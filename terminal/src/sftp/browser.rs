use crate::sftp_menu::{self, SftpMenuContext};
use crate::terminal_core::ssh::{SftpDirectory, SshConnection, TransferProgress};
use crate::ui::RelayStyle as _;
use crate::ui::{self, matches_filter as name_matches_filter};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::{InputEvent, InputState},
    menu::{ContextMenuExt, PopupMenuItem},
};
use gpui_kit::{prelude::*, *};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[path = "transfers.rs"]
mod transfers;
use transfers::{Request, Tray};

fn icon_button(id: impl Into<ElementId>, asset: &'static str, label: &'static str) -> Button {
    ui::button(id)
        .ghost()
        .xsmall()
        .flex_none()
        .icon(Icon::default().path(asset))
        .tooltip(label)
        .accessibility_label(label)
}

fn display_size(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if size < 1000. || unit == "TB" {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{size:.1} {unit}")
            };
        }
        size /= 1000.;
    }
    unreachable!()
}

#[cfg(windows)]
#[derive(Clone)]
struct PreparedDownloads {
    directory: std::sync::Arc<tempfile::TempDir>,
    files: Vec<PathBuf>,
    sources: std::collections::HashMap<String, PathBuf>,
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct DragSource {
    window: AnyWindowHandle,
    hwnd: isize,
}

#[cfg(windows)]
struct PendingDownload {
    local: PathBuf,
    remote: String,
    drag: Option<DragSource>,
}

#[cfg(windows)]
struct DownloadDragPreview;

#[cfg(windows)]
impl Render for DownloadDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[derive(Default)]
struct DirectoryFilter {
    query: String,
    matching: Option<Arc<[usize]>>,
}

impl DirectoryFilter {
    fn update(&mut self, entries: &[crate::terminal_core::ssh::SftpEntry], query: String) -> bool {
        if self.query == query {
            return false;
        }
        self.matching = if query.is_empty() {
            None
        } else {
            let mut folded = String::new();
            let mut matches =
                |index: usize| name_matches_filter(&entries[index].name, &query, &mut folded);
            // Adding text can only narrow a substring search. Reuse the last
            // result, including an empty result, instead of scanning all files.
            Some(
                match self
                    .matching
                    .as_ref()
                    .filter(|_| query.contains(&self.query))
                {
                    Some(previous) => previous
                        .iter()
                        .copied()
                        .filter(|&index| matches(index))
                        .collect(),
                    None => (0..entries.len()).filter(|&index| matches(index)).collect(),
                },
            )
        };
        self.query = query;
        true
    }
}

pub struct SftpBrowser {
    connection: SshConnection,
    input: Entity<InputState>,
    filter: Entity<InputState>,
    directory_filter: DirectoryFilter,
    edit_path: bool,
    _filter_events: Subscription,
    new_folder: Option<Entity<InputState>>,
    rename: Option<(String, Entity<InputState>)>,
    directory: Option<SftpDirectory>,
    scroll: UniformListScrollHandle,
    busy: bool,
    #[cfg(windows)]
    prepared_downloads: Option<PreparedDownloads>,
    #[cfg(windows)]
    pending_download: Option<PendingDownload>,
    #[cfg(windows)]
    dragging_downloads: bool,
    follow_shell: bool,
    shell_directory: Option<String>,
    pending_directory: Option<String>,
    status: Option<SharedString>,
    transfer_result: Option<SharedString>,
    transfers: Tray,
    task: Option<Task<()>>,
    _input_events: Subscription,
}

impl SftpBrowser {
    pub(crate) fn filter_focus(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
    pub(crate) fn following_shell(&self) -> bool {
        self.follow_shell
    }

    pub fn new(
        connection: SshConnection,
        shell_directory: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let events = cx.subscribe(&input, |browser: &mut Self, state, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                browser.edit_path = false;
                browser.load(state.read(cx).value().to_string(), cx);
            }
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
        let filter_events = cx.subscribe(&filter, |browser: &mut Self, _, event, cx| {
            if matches!(event, InputEvent::Change) && browser.update_filter(cx) {
                browser.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        let mut browser = Self {
            connection,
            input,
            filter,
            directory_filter: DirectoryFilter::default(),
            edit_path: false,
            _filter_events: filter_events,
            new_folder: None,
            rename: None,
            directory: None,
            scroll: UniformListScrollHandle::new(),
            busy: false,
            #[cfg(windows)]
            prepared_downloads: None,
            #[cfg(windows)]
            pending_download: None,
            #[cfg(windows)]
            dragging_downloads: false,
            follow_shell: true,
            shell_directory: shell_directory.clone(),
            pending_directory: None,
            status: None,
            transfer_result: None,
            transfers: Tray::default(),
            task: None,
            _input_events: events,
        };
        browser.load(shell_directory.unwrap_or_else(|| ".".into()), cx);
        browser
    }

    fn update_filter(&mut self, cx: &App) -> bool {
        let query = self.filter.read(cx).value().trim().to_lowercase();
        let entries = self
            .directory
            .as_ref()
            .map_or(&[][..], |directory| directory.entries.as_slice());
        self.directory_filter.update(entries, query)
    }

    pub(crate) fn shell_directory(&self) -> Option<&str> {
        self.shell_directory.as_deref()
    }

    pub fn shell_directory_changed(&mut self, path: String, cx: &mut Context<Self>) {
        if self.shell_directory.as_ref() == Some(&path) {
            return;
        }
        self.shell_directory = Some(path.clone());
        if self.follow_shell {
            self.pending_directory = Some(path);
            self.apply_pending_directory(cx);
        }
        cx.notify();
    }

    fn apply_pending_directory(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return false;
        }
        if let Some(path) = self.pending_directory.take()
            && self
                .directory
                .as_ref()
                .is_none_or(|directory| directory.path != path)
        {
            self.load(path, cx);
            return true;
        }
        false
    }

    fn load(&mut self, path: String, cx: &mut Context<Self>) {
        if self.busy || path.is_empty() {
            return;
        }
        self.new_folder = None;
        self.rename = None;
        self.busy = true;
        self.status = Some("Loading directory…".into());
        cx.notify();
        let connection = self.connection.clone();
        let job = cx
            .background_executor()
            .spawn(async move { connection.list_directory(path) });
        self.task = Some(cx.spawn(async move |browser, cx| {
            let result = job.await;
            let _ = browser.update(cx, |browser, cx| {
                browser.busy = false;
                match result {
                    Ok(directory) => {
                        browser.directory = Some(directory);
                        // Indices belong to the old listing, even if the query did not change.
                        browser.directory_filter = DirectoryFilter::default();
                        browser.update_filter(cx);
                        browser.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        browser.status = None;
                    }
                    Err(error) => browser.status = Some(format!("{error:#}").into()),
                }
                browser.apply_pending_directory(cx);
                cx.notify();
            });
        }));
    }

    #[cfg(windows)]
    fn prepare_download_for(
        &mut self,
        entry: SftpMenuContext,
        drag: Option<DragSource>,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dragging_downloads {
            return;
        }
        let preparation = (|| -> gpui_kit::Result<_> {
            let name = crate::terminal_core::ssh::sftp_local_name(&entry.name)?;
            if self.prepared_downloads.is_none() {
                self.prepared_downloads = Some(PreparedDownloads {
                    directory: std::sync::Arc::new(tempfile::tempdir()?),
                    files: Vec::new(),
                    sources: Default::default(),
                });
            }
            let prepared = self
                .prepared_downloads
                .as_ref()
                .expect("prepared directory");
            let destination = prepared.directory.path().join(name);
            anyhow::ensure!(
                !destination.exists(),
                "An item named {name} is already prepared"
            );
            Ok((prepared.directory.clone(), destination))
        })();
        let (directory, destination) = match preparation {
            Ok(value) => value,
            Err(error) => {
                self.transfer_result = Some(format!("{error:#}").into());
                cx.notify();
                return;
            }
        };
        self.start_transfer(
            Request::Prepare {
                entry,
                directory,
                destination,
            },
            cx,
        );
        if let Some(pending) = &mut self.pending_download {
            pending.drag = drag;
        }
    }

    #[cfg(windows)]
    fn drag_source(window: &Window) -> Option<DragSource> {
        Some(DragSource {
            window: window.window_handle(),
            hwnd: crate::ec2_key_picker::owner(window)?,
        })
    }

    #[cfg(windows)]
    fn begin_native_drag(
        &mut self,
        source: DragSource,
        directory: std::sync::Arc<tempfile::TempDir>,
        files: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.dragging_downloads = true;
        cx.notify();
        cx.spawn(async move |browser, cx| {
            let held =
                cx.update(|cx| cx.has_active_drag()) && crate::explorer_drop::left_button_held();
            #[cfg(test)]
            if std::env::var_os("RELAY_SFTP_EXPLORER_DOWNLOAD").is_some() {
                println!(
                    "Windows Shell drag: {} staged items, button held: {held}",
                    files.len()
                );
            }
            let result = held.then(|| {
                crate::explorer_drop::drag_downloads(source.hwnd, directory.path(), &files)
            });
            let _ = source.window.update(cx, |_, window, cx| {
                // The native modal loop consumes the release and GPUI never sees it.
                if held {
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Left,
                            position: point(px(-1.), px(-1.)),
                            modifiers: Modifiers::default(),
                            click_count: 1,
                        }),
                        cx,
                    );
                }
                let _ = browser.update(cx, |browser, cx| {
                    browser.dragging_downloads = false;
                    browser.transfer_result = Some(match result {
                        Some(Ok(true)) => "Copied prepared downloads to Explorer".into(),
                        None | Some(Ok(false)) => "Download ready. Drag it into Explorer.".into(),
                        Some(Err(error)) => format!("Could not drag downloads: {error:#}").into(),
                    });
                    cx.notify();
                });
            });
        })
        .detach();
    }

