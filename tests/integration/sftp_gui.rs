use super::SftpBrowser;
use crate::terminal_core::ssh::SshConnection;
use crate::terminal_core::ssh::SshOptions;
use crate::{App, AsyncWindowContext, Bounds, Div, Global, Pixels, point, px, size};
use gpui_kit::{AppContext, WindowOptions};

use russh::{
    Channel, ChannelId, Pty,
    keys::PublicKey,
    server::{self, Auth, VerifiedPublicKey},
};
use russh_sftp::{
    protocol::{
        Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
        StatusCode,
    },
    server::Handler,
};
use std::time::{Duration, Instant};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

type Received = Arc<Mutex<HashMap<SftpHandle, Vec<u8>>>>;

const FILE: &str = "drop.txt";
const FOLDER: &str = "drop folder";
const NESTED_FILE: &str = "nested.txt";
const NEW_FOLDER: &str = "relay-new-folder";
const RENAMED: &str = "relay-renamed.txt";
const FILE_BYTES: &[u8] = b"Windows native GPUI SFTP drop";
const NESTED_BYTES: &[u8] = b"Nested file from Explorer";

fn is_staging(path: &[u8]) -> bool {
    path.starts_with(b"/files/.relay-transfer-")
}

struct Server {
    identity: PublicKey,
    channel: Option<Channel<server::Msg>>,
    received: Received,
    download: bool,
    write_delay: Duration,
}

