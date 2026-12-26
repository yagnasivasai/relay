use super::SftpBrowser;
use crate::terminal_core::ssh::SshConnection;
use crate::terminal_core::ssh::SshOptions;
use crate::{App, AsyncWindowContext, Bounds, Div, Global, Pixels, point, px, size};
use gpui_kit::{AppContext, WindowOptions};

use russh::{
    Channel, ChannelId,
    keys::{Algorithm, HashAlg, PrivateKey, PublicKey},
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
const FILE_BYTES: &[u8] = b"Windows native GPUI SFTP drop";
const NESTED_BYTES: &[u8] = b"Nested file from Explorer";

struct Server {
    identity: PublicKey,
    channel: Option<Channel<server::Msg>>,
    received: Received,
    download: bool,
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
            Files(self.received.clone(), self.download, false),
        )
        .await;
        Ok(())
    }
}

struct Files(Received, bool, bool);

fn fixture_attrs(path: &[u8]) -> FileAttributes {
    let directory = path == b"/files/drop folder";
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
            b"/files" => vec![
                File::new("drop.txt", fixture_attrs(b"/files/drop.txt")),
                File::new("drop folder", fixture_attrs(b"/files/drop folder")),
            ],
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
        if !matches!(
            path.as_bytes(),
            b"/files/drop.txt" | b"/files/drop folder/nested.txt"
        ) || !(flags.contains(OpenFlags::CREATE | OpenFlags::EXCLUDE)
            || self.1 && flags.bits() == OpenFlags::READ.bits())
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
        if path.as_bytes() != b"/files/drop folder" {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(ok(id))
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        bytes: Vec<u8>,
    ) -> Result<Status, StatusCode> {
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
    split: std::cell::Cell<Option<[Bounds<Pixels>; 2]>>,
    entries: std::cell::RefCell<[Option<Bounds<Pixels>>; 2]>,
    fields_aligned: std::cell::RefCell<[bool; 2]>,
}

impl Global for Layout {}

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
        window.refresh();
        window.viewport_size().height
    })?;
    crate::workspace_smoke::resize_and_paint(cx, size(width, height)).await?;
    cx.update(|window, cx| {
        let probe = cx.global::<Layout>();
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
        let start = point(wide.left() + px(2.), wide.center().y);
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

fn run_fixture(download: bool, embedded: bool) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let listener =
        runtime.block_on(async { tokio::net::TcpListener::bind("127.0.0.1:0").await })?;
    let port = listener.local_addr()?.port();
    let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let pin = host.public_key().fingerprint(HashAlg::Sha256).to_string();
    let identity = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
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
    let key = directory.path().join("key");
    std::fs::write(&key, identity.to_openssh(Default::default())?.as_bytes())?;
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
            };
            let _ = server::run_stream(config.clone(), socket, handler).await;
        }
    });
    let connection = SshConnection::connect(SshOptions {
        tofu_directory: None,
        ec2_instance_connect: None,
        host: "127.0.0.1".into(),
        port,
        user: "fixture".into(),
        host_key_sha256: Some(pin),
        identity_file: Some(key),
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
    })?;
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
                    if embedded {
                        let view = cx.new(|cx| {
                            crate::TerminalView::new(
                                crate::Profiles::default().default_profile().clone(),
                                false,
                                window,
                                cx,
                            )
                        });
                        let browser = view.update(cx, |view, cx| {
                            view.open_fixture_sftp(connection, window, cx)
                        });
                        assert!(installed_browser.set(browser).is_ok());
                        cx.new(|_| FixtureView(view.into()))
                    } else {
                        let browser = cx.new(|cx| SftpBrowser::new(connection, None, window, cx));
                        assert!(installed_browser.set(browser.clone()).is_ok());
                        cx.new(|_| FixtureView(browser.into()))
                    }
                },
            );
            let executor = cx.background_executor().clone();
            cx.spawn(async move |cx| {
                let (browser_window, _) = browser_window.await.expect("native SFTP window");
                let browser = embedded_browser.get().expect("SFTP browser").clone();
                let mut dispatched = false;
                let mut reported_directory = false;
                let mut stage_index = 0;
                let mut ready_announced = false;
                let deadline = Instant::now() + Duration::from_secs(if explorer { 600 } else { 8 });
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
                                        browser.prepare_download(entry, cx)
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
                            let files = received.lock().unwrap();
                            files
                                .get(&SftpHandle::from("/files/drop.txt"))
                                .is_some_and(|bytes| bytes == FILE_BYTES)
                                && files
                                    .get(&SftpHandle::from("/files/drop folder/nested.txt"))
                                    .is_some_and(|bytes| bytes == NESTED_BYTES)
                                && browser
                                    .read(cx)
                                    .transfer_result
                                    .as_deref()
                                    .is_some_and(|result| result.starts_with("Transferred"))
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
            "Embedded SFTP failed to load or resize both entries"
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
        "SFTP drop did not upload both fixture payloads"
    );
    Ok(())
}
