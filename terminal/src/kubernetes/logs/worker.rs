//! Child process lifetime and bounded output for live log streams.

use super::TAIL_BYTES;
use gpui_kit::SharedString;
use std::{
    collections::VecDeque,
    io::{self, Read},
    process::Command,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

#[derive(Default)]
pub(super) struct Tail {
    pub(super) text: VecDeque<u8>,
    revised: bool,
    truncated: bool,
}

impl Tail {
    pub(super) fn append(&mut self, bytes: &[u8]) {
        let overflow = (self.text.len() + bytes.len()).saturating_sub(TAIL_BYTES);
        self.truncated |= overflow != 0;
        if overflow >= self.text.len() {
            let skip = overflow - self.text.len();
            self.text.clear();
            self.text.extend(&bytes[skip..]);
        } else {
            self.text.drain(..overflow);
            self.text.extend(bytes);
        }
        self.revised = true;
    }
    pub(super) fn updated(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.revised) {
            return None;
        }
        let prefix = if self.truncated {
            "[Earlier output discarded]\n"
        } else {
            ""
        };
        let mut result = String::with_capacity(prefix.len() + self.text.len());
        result.push_str(prefix);
        let text = String::from_utf8_lossy(self.text.make_contiguous());
        crate::ui::append_clean_text(&mut result, &text, false);
        Some(result)
    }
}

pub(super) enum Update {
    Output(String),
    End(SharedString, Option<String>),
}

pub(super) fn follow(
    command: Command,
    stop: &mpsc::Receiver<()>,
    send: &async_channel::Sender<Update>,
) -> anyhow::Result<()> {
    let (mut child, mut reader, job) = crate::forwards::spawn_kubectl(
        command,
        "Could not start kubectl logs",
        "Could not manage kubectl logs",
    )?;
    let tail = Arc::new(Mutex::new(Tail::default()));
    let buffer = tail.clone();
    let read = thread::Builder::new()
        .name("relay-pod-log-reader".into())
        .spawn(move || -> io::Result<()> {
            let mut chunk = [0_u8; 8192];
            loop {
                let size = reader.read(&mut chunk)?;
                if size == 0 {
                    return Ok(());
                }
                buffer.lock().unwrap().append(&chunk[..size]);
            }
        });
    let result = read
        .as_ref()
        .map_err(|error| anyhow::anyhow!("Could not read logs: {error}"))
        .and_then(|_| {
            loop {
                if send.is_closed() {
                    return Ok(SharedString::from("Stopped"));
                }
                if let Some(status) = child.try_wait()? {
                    return Ok(if status.success() {
                        "Ended".into()
                    } else {
                        format!("kubectl exited {status}").into()
                    });
                }
                if !send.is_full()
                    && let Some(text) = tail.lock().unwrap().updated()
                {
                    let _ = send.try_send(Update::Output(text));
                }
                if !matches!(
                    stop.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return Ok(SharedString::from("Stopped"));
                }
            }
        });
    drop(job);
    let _ = child.wait();
    if let Ok(read) = read {
        read.join()
            .map_err(|_| anyhow::anyhow!("Log reader stopped unexpectedly"))??;
    }
    let text = tail.lock().unwrap().updated();
    let _ = send.send_blocking(Update::End(result?, text));
    Ok(())
}