    #[cfg(windows)]
    fn drag_entry(&mut self, entry: SftpMenuContext, window: &Window, cx: &mut Context<Self>) {
        if self.busy || self.dragging_downloads {
            return;
        }
        let Some(drag) = Self::drag_source(window) else {
            return;
        };
        if let Some(prepared) = &self.prepared_downloads
            && let Some(path) = prepared.sources.get(&entry.path)
        {
            self.begin_native_drag(drag, prepared.directory.clone(), vec![path.clone()], cx);
        } else {
            self.prepare_download_for(entry, Some(drag), cx);
        }
    }

    fn download(&mut self, remote: String, name: &str, cx: &mut Context<Self>) {
        let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let safe_name = (!name.is_empty()
            && name != "."
            && name != ".."
            && !name.contains(['/', '\\', ':'])
            && !name.chars().any(char::is_control))
        .then_some(name);
        let choice = cx.prompt_for_new_path(&directory, safe_name);
        let name = name.to_owned();
        self.choose_transfer(
            async move {
                Ok(choice.await??.map(|destination| Request::Download {
                    remote,
                    name,
                    destination,
                }))
            },
            cx,
        );
    }

    fn begin_rename(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.new_folder = None;
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name.clone()));
        let focus = input.focus_handle(cx);
        self.rename = Some((name, input));
        ui::focus_next_frame(window, focus);
        cx.notify();
    }

    fn download_folder(&mut self, parent: String, name: String, cx: &mut Context<Self>) {
        let choice = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose where to save the folder".into()),
        });
        self.choose_transfer(
            async move {
                Ok(choice
                    .await??
                    .and_then(|paths| paths.into_iter().next())
                    .map(|destination| Request::DownloadFolder {
                        parent,
                        name,
                        destination,
                    }))
            },
            cx,
        );
    }

    fn update_directory(
        &mut self,
        status: &'static str,
        operation: impl FnOnce(SshConnection, String) -> gpui_kit::Result<()> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(directory) = &self.directory else {
            return;
        };
        if self.busy {
            return;
        }
        let parent = directory.path.clone();
        let target = parent.clone();
        self.busy = true;
        self.status = Some(status.into());
        cx.notify();
        let connection = self.connection.clone();
        let job = cx
            .background_executor()
            .spawn(async move { operation(connection, target) });
        self.task = Some(cx.spawn_in(window, async move |browser, cx| {
            let result = job.await;
            let _ = cx.update(|window, cx| {
                browser.update(cx, |browser, cx| {
                    use gpui_kit::component::notification::NotificationType;
                    browser.busy = false;
                    if result.is_ok() {
                        crate::ui::toast(
                            window,
                            cx,
                            NotificationType::Success,
                            "Remote change saved",
                        );
                    } else {
                        crate::ui::toast(
                            window,
                            cx,
                            NotificationType::Error,
                            "Remote change failed",
                        );
                    }
                    match result {
                        Ok(()) if browser.apply_pending_directory(cx) => {}
                        Ok(()) => browser.load(parent, cx),
                        Err(error) => {
                            browser.status = Some(format!("{error:#}").into());
                            browser.apply_pending_directory(cx);
                        }
                    }
                    cx.notify();
                })
            });
        }));
    }

    fn delete(
        &mut self,
        name: String,
        recursive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(directory) = &self.directory else {
            return;
        };
        let expected_parent = directory.path.clone();
        let message = if recursive {
            format!("Delete '{name}' and all its contents from the SSH server?")
        } else {
            format!("Delete '{name}' from the SSH server?")
        };
        let detail = if recursive {
            "This permanently deletes all files and subfolders. Symbolic links are removed without following their targets."
        } else {
            "This permanently deletes the selected entry."
        };
        let action = if recursive {
            "Delete folder and contents"
        } else {
            "Delete"
        };
        let choice = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(detail),
            &["Cancel", action],
            cx,
        );
        cx.spawn_in(window, async move |browser, cx| {
            if matches!(choice.await, Ok(1)) {
                let _ = cx.update(|window, cx| {
                    browser.update(cx, |browser, cx| {
                        browser.delete_confirmed(&expected_parent, name, recursive, window, cx);
                    })
                });
            }
        })
        .detach();
    }

    fn delete_confirmed(
        &mut self,
        expected_parent: &str,
        name: String,
        recursive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .directory
            .as_ref()
            .is_some_and(|directory| directory.path == expected_parent)
        {
            self.update_directory(
                "Deleting remote entry…",
                move |connection, parent| {
                    if recursive {
                        connection.delete_directory_tree(&parent, &name).map(|_| ())
                    } else {
                        connection.delete_entry(&parent, &name)
                    }
                },
                window,
                cx,
            );
        }
    }

    fn apply_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((old, input)) = &self.rename {
            let old = old.clone();
            let new = input.read(cx).value().to_string();
            self.update_directory(
                "Renaming remote entry…",
                move |connection, parent| connection.rename_entry(&parent, &old, &new),
                window,
                cx,
            );
        }
    }

    fn create_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.new_folder else {
            return;
        };
        let name = input.read(cx).value().to_string();
        self.update_directory(
            "Creating folder…",
            move |connection, parent| connection.create_directory(&parent, &name),
            window,
            cx,
        );
    }

    fn upload_selection(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        #[cfg(test)]
        if std::env::var_os("RELAY_SFTP_EXPLORER_DROP").is_some() {
            println!(
                "SFTP panel received {} local items (busy: {})",
                paths.len(),
                self.busy
            );
        }
        let Some(remote) = self
            .directory
            .as_ref()
            .filter(|_| !self.busy)
            .map(|directory| directory.path.clone())
        else {
            self.transfer_result = Some(
                "Wait for the remote folder or current operation to finish, then try again.".into(),
            );
            cx.notify();
            return;
        };
        if paths.is_empty() {
            self.transfer_result = Some("No local files or folders were supplied.".into());
            cx.notify();
            return;
        }
        self.start_transfer(
            Request::Upload {
                sources: paths.into(),
                remote,
            },
            cx,
        );
    }

    fn upload(&mut self, remote: String, folders: bool, cx: &mut Context<Self>) {
        let choice = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some(
                if folders {
                    "Choose folders to upload"
                } else {
                    "Choose files to upload"
                }
                .into(),
            ),
        });
        self.choose_transfer(
            async move {
                Ok(choice
                    .await??
                    .filter(|paths| !paths.is_empty())
                    .map(|paths| Request::Upload {
                        sources: paths.into(),
                        remote,
                    }))
            },
            cx,
        );
    }
}