impl server::Handler for Server {
    type Error = anyhow::Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> anyhow::Result<Auth> {
        Ok(if user == "fixture" && key.public_key == &self.identity {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<server::Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> anyhow::Result<()> {
        self.channel = Some(channel);
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        session: &mut server::Session,
    ) -> anyhow::Result<()> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut server::Session,
    ) -> anyhow::Result<()> {
        session.channel_success(channel)?;
        session.data(channel, b"relay SSH fixture> ".to_vec())?;
        Ok(())
    }

    async fn data(
        &mut self,
        _: ChannelId,
        bytes: &[u8],
        session: &mut server::Session,
    ) -> anyhow::Result<()> {
        if bytes == b"fixture-drop" {
            session.disconnect(
                russh::Disconnect::ConnectionLost,
                "simulated network loss",
                "en",
            )?;
        }
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        command: &[u8],
        session: &mut server::Session,
    ) -> anyhow::Result<()> {
        if !command
            .windows(b"RELAY_HEALTH_V1".len())
            .any(|chunk| chunk == b"RELAY_HEALTH_V1")
        {
            session.channel_failure(channel)?;
            return Ok(());
        }
        session.channel_success(channel)?;
        session.data(channel, b"RELAY_HEALTH_V1\nuptime 3602.5\nload 0.42\nmemory 4096 1024\ndisk 75%\ncpu 100 0 20 880 0 0 0 0\nRELAY_HEALTH_END\n".to_vec())?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut server::Session,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(name == "sftp");
        session.channel_success(channel)?;
        let wire = self.channel.take().expect("session channel");
        russh_sftp::server::run(
            wire.into_stream(),
            Files(
                self.received.clone(),
                self.download,
                false,
                self.write_delay,
            ),
        )
        .await;
        Ok(())
    }
}

struct Files(Received, bool, bool, Duration);

fn fixture_attrs(path: &[u8]) -> FileAttributes {
    let directory = matches!(
        path,
        b"/files" | b"/files/drop folder" | b"/files/relay-new-folder"
    ) || is_staging(path) && !path.ends_with(b".txt");
    FileAttributes {
        permissions: Some(if directory { 0o040755 } else { 0o100644 }),
        size: Some(match path {
            b"/files/drop.txt" => FILE_BYTES.len() as u64,
            b"/files/drop folder/nested.txt" => NESTED_BYTES.len() as u64,
            _ => 0,
        }),
        ..Default::default()
    }
}

impl Handler for Files {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, StatusCode> {
        let path = if path.as_bytes() == b"." {
            "/home/fixture".into()
        } else {
            path
        };
        Ok(Name {
            id,
            files: vec![File::dummy(path)],
        })
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, StatusCode> {
        self.2 = false;
        Ok(Handle {
            id,
            handle: path.into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        if !self.1 || std::mem::replace(&mut self.2, true) {
            return Err(StatusCode::Eof);
        }
        let files = match handle.as_bytes() {
            b"/files" => {
                let changes = self.0.lock().unwrap();
                let mut entries = vec![File::new(FOLDER, fixture_attrs(b"/files/drop folder"))];
                if changes.contains_key(&SftpHandle::from("/files/relay-new-folder")) {
                    entries.push(File::new(
                        NEW_FOLDER,
                        fixture_attrs(b"/files/relay-new-folder"),
                    ));
                }
                if !changes.contains_key(&SftpHandle::from("/files/.deleted")) {
                    let name =
                        if changes.contains_key(&SftpHandle::from("/files/relay-renamed.txt")) {
                            RENAMED
                        } else {
                            FILE
                        };
                    entries.push(File::new(name, fixture_attrs(b"/files/drop.txt")));
                }
                entries
            }
            b"/files/drop folder" => vec![File::new(
                "nested.txt",
                fixture_attrs(b"/files/drop folder/nested.txt"),
            )],
            _ => return Err(StatusCode::Eof),
        };
        Ok(Name { id, files })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        Ok(Attrs {
            id,
            attrs: fixture_attrs(path.as_bytes()),
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        self.lstat(id, path).await
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let bytes = match handle.as_bytes() {
            b"/files/drop.txt" => FILE_BYTES,
            b"/files/drop folder/nested.txt" => NESTED_BYTES,
            _ => return Err(StatusCode::NoSuchFile),
        };
        let start = offset as usize;
        if start >= bytes.len() {
            return Err(StatusCode::Eof);
        }
        Ok(Data {
            id,
            data: bytes[start..bytes.len().min(start + len as usize)].to_vec(),
        })
    }

    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        if is_staging(path.as_bytes()) && flags.contains(OpenFlags::CREATE | OpenFlags::EXCLUDE) {
            let mut files = self.0.lock().unwrap();
            let key = path.clone().into();
            if files.contains_key(&key) {
                return Err(StatusCode::Failure);
            }
            files.insert(key, Vec::new());
        } else if !(self.1
            && flags.bits() == OpenFlags::READ.bits()
            && matches!(
                path.as_bytes(),
                b"/files/drop.txt" | b"/files/drop folder/nested.txt"
            ))
        {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(Handle {
            id,
            handle: path.into(),
        })
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        match path.as_bytes() {
            path_bytes if is_staging(path_bytes) => {
                let mut files = self.0.lock().unwrap();
                let key = path.into();
                if files.contains_key(&key) {
                    return Err(StatusCode::Failure);
                }
                files.insert(key, Vec::new());
            }
            b"/files/relay-new-folder" if self.1 => {
                self.0.lock().unwrap().insert(path.into(), Vec::new());
            }
            _ => return Err(StatusCode::PermissionDenied),
        }
        Ok(ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        old: SftpString,
        new: SftpString,
    ) -> Result<Status, StatusCode> {
        if is_staging(old.as_bytes())
            && matches!(new.as_bytes(), b"/files/drop.txt" | b"/files/drop folder")
        {
            let mut files = self.0.lock().unwrap();
            let old = old.as_bytes();
            let new = new.as_bytes();
            let prefix = [old, b"/"].concat();
            let moves: Vec<_> = files
                .keys()
                .filter_map(|entry| {
                    let path = entry.as_bytes();
                    let suffix = if path == old {
                        &b""[..]
                    } else {
                        path.strip_prefix(prefix.as_slice())?;
                        &path[old.len()..]
                    };
                    Some((entry.clone(), SftpHandle::from([new, suffix].concat())))
                })
                .collect();
            if moves.is_empty() || moves.iter().any(|(_, target)| files.contains_key(target)) {
                return Err(StatusCode::Failure);
            }
            for (old, new) in moves {
                let bytes = files.remove(&old).expect("staged entry");
                files.insert(new, bytes);
            }
            return Ok(ok(id));
        }
        if !self.1
            || old.as_bytes() != b"/files/drop.txt"
            || new.as_bytes() != b"/files/relay-renamed.txt"
        {
            return Err(StatusCode::PermissionDenied);
        }
        self.0.lock().unwrap().insert(new.into(), Vec::new());
        Ok(ok(id))
    }

    async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        if is_staging(path.as_bytes()) {
            self.0
                .lock()
                .unwrap()
                .remove(&path.into())
                .ok_or(StatusCode::NoSuchFile)?;
            return Ok(ok(id));
        }
        if !self.1 || path.as_bytes() != b"/files/relay-renamed.txt" {
            return Err(StatusCode::PermissionDenied);
        }
        let mut changes = self.0.lock().unwrap();
        changes
            .remove(&SftpHandle::from("/files/relay-renamed.txt"))
            .ok_or(StatusCode::NoSuchFile)?;
        changes.insert(SftpHandle::from("/files/.deleted"), Vec::new());
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
        let prefix = [path.as_bytes(), b"/"].concat();
        if !is_staging(path.as_bytes())
            || self
                .0
                .lock()
                .unwrap()
                .keys()
                .any(|key| key.as_bytes().starts_with(&prefix))
        {
            return Err(StatusCode::Failure);
        }
        self.remove(id, path).await
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        bytes: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        if handle.as_bytes().ends_with(b"/nested.txt") {
            tokio::time::sleep(Duration::from_millis(850)).await;
        }
        if !self.3.is_zero() {
            tokio::time::sleep(self.3).await;
        }
        if std::env::var_os("RELAY_SFTP_EXPLORER_DROP").is_some() {
            println!(
                "SFTP WRITE {} at {offset}: {} bytes",
                String::from_utf8_lossy(handle.as_bytes()),
                bytes.len()
            );
        }
        let mut received = self.0.lock().unwrap();
        let contents = received.entry(handle).or_default();
        if offset != contents.len() as u64 {
            return Err(StatusCode::Failure);
        }
        contents.extend(bytes);
        Ok(ok(id))
    }

    async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, StatusCode> {
        Ok(ok(id))
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "".into(),
        language_tag: "".into(),
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn windows_sftp_drop_reaches_loopback_server() -> anyhow::Result<()> {
    run_fixture(false, false)
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn windows_sftp_drag_downloads() -> anyhow::Result<()> {
    run_fixture(true, false)
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn windows_sftp_opens_inside_terminal_view() -> anyhow::Result<()> {
    run_fixture(true, true)
}

#[derive(Default)]
struct Layout {
    surfaces: std::cell::RefCell<HashMap<&'static str, bool>>,
    split: std::cell::Cell<Option<[Bounds<Pixels>; 2]>>,
    entries: std::cell::RefCell<[Option<Bounds<Pixels>>; 2]>,
    fields_aligned: std::cell::RefCell<[bool; 2]>,
    name_columns: std::cell::RefCell<[Option<(Pixels, Pixels)>; 2]>,
}

impl Global for Layout {}

pub(super) fn track_surface(mut panel: Div, name: &'static str, cx: &App) -> Div {
    use crate::panel_layout::matches_surface;
    use gpui_kit::component::ActiveTheme;
    if let Some(probe) = cx.try_global::<Layout>() {
        let valid = match name {
            "browser" => matches_surface(&mut panel, cx.theme().ring.opacity(0.10), true, cx),
            "files" => matches_surface(&mut panel, cx.theme().sidebar, false, cx),
            _ => matches_surface(&mut panel, cx.theme().secondary.opacity(0.45), true, cx),
        };
        probe.surfaces.borrow_mut().insert(name, valid);
    }
    panel
}

pub(crate) fn track_split(row: Div, cx: &App) -> Div {
    if !cx.has_global::<Layout>() {
        return row;
    }
    row.on_children_prepainted(|bounds, _, cx| {
        if let [terminal, drawer] = bounds.as_slice() {
            cx.global::<Layout>().split.set(Some([*terminal, *drawer]));
        }
    })
}

pub(super) fn track_row(row: gpui_kit::AnyElement, index: usize, cx: &App) -> gpui_kit::AnyElement {
    use crate::{IntoElement, ParentElement, Styled, div};

    if !cx.has_global::<Layout>() || index >= 2 {
        return row;
    }
    // Measure the row itself. Its labels and hover actions have intrinsic widths.
    div()
        .w_full()
        .child(row)
        .on_children_prepainted(move |bounds, _, cx| {
            cx.global::<Layout>().entries.borrow_mut()[index] = bounds.first().copied();
        })
        .into_any_element()
}

pub(super) fn track_name(content: Div, index: usize, cx: &App) -> Div {
    if !cx.has_global::<Layout>() || index >= 2 {
        return content;
    }
    content.on_children_prepainted(move |bounds, _, cx| {
        if let [icon, name] = bounds.as_slice() {
            cx.global::<Layout>().name_columns.borrow_mut()[index] =
                Some((icon.left(), name.left()));
        }
    })
}

pub(super) fn track_entry(row: Div, index: usize, cx: &App) -> Div {
    if !cx.has_global::<Layout>() || index >= 2 {
        return row;
    }
    row.on_children_prepainted(move |bounds, _, cx| {
        // Exclude the absolute hover actions, which intentionally overlay the fields.
        let fields = &bounds[..bounds.len().saturating_sub(1)];
        cx.global::<Layout>().fields_aligned.borrow_mut()[index] = !fields.is_empty()
            && fields
                .windows(2)
                .all(|pair| pair[0].right() <= pair[1].left() + px(1.));
    })
}

async fn measure(cx: &mut AsyncWindowContext, width: Pixels) -> anyhow::Result<Bounds<Pixels>> {
    let height = cx.update(|window, cx| {
        cx.set_global(Layout::default());
        cx.set_global(crate::workspace_smoke::PanelEdges::default());
        window.refresh();
        window.viewport_size().height
    })?;
    crate::workspace_smoke::resize_and_paint(cx, size(width, height)).await?;
    cx.update(|window, cx| {
        crate::workspace_smoke::require_edge(cx, "SFTP drawer")?;
        crate::workspace_smoke::require_edge(cx, "SFTP")?;
        let probe = cx.global::<Layout>();
        let surfaces = probe.surfaces.borrow();
        for name in ["browser", "controls", "files"] {
            anyhow::ensure!(surfaces.get(name) == Some(&true),
                "SFTP {name} missing or incorrect panel color, radius or divider at {width:?}: {surfaces:?}");
        }
        let Some([terminal, drawer]) = probe.split.get() else {
            anyhow::bail!("Missing embedded SFTP split at {width:?}");
        };
        let close = |a: Pixels, b: Pixels| (a - b).abs() <= px(2.);
        anyhow::ensure!(
            terminal.size.width > px(0.)
                && close(terminal.right(), drawer.left())
                && close(terminal.top(), drawer.top())
                && close(terminal.bottom(), drawer.bottom())
                && drawer.right() <= window.viewport_size().width + px(1.)
                && drawer.size.width <= width * 0.55 + px(1.),
            "Invalid SFTP split: {terminal:?} {drawer:?}"
        );
        let [Some(a), Some(b)] = *probe.entries.borrow() else {
            anyhow::bail!("Missing SFTP rows at {width:?}");
        };
        let [Some((icon, name)), Some((other_icon, other_name))] = *probe.name_columns.borrow() else {
            anyhow::bail!("Missing SFTP icons or names at {width:?}");
        };
        anyhow::ensure!(
            (icon - other_icon).abs() <= px(1.) && (name - other_name).abs() <= px(1.)
                && icon >= a.left() && icon <= a.left() + px(16.) && name > icon,
            "SFTP icons and names must start in aligned left columns at {width:?}"
        );
        anyhow::ensure!(
            probe.fields_aligned.borrow().iter().all(|aligned| *aligned)
                && close(a.size.height, crate::ui::density(cx).row_height())
                && close(b.size.height, crate::ui::density(cx).row_height())
                && a.size.width > drawer.size.width * 0.8
                && b.size.width > drawer.size.width * 0.8
                && close(a.left(), b.left())
                && close(a.right(), b.right())
                && a.left() >= drawer.left()
                && b.left() >= drawer.left()
                && a.right() <= drawer.right() + px(1.)
                && b.right() <= drawer.right() + px(1.)
                && (a.bottom() <= b.top() + px(1.) || b.bottom() <= a.top() + px(1.)),
            "Misaligned SFTP rows at {width:?}: {a:?} {b:?}, fields aligned: {:?}",
            probe.fields_aligned.borrow()
        );
        Ok::<_, anyhow::Error>(drawer)
    })?
}

async fn check_resize(cx: &mut AsyncWindowContext) -> anyhow::Result<()> {
    use crate::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    let wide_width = crate::workspace_smoke::WIDE_WIDTH;
    let wide = measure(cx, wide_width).await?;
    cx.update(|window, cx| {
        let start = point(wide.left() + px(3.), wide.center().y);
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: start,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        for delta in [12., 40., 84.] {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: start - point(px(delta), px(0.)),
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
        }
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: start - point(px(84.), px(0.)),
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    })?;
    let dragged = measure(cx, wide_width).await?;
    anyhow::ensure!(
        dragged.size.width > wide.size.width + px(16.)
            && (dragged.right() - wide.right()).abs() <= px(2.),
        "SFTP divider did not widen the drawer"
    );
    let narrow = measure(cx, px(620.)).await?;
    anyhow::ensure!(
        narrow.size.width < dragged.size.width,
        "SFTP drawer failed to shrink"
    );
    let restored = measure(cx, wide_width).await?;
    anyhow::ensure!(
        (restored.left() - dragged.left()).abs() <= px(2.)
            && (restored.right() - dragged.right()).abs() <= px(2.),
        "SFTP divider position was lost after widening"
    );
    Ok(())
}

struct FixtureView(gpui_kit::AnyView);

impl gpui_kit::Render for FixtureView {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        self.0.clone()
    }
}

async fn check_file_actions(
    browser: &gpui_kit::Entity<SftpBrowser>,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    for (step, expected) in [
        ["drop folder", NEW_FOLDER, FILE].as_slice(),
        ["drop folder", NEW_FOLDER, RENAMED].as_slice(),
        ["drop folder", NEW_FOLDER].as_slice(),
    ]
    .into_iter()
    .enumerate()
    {
        cx.update(|window, cx| {
            browser.update(cx, |browser, cx| match step {
                0 => {
                    browser.new_folder =
                        Some(cx.new(|cx| {
                            super::InputState::new(window, cx).default_value(NEW_FOLDER)
                        }));
                    browser.create_folder(window, cx);
                }
                1 => {
                    browser.begin_rename(FILE.into(), window, cx);
                    browser.rename.as_ref().unwrap().1.update(cx, |input, cx| {
                        input.set_value(RENAMED, window, cx);
                    });
                    browser.apply_rename(window, cx);
                }
                _ => browser.delete_confirmed("/files", RENAMED.into(), false, window, cx),
            });
        })?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let done = cx.update(|_, cx| {
                let browser = browser.read(cx);
                !browser.busy
                    && browser.directory.as_ref().is_some_and(|dir| {
                        dir.entries.len() == expected.len()
                            && expected
                                .iter()
                                .all(|name| dir.entries.iter().any(|entry| entry.name == *name))
                    })
            })?;
            if done {
                break;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "SFTP listing did not update to {expected:?}"
            );
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        crate::workspace_smoke::painted(cx).await?;
    }
    Ok(())
}

pub(crate) struct LoopbackSftp {
    _runtime: tokio::runtime::Runtime,
    port: u16,
    pin: String,
    key: std::path::PathBuf,
    received: Received,
}

impl LoopbackSftp {
    pub(crate) fn start(
        directory: &std::path::Path,
        download: bool,
        write_delay: Duration,
    ) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Runtime::new()?;
        let listener =
            runtime.block_on(async { tokio::net::TcpListener::bind("127.0.0.1:0").await })?;
        let port = listener.local_addr()?.port();
        let key = directory.join("key");
        let (host, identity, pin) = crate::terminal_core::ssh::loopback_keys(&key)?;
        let received = Received::default();
        let server_received = received.clone();
        runtime.spawn(async move {
            let config = Arc::new(server::Config {
                keys: vec![host],
                ..Default::default()
            });
            while let Ok((socket, _)) = listener.accept().await {
                let handler = Server {
                    identity: identity.public_key().clone(),
                    channel: None,
                    received: server_received.clone(),
                    download,
                    write_delay,
                };
                let _ = server::run_stream(config.clone(), socket, handler).await;
            }
        });
        Ok(Self {
            _runtime: runtime,
            port,
            pin,
            key,
            received,
        })
    }

    pub(crate) fn profile(&self, mut profile: crate::Profile) -> crate::Profile {
        profile.transport = crate::Transport::Ssh(
            serde_json::from_value(serde_json::json!({
                "host": "127.0.0.1", "user": "fixture", "port": self.port,
                "host_key_sha256": self.pin, "identity_file": self.key
            }))
            .expect("SSH fixture profile"),
        );
        profile
    }

    pub(crate) fn received_bytes(&self) -> usize {
        self.received.lock().unwrap().values().map(Vec::len).sum()
    }

    pub(crate) fn take_upload(&self) -> Option<Vec<u8>> {
        self.received
            .lock()
            .unwrap()
            .remove(&SftpHandle::from("/files/drop.txt"))
    }
}

pub(crate) fn queue_benchmark_upload(
    browser: &mut SftpBrowser,
    source: std::path::PathBuf,
    cx: &mut gpui_kit::Context<SftpBrowser>,
) {
    browser.upload_selection(vec![source], cx);
}

pub(crate) fn benchmark_directory_ready(browser: &SftpBrowser) -> bool {
    !browser.busy
        && browser
            .directory
            .as_ref()
            .is_some_and(|dir| dir.path == "/files")
}

pub(crate) fn load_benchmark_directory(
    browser: &mut SftpBrowser,
    cx: &mut gpui_kit::Context<SftpBrowser>,
) -> bool {
    if browser.busy {
        return false;
    }
    browser.load("/files".into(), cx);
    true
}

pub(crate) fn benchmark_transfer_state(browser: &SftpBrowser) -> Option<&'static str> {
    browser.fixture_transfer().map(|(_, state, _)| state)
}

fn run_fixture(download: bool, embedded: bool) -> anyhow::Result<()> {
    let explorer = if download {
        std::env::var_os("RELAY_SFTP_EXPLORER_DOWNLOAD").is_some()
    } else {
        std::env::var_os("RELAY_SFTP_EXPLORER_DROP").is_some()
    };
    let directory = if explorer {
        // Explorer runs outside the command sandbox and needs a visible source folder.
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target");
        std::fs::create_dir_all(&target)?;
        tempfile::Builder::new()
            .prefix("sftp-explorer-")
            .tempdir_in(target.canonicalize()?)?
    } else {
        tempfile::tempdir()?
    };
    let server = LoopbackSftp::start(directory.path(), download, Duration::ZERO)?;
    let source = directory.path().join("Explorer drop fixture");
    let folder = source.join(FOLDER);
    std::fs::create_dir_all(&folder)?;
    let path = source.join(FILE);
    std::fs::write(&path, FILE_BYTES)?;
    std::fs::write(folder.join(NESTED_FILE), NESTED_BYTES)?;
    if explorer {
        println!(
            "Explorer source: {}",
            source.display().to_string().trim_start_matches(r"\\?\")
        );
    }
    let destination = directory.path().join("Explorer download destination");
    if explorer && download {
        std::fs::create_dir(&destination)?;
        println!(
            "Explorer destination: {}",
            destination
                .display()
                .to_string()
                .trim_start_matches(r"\\?\")
        );
    }
    let destination_check = destination.clone();
    let received = server.received.clone();
    let ssh_profile =
        embedded.then(|| server.profile(crate::Profiles::default().default_profile().clone()));
    let connection = if embedded {
        None
    } else {
        Some(SshConnection::connect(SshOptions {
            tofu_directory: None,
            ec2_instance_connect: None,
            host: "127.0.0.1".into(),
            port: server.port,
            user: "fixture".into(),
            host_key_sha256: Some(server.pin.clone()),
            identity_file: Some(server.key.clone()),
            jump_hosts: vec![],
            outbound_proxy: None,
            proxy_command: None,
            known_hosts: None,
            agent: false,
            pageant: false,
            agent_forward: false,
            x11: None,
            reuse_key: None,
            login_script: vec![],
            keyboard_interactive: false,
            socks_ports: vec![],
            passphrase_env: None,
            password_env: None,
            saved_password: None,
            saved_key_passphrase: None,
            local_forwards: vec![],
            remote_forwards: vec![],
        })?)
    };
    let report = received.clone();
    let outcome = std::rc::Rc::new(std::cell::Cell::new(false));
    let outcome_in_app = outcome.clone();
    gpui_kit::application()
        .with_assets(crate::appearance::Assets)
        .run(move |cx| {
            gpui_kit::component::init(cx);
            crate::sftp_menu::init(cx);
            crate::sftp_menu::register_sftp_menu_hook(cx, |entry| {
                if !entry.is_directory {
                    vec![crate::sftp_menu::SftpMenuAction::new(
                        "Fixture file action",
                        |_, _, _| {},
                    )]
                } else {
                    vec![]
                }
            });
            let entry = crate::sftp_menu::SftpMenuContext {
                directory: "/files".into(),
                path: "/files/drop.txt".into(),
                name: "drop.txt".into(),
                is_directory: false,
                is_symlink: false,
            };
            let actions = crate::sftp_menu::actions(cx, &entry);
            assert!(
                actions
                    .iter()
                    .any(|action| action.label.as_ref() == "Fixture file action")
            );
            crate::appearance::apply_theme(crate::appearance::TerminalTheme::default(), cx);
            let target = std::rc::Rc::new(std::cell::OnceCell::new());
            let installed = target.clone();
            let embedded_browser = std::rc::Rc::new(std::cell::OnceCell::new());
            let installed_browser = embedded_browser.clone();
            let ssh_terminal = std::rc::Rc::new(std::cell::OnceCell::new());
            let installed_terminal = ssh_terminal.clone();
            let browser_window = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: (explorer && download).then(|| {
                        gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                            gpui_kit::point(gpui_kit::px(70.), gpui_kit::px(30.)),
                            gpui_kit::size(gpui_kit::px(850.), gpui_kit::px(420.)),
                        ))
                    }),
                    titlebar: Some(gpui_kit::TitlebarOptions {
                        title: Some(
                            if download {
                                "Relay SFTP Explorer Download Test"
                            } else {
                                "Relay SFTP Explorer Drop Test"
                            }
                            .into(),
                        ),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let drop_target =
                        crate::explorer_drop::install(window, cx).expect("Windows drop target");
                    assert!(installed.set(drop_target).is_ok());
                    if let Some(profile) = ssh_profile {
                        let view =
                            cx.new(|cx| crate::TerminalView::new(profile, false, window, cx));
                        assert!(installed_terminal.set(view.clone()).is_ok());
                        cx.new(|_| FixtureView(view.into()))
                    } else {
                        let browser = cx.new(|cx| {
                            SftpBrowser::new(
                                connection.expect("SFTP fixture connection"),
                                None,
                                window,
                                cx,
                            )
                        });
                        assert!(installed_browser.set(browser.clone()).is_ok());
                        cx.new(|_| FixtureView(browser.into()))
                    }
                },
            );
            let executor = cx.background_executor().clone();
            cx.spawn(async move |cx| {
                let (browser_window, _) = browser_window.await.expect("native SFTP window");
                let browser = if let Some(terminal) = ssh_terminal.get() {
                    let mut window_cx = browser_window
                        .update(cx, |_, window, cx| window.to_async(cx))
                        .expect("SFTP window");
                    match crate::TerminalView::verify_ssh_lifecycle(terminal, &mut window_cx).await
                    {
                        Ok(browser) => browser,
                        Err(error) => {
                            eprintln!("SSH lifecycle failed: {error:#}");
                            cx.update(|cx| cx.quit());
                            return;
                        }
                    }
                } else {
                    embedded_browser.get().expect("SFTP browser").clone()
                };
                let mut dispatched = false;
                let mut reported_directory = false;
                let mut stage_index = 0;
                let mut ready_announced = false;
                let mut cancelled = false;
                let mut retried = false;
                let mut jump_stage = 0;
                let deadline =
                    Instant::now() + Duration::from_secs(if explorer { 600 } else { 12 });
                while Instant::now() < deadline {
                    executor.timer(Duration::from_millis(50)).await;
                    let done = browser_window
                        .update(cx, |_, window, cx| {
                            let directory = browser
                                .read(cx)
                                .directory
                                .as_ref()
                                .map(|dir| dir.path.clone());
                            if !reported_directory && directory.as_deref() == Some("/home/fixture")
                            {
                                browser.update(cx, |browser, cx| {
                                    browser.shell_directory_changed("/files".into(), cx)
                                });
                                reported_directory = true;
                            }
                            if embedded {
                                return browser
                                    .read(cx)
                                    .directory
                                    .as_ref()
                                    .is_some_and(|dir| dir.entries.len() == 2);
                            }
                            if download {
                                let state = browser.read(cx);
                                if !state.busy
                                    && directory.as_deref() == Some("/files")
                                    && stage_index < 2
                                {
                                    let (name, is_directory) = if stage_index == 0 {
                                        (FILE, false)
                                    } else {
                                        (FOLDER, true)
                                    };
                                    let entry = crate::sftp_menu::SftpMenuContext {
                                        name: name.into(),
                                        path: format!("/files/{name}"),
                                        directory: "/files".into(),
                                        is_directory,
                                        is_symlink: false,
                                    };
                                    browser.update(cx, |browser, cx| {
                                        browser.prepare_download_for(entry, None, cx)
                                    });
                                    stage_index += 1;
                                }
                                let ready = browser
                                    .read(cx)
                                    .prepared_downloads
                                    .as_ref()
                                    .filter(|ready| ready.files.len() == 2);
                                if explorer && ready.is_some() && !ready_announced {
                                    println!(
                                        "Prepared both downloads. Drag the handle to Explorer now."
                                    );
                                    ready_announced = true;
                                }
                                return ready.is_some_and(|ready| {
                                    let root = if explorer {
                                        &destination_check
                                    } else {
                                        ready.directory.path()
                                    };
                                    let shell_paths = crate::explorer_drop::fixture_drag_paths(
                                        ready.directory.path(),
                                        &ready.files,
                                    );
                                    shell_paths.is_ok_and(|paths| {
                                        paths.len() == ready.files.len()
                                            && ready.files.iter().all(|expected| {
                                                let Ok(expected) = expected.canonicalize() else {
                                                    return false;
                                                };
                                                paths.iter().any(|path| {
                                                    path.canonicalize()
                                                        .is_ok_and(|path| path == expected)
                                                })
                                            })
                                    }) && std::fs::read(root.join(FILE))
                                        .is_ok_and(|bytes| bytes == FILE_BYTES)
                                        && std::fs::read(root.join(FOLDER).join(NESTED_FILE))
                                            .is_ok_and(|bytes| bytes == NESTED_BYTES)
                                        && (!explorer
                                            || browser
                                                .read(cx)
                                                .transfer_result
                                                .as_deref()
                                                .is_some_and(|status| {
                                                    matches!(
                                                        status,
                                                        "Copied prepared downloads to Explorer"
                                                            | "Ready to paste in Explorer"
                                                    )
                                                }))
                                });
                            }
                            if !explorer
                                && !dispatched
                                && directory.as_deref() == Some("/files")
                                && !browser.read(cx).busy
                            {
                                if let Err(error) = crate::explorer_drop::dispatch_fixture_drop(
                                    target.get().expect("Installed drop target"),
                                    window,
                                    &source,
                                    &[&path, &folder],
                                ) {
                                    eprintln!("Native fixture drag failed: {error:#}");
                                }
                                dispatched = true;
                            }
                            let Some((id, state, file)) = browser.read(cx).fixture_transfer()
                            else {
                                return false;
                            };
                            if !explorer
                                && !cancelled
                                && state == "Transferring"
                                && file.ends_with("/nested.txt")
                            {
                                browser.update(cx, |view, cx| view.cancel_transfer(id, cx));
                                cancelled = true;
                                return false;
                            }
                            if !explorer
                                && cancelled
                                && !retried
                                && state == "Cancelled"
                                && !browser.read(cx).busy
                            {
                                let files = received.lock().unwrap();
                                if files
                                    .get(&SftpHandle::from("/files/drop.txt"))
                                    .is_none_or(|bytes| bytes != FILE_BYTES)
                                    || files.contains_key(&SftpHandle::from(
                                        "/files/drop folder/nested.txt",
                                    ))
                                    || files.keys().any(|path| is_staging(path.as_bytes()))
                                {
                                    return false;
                                }
                                drop(files);
                                browser.update(cx, |view, cx| view.retry_transfer(id, cx));
                                retried = true;
                                return false;
                            }
                            if state != "Completed"
                                || browser.read(cx).busy
                                || !explorer && !retried
                            {
                                return false;
                            }
                            let uploaded = {
                                let files = received.lock().unwrap();
                                files
                                    .get(&SftpHandle::from("/files/drop.txt"))
                                    .is_some_and(|bytes| bytes == FILE_BYTES)
                                    && files
                                        .get(&SftpHandle::from("/files/drop folder/nested.txt"))
                                        .is_some_and(|bytes| bytes == NESTED_BYTES)
                                    && !files.keys().any(|path| is_staging(path.as_bytes()))
                            };
                            if !uploaded || explorer {
                                return uploaded;
                            }
                            match jump_stage {
                                0 => {
                                    browser.update(cx, |view, cx| {
                                        view.load("/home/fixture".into(), cx)
                                    });
                                    jump_stage = 1;
                                    false
                                }
                                1 if directory.as_deref() == Some("/home/fixture") => {
                                    browser.update(cx, |view, cx| {
                                        view.jump_to_destination(id, window, cx)
                                    });
                                    jump_stage = 2;
                                    false
                                }
                                2 => {
                                    directory.as_deref() == Some("/files")
                                        && !browser.read(cx).following_shell()
                                }
                                _ => false,
                            }
                        })
                        .unwrap_or(false);
                    if done {
                        if embedded {
                            let mut window_cx = browser_window
                                .update(cx, |_, window, cx| window.to_async(cx))
                                .expect("SFTP window");
                            if let Err(error) = check_resize(&mut window_cx).await {
                                eprintln!("SFTP resize failed: {error:#}");
                                break;
                            }
                            println!("SFTP divider, narrow rows and restored width passed");
                            if let Err(error) = check_file_actions(&browser, &mut window_cx).await {
                                eprintln!("SFTP file actions failed: {error:#}");
                                break;
                            }
                            println!(
                                "SFTP listing refreshed after folder creation, rename and delete"
                            );
                        }
                        outcome_in_app.set(true);
                        // Allow the completion frame and its accessibility notifications to settle.
                        executor.timer(Duration::from_millis(500)).await;
                        break;
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    if embedded {
        anyhow::ensure!(
            outcome.get(),
            "Embedded SSH and SFTP lifecycle fixture failed"
        );
        println!("Native terminal rendered its SFTP panel with both entries");
        return Ok(());
    }
    if download {
        if explorer && !outcome.get() {
            for path in [
                destination.join(FILE),
                destination.join(FOLDER).join(NESTED_FILE),
            ] {
                println!(
                    "{}: {:?}",
                    path.display(),
                    std::fs::metadata(&path).map(|attr| attr.len())
                );
            }
        }
        anyhow::ensure!(outcome.get(), "Did not verify both native SFTP downloads");
        println!(
            "Verified {FILE} ({} bytes) and {FOLDER}/{NESTED_FILE} ({} bytes)",
            FILE_BYTES.len(),
            NESTED_BYTES.len()
        );
        return Ok(());
    }
    let files = report.lock().unwrap();
    for (path, expected) in [
        ("/files/drop.txt", FILE_BYTES),
        ("/files/drop folder/nested.txt", NESTED_BYTES),
    ] {
        let received = files.get(&SftpHandle::from(path));
        println!(
            "{path}: {}",
            match received {
                Some(bytes) if bytes == expected => format!("verified {} bytes", bytes.len()),
                Some(bytes) => format!(
                    "received {} bytes, expected {} matching bytes",
                    bytes.len(),
                    expected.len()
                ),
                None => "no upload received".into(),
            }
        );
    }
    anyhow::ensure!(
        outcome.get(),
        "SFTP drop, cancellation, retry, or destination navigation failed"
    );
    Ok(())
}
