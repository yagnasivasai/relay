use crate::profiles::{Profile, Transport};
use gpui_kit::{App, Global};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, Weak},
};
use zeroize::{Zeroize, Zeroizing};

const LIMIT: usize = 30;
const MAX_BYTES: usize = 500;

fn connection_key(profile: &Profile) -> String {
    let mut hash = Sha256::new();
    let mut field = |s: &str| {
        hash.update((s.len() as u64).to_le_bytes());
        hash.update(s.as_bytes());
    };
    field(&profile.id);
    match &profile.transport {
        Transport::Ssh(ssh) => {
            field("ssh");
            field(&ssh.host.to_ascii_lowercase());
            field(&ssh.port.to_string());
            field(&ssh.user);
            for jump in &ssh.jump_hosts {
                field(jump);
            }
        }
        Transport::Local { command, args } => {
            field("local");
            field(command);
            for arg in args {
                field(arg);
            }
        }
        Transport::Telnet { host, port } => {
            field("telnet");
            field(host);
            field(&port.to_string());
        }
        Transport::Serial { port, baud_rate } => {
            field("serial");
            field(port);
            field(&baud_rate.to_string());
        }
    }
    use std::fmt::Write;
    let mut key = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(&mut key, "{byte:02x}").unwrap();
    }
    key
}

// DPAPI uses the current Windows user's scope. Bind each blob to its connection.
fn protect(data: &mut [u8], key: &str, encrypt: bool) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    use std::{ptr, slice};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    anyhow::ensure!(
        !data.is_empty() && data.len() <= 128 * 1024,
        "Invalid history size"
    );
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into()?,
        pbData: data.as_mut_ptr(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: key.len().try_into()?,
        pbData: key.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: both inputs live through the call. Windows owns the returned buffer
    // until LocalFree; copy it out and wipe plaintext before releasing it.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        anyhow::ensure!(!output.pbData.is_null(), "Missing DPAPI result");
        let bytes = slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(bytes.to_vec());
        if !encrypt {
            bytes.zeroize();
        }
        LocalFree(output.pbData.cast());
        Ok(copy)
    }
}

fn load(path: &Path, key: &str) -> anyhow::Result<Vec<String>> {
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    anyhow::ensure!(
        path.metadata()?.len() <= 128 * 1024,
        "History file too large"
    );
    let data = protect(&mut std::fs::read(path)?, key, false)?;
    let mut entries: Vec<String> = serde_json::from_slice(&data)?;
    entries.retain(|s| s.len() <= MAX_BYTES && crate::terminal_view::commands::learnable(s));
    entries.truncate(LIMIT);
    Ok(entries)
}

fn promote(entries: &mut Vec<String>, command: String) {
    entries.retain(|s| s != &command);
    entries.insert(0, command);
    entries.truncate(LIMIT);
}

fn update(dir: &Path, key: &str, command: Option<String>) -> anyhow::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    // Serialize read/modify/replace across separate Relay processes.
    let lock = std::fs::File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join("writer.lock"))?;
    lock.lock()?;
    let path = dir.join(key);
    if let Some(command) = command {
        let mut entries = load(&path, key)?;
        if entries.first() == Some(&command) {
            return Ok(());
        }
        promote(&mut entries, command);
        let mut data = Zeroizing::new(serde_json::to_vec(&entries)?);
        let encrypted = protect(&mut data, key, true)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&encrypted)?;
        file.persist(&path)?;
    } else if path.try_exists()? {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct State {
    pub entries: Vec<String>,
    pub failed: bool,
    cleared: bool,
    generation: u64,
}

enum Action {
    Load,
    Add(String),
    Clear,
}

struct Job {
    key: Arc<str>,
    state: Arc<Mutex<State>>,
    action: Action,
}

impl Job {
    fn run(self, dir: &Path) -> anyhow::Result<()> {
        match self.action {
            Action::Load => {
                let entries = load(&dir.join(&*self.key), &self.key)?;
                let mut state = self.state.lock().unwrap();
                if !state.cleared {
                    for entry in entries {
                        if state.entries.len() >= LIMIT {
                            break;
                        }
                        if !state.entries.contains(&entry) {
                            state.entries.push(entry);
                        }
                    }
                }
                Ok(())
            }
            Action::Add(command) => update(dir, &self.key, Some(command)),
            Action::Clear => update(dir, &self.key, None),
        }
    }
}

struct Store {
    queue: async_channel::Sender<Job>,
    open: HashMap<Arc<str>, Weak<Mutex<State>>>,
}
impl Global for Store {}

pub(crate) fn init(cx: &mut App) {
    let Ok(dir) = crate::storage::directory().map(|p| p.join("CommandHistory")) else {
        return;
    };
    let (queue, jobs) = async_channel::bounded::<Job>(256);
    let mut worker = Some(cx.background_executor().spawn(async move {
        while let Ok(job) = jobs.recv().await {
            let state = job.state.clone();
            let failed = job.run(&dir).is_err();
            state.lock().unwrap().failed = failed;
        }
    }));
    cx.set_global(Store {
        queue: queue.clone(),
        open: HashMap::new(),
    });
    cx.on_app_quit(move |_| {
        queue.close();
        let worker = worker.take();
        async move {
            if let Some(task) = worker {
                task.await;
            }
        }
    })
    .detach();
}

#[derive(Default, Clone)]
pub(crate) struct History {
    state: Arc<Mutex<State>>,
    store: Option<(Arc<str>, async_channel::Sender<Job>)>,
}

impl History {
    pub fn open(profile: &Profile, cx: &mut App) -> Self {
        if !cx.has_global::<Store>() {
            return Self::default();
        }
        Self::connect(profile, cx.global_mut::<Store>())
    }

    fn connect(profile: &Profile, store: &mut Store) -> Self {
        let key: Arc<str> = connection_key(profile).into();
        store.open.retain(|_, state| state.strong_count() > 0);
        let existing = store.open.get(&key).and_then(Weak::upgrade);
        let load = existing.is_none();
        let state = existing.unwrap_or_default();
        store.open.insert(key.clone(), Arc::downgrade(&state));
        let history = Self {
            state,
            store: Some((key, store.queue.clone())),
        };
        if load {
            history.enqueue(Action::Load);
        }
        history
    }

    fn enqueue(&self, action: Action) {
        if let Some((key, queue)) = &self.store
            && queue
                .try_send(Job {
                    key: key.clone(),
                    state: self.state.clone(),
                    action,
                })
                .is_err()
        {
            self.read().failed = true;
        }
    }

    pub fn read(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn remember(&self, command: String, persist: bool) {
        if command.len() > MAX_BYTES {
            return;
        }
        if persist {
            if !crate::terminal_view::commands::learnable(&command) {
                return;
            }
            promote(&mut self.read().entries, command.clone());
            self.enqueue(Action::Add(command));
        } else {
            promote(&mut self.read().entries, command);
        }
    }

    pub fn clear(&self) {
        {
            let mut state = self.read();
            state.entries.clear();
            state.cleared = true;
            state.generation += 1;
        }
        self.enqueue(Action::Clear);
    }

    pub fn generation(&self) -> u64 {
        self.read().generation
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/command_history.rs"]
mod tests;