fn upload_path(
    connection: &SshConnection,
    source: &Path,
    remote: &str,
    progress: &TransferProgress,
) -> gpui_kit::Result<u64> {
    let metadata = std::fs::symlink_metadata(source)?;
    #[cfg(windows)]
    anyhow::ensure!(
        !crate::terminal_core::ssh::is_reparse_point(&metadata),
        "Cannot upload a Windows reparse point"
    );
    if metadata.is_dir() {
        connection.upload_directory_with_progress(source, remote, progress)
    } else {
        anyhow::ensure!(
            metadata.is_file(),
            "Select a regular file or folder to upload"
        );
        connection.upload_with_progress(source, remote, progress)
    }
}

fn permission_label(mode: u32) -> String {
    let mut label = String::with_capacity(9);
    for (shift, special, marker) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let bits = (mode >> shift) & 7;
        label.push(if bits & 4 != 0 { 'r' } else { '-' });
        label.push(if bits & 2 != 0 { 'w' } else { '-' });
        label.push(match (mode & special != 0, bits & 1 != 0) {
            (true, true) => marker,
            (true, false) => marker.to_ascii_uppercase(),
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    label
}

#[cfg(test)]
#[path = "../../../tests/unit/sftp_browser.rs"]
mod tests;

// Keep one snapshot for all actions, even if the listing refreshes before a click.
fn row_context(
    directory: &str,
    entry: &crate::terminal_core::ssh::SftpEntry,
) -> Option<Arc<SftpMenuContext>> {
    let path = entry.path.as_ref()?;
    Some(Arc::new(SftpMenuContext {
        directory: directory.to_owned(),
        path: path.clone(),
        name: entry.name.clone(),
        is_directory: entry.directory,
        is_symlink: entry.symlink,
    }))
}

#[derive(Clone, Copy)]
enum EntryAction {
    Download,
    Rename,
    Delete,
}

impl SftpBrowser {
    fn entry_action(
        &mut self,
        action: EntryAction,
        entry: &SftpMenuContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy
            || self
                .directory
                .as_ref()
                .is_none_or(|dir| dir.path != entry.directory)
        {
            return;
        }
        let recursive = entry.is_directory && !entry.is_symlink;
        match action {
            EntryAction::Download if recursive => {
                self.download_folder(entry.directory.clone(), entry.name.clone(), cx)
            }
            EntryAction::Download => self.download(entry.path.clone(), &entry.name, cx),
            EntryAction::Rename => self.begin_rename(entry.name.clone(), window, cx),
            EntryAction::Delete => self.delete(entry.name.clone(), recursive, window, cx),
        }
    }

    #[inline(never)]
    fn entry_row(
        &self,
        index: usize,
        entry: &crate::terminal_core::ssh::SftpEntry,
        directory: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = &entry.name;
        let is_directory = entry.directory;
        let recursive = is_directory && !entry.symlink;
        let dark = cx.theme().mode.is_dark();
        let (icon, kind_color) = if entry.symlink {
            (
                "icons/link.svg",
                rgb(if dark { 0xc9a7f2 } else { 0x674094 }).into(),
            )
        } else if is_directory {
            (
                "icons/folder.svg",
                rgb(if dark { 0x89c4ff } else { 0x255d9a }).into(),
            )
        } else if entry.file && entry.permissions.is_some_and(|mode| mode & 0o111 != 0) {
            (
                "icons/file.svg",
                rgb(if dark { 0xa6dc98 } else { 0x326b39 }).into(),
            )
        } else {
            ("icons/file.svg", cx.theme().foreground)
        };
        let size = (entry.file && !entry.symlink).then(|| display_size(entry.bytes));
        let mut details = name.to_owned();
        if entry.symlink {
            details.push_str(" (symbolic link)");
        }
        if let Some(mode) = entry.permissions {
            details.push_str(&format!(" · {:04o}", mode & 0o7777));
        }
        if let Some(time) = entry
            .modified
            .and_then(|stamp| time::OffsetDateTime::from_unix_timestamp(stamp.into()).ok())
        {
            details.push_str(&format!(" · {}", time.date()));
        }
        let available = entry.path.is_some() && !self.busy;
        let menu_context = row_context(directory, entry);
        let open = menu_context.clone();
        let browser = cx.entity().downgrade();
        let regular = entry.file && !entry.symlink;
        let actions = [
            (
                EntryAction::Download,
                "Download",
                "sftp-download",
                "icons/download.svg",
                regular || recursive,
            ),
            (
                EntryAction::Rename,
                "Rename",
                "sftp-rename",
                "icons/pencil.svg",
                true,
            ),
            (
                EntryAction::Delete,
                "Delete",
                "sftp-delete",
                "icons/trash.svg",
                true,
            ),
        ];
        // The button centers its inner label. Fill that space with a left-aligned row.
        let content = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(ui::space::XS)
            .child(
                Icon::default()
                    .path(icon)
                    .size(px(12.))
                    .flex_none()
                    .text_color(kind_color),
            )
            .child(div().min_w_0().truncate().child(name.clone()));
        #[cfg(all(test, windows))]
        let content = gui_test::track_name(content, index, cx);
        let mut entry_name = ui::button(("sftp-entry", index))
            .ghost()
            .xsmall()
            .w_full()
            .min_w_0()
            .accessibility_label(name.clone())
            .child(content)
            .tooltip(details)
            .disabled(!available || !(entry.directory || entry.file))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(entry) = &open {
                    if is_directory {
                        this.load(entry.path.clone(), cx);
                    } else {
                        this.download(entry.path.clone(), &entry.name, cx);
                    }
                }
            }));
        #[cfg(windows)]
        if available
            && (regular || recursive)
            && !self.dragging_downloads
            && let Some(entry) = menu_context.as_ref()
        {
            let browser = browser.clone();
            entry_name = entry_name.cursor_grab();
            entry_name.interactivity().on_drag(
                entry.as_ref().clone(),
                move |entry, _, window, cx| {
                    let _ = browser.update(cx, |browser, cx| {
                        browser.drag_entry(entry.clone(), window, cx)
                    });
                    cx.new(|_| DownloadDragPreview)
                },
            );
        }
        let row = div();
        #[cfg(all(test, windows))]
        let row = gui_test::track_entry(row, index, cx);
        row.id(("sftp-row", index))
            .group("sftp-entry")
            .w_full()
            .relative()
            .h(ui::density(cx).row_height())
            .px(ui::space::XS)
            .rounded(ui::tokens::CONTROL_RADIUS)
            .flex()
            .items_center()
            .gap(ui::space::XS)
            .hover(|style| style.bg(cx.theme().secondary_hover))
            .child(div().min_w_0().flex_1().child(entry_name))
            .children(entry.permissions.map(|mode| {
                div()
                    .flex_none()
                    .font_family(crate::terminal_font::TerminalFont::CascadiaMono.family())
                    .caption_text()
                    .text_color(if mode & 0o6022 != 0 {
                        rgb(if dark { 0xf0c580 } else { 0x805115 }).into()
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(permission_label(mode))
            }))
            .children(size.map(|size| {
                div()
                    .flex_none()
                    .pr(ui::space::XS)
                    .caption_text()
                    .text_color(cx.theme().muted_foreground)
                    .child(size)
            }))
            .child(
                div()
                    .absolute()
                    .right_1()
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .rounded(ui::tokens::CONTROL_RADIUS)
                    .bg(cx.theme().secondary_hover)
                    .opacity(0.)
                    .group_hover("sftp-entry", |style| style.opacity(1.))
                    .children(actions.into_iter().filter(|action| action.4).map(
                        |(action, label, id, icon, _)| {
                            let entry = menu_context.clone();
                            icon_button((id, index), icon, label)
                                .disabled(!available)
                                .on_click(cx.listener(move |browser, _, window, cx| {
                                    if let Some(entry) = &entry {
                                        browser.entry_action(action, entry, window, cx);
                                    }
                                }))
                        },
                    )),
            )
            .context_menu(move |mut menu, _, cx| {
                let Some(entry) = &menu_context else {
                    return menu;
                };
                for (action, label, _, _, enabled) in actions {
                    let browser = browser.clone();
                    let entry = entry.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .disabled(!available || !enabled)
                            .on_click(move |_, window, cx| {
                                let _ = browser.update(cx, |browser, cx| {
                                    browser.entry_action(action, &entry, window, cx);
                                });
                            }),
                    );
                }
                #[cfg(windows)]
                if regular || recursive {
                    let browser = browser.clone();
                    let entry = entry.clone();
                    menu = menu.item(
                        PopupMenuItem::new("Prepare for Explorer drag")
                            .disabled(!available)
                            .on_click(move |_, _, cx| {
                                let _ = browser.update(cx, |browser, cx| {
                                    browser.prepare_download_for(entry.as_ref().clone(), None, cx)
                                });
                            }),
                    );
                }
                let actions = sftp_menu::actions(cx, entry);
                if !actions.is_empty() {
                    menu = menu.separator();
                }
                for action in actions {
                    let entry = entry.clone();
                    menu = menu.item(
                        PopupMenuItem::new(action.label.clone())
                            .on_click(move |_, window, cx| action.run(&entry, window, cx)),
                    );
                }
                menu
            })
            .into_any_element()
    }
}

impl Render for SftpBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accepting_uploads = !self.busy && self.directory.is_some();
        let control_panel = || {
            let card = ui::settings_card(cx)
                .px(ui::space::SM)
                .py(ui::space::XS)
                .flex()
                .items_center()
                .gap(ui::space::XS);
            #[cfg(all(test, windows))]
            let card = gui_test::track_surface(card, "controls", cx);
            card
        };
        let panel = ui::sidebar_card(cx);
        #[cfg(all(test, windows))]
        let panel = gui_test::track_surface(panel, "browser", cx);
        let mut panel = panel
            .id("sftp-browser")
            .flex()
            .flex_col()
            .size_full()
            .gap(ui::space::XS)
            .p(ui::space::XS)
            .drag_over::<ExternalPaths>(move |style, _, _, cx| {
                if accepting_uploads {
                    style.bg(cx.theme().muted)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.upload_selection(paths.paths().to_vec(), cx);
            }));
        #[cfg(windows)]
        if let Some(prepared) = &self.prepared_downloads
            && !prepared.files.is_empty()
        {
            let browser = cx.entity().downgrade();
            let drag = div()
                .id("sftp-drag-downloads")
                .p(ui::space::XS)
                .rounded(ui::tokens::PANEL_RADIUS)
                .bg(cx.theme().ring.opacity(0.14))
                .cursor_grab()
                .child(format!(
                    "Drag {} prepared items to Explorer",
                    prepared.files.len()
                ));
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::space::SM)
                    .child(if self.busy || self.dragging_downloads {
                        drag
                    } else {
                        drag.on_drag(prepared.clone(), move |prepared, _, window, cx| {
                            if let Some(source) = Self::drag_source(window) {
                                let _ = browser.update(cx, |browser, cx| {
                                    browser.begin_native_drag(
                                        source,
                                        prepared.directory.clone(),
                                        prepared.files.clone(),
                                        cx,
                                    );
                                });
                            }
                            cx.new(|_| DownloadDragPreview)
                        })
                    })
                    .child(
                        ui::button("sftp-copy-prepared-downloads")
                            .label("Copy")
                            .disabled(self.busy || self.dragging_downloads)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let Some(prepared) = &this.prepared_downloads else {
                                    return;
                                };
                                this.transfer_result = Some(
                                    match crate::explorer_drop::copy_downloads(
                                        prepared.directory.path(),
                                        &prepared.files,
                                    ) {
                                        Ok(()) => "Ready to paste in Explorer".into(),
                                        Err(error) => format!("{error:#}").into(),
                                    },
                                );
                                #[cfg(test)]
                                if std::env::var_os("RELAY_SFTP_EXPLORER_DOWNLOAD").is_some() {
                                    println!("Clipboard handoff: {:?}", this.transfer_result);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::button("sftp-clear-prepared-downloads")
                            .label("Clear")
                            .disabled(self.busy || self.dragging_downloads)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.prepared_downloads = None;
                                this.transfers.clear_prepared();
                                this.transfer_result = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        let directory = self.directory.as_ref();
        let can_go_up = directory.is_some_and(|directory| directory.path != "/");
        panel = panel.child(
            control_panel()
                .flex_wrap()
                .child(
                    icon_button("sftp-up", "icons/arrow-up.svg", "Up")
                        .disabled(self.busy || !can_go_up)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(directory) = &this.directory {
                                this.load(
                                    format!("{}/..", directory.path.trim_end_matches('/')),
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    icon_button("sftp-refresh", "icons/refresh-cw.svg", "Refresh")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let path = this
                                .directory
                                .as_ref()
                                .map_or_else(|| ".".into(), |directory| directory.path.clone());
                            this.load(path, cx);
                        })),
                )
                .child(
                    icon_button("sftp-upload", "icons/file-up.svg", "Upload files")
                        .disabled(self.busy || directory.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(directory) = &this.directory {
                                this.upload(directory.path.clone(), false, cx);
                            }
                        })),
                )
                .child(
                    icon_button(
                        "sftp-upload-folders",
                        "icons/folder-up.svg",
                        "Upload folders",
                    )
                    .disabled(self.busy || directory.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(directory) = &this.directory {
                            this.upload(directory.path.clone(), true, cx);
                        }
                    })),
                )
                .child(
                    icon_button("sftp-new-folder", "icons/folder-plus.svg", "New folder")
                        .disabled(self.busy || directory.is_none() || self.new_folder.is_some())
                        .on_click(cx.listener(|browser, _, window, cx| {
                            let input =
                                cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
                            let focus = input.focus_handle(cx);
                            browser.new_folder = Some(input);
                            ui::focus_next_frame(window, focus);
                            cx.notify();
                        })),
                )
                .when(cfg!(windows), |toolbar| {
                    #[cfg(windows)]
                    let toolbar = toolbar.child(
                        icon_button(
                            "sftp-paste-files",
                            "icons/clipboard.svg",
                            "Upload copied files",
                        )
                        .disabled(!accepting_uploads)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.upload_selection(crate::explorer_drop::clipboard_paths(), cx);
                        })),
                    );
                    toolbar
                })
                .child(
                    div()
                        .min_w(px(92.))
                        .flex_1()
                        .child(ui::search(&self.filter, "Filter files")),
                )
                .child(self.transfer_tray_toggle(cx)),
        );
        let follow = ui::button("sftp-follow-shell")
            .ghost()
            .xsmall()
            .rounded_full()
            .flex_none()
            .selected(self.follow_shell)
            .label("Follow CWD")
            .tooltip("Follow shell working directory")
            .on_click(cx.listener(|this, _, _, cx| {
                this.follow_shell = !this.follow_shell;
                this.pending_directory = if this.follow_shell {
                    this.shell_directory.clone()
                } else {
                    None
                };
                this.apply_pending_directory(cx);
                cx.notify();
            }));
        if let Some(input) = &self.new_folder {
            panel = panel.child(
                control_panel()
                    .child(
                        div()
                            .flex_1()
                            .child(ui::input(input).aria_label("New folder name")),
                    )
                    .child(
                        ui::button("sftp-create-folder")
                            .label("Create")
                            .disabled(self.busy)
                            .on_click(cx.listener(|browser, _, window, cx| {
                                browser.create_folder(window, cx)
                            })),
                    )
                    .child(
                        ui::button("sftp-cancel-folder")
                            .label("Cancel")
                            .disabled(self.busy)
                            .on_click(cx.listener(|browser, _, _, cx| {
                                browser.new_folder = None;
                                browser.status = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some((_, input)) = &self.rename {
            panel = panel.child(
                control_panel()
                    .child(
                        div()
                            .flex_1()
                            .child(ui::input(input).aria_label("New name for remote entry")),
                    )
                    .child(
                        ui::button("sftp-rename-apply")
                            .label("Rename")
                            .disabled(self.busy)
                            .on_click(cx.listener(|browser, _, window, cx| {
                                browser.apply_rename(window, cx);
                            })),
                    )
                    .child(
                        ui::button("sftp-rename-cancel")
                            .label("Cancel")
                            .disabled(self.busy)
                            .on_click(cx.listener(|browser, _, _, cx| {
                                browser.rename = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(transfer) = &self.transfer_result {
            panel = panel.child(
                ui::settings_surface(cx)
                    .p(ui::space::SM)
                    .body_text(cx)
                    .child(transfer.clone()),
            );
        }
        if let Some(status) = &self.status {
            panel = panel.child(
                control_panel()
                    .when(self.busy, |row| {
                        row.child(gpui_kit::component::spinner::Spinner::new().small())
                    })
                    .child(status.clone()),
            );
        }
        if let Some(directory) = directory {
            let mut breadcrumbs = div()
                .id("sftp-breadcrumbs")
                .flex()
                .items_center()
                .overflow_x_scroll()
                .child(
                    ui::button("sftp-root")
                        .ghost()
                        .xsmall()
                        .flex_none()
                        .label("/")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.load("/".into(), cx))),
                );
            let mut path = String::new();
            for (index, part) in directory
                .path
                .split('/')
                .filter(|part| !part.is_empty())
                .enumerate()
            {
                path.push('/');
                path.push_str(part);
                let target = path.clone();
                if index > 0 {
                    breadcrumbs = breadcrumbs.child(
                        div()
                            .flex_none()
                            .text_color(cx.theme().muted_foreground)
                            .child("/"),
                    );
                }
                breadcrumbs = breadcrumbs.child(
                    ui::button(("sftp-ancestor", index))
                        .ghost()
                        .xsmall()
                        .flex_none()
                        .label(part.to_owned())
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.load(target.clone(), cx))),
                );
            }
            panel = panel.child(
                control_panel()
                    .child(div().min_w_0().flex_1().child(breadcrumbs))
                    .child(
                        icon_button("sftp-edit-path", "icons/pencil.svg", "Edit path").on_click(
                            cx.listener(|browser, _, window, cx| {
                                browser.edit_path = !browser.edit_path;
                                if browser.edit_path {
                                    let focus = browser.input.focus_handle(cx);
                                    ui::focus_next_frame(window, focus);
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(follow),
            );
            if self.edit_path {
                panel = panel.child(ui::input(&self.input).aria_label("Remote directory path"));
            }
            let matching = self.directory_filter.matching.clone();
            let item_count = matching
                .as_ref()
                .map_or(directory.entries.len(), |entries| entries.len());
            if item_count == 0 {
                panel = panel.child(
                    ui::settings_surface(cx)
                        .p(ui::space::SM)
                        .body_text(cx)
                        .text_color(cx.theme().muted_foreground)
                        .child(if matching.is_none() {
                            "Folder is empty"
                        } else {
                            "No matching files"
                        }),
                );
            } else {
                let browser = cx.entity();
                let list = uniform_list("sftp-list", item_count, move |range, _, cx| {
                    browser.update(cx, |browser, cx| {
                        let Some(directory) = browser.directory.as_ref() else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|item| {
                                let index = match &matching {
                                    Some(indices) => *indices.get(item)?,
                                    None => item,
                                };
                                let entry = directory.entries.get(index)?;
                                let row = browser.entry_row(index, entry, &directory.path, cx);
                                #[cfg(all(test, windows))]
                                let row = gui_test::track_row(row, index, cx);
                                Some(row)
                            })
                            .collect()
                    })
                })
                .track_scroll(&self.scroll)
                .size_full();
                let files = ui::settings_surface(cx).bg(cx.theme().sidebar);
                #[cfg(all(test, windows))]
                let files = gui_test::track_surface(files, "files", cx);
                panel = panel.child(
                    files
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(list)
                        .child(gpui_kit::base::Scrollbar::vertical(&self.scroll)),
                );
            }
        }
        panel.children(self.transfer_tray(cx))
    }
}

#[cfg(all(test, windows))]
#[path = "../../../tests/integration/sftp_gui.rs"]
pub(crate) mod gui_test;
