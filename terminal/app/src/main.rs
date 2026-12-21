#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod appearance;
mod broadcast;
mod command_history;
mod credentials;
#[cfg(windows)]
mod ec2_key_picker;
#[cfg(windows)]
mod explorer_drop;
mod forwards;
mod kube_logs;
mod kube_refresh;
mod kubernetes;
mod openssh_import;
mod profiles;
mod resource_explorer;
mod saved_logins;
mod session_log;
mod sftp_browser;
pub mod sftp_menu;
mod storage;
mod terminal_element;
mod terminal_font;
mod terminal_view;

use gpui_kit::base::Placement;
use gpui_kit::component::{
    self as gpui_component, ActiveTheme, Disableable, Icon, IconName, Sizable, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    dock::{
        DockArea, DockAreaState, DockLayout, DockPlacement, DockSkin, InsertTarget, PaneRef,
        PanelId, PanelInfo, PanelState, panel_handle, register_panel,
    },
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
};
use gpui_kit::{actions, prelude::*, *};
use profiles::{Profile, Profiles, Transport};
use saved_logins::{JUMP_FIELDS, LOGIN_FIELDS, LoginEditor, SavedLogins};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use terminal_view::TerminalView;

actions!(
    relay,
    [
        CopySelection,
        Paste,
        IncreaseTerminalFontSize,
        DecreaseTerminalFontSize,
        ResetTerminalFontSize,
        Find,
        DismissSearch,
        Quit,
        NewTab,
        SplitRight,
        SplitDown,
        ToggleProfiles,
        DismissProfiles,
        SaveWorkspace,
        CloseTab,
        ClosePane,
        RunKubernetesCommand
    ]
);

struct Workspace {
    broadcast: Option<broadcast::Broadcast>,
    broadcast_open: bool,
    forwards: Option<forwards::Manager>,
    forwards_open: bool,
    kubectl_executable: String,
    kubeconfig_files: Vec<String>,
    kubeconfig: Option<String>,
    kubernetes_selected: HashSet<String>,
    kubernetes_input: Option<Entity<InputState>>,
    kubernetes_explorer: Option<resource_explorer::Explorer>,
    kubernetes_explorer_open: bool,
    kube_logs: Option<kube_logs::LiveLogs>,
    kubernetes_invalid: bool,
    kubernetes_suggestion: Option<String>,
    _kubernetes_command_keys: Option<Subscription>,
    kubernetes_filter: Option<Entity<InputState>>,
    kubernetes_sidebar_width: Pixels,
    kubernetes_view: KubernetesView,
    kube_refresh: Option<kube_refresh::Refresh>,
    kubernetes_view_path: Option<PathBuf>,
    kubernetes_column_widths: HashMap<String, Pixels>,
    kubernetes_column_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    kubernetes_custom_presets: Vec<kubernetes::CustomPreset>,
    kubernetes_preset_path: Option<PathBuf>,
    kubernetes_run: Option<KubernetesRun>,
    kubernetes_task: Option<Task<()>>,
    kubernetes_history: Vec<KubernetesRun>,
    kubernetes_contexts: Option<anyhow::Result<Vec<String>>>,
    kubernetes_load: Option<Task<()>>,
    kubernetes_focus: FocusHandle,
    tabs: Vec<WorkspaceTab>,
    active: usize,
    tab_scroll: ScrollHandle,
    tab_viewport_width: Option<Pixels>,
    profiles: Profiles,
    startup_profile_id: Option<String>,
    startup_profile_path: Option<PathBuf>,
    recent_profiles: Vec<String>,
    recent_profiles_path: Option<PathBuf>,
    saved_logins: SavedLogins,
    login_editor: Option<LoginEditor>,
    login_status: Option<SharedString>,
    import_notice: Option<SharedString>,
    import_generation: u64,
    _import_notice_timer: Option<Task<()>>,
    logins_writable: bool,
    profiles_open: bool,
    hide_empty_default_folder: bool,
    default_folder_visibility_path: Option<PathBuf>,
    collapsed_connection_folders: HashSet<String>,
    connection_folder_input: Option<ConnectionFolderEditor>,
    profiles_focus: FocusHandle,
    _profiles_keys: Option<Subscription>,
    profiles_advanced_focus: FocusHandle,
    profiles_folder_focus: FocusHandle,
    profiles_save_focus: FocusHandle,
    profiles_cancel_focus: FocusHandle,
    config_status: Option<SharedString>,
    layout_path: Option<PathBuf>,
    layout_status: Option<SharedString>,
    saving: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ProfileFolder {
    Local,
    Default,
    Other,
}

impl ProfileFolder {
    const ALL: [Self; 3] = [Self::Local, Self::Default, Self::Other];

    fn of(profile: &Profile) -> Self {
        match &profile.transport {
            Transport::Local { .. } => Self::Local,
            Transport::Ssh(_) => Self::Default,
            _ => Self::Other,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Local => "Local shells",
            Self::Default => saved_logins::DEFAULT_CONNECTION_FOLDER,
            Self::Other => "Other connections",
        }
    }
}

type ProfileGroups<T> = Vec<(String, Vec<(bool, T)>)>;

fn grouped_profiles<'a>(
    profiles: impl IntoIterator<Item = (bool, &'a Profile)>,
    saved: &SavedLogins,
    hide_empty_default: bool,
) -> ProfileGroups<&'a Profile> {
    let mut groups: ProfileGroups<_> = ProfileFolder::ALL
        .into_iter()
        .map(|folder| (folder.label().to_owned(), Vec::new()))
        .chain(saved.folders.iter().map(|name| (name.clone(), Vec::new())))
        .collect();
    for (managed, profile) in profiles {
        let folder = managed
            .then(|| saved.folder_for(&profile.id))
            .flatten()
            .unwrap_or_else(|| ProfileFolder::of(profile).label());
        if let Some((_, entries)) = groups.iter_mut().find(|(name, _)| name == folder) {
            entries.push((managed, profile));
        }
    }
    groups.retain(|(name, rows)| {
        !rows.is_empty()
            || (name == ProfileFolder::Default.label() && !hide_empty_default)
            || (saved.folders.contains(name) && !saved.hides_empty_folder(name))
    });
    groups
}

struct ConnectionFolderEditor {
    original: Option<String>,
    input: Entity<InputState>,
}

struct KubernetesRun {
    plan: kubernetes::RunPlan,
    rows: Vec<KubernetesRunRow>,
    active: usize,
    started: Instant,
    elapsed: Option<Duration>,
    log: Option<KubernetesRunLog>,
}

struct KubernetesRunLog {
    paths: Rc<RefCell<HashMap<String, PathBuf>>>,
    entries: async_channel::Sender<session_log::KubernetesLogEntry>,
}

struct KubernetesRunRow {
    context: String,
    checks: Option<Vec<kubernetes::CheckResult>>,
    single_output_expanded: bool,
    compare_output_expanded: bool,
}

impl KubernetesRunRow {
    fn output_expanded(&self, compare: bool) -> bool {
        if compare {
            self.compare_output_expanded
        } else {
            self.single_output_expanded
        }
    }
}

#[derive(Clone)]
struct KubernetesSidebarDrag {
    width: Pixels,
    start_x: Cell<Pixels>,
}

impl Render for KubernetesSidebarDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

const MIN_KUBERNETES_COLUMN_WIDTH: Pixels = px(320.);
const COLLAPSED_KUBERNETES_COLUMN_WIDTH: Pixels = px(180.);

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct KubernetesView {
    layout: KubernetesResultLayout,
    resize_columns: bool,
    auto_refresh: bool,
    refresh_interval: kube_refresh::Interval,
}

impl Default for KubernetesView {
    fn default() -> Self {
        Self {
            layout: KubernetesResultLayout::Single,
            resize_columns: true,
            auto_refresh: false,
            refresh_interval: kube_refresh::Interval::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum KubernetesResultLayout {
    Single,
    SideBySide,
    Grid,
}

#[derive(Clone)]
struct KubernetesColumnDrag {
    index: usize,
    initial_width: Cell<Option<Pixels>>,
    start_x: Cell<Pixels>,
}

impl Render for KubernetesColumnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl KubernetesRun {
    fn running(&self) -> bool {
        self.elapsed.is_none()
    }

    fn complete(&self, row: &KubernetesRunRow) -> bool {
        row.checks
            .as_ref()
            .is_some_and(|checks| checks.len() == self.plan.check_count())
    }

    fn can_retry(&self) -> bool {
        self.rows
            .iter()
            .any(|row| !self.complete(row) || row.checks.iter().flatten().any(|check| check.failed))
    }

    fn status(&self, row: &KubernetesRunRow) -> kubernetes::Status {
        if self.complete(row) {
            kubernetes::Status::of(row.checks.as_deref())
        } else {
            kubernetes::Status::Pending
        }
    }

    fn log_path(&self, index: usize) -> Option<PathBuf> {
        let context = &self.rows.get(index)?.context;
        self.log.as_ref()?.paths.borrow().get(context).cloned()
    }
}

fn quick_shells() -> &'static [Profile] {
    static SHELLS: std::sync::OnceLock<Vec<Profile>> = std::sync::OnceLock::new();
    SHELLS.get_or_init(|| {
        if !cfg!(windows) {
            return Vec::new();
        }
        let local = |id: &str, name: &str, command: String, args: Vec<String>| Profile {
            id: format!("builtin-{id}"),
            name: name.into(),
            cwd: None,
            env: Default::default(),
            color_scheme: None,
            scrollback: 25_000,
            transport: Transport::Local { command, args },
        };
        let mut shells = vec![
            local("cmd", "cmd", "cmd.exe".into(), vec![]),
            local("powershell", "PowerShell", "powershell.exe".into(), vec![]),
        ];
        let paths = std::env::var_os("PATH").unwrap_or_default();
        if let Some(pwsh) = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .map(|root| root.join("PowerShell/7/pwsh.exe"))
            .into_iter()
            .chain(std::env::split_paths(&paths).map(|entry| entry.join("pwsh.exe")))
            .find(|path| path.is_file())
        {
            shells.push(local(
                "pwsh",
                "PowerShell 7",
                pwsh.to_string_lossy().into_owned(),
                vec![],
            ));
        }
        let git = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .flat_map(|root| {
                [
                    root.join("Git/bin/bash.exe"),
                    root.join("Programs/Git/bin/bash.exe"),
                ]
            })
            .chain(
                std::env::split_paths(&paths)
                    .filter(|entry| entry.join("git.exe").is_file())
                    .filter_map(|entry| entry.parent().map(|root| root.join("bin/bash.exe"))),
            )
            .find(|path| path.is_file());
        if let Some(git) = git {
            shells.push(local(
                "git-bash",
                "git",
                git.to_string_lossy().into_owned(),
                vec!["--login".into(), "-i".into()],
            ));
        }
        shells
    })
}

#[derive(Clone)]
struct DraggedTab(EntityId, String);

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .bg(cx.theme().tab_active)
            .text_color(cx.theme().tab_active_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .child(self.1.clone())
    }
}

enum WorkspaceTab {
    Terminal(Box<TerminalTab>),
    Kubernetes(EntityId),
}

impl WorkspaceTab {
    fn id(&self) -> EntityId {
        match self {
            Self::Terminal(tab) => tab.dock.entity_id(),
            Self::Kubernetes(id) => *id,
        }
    }

    fn title(&self) -> &str {
        match self {
            Self::Terminal(tab) => &tab.profile.name,
            Self::Kubernetes(_) => "Kubernetes",
        }
    }

    fn terminal(&self) -> Option<&TerminalTab> {
        match self {
            Self::Terminal(tab) => Some(tab),
            Self::Kubernetes(_) => None,
        }
    }
}

struct TerminalTab {
    dock: Entity<DockArea>,
    profile: Profile,
    last_focus: Option<FocusHandle>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedWorkspace {
    active: usize,
    tabs: Vec<SavedTab>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedTab {
    profile: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    dock: Option<DockAreaState>,
}

const KUBERNETES_TAB_PROFILE: &str = "builtin-kubernetes-dashboard";

fn new_dock(window: &mut Window, cx: &mut App) -> Entity<DockArea> {
    let (dock, skin) = DockSkin::dock_area("relay-splits", Some(1), window, cx);
    skin.set_split_divider_line_visible(true, cx);
    dock.update(cx, |dock, cx| dock.set_locked(true, window, cx));
    dock
}

fn terminal_target(
    dock: &DockArea,
    window: &Window,
    cx: &App,
    remembered: Option<&FocusHandle>,
) -> Option<(gpui_kit::component::dock::NodeId, PanelId, FocusHandle)> {
    let mut first = None;
    let mut focused = None;
    let mut previous = None;
    dock.layout(DockPlacement::Center)?
        .root()
        .walk(&mut |node| {
            if let PaneRef::Tabs { panels, active_ix } = node.kind()
                && let Some(&id) = panels.get(active_ix)
                && let Some(panel) = dock.panel(id)
            {
                let handle = panel.focus_handle(cx);
                if handle.contains_focused(window, cx) {
                    focused = Some((node.id(), id, handle.clone()));
                }
                if remembered == Some(&handle) {
                    previous = Some((node.id(), id, handle.clone()));
                }
                first.get_or_insert((node.id(), id, handle));
            }
        });
    focused.or(previous).or(first)
}

fn legacy_workspace(dock: DockAreaState, default: &str) -> SavedWorkspace {
    fn profile(state: &PanelState) -> Option<&str> {
        match &state.info {
            PanelInfo::Panel(value) => value.as_str(),
            _ => state.children.iter().find_map(profile),
        }
    }

    fn split_legacy_groups(state: &mut PanelState) {
        for child in &mut state.children {
            split_legacy_groups(child);
        }
        if matches!(state.info, PanelInfo::Tabs { .. }) && state.children.len() > 1 {
            state.info = PanelInfo::stack(Vec::new(), Axis::Horizontal);
            state.panel_name = "StackPanel".into();
        }
    }

    if let PanelInfo::Tabs { active_index } = dock.center.info {
        let tabs = dock
            .center
            .children
            .iter()
            .map(|panel| {
                let mut center = dock.center.clone();
                center.children = vec![panel.clone()];
                center.info = PanelInfo::tabs(0);
                SavedTab {
                    profile: profile(panel).unwrap_or(default).into(),
                    dock: Some(DockAreaState {
                        center,
                        ..dock.clone()
                    }),
                }
            })
            .collect();
        SavedWorkspace {
            active: active_index,
            tabs,
        }
    } else {
        let key = profile(&dock.center).unwrap_or(default).to_owned();
        let mut dock = dock;
        split_legacy_groups(&mut dock.center);
        SavedWorkspace {
            active: 0,
            tabs: vec![SavedTab {
                profile: key,
                dock: Some(dock),
            }],
        }
    }
}

fn preference_path(file: &str) -> gpui_kit::Result<PathBuf> {
    Ok(storage::directory()?.join(file))
}

fn read_json<T: serde::de::DeserializeOwned + Default>(
    path: &std::path::Path,
) -> gpui_kit::Result<T> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.into()),
    }
}

fn write_json(path: &std::path::Path, state: &impl serde::Serialize) -> gpui_kit::Result<()> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(file.as_file_mut(), state)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

fn load_default_folder_visibility(path: &std::path::Path) -> bool {
    #[derive(Default, serde::Deserialize)]
    struct LegacyVisibility {
        hide_empty_ssh: bool,
        hide_empty_ec2: bool,
    }

    if let Ok(Some(hidden)) = read_json::<Option<bool>>(path) {
        return hidden;
    }
    if let Ok(Some(legacy)) = read_json::<Option<LegacyVisibility>>(
        &path.with_file_name("connection-folder-visibility.json"),
    ) {
        return legacy.hide_empty_ssh && legacy.hide_empty_ec2;
    }
    read_json(&path.with_file_name("hide-empty-connection-folders.json")).unwrap_or_default()
}

impl Workspace {
    fn ec2_key_form(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str,
                     input: &Entity<gpui_kit::component::input::InputState>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_xs().child(label))
                .child(Input::new(input))
        };
        let username = editor.fields[2].clone();
        let selected = username.read(cx).value().to_string();
        let mut form = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(field("Profile Name", &editor.fields[0]))
            .child(
                div().flex().gap_1().children(
                    [
                        ("Ubuntu", "ubuntu"),
                        ("Amazon Linux", "ec2-user"),
                        ("Debian", "admin"),
                    ]
                    .into_iter()
                    .map(|(label, user)| {
                        let username = username.clone();
                        Button::new(format!("ec2-os-{user}"))
                            .small()
                            .rounded(px(999.))
                            .label(label)
                            .when(selected == user, |button| button.primary())
                            .on_click(move |_, window, cx| {
                                username.update(cx, |input, cx| input.set_value(user, window, cx));
                            })
                    }),
                ),
            )
            .child(field("Host (Public IP or DNS)", &editor.fields[1]))
            .child(field("Username", &editor.fields[2]))
            .child(field("Port", &editor.fields[3]))
            .child(field("Private Key (.pem)", &editor.fields[5]));
        #[cfg(windows)]
        {
            let input = editor.fields[5].clone();
            form = form.child(
                Button::new("ec2-key-picker")
                    .label("Choose key file…")
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let owner = ec2_key_picker::owner(window);
                        let input = input.clone();
                        cx.spawn_in(window, async move |workspace, cx| {
                            let picked = ec2_key_picker::pick_private_key(owner);
                            let _ = cx.update(|window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    if !workspace
                                        .login_editor
                                        .as_ref()
                                        .is_some_and(|editor| editor.fields[5] == input)
                                    {
                                        return;
                                    }
                                    match picked {
                                        Ok(Some(path)) => input.update(cx, |input, cx| {
                                            input.set_value(path.display().to_string(), window, cx);
                                        }),
                                        Ok(None) => {}
                                        Err(error) => {
                                            workspace.login_status =
                                                Some(format!("{error:#}").into())
                                        }
                                    }
                                    cx.notify();
                                });
                            });
                        })
                        .detach();
                    })),
            );
        }
        form = form
            .child(field("Passphrase (optional)", &editor.passphrase))
            .child(
                Button::new("ec2-advanced")
                    .track_focus(&self.profiles_advanced_focus)
                    .ghost()
                    .label(if editor.advanced {
                        "▾ Advanced"
                    } else {
                        "▸ Advanced"
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(editor) = &mut view.login_editor {
                            editor.advanced = !editor.advanced;
                            cx.notify();
                        }
                    })),
            );
        if editor.advanced {
            form = form
                .child(div().text_xs().child("Host verification"))
                .child(
                    div().flex().gap_1().children(
                        [("Trust on First Use", false), ("Known hosts", true)]
                            .into_iter()
                            .map(|(label, strict)| {
                                Button::new(("ec2-trust", usize::from(strict)))
                                    .small()
                                    .label(label)
                                    .when(editor.require_known_hosts == strict, |button| {
                                        button.primary()
                                    })
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if let Some(editor) = &mut view.login_editor {
                                            editor.require_known_hosts = strict;
                                            cx.notify();
                                        }
                                    }))
                            }),
                    ),
                );
            if editor.require_known_hosts {
                form = form.child(field("OpenSSH known_hosts path", &editor.fields[4]));
            }
            let jump = editor.fields[6].clone();
            let selected = jump.read(cx).value().to_string();
            let mut hosts = vec![(String::new(), String::from("None"))];
            for profile in self
                .saved_logins
                .profiles
                .iter()
                .chain(&self.profiles.profiles)
            {
                if matches!(profile.transport, Transport::Ssh(_))
                    && editor.original_id() != Some(profile.id.as_str())
                    && !hosts.iter().any(|(id, _)| id == &profile.id)
                {
                    hosts.push((profile.id.clone(), profile.name.clone()));
                }
            }
            let label = hosts
                .iter()
                .find(|(id, _)| id == &selected)
                .map(|(_, name)| name.clone())
                .unwrap_or(selected);
            form = form
                .child(div().text_xs().child("Jump Host (optional)"))
                .child(Button::new("ec2-jump-host").label(label).dropdown_menu(
                    move |mut menu, _, _| {
                        for (id, name) in &hosts {
                            let id = id.clone();
                            let jump = jump.clone();
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(
                                move |_, window, cx| {
                                    jump.update(cx, |field, cx| {
                                        field.set_value(id.clone(), window, cx)
                                    });
                                },
                            ));
                        }
                        menu
                    },
                ));
        }
        form
    }
}

impl Workspace {
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.layout_path.clone() else {
            return;
        };
        if self.saving {
            return;
        }
        let state = self.snapshot(cx);
        self.saving = true;
        cx.notify();
        let job = cx
            .background_executor()
            .spawn(async move { write_json(&path, &state) });
        cx.spawn(async move |workspace, cx| {
            let result = job.await;
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.saving = false;
                workspace.layout_status = Some(match result {
                    Ok(()) => "Workspace saved".into(),
                    Err(error) => format!("Workspace: {error}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn snapshot(&self, cx: &App) -> SavedWorkspace {
        SavedWorkspace {
            active: self.active,
            tabs: self
                .tabs
                .iter()
                .map(|tab| match tab {
                    WorkspaceTab::Terminal(tab) => SavedTab {
                        profile: tab.profile.id.clone(),
                        dock: Some(tab.dock.read(cx).dump(cx)),
                    },
                    WorkspaceTab::Kubernetes(_) => SavedTab {
                        profile: KUBERNETES_TAB_PROFILE.into(),
                        dock: None,
                    },
                })
                .collect(),
        }
    }

    fn restore(
        &mut self,
        saved: SavedWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Result<()> {
        let mut tabs = Vec::with_capacity(saved.tabs.len());
        let mut has_kubernetes = false;
        for tab in saved.tabs {
            if tab.profile == KUBERNETES_TAB_PROFILE && tab.dock.is_none() {
                if !has_kubernetes {
                    tabs.push(self.kubernetes_tab(window, cx));
                    has_kubernetes = true;
                }
                continue;
            }
            let layout = tab
                .dock
                .ok_or_else(|| anyhow::anyhow!("Terminal tab has no dock layout"))?;
            let dock = new_dock(window, cx);
            dock.update(cx, |dock, cx| dock.load(layout, window, cx))?;
            let profile = self
                .profiles
                .profiles
                .iter()
                .chain(&self.saved_logins.profiles)
                .chain(quick_shells())
                .find(|p| p.id == tab.profile)
                .cloned()
                .or_else(|| {
                    kubernetes::saved_profile(
                        &tab.profile,
                        &self.kubectl_executable,
                        self.kubeconfig.as_deref(),
                    )
                })
                .unwrap_or_else(|| self.profiles.default_profile().clone());
            tabs.push(WorkspaceTab::Terminal(Box::new(TerminalTab {
                dock,
                profile,
                last_focus: None,
            })));
        }
        self.tabs = tabs;
        self.active = saved.active.min(self.tabs.len().saturating_sub(1));
        self.reveal_active_tab();
        self.focus_active(window, cx);
        if has_kubernetes {
            self.load_kubernetes_contexts(cx);
        }
        cx.notify();
        Ok(())
    }

    fn remember_focus(&mut self, window: &Window, cx: &App) {
        if let Some(WorkspaceTab::Terminal(tab)) = self.tabs.get_mut(self.active)
            && let Some((_, _, focus)) = terminal_target(tab.dock.read(cx), window, cx, None)
            && focus.contains_focused(window, cx)
        {
            tab.last_focus = Some(focus);
        }
    }

    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        let focus = match self.tabs.get(self.active) {
            Some(WorkspaceTab::Kubernetes(_)) => Some(self.kubernetes_focus.clone()),
            Some(WorkspaceTab::Terminal(tab)) => tab.last_focus.clone().or_else(|| {
                terminal_target(tab.dock.read(cx), window, cx, None).map(|(_, _, focus)| focus)
            }),
            None => None,
        };
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    }

    fn reveal_active_tab(&self) {
        if self.tabs.get(self.active).is_some() {
            self.tab_scroll.scroll_to_item(self.active);
        } else {
            self.tab_scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    fn close_active_health(&self, cx: &mut App) {
        let Some(tab) = self.tabs.get(self.active).and_then(WorkspaceTab::terminal) else {
            return;
        };
        let dock = tab.dock.read(cx);
        let Some(layout) = dock.layout(DockPlacement::Center) else {
            return;
        };
        let mut terminals = Vec::new();
        layout.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind() {
                terminals.extend(
                    panels
                        .iter()
                        .filter_map(|id| dock.panel(*id))
                        .filter_map(|panel| panel.view().downcast::<TerminalView>().ok()),
                );
            }
        });
        for terminal in terminals {
            terminal.update(cx, |terminal, cx| terminal.close_health(cx));
        }
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if self.active != index {
            self.close_active_health(cx);
        }
        self.remember_focus(window, cx);
        self.active = index;
        if let WorkspaceTab::Terminal(tab) = &self.tabs[index] {
            let profile_id = tab.profile.id.clone();
            self.record_profile_use(&profile_id);
        }
        self.reveal_active_tab();
        self.focus_active(window, cx);
        cx.notify();
    }

    fn move_tab(&mut self, source: EntityId, destination: usize, cx: &mut Context<Self>) {
        let Some(source) = self.tabs.iter().position(|tab| tab.id() == source) else {
            return;
        };
        if source == destination || destination >= self.tabs.len() {
            return;
        }
        let active = self.tabs[self.active].id();
        let tab = self.tabs.remove(source);
        self.tabs.insert(destination, tab);
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.id() == active)
            .unwrap_or(0);
        self.reveal_active_tab();
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if matches!(self.tabs[index], WorkspaceTab::Kubernetes(_)) {
            self.kube_logs = None;
        }
        self.tabs.remove(index);
        if self.active > index {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        self.reveal_active_tab();
        self.focus_active(window, cx);
        cx.notify();
    }

    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(WorkspaceTab::Terminal(tab)) = self.tabs.get_mut(self.active) else {
            return;
        };
        let dock = tab.dock.read(cx);
        let Some((_, id, _)) = terminal_target(dock, window, cx, None) else {
            return;
        };
        if dock
            .layout(DockPlacement::Center)
            .is_some_and(|tree| tree.panels().count() == 1)
        {
            self.close_tab(self.active, window, cx);
            return;
        }
        let Some(terminal) = dock
            .panel(id)
            .and_then(|panel| panel.view().downcast::<TerminalView>().ok())
        else {
            return;
        };
        tab.dock
            .update(cx, |dock, cx| dock.remove_panel(terminal, window, cx));
        tab.last_focus =
            terminal_target(tab.dock.read(cx), window, cx, None).map(|(_, _, focus)| focus);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn open_selected_profile(
        &mut self,
        profile: Profile,
        managed: bool,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Transport::Ssh(ssh) = &profile.transport else {
            self.open(profile, placement, window, cx);
            return;
        };
        if !ssh.ec2_key_pair && ssh.ec2_instance_connect.is_none() {
            self.open(profile, placement, window, cx);
            return;
        }

        let saved_host = ssh.host.clone();
        let address = cx.new(|cx| {
            InputState::new(window, cx).placeholder(format!("Saved address: {saved_host}"))
        });
        let initial_focus = Cell::new(true);
        let address_error = Rc::new(RefCell::new(None::<SharedString>));
        let workspace = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                address.focus_handle(cx).focus(window, cx);
            }
            let address_for_connect = address.clone();
            let error_for_connect = address_error.clone();
            let workspace = workspace.clone();
            let profile_for_connect = profile.clone();
            dialog
                .title(format!("Connect to {}", profile.name))
                .description(if managed {
                    "Enter a new IP address or hostname to save it for this connection. Leave it blank to use the saved address."
                } else {
                    "Enter a new IP address or hostname for this session. Leave it blank to use the configured address."
                })
                .child(Input::new(&address).aria_label("EC2 address"))
                .children(address_error.borrow().clone().map(|error| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error)
                }))
                .show_cancel(true)
                .ok_text("Connect")
                .on_ok(move |_, window, cx| {
                    let result = workspace.update(cx, |workspace, cx| {
                        let mut profile = if managed {
                            workspace.saved_logins.profiles.iter()
                                .find(|profile| profile.id == profile_for_connect.id)
                                .cloned()
                                .ok_or_else(|| anyhow::anyhow!("This saved connection no longer exists."))?
                        } else {
                            profile_for_connect.clone()
                        };
                        let Transport::Ssh(ssh) = &mut profile.transport else {
                            anyhow::bail!("This connection no longer uses SSH.");
                        };
                        let value = address_for_connect.read(cx).value();
                        let host = value.trim();
                        let changed = !host.is_empty() && host != ssh.host;
                        if changed {
                            ssh.host = host.to_owned();
                        }
                        ssh.validate().map_err(|_| anyhow::anyhow!("Enter a valid IP address or hostname."))?;
                        if managed && changed {
                            anyhow::ensure!(workspace.logins_writable, "Saved connections are read-only.");
                            workspace.saved_logins.upsert(profile.clone())
                                .map_err(|error| anyhow::anyhow!("Could not save the address: {error:#}"))?;
                            cx.notify();
                        }
                        Ok(profile)
                    }).and_then(|result| result);
                    let profile = match result {
                        Ok(profile) => profile,
                        Err(error) => {
                            *error_for_connect.borrow_mut() = Some(error.to_string().into());
                            window.refresh();
                            return false;
                        }
                    };
                    let workspace = workspace.clone();
                    window.on_next_frame(move |window, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            workspace.open(profile, placement, window, cx);
                        });
                    });
                    true
                })
        });
    }

    fn open(
        &mut self,
        profile: Profile,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.record_profile_use(&profile.id);
        if let Some(placement) = placement
            && let Some(WorkspaceTab::Terminal(tab)) = self.tabs.get_mut(self.active)
            && let Some((target, _, _)) =
                terminal_target(tab.dock.read(cx), window, cx, tab.last_focus.as_ref())
        {
            let mut profile = profile;
            profile.resolve_route(
                self.profiles
                    .profiles
                    .iter()
                    .chain(&self.saved_logins.profiles),
            );
            let terminal = cx.new(|cx| TerminalView::new(profile, false, window, cx));
            let focus = terminal.focus_handle(cx);
            let panel = PanelId::from(terminal.entity_id());
            tab.dock.update(cx, |dock, cx| {
                dock.add_panel_view(
                    panel_handle(terminal),
                    DockPlacement::Center,
                    None,
                    window,
                    cx,
                );
                dock.move_panel(
                    panel,
                    InsertTarget::Split {
                        node: target,
                        placement,
                        size: None,
                    },
                    window,
                    cx,
                );
                dock.select_panel(panel, window, cx);
            });
            tab.last_focus = Some(focus.clone());
            focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.new_tab(profile, false, window, cx);
    }

    fn new_tab(
        &mut self,
        profile: Profile,
        smoke: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_focus(window, cx);
        let dock = new_dock(window, cx);
        let mut profile = profile;
        profile.resolve_route(
            self.profiles
                .profiles
                .iter()
                .chain(&self.saved_logins.profiles),
        );
        let terminal = cx.new(|cx| TerminalView::new(profile.clone(), smoke, window, cx));
        let focus = terminal.focus_handle(cx);
        let layout = DockLayout::tabs().panel_view(panel_handle(terminal), cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        self.close_active_health(cx);
        self.active = self.tabs.len();
        self.tabs.push(WorkspaceTab::Terminal(Box::new(TerminalTab {
            dock,
            profile,
            last_focus: Some(focus.clone()),
        })));
        self.reveal_active_tab();
        focus.focus(window, cx);
        cx.notify();
    }

    fn remove_ssh_login(&mut self, profile: Profile, window: &mut Window, cx: &mut Context<Self>) {
        let choice = window.prompt(
            PromptLevel::Warning,
            &format!("Remove SSH login {}?", profile.name),
            Some(
                "This removes the profile and its saved credential. Open sessions stay connected.",
            ),
            &["Cancel", "Remove"],
            cx,
        );
        cx.spawn(async move |view, cx| {
            if !matches!(choice.await, Ok(1)) {
                return;
            }
            let _ = view.update(cx, |workspace, cx| {
                workspace.login_status = Some(match workspace.saved_logins.remove(&profile.id) {
                    Ok(()) => {
                        workspace.login_editor = None;
                        "SSH login removed".into()
                    }
                    Err(error) => format!("Could not remove SSH login: {error:#}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_import_notice(&mut self) {
        self.import_generation = self.import_generation.wrapping_add(1);
        self.import_notice = None;
        self._import_notice_timer = None;
    }

    fn toggle_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.profiles_open {
            self.remember_focus(window, cx);
        }
        self.profiles_open = !self.profiles_open;
        self.clear_import_notice();
        if self.profiles_open {
            self.profiles_focus.focus(window, cx);
            let workspace = cx.entity().downgrade();
            let target = window.window_handle();
            self._profiles_keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
                let mods = event.keystroke.modifiers;
                if window.window_handle() == target
                    && event.keystroke.key == "tab"
                    && !mods.control
                    && !mods.alt
                    && !mods.platform
                {
                    let _ = workspace.update(cx, |workspace, cx| {
                        if workspace.profiles_open {
                            workspace.step_profile_focus(mods.shift, window, cx);
                            cx.stop_propagation();
                        }
                    });
                }
            }));
        } else {
            self._profiles_keys = None;
            self.login_editor = None;
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn import_openssh_config(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.clear_import_notice();
        let generation = self.import_generation;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a trusted OpenSSH config file".into()),
        });
        let executor = cx.background_executor().clone();
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let result = async {
                let Some(path) = selection.await??.and_then(|paths| paths.into_iter().next()) else { return Ok(None) };
                let import = executor.spawn(async move { openssh_import::read(&path) }).await?;
                let shells = import.logins.iter().filter(|profile| matches!(&profile.transport,
                    Transport::Ssh(ssh) if ssh.proxy_command.as_ref().is_some_and(|command| command.shell.is_some())
                )).count();
                if shells > 0 {
                    let prompt = cx.update(|window, cx| window.prompt(
                        PromptLevel::Warning,
                        &format!("Import {shells} SSH profiles that run shell commands?"),
                        Some("Relay will run those ProxyCommands when you connect. Import them only from a config you trust."),
                        &["Cancel", "Import"],
                        cx,
                    ))?;
                    if !matches!(prompt.await, Ok(1)) { return Ok(None); }
                }
                Ok::<_, anyhow::Error>(Some(import))
            }.await;
            let _ = cx.update(|_, cx| view.update(cx, |workspace, cx| {
                let message = match result {
                    Ok(Some(import)) => match import.save(&mut workspace.saved_logins) {
                        Ok(summary) => summary,
                        Err(error) => format!("Could not save imported logins: {error:#}"),
                    },
                    Ok(None) => return,
                    Err(error) => format!("Could not import SSH logins: {error:#}"),
                };
                if workspace.profiles_open && workspace.import_generation == generation {
                    workspace.import_notice = Some(message.into());
                    let delay = cx.background_executor().timer(Duration::from_secs(8));
                    workspace._import_notice_timer = Some(cx.spawn(async move |view, cx| {
                        delay.await;
                        let _ = view.update(cx, |workspace, cx| {
                            if workspace.import_generation == generation {
                                workspace.import_notice = None;
                                cx.notify();
                            }
                        });
                    }));
                }
                cx.notify();
            }));
        }).detach();
    }
}

impl Workspace {
    fn launcher_profiles(&self) -> Vec<(bool, Profile)> {
        let mut profiles: Vec<_> = self
            .profiles
            .profiles
            .iter()
            .map(|profile| (false, profile.clone()))
            .chain(
                self.saved_logins
                    .profiles
                    .iter()
                    .map(|profile| (true, profile.clone())),
            )
            .collect();
        for shell in quick_shells() {
            if !profiles.iter().any(|(_, profile)| {
                profile.id == shell.id || (shell.id == "builtin-cmd" && profile.id == "cmd")
            }) {
                profiles.push((false, shell.clone()));
            }
        }
        profiles.sort_by_key(|(_, profile)| {
            self.recent_profiles
                .iter()
                .position(|id| id == &profile.id)
                .unwrap_or(usize::MAX)
        });
        profiles
    }

    fn record_profile_use(&mut self, id: &str) {
        if self
            .recent_profiles
            .first()
            .is_some_and(|recent| recent == id)
        {
            return;
        }
        self.recent_profiles.retain(|recent| recent != id);
        self.recent_profiles.insert(0, id.to_owned());
        if let Some(path) = &self.recent_profiles_path
            && let Err(error) = write_json(path, &self.recent_profiles)
        {
            eprintln!("Could not save recent profiles: {error:#}");
        }
    }

    fn default_launch_profile(&self) -> Profile {
        self.startup_profile_id
            .as_deref()
            .and_then(|id| {
                self.profiles
                    .profiles
                    .iter()
                    .chain(&self.saved_logins.profiles)
                    .find(|profile| profile.id == id)
                    .cloned()
                    .or_else(|| {
                        let shell = quick_shells().iter().find(|shell| shell.id == id)?;
                        if shell.id == "builtin-cmd"
                            && self
                                .profiles
                                .profiles
                                .iter()
                                .chain(&self.saved_logins.profiles)
                                .any(|profile| profile.id == "cmd")
                        {
                            return None;
                        }
                        Some(shell.clone())
                    })
            })
            .unwrap_or_else(|| self.profiles.default_profile().clone())
    }

    fn open_default_profile(
        &mut self,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open(self.default_launch_profile(), placement, window, cx);
    }

    fn set_startup_profile(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self
            .startup_profile_path
            .as_deref()
            .ok_or_else(|| {
                std::io::Error::other("Windows local application data path is unavailable").into()
            })
            .and_then(|path| write_json(path, &id))
        {
            let message = format!("{error:#}");
            drop(window.prompt(
                PromptLevel::Warning,
                "Could not save startup profile",
                Some(&message),
                &["OK"],
                cx,
            ));
            return;
        }
        self.startup_profile_id = id;
        cx.notify();
    }

    fn launcher_profile_groups(&self) -> ProfileGroups<Profile> {
        let profiles = self.launcher_profiles();
        grouped_profiles(
            profiles
                .iter()
                .map(|(managed, profile)| (*managed, profile)),
            &self.saved_logins,
            self.hide_empty_default_folder,
        )
        .into_iter()
        .map(|(name, rows)| {
            (
                name,
                rows.into_iter()
                    .map(|(managed, profile)| (managed, profile.clone()))
                    .collect(),
            )
        })
        .collect()
    }

    fn quick_launch_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = cx.entity().downgrade();
        Button::new("quick-launch")
            .ghost()
            .small()
            .icon(Icon::new(IconName::ChevronDown))
            .tooltip("Profiles and open tabs")
            .accessibility_label("Profiles and open tabs")
            .dropdown_menu(move |menu, window, cx| {
                let Some(view) = workspace.upgrade() else {
                    return menu;
                };
                let state = view.read(cx);
                let profiles = state.launcher_profile_groups();
                if let Some(probe) = cx.try_global::<connections_smoke::Probe>() {
                    probe.record_launcher(&profiles);
                }
                let active = state.active;
                let tabs: Vec<_> = state
                    .tabs
                    .iter()
                    .map(|tab| (tab.id(), tab.title().to_owned()))
                    .collect();
                let menu = Self::profile_folders(menu, &profiles, &workspace, None, window, cx);
                let terminal_focus = view.read(cx).tabs.get(active).and_then(|tab| {
                    let tab = tab.terminal()?;
                    terminal_target(tab.dock.read(cx), window, cx, tab.last_focus.as_ref())
                        .map(|(_, _, focus)| focus)
                });
                let right_focus = terminal_focus.clone();
                let right_profiles = profiles.clone();
                let right_workspace = workspace.clone();
                let down_profiles = profiles;
                let down_workspace = workspace.clone();
                let kubernetes_workspace = workspace.clone();
                menu.submenu_with_icon(
                    Some(Icon::default().path("icons/folder.svg")),
                    "Kubernetes",
                    window,
                    cx,
                    move |menu, _, _| {
                        let workspace = kubernetes_workspace.clone();
                        menu.item(PopupMenuItem::new("Open dashboard").on_click(
                            move |_, window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    workspace.open_kubernetes(window, cx);
                                });
                            },
                        ))
                    },
                )
                .submenu("Split right", window, cx, move |menu, window, cx| {
                    Self::profile_folders(
                        menu,
                        &right_profiles,
                        &right_workspace,
                        Some((Placement::Right, right_focus.clone())),
                        window,
                        cx,
                    )
                })
                .submenu("Split down", window, cx, move |menu, window, cx| {
                    Self::profile_folders(
                        menu,
                        &down_profiles,
                        &down_workspace,
                        Some((Placement::Bottom, terminal_focus.clone())),
                        window,
                        cx,
                    )
                })
                .submenu("Open tabs", window, cx, {
                    let workspace = workspace.clone();
                    move |menu, _, _| Self::tab_switcher_items(menu, &tabs, active, &workspace)
                })
            })
    }

    fn open_kubernetes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, WorkspaceTab::Kubernetes(_)))
        {
            self.select_tab(index, window, cx);
            return;
        }
        let tab = self.kubernetes_tab(window, cx);
        self.tabs.push(tab);
        self.select_tab(self.tabs.len() - 1, window, cx);
        self.load_kubernetes_contexts(cx);
    }

    fn kubernetes_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> WorkspaceTab {
        if self.kubernetes_filter.is_none() {
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter clusters"));
            cx.subscribe(&filter, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            self.kubernetes_filter = Some(filter);
        }
        let input = self.kubernetes_input.get_or_insert_with(|| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Type a read-only command, then press Enter")
            });
            cx.subscribe(&input, |workspace, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value();
                    workspace.kubernetes_suggestion = kubernetes::command_suggestion(&value);
                    workspace.kubernetes_invalid = workspace.kubernetes_suggestion.is_some()
                        || (!value.trim().is_empty() && kubernetes::custom_plan(&value).is_err());
                    cx.notify();
                } else if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    }
                ) {
                    workspace.run_kubernetes_command(cx);
                }
            })
            .detach();
            let focus = input.focus_handle(cx);
            let command = input.downgrade();
            let target = window.window_handle();
            self._kubernetes_command_keys =
                Some(cx.intercept_keystrokes(move |event, window, cx| {
                    let mods = event.keystroke.modifiers;
                    if window.window_handle() == target
                        && event.keystroke.key == "tab"
                        && !mods.control
                        && !mods.alt
                        && !mods.platform
                        && !mods.shift
                        && focus.is_focused(window)
                        && let Some(command) = command.upgrade()
                        && let Some(suggestion) =
                            kubernetes::command_suggestion(&command.read(cx).value())
                    {
                        command.update(cx, |input, cx| input.set_value(suggestion, window, cx));
                        cx.stop_propagation();
                    }
                }));
            input
        });
        WorkspaceTab::Kubernetes(input.entity_id())
    }

    fn load_kubernetes_contexts(&mut self, cx: &mut Context<Self>) {
        self.kubernetes_contexts = None;
        let executable = self.kubectl_executable.clone();
        let kubeconfig = self.kubeconfig.clone();
        let load = cx
            .background_executor()
            .spawn(async move { kubernetes::contexts(&executable, kubeconfig.as_deref()) });
        self.kubernetes_load = Some(cx.spawn(async move |workspace, cx| {
            let result = load.await;
            let _ = workspace.update(cx, |workspace, cx| {
                if let Ok(contexts) = &result {
                    workspace
                        .kubernetes_selected
                        .retain(|context| contexts.contains(context));
                }
                workspace.kubernetes_contexts = Some(result);
                workspace.kubernetes_load = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_kubectl(&mut self, window: &Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose your kubectl executable".into()),
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let result = async {
                let Some(path) = selection.await??.and_then(|paths| paths.into_iter().next()) else {
                    return Ok(None);
                };
                if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
                    anyhow::bail!("Choose the kubectl .exe file.");
                }
                let executable = path.into_os_string().into_string()
                    .map_err(|_| anyhow::anyhow!("The executable path could not be read as Unicode."))?;
                Ok::<_, anyhow::Error>(Some(executable))
            }.await;
            let _ = cx.update(|window, cx| workspace.update(cx, |workspace, cx| {
                let result = match result {
                    Ok(Some(executable)) => {
                        let saved = preference_path(kubernetes::EXECUTABLE_PREFERENCE)
                            .and_then(|path| write_json(&path, &executable));
                        workspace.kubectl_executable = executable;
                        workspace.stop_kubernetes_checks(cx);
                        workspace.kubernetes_run = None;
                        workspace.kubernetes_history.clear();
                        workspace.kubernetes_selected.clear();
                        if workspace.kubernetes_load.is_some() || workspace.kubernetes_contexts.is_some() {
                            workspace.load_kubernetes_contexts(cx);
                        }
                        saved.map_err(|error| anyhow::anyhow!("Using the selected executable for this session. Could not save its path: {error}"))
                    }
                    Ok(None) => return,
                    Err(error) => Err(error),
                };
                if let Err(error) = result {
                    drop(window.prompt(PromptLevel::Warning, "Kubernetes executable", Some(&error.to_string()), &["OK"], cx));
                }
            }));
        }).detach();
    }

    fn set_kubeconfig_files(
        &mut self,
        files: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kubeconfig = match kubernetes::join_kubeconfigs(&files) {
            Ok(kubeconfig) => kubeconfig,
            Err(error) => {
                drop(window.prompt(
                    PromptLevel::Warning,
                    "Kubeconfig files",
                    Some(&format!("{error:#}")),
                    &["OK"],
                    cx,
                ));
                return;
            }
        };
        let saved = preference_path(kubernetes::KUBECONFIG_PREFERENCE)
            .and_then(|path| write_json(&path, &files));
        self.kubeconfig_files = files;
        self.kubeconfig = kubeconfig;
        self.stop_kubernetes_checks(cx);
        self.kube_logs = None;
        self.kubernetes_run = None;
        self.kubernetes_history.clear();
        self.kubernetes_selected.clear();
        self.load_kubernetes_contexts(cx);
        if let Err(error) = saved {
            drop(window.prompt(
                PromptLevel::Warning,
                "Kubeconfig files",
                Some(&format!(
                    "Using these files for this session. Could not save the list: {error}"
                )),
                &["OK"],
                cx,
            ));
        }
    }

    fn add_kubeconfig_files(&mut self, window: &Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose kubeconfig files to add".into()),
        });
        cx.spawn_in(window, async move |workspace, cx| {
            let chosen = match selection.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let _ = cx.update(|window, cx| {
                        drop(window.prompt(
                            PromptLevel::Warning,
                            "Kubeconfig files",
                            Some(&format!("Could not read the selection: {error}")),
                            &["OK"],
                            cx,
                        ));
                    });
                    return;
                }
            };
            let _ = cx.update(|window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    let mut files = workspace.kubeconfig_files.clone();
                    for path in chosen {
                        let Ok(path) = path.into_os_string().into_string() else {
                            continue;
                        };
                        if !files.contains(&path) {
                            files.push(path);
                        }
                    }
                    workspace.set_kubeconfig_files(files, window, cx);
                });
            });
        })
        .detach();
    }

    fn kubernetes_targets(&self) -> Vec<String> {
        match &self.kubernetes_contexts {
            Some(Ok(contexts)) => contexts
                .iter()
                .filter(|context| self.kubernetes_selected.contains(*context))
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    fn run_kubernetes(
        &mut self,
        plan: kubernetes::RunPlan,
        targets: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty()
            || self
                .kubernetes_run
                .as_ref()
                .is_some_and(KubernetesRun::running)
        {
            return;
        }
        let rows = targets
            .into_iter()
            .map(|context| KubernetesRunRow {
                context,
                checks: None,
                single_output_expanded: matches!(plan, kubernetes::RunPlan::Custom { .. }),
                compare_output_expanded: false,
            })
            .collect();
        if let Some(previous) = self.kubernetes_run.take() {
            self.kubernetes_history.insert(0, previous);
            self.kubernetes_history.truncate(12);
        }
        let log = Self::start_kubernetes_log(&plan, cx);
        self.kubernetes_run = Some(KubernetesRun {
            plan,
            rows,
            active: 0,
            started: Instant::now(),
            elapsed: None,
            log: Some(log),
        });
        self.start_kubernetes_checks(cx);
    }

    fn start_kubernetes_log(
        plan: &kubernetes::RunPlan,
        cx: &mut Context<Self>,
    ) -> KubernetesRunLog {
        let (entries, pending) = async_channel::unbounded();
        let (ready, paths_ready) = async_channel::unbounded();
        let paths = Rc::new(RefCell::new(HashMap::new()));
        let saved_paths = Rc::clone(&paths);
        let label = plan.label().to_owned();
        let scope = plan.scope().to_owned();
        let recording = cx
            .background_executor()
            .spawn(session_log::record_kubernetes_run(
                label, scope, pending, ready,
            ));
        cx.spawn(async move |workspace, cx| {
            while let Ok((context, path)) = paths_ready.recv().await {
                saved_paths.borrow_mut().insert(context, path);
                let _ = workspace.update(cx, |_, cx| cx.notify());
            }
            if let Err(error) = recording.await {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.config_status =
                        Some(format!("Could not record Kubernetes run: {error}").into());
                    cx.notify();
                });
            }
        })
        .detach();
        KubernetesRunLog { paths, entries }
    }

    fn retry_kubernetes_checks(&mut self, cx: &mut Context<Self>) {
        let Some(run) = &mut self.kubernetes_run else {
            return;
        };
        if run.running() || !run.can_retry() {
            return;
        }
        for checks in run.rows.iter_mut().filter_map(|row| row.checks.as_mut()) {
            checks.retain(|check| !check.failed);
        }
        self.start_kubernetes_checks(cx);
    }

    fn stop_kubernetes_checks(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &mut self.kubernetes_run
            && run.running()
        {
            self.kubernetes_task = None;
            run.elapsed = Some(run.started.elapsed());
            cx.notify();
        }
    }

    fn start_kubernetes_checks(&mut self, cx: &mut Context<Self>) {
        self.kube_refresh = None;
        let Some(run) = &mut self.kubernetes_run else {
            return;
        };
        let mut jobs = Vec::new();
        for index in 0..run.plan.check_count() {
            for (row_index, row) in run.rows.iter().enumerate() {
                if !row
                    .checks
                    .iter()
                    .flatten()
                    .any(|check| check.index == index)
                {
                    jobs.push((row_index, row.context.clone(), index));
                }
            }
        }
        run.started = Instant::now();
        run.elapsed = None;
        let updates = kube_refresh::dispatch_checks(
            jobs,
            run.plan.clone(),
            self.kubectl_executable.clone(),
            self.kubeconfig.clone(),
            cx,
        );
        let log_results = run.log.as_ref().map(|log| log.entries.clone());
        self.kubernetes_task = Some(cx.spawn(async move |workspace, cx| {
            while let Ok((row_index, check)) = updates.recv().await {
                if workspace
                    .update(cx, |workspace, cx| {
                        if let Some(row) = workspace
                            .kubernetes_run
                            .as_mut()
                            .and_then(|run| run.rows.get_mut(row_index))
                        {
                            if let Some(log_results) = &log_results
                                && !log_results.is_closed()
                            {
                                let _ = log_results.try_send(session_log::KubernetesLogEntry {
                                    context: row.context.clone(),
                                    command: check.command.clone(),
                                    summary: check.summary.clone(),
                                    output: check.output.clone(),
                                });
                            }
                            let checks = row.checks.get_or_insert_with(Vec::new);
                            let position =
                                checks.partition_point(|result| result.index < check.index);
                            checks.insert(position, check);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = workspace.update(cx, |workspace, cx| {
                if let Some(run) = &mut workspace.kubernetes_run {
                    run.elapsed = Some(run.started.elapsed());
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn run_kubernetes_command(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.kubernetes_input else {
            return;
        };
        let value = input.read(cx).value();
        if kubernetes::command_suggestion(&value).is_none()
            && let Ok(plan) = kubernetes::custom_plan(&value)
        {
            workspace_smoke::record_kubernetes_command_submission(cx);
            self.run_kubernetes(plan, self.kubernetes_targets(), cx);
        }
    }

    fn run_custom_kubernetes_preset(
        &mut self,
        plan: anyhow::Result<kubernetes::RunPlan>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                drop(window.prompt(
                    PromptLevel::Warning,
                    "Check the kubectl command",
                    Some(&error.to_string()),
                    &["OK"],
                    cx,
                ));
                return;
            }
        };
        self.run_kubernetes(plan, self.kubernetes_targets(), cx);
    }

    fn save_kubernetes_presets(
        &mut self,
        presets: Vec<kubernetes::CustomPreset>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let path = self
            .kubernetes_preset_path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("The custom preset settings are unavailable."))?;
        write_json(path, &presets)?;
        self.kubernetes_custom_presets = presets;
        cx.notify();
        Ok(())
    }

    fn edit_kubernetes_preset(
        &mut self,
        preset: Option<kubernetes::CustomPreset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = if preset.is_some() {
            "Edit custom preset"
        } else {
            "New custom preset"
        };
        let original = preset.as_ref().map(|preset| preset.name.clone());
        let initial_command = preset.map_or_else(
            || {
                self.kubernetes_input
                    .as_ref()
                    .map_or_else(String::new, |input| input.read(cx).value().to_string())
            },
            |preset| preset.command,
        );
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Preset name");
            if let Some(original) = &original {
                input.set_value(original.clone(), window, cx);
            }
            input
        });
        let command = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("get pods -A");
            input.set_value(initial_command, window, cx);
            input
        });
        let error = Rc::new(RefCell::new(None::<SharedString>));
        let initial_focus = Cell::new(true);
        let workspace = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                name.focus_handle(cx).focus(window, cx);
            }
            let (name_field, command_field) = (name.clone(), command.clone());
            let (workspace, original, save_error) =
                (workspace.clone(), original.clone(), error.clone());
            dialog
                .title(title)
                .description("Save a read-only kubectl command for reuse across selected clusters.")
                .child(Input::new(&name).aria_label("Preset name"))
                .child(Input::new(&command).aria_label("Read-only kubectl command"))
                .children(
                    error.borrow().clone().map(|message| {
                        div().text_sm().text_color(cx.theme().danger).child(message)
                    }),
                )
                .show_cancel(true)
                .ok_text("Save preset")
                .on_ok(move |_, window, cx| {
                    let name = name_field.read(cx).value().trim().to_owned();
                    let command = command_field.read(cx).value().trim().to_owned();
                    let result = workspace
                        .update(cx, |workspace, cx| {
                            anyhow::ensure!(
                                !name.is_empty() && !name.chars().any(char::is_control),
                                "Enter a preset name."
                            );
                            let mut presets = workspace.kubernetes_custom_presets.clone();
                            anyhow::ensure!(
                                !presets.iter().any(|preset| {
                                    Some(&preset.name) != original.as_ref()
                                        && preset.name.eq_ignore_ascii_case(&name)
                                }),
                                "A custom preset already uses that name."
                            );
                            let preset = kubernetes::CustomPreset { name, command };
                            preset.plan()?;
                            if let Some(original) = &original {
                                let existing = presets
                                    .iter_mut()
                                    .find(|preset| &preset.name == original)
                                    .ok_or_else(|| anyhow::anyhow!("This preset was removed."))?;
                                *existing = preset;
                            } else {
                                presets.push(preset);
                            }
                            workspace.save_kubernetes_presets(presets, cx)
                        })
                        .and_then(|result| result);
                    if let Err(error) = result {
                        *save_error.borrow_mut() = Some(error.to_string().into());
                        window.refresh();
                        return false;
                    }
                    true
                })
        });
    }

    fn remove_kubernetes_preset(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choice = window.prompt(
            PromptLevel::Warning,
            &format!("Remove the custom preset {name}?"),
            None,
            &["Cancel", "Remove"],
            cx,
        );
        cx.spawn_in(window, async move |workspace, cx| {
            if !matches!(choice.await, Ok(1)) {
                return;
            }
            let _ = cx.update(|window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    let mut presets = workspace.kubernetes_custom_presets.clone();
                    presets.retain(|preset| preset.name != name);
                    if let Err(error) = workspace.save_kubernetes_presets(presets, cx) {
                        drop(window.prompt(
                            PromptLevel::Warning,
                            "Could not remove preset",
                            Some(&error.to_string()),
                            &["OK"],
                            cx,
                        ));
                    }
                });
            });
        })
        .detach();
    }

    fn custom_kubernetes_menu(
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
        workspace: WeakEntity<Self>,
        presets: Vec<kubernetes::CustomPreset>,
        can_run: bool,
    ) -> PopupMenu {
        menu.submenu("Custom presets", window, cx, move |mut menu, window, cx| {
            let add = workspace.clone();
            menu = menu.item(
                PopupMenuItem::new("New preset…").on_click(move |_, window, cx| {
                    let _ = add.update(cx, |workspace, cx| {
                        workspace.edit_kubernetes_preset(None, window, cx)
                    });
                }),
            );
            if presets.is_empty() {
                return menu;
            }
            menu = menu.separator();
            for preset in &presets {
                let (workspace, preset) = (workspace.clone(), preset.clone());
                menu = menu.item(
                    PopupMenuItem::new(preset.name.clone())
                        .disabled(!can_run)
                        .on_click(move |_, window, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.run_custom_kubernetes_preset(preset.plan(), window, cx);
                            });
                        }),
                );
            }
            menu = menu.separator();
            for (label, remove) in [("Edit preset", false), ("Remove preset", true)] {
                let (workspace, presets) = (workspace.clone(), presets.clone());
                menu = menu.submenu(label, window, cx, move |mut menu, _, _| {
                    for preset in &presets {
                        let (workspace, preset) = (workspace.clone(), preset.clone());
                        menu = menu.item(PopupMenuItem::new(preset.name.clone()).on_click(
                            move |_, window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    if remove {
                                        workspace.remove_kubernetes_preset(
                                            preset.name.clone(),
                                            window,
                                            cx,
                                        );
                                    } else {
                                        workspace.edit_kubernetes_preset(
                                            Some(preset.clone()),
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            },
                        ));
                    }
                    menu.scrollable(true)
                });
            }
            menu.scrollable(true)
        })
    }

    fn kubernetes_status_color(status: kubernetes::Status, cx: &App) -> Hsla {
        let theme = cx.theme();
        match status {
            kubernetes::Status::Pending => theme.muted_foreground,
            kubernetes::Status::Failed => theme.danger,
            kubernetes::Status::Attention => theme.warning,
            kubernetes::Status::Ok => theme.success,
        }
    }

    fn save_kubernetes_view(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = &self.kubernetes_view_path
            && let Err(error) = write_json(path, &self.kubernetes_view)
        {
            drop(window.prompt(
                PromptLevel::Warning,
                "Kubernetes view settings",
                Some(&format!(
                    "Using these settings for this session. Could not save them: {error}"
                )),
                &["OK"],
                cx,
            ));
        }
        cx.notify();
    }

    fn kubernetes_column_divider(index: usize, cx: &App) -> impl IntoElement {
        let ring = cx.theme().ring;
        // Keep the drag target out of the column's intrinsic width on narrow windows.
        div()
            .id(("kube-column-divider", index))
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(6.))
            .cursor_col_resize()
            .occlude()
            .hover(move |style| style.bg(ring.opacity(0.55)))
            .on_drag(
                KubernetesColumnDrag {
                    index,
                    initial_width: Cell::new(None),
                    start_x: Cell::new(px(0.)),
                },
                move |drag, _, window, cx| {
                    drag.start_x.set(window.mouse_position().x);
                    cx.new(|_| drag.clone())
                },
            )
    }

    fn kubernetes_results(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let Some(run) = &self.kubernetes_run else {
            return div()
                .flex_1()
                .border_t_1()
                .border_color(border)
                .p_2()
                .text_sm()
                .text_color(muted)
                .child("Select clusters and run a check to see results here.")
                .into_any_element();
        };
        let finished = run
            .rows
            .iter()
            .map(|row| row.checks.as_ref().map_or(0, Vec::len))
            .sum::<usize>();
        let total = run.rows.len() * run.plan.check_count();
        let mut timing = run.elapsed.map_or_else(
            || format!("{finished}/{total} checks"),
            |duration| {
                if finished < total {
                    format!("Stopped · {finished}/{total} checks")
                } else {
                    format!(
                        "{} clusters · {:.1}s",
                        run.rows.len(),
                        duration.as_secs_f64()
                    )
                }
            },
        );
        if self.kubernetes_view.auto_refresh {
            if self.kube_refresh.is_some() {
                timing.push_str(&format!(
                    " | Auto {}s",
                    self.kubernetes_view.refresh_interval.seconds()
                ));
            } else {
                timing.push_str(" | Auto paused");
            }
        }
        let layout = if run.rows.len() > 1 {
            self.kubernetes_view.layout
        } else {
            KubernetesResultLayout::Single
        };
        let compare = layout != KubernetesResultLayout::Single;
        let body = match layout {
            KubernetesResultLayout::Single => self
                .kubernetes_context_result(run, run.active, false, window, cx)
                .into_any_element(),
            KubernetesResultLayout::SideBySide => {
                let column_bounds = self.kubernetes_column_bounds.clone();
                div()
                    .on_children_prepainted(move |bounds, _, _| {
                        column_bounds.replace(bounds);
                    })
                    .id("kube-results-compare")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .children(run.rows.iter().enumerate().map(|(index, row)| {
                        let expanded = row.compare_output_expanded;
                        let can_resize = expanded && self.kubernetes_view.resize_columns;
                        div()
                            .relative()
                            .flex()
                            .min_h_0()
                            .when(expanded, |column| {
                                column.flex_1().min_w(MIN_KUBERNETES_COLUMN_WIDTH)
                            })
                            .when(!expanded, |column| {
                                column.flex_none().w(COLLAPSED_KUBERNETES_COLUMN_WIDTH)
                            })
                            .when_some(
                                self.kubernetes_column_widths
                                    .get(&row.context)
                                    .copied()
                                    .filter(|_| expanded && self.kubernetes_view.resize_columns),
                                |column, width| column.flex_none().w(width),
                            )
                            .border_r_1()
                            .border_color(border)
                            .child(
                                self.kubernetes_comparison_card(run, index, window, cx)
                                    .flex_1(),
                            )
                            .when(can_resize, |column| {
                                column.child(Self::kubernetes_column_divider(index, cx))
                            })
                    }))
                    .overflow_x_scrollbar()
                    .into_any_element()
            }
            KubernetesResultLayout::Grid => self
                .kubernetes_results_grid(run, window, cx)
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .border_t_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .min_w_0()
                    .border_b_1()
                    .border_color(border)
                    .gap_1()
                    .px_2()
                    .when(!compare, |header| {
                        header.child(self.kubernetes_result_tabs(run, cx))
                    })
                    .when(compare, |header| header.child(div().flex_1()))
                    .child(div().text_xs().text_color(muted).flex_none().child(timing))
                    .when(!compare, |header| {
                        header.child(Self::open_kubernetes_log(run, run.active))
                    }),
            )
            .child(
                workspace_smoke::track_kubernetes_run_bar(div(), cx)
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} · {}",
                        run.plan.label(),
                        run.plan.scope()
                    )))
                    .children(run.running().then(|| {
                        Button::new("stop-kubernetes")
                            .small()
                            .ghost()
                            .label("Stop")
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                workspace.stop_kubernetes_checks(cx)
                            }))
                    }))
                    .children((!run.running()).then(|| {
                        Button::new("retry-kubernetes")
                            .disabled(!run.can_retry())
                            .small()
                            .ghost()
                            .label(if finished == total {
                                "Retry failed"
                            } else {
                                "Retry incomplete"
                            })
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                workspace.retry_kubernetes_checks(cx)
                            }))
                    })),
            )
            .child(body)
            .into_any_element()
    }

    fn kubernetes_results_grid(
        &self,
        run: &KubernetesRun,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let sidebar_max = (window.viewport_size().width * 0.55).min(px(520.));
        let sidebar = self
            .kubernetes_sidebar_width
            .clamp(px(150.).min(sidebar_max), sidebar_max);
        let available = window.viewport_size().width - sidebar - px(5.);
        let columns = if available >= MIN_KUBERNETES_COLUMN_WIDTH * 2. + px(24.) {
            2
        } else {
            1
        };
        workspace_smoke::track_kubernetes_grid_rows(div(), cx)
            .id("kube-results-grid")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .p_2()
            .children(run.rows.chunks(columns).enumerate().map(|(row, contexts)| {
                workspace_smoke::track_kubernetes_grid_row(div(), cx, row)
                    .flex()
                    .flex_none()
                    .h(px(238.))
                    .gap_2()
                    .children(contexts.iter().enumerate().map(|(column, context)| {
                        let expanded = context.compare_output_expanded;
                        div().flex().flex_1().min_w_0().child(
                            self.kubernetes_comparison_card(
                                run,
                                row * columns + column,
                                window,
                                cx,
                            )
                            .when(expanded, |card| card.flex_1().border_1())
                            .when(!expanded, |card| {
                                card.w(COLLAPSED_KUBERNETES_COLUMN_WIDTH).max_w_full()
                            })
                            .rounded_md()
                            .border_color(cx.theme().border),
                        )
                    }))
                    .when(contexts.len() < columns, |row| row.child(div().flex_1()))
            }))
            .overflow_y_scrollbar()
    }

    fn kubernetes_comparison_card(
        &self,
        run: &KubernetesRun,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = &run.rows[index];
        let color = Self::kubernetes_status_color(run.status(row), cx);
        let expanded = row.compare_output_expanded;
        let header = workspace_smoke::track_kubernetes_output_toggle(div(), cx, index)
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(cx.theme().muted)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(Self::kubernetes_output_toggle(row, index, true, cx))
            .child(div().size(px(7.)).flex_none().rounded_full().bg(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .truncate()
                    .child(row.context.clone()),
            )
            .when(expanded, |header| {
                header.child(Self::open_kubernetes_log(run, index))
            });
        let content = if expanded {
            self.kubernetes_context_result(run, index, true, window, cx)
        } else {
            let summary = row
                .checks
                .as_ref()
                .and_then(|checks| checks.first())
                .map_or_else(
                    || {
                        SharedString::from(if run.running() {
                            "Waiting for checks…"
                        } else {
                            "No completed checks"
                        })
                    },
                    |check| check.summary.clone().into(),
                );
            div()
                .p_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(div().truncate().child(summary))
                .child(Self::open_kubernetes_log(run, index).xsmall())
        };
        div()
            .id(("kube-context-column", index))
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(header)
            .child(content)
    }

    fn kubernetes_result_tabs(
        &self,
        run: &KubernetesRun,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let ring = cx.theme().ring;
        let mut tabs = div()
            .id("kube-result-tabs")
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .gap_1();
        for (index, row) in run.rows.iter().enumerate() {
            let color = Self::kubernetes_status_color(run.status(row), cx);
            let active = run.active == index;
            tabs = tabs.child(
                div()
                    .id(("kube-result-tab", index))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .flex_none()
                    .max_w(px(210.))
                    .border_b_2()
                    .border_color(if active { ring } else { border })
                    .text_color(if active { cx.theme().foreground } else { muted })
                    .hover(|style| style.bg(cx.theme().muted))
                    .cursor_pointer()
                    .on_click(cx.listener(move |workspace, _, _, cx| {
                        if let Some(run) = &mut workspace.kubernetes_run {
                            run.active = index;
                            cx.notify();
                        }
                    }))
                    .child(div().size(px(7.)).flex_none().rounded_full().bg(color))
                    .child(div().text_sm().truncate().child(row.context.clone())),
            );
        }
        tabs
    }

    fn open_kubernetes_log(run: &KubernetesRun, index: usize) -> Button {
        let path = run.log_path(index);
        Button::new("open-kube-session-log")
            .small()
            .ghost()
            .label("Open session log")
            .tooltip(if path.is_some() {
                "Open this context’s transcript in Notepad"
            } else {
                "Available after this context returns results with recording enabled"
            })
            .disabled(path.is_none())
            .on_click(move |_, window, cx| {
                if let Some(path) = &path
                    && let Err(error) = std::process::Command::new("notepad.exe").arg(path).spawn()
                {
                    drop(window.prompt(
                        PromptLevel::Warning,
                        "Could not open Kubernetes session log",
                        Some(&error.to_string()),
                        &["OK"],
                        cx,
                    ));
                }
            })
    }

    fn kubernetes_output_toggle(
        row: &KubernetesRunRow,
        index: usize,
        compare: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let expanded = row.output_expanded(compare);
        let label = if expanded {
            "Hide output"
        } else {
            "Show output"
        };
        Button::new("kube-raw-output")
            .ghost()
            .when(compare, |button| {
                button
                    .xsmall()
                    .icon(Icon::new(if expanded {
                        IconName::ChevronLeft
                    } else {
                        IconName::ChevronRight
                    }))
                    .tooltip(label)
                    .accessibility_label(format!("{label} for {}", row.context))
            })
            .when(!compare, |button| {
                button
                    .small()
                    .icon(Icon::default().path(if expanded {
                        "icons/eye-off.svg"
                    } else {
                        "icons/eye.svg"
                    }))
                    .tooltip(label)
                    .accessibility_label(label)
            })
            .on_click(cx.listener(move |workspace, _, _, cx| {
                if let Some(row) = workspace
                    .kubernetes_run
                    .as_mut()
                    .and_then(|run| run.rows.get_mut(index))
                {
                    let expanded = if compare {
                        &mut row.compare_output_expanded
                    } else {
                        &mut row.single_output_expanded
                    };
                    *expanded = !*expanded;
                    cx.notify();
                }
            }))
    }

    fn kubernetes_context_result(
        &self,
        run: &KubernetesRun,
        index: usize,
        compare: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let row = &run.rows[index];
        let expanded = row.output_expanded(compare);
        let mut content = div()
            .id("kube-result-content")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .text_xs()
            .border_t_1()
            .border_color(border);
        if let Some(checks) = row.checks.as_ref().filter(|checks| !checks.is_empty()) {
            let pods = checks.iter().find_map(|check| check.pods.as_deref());
            if let Some(pods) = pods {
                let widths = [0.18, 0.32, 0.10, 0.22, 0.10, 0.08];
                let line = |cells: [String; 6], status_color: Hsla| {
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .border_b_1()
                        .border_color(border)
                        .px_2()
                        .py_1()
                        .children(cells.into_iter().zip(widths).enumerate().map(
                            |(index, (cell, width))| {
                                div()
                                    .w(relative(width))
                                    .min_w_0()
                                    .flex_none()
                                    .pr_1()
                                    .truncate()
                                    .text_xs()
                                    .text_color(if index == 3 {
                                        status_color
                                    } else {
                                        cx.theme().foreground
                                    })
                                    .child(cell)
                            },
                        ))
                };
                content = content.child(
                    line(
                        ["NAMESPACE", "NAME", "READY", "STATUS", "RESTARTS", "AGE"]
                            .map(str::to_owned),
                        muted,
                    )
                    .bg(cx.theme().muted),
                );
                if pods.is_empty() {
                    content = content.child(
                        div()
                            .p_2()
                            .text_sm()
                            .text_color(muted)
                            .child("No pods returned."),
                    );
                }
                for pod in pods {
                    content = content.child(
                        line(
                            [
                                pod.namespace.clone(),
                                pod.name.clone(),
                                pod.ready.clone(),
                                pod.status.clone(),
                                pod.restarts.to_string(),
                                pod.age.clone(),
                            ],
                            Self::kubernetes_status_color(pod.state, cx),
                        )
                        .font_family("Cascadia Mono"),
                    );
                }
                for (state, label) in [
                    (kubernetes::Status::Ok, "ready or completed"),
                    (kubernetes::Status::Attention, "need attention"),
                    (kubernetes::Status::Failed, "failing"),
                ] {
                    let count = pods.iter().filter(|pod| pod.state == state).count();
                    footer = footer.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(muted)
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(Self::kubernetes_status_color(state, cx)),
                            )
                            .child(format!("{count} {label}")),
                    );
                }
            }
            if run.plan.check_count() > 1 || pods.is_none() || expanded {
                for check in checks {
                    let state = if check.failed {
                        kubernetes::Status::Failed
                    } else if check.issues {
                        kubernetes::Status::Attention
                    } else {
                        kubernetes::Status::Ok
                    };
                    let mut summary = div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .text_sm()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div().flex().flex_wrap().gap_1().child(check.label).child(
                                div()
                                    .text_color(Self::kubernetes_status_color(state, cx))
                                    .child(check.summary.clone()),
                            ),
                        );
                    if expanded {
                        let output = (!check.output.is_empty()).then(|| {
                            window.use_keyed_state(
                                format!("kube-output-{:?}-{}-{}", run.started, index, check.index),
                                cx,
                                |window, cx| {
                                    TextareaState::new(window, cx)
                                        .auto_grow(1, 24)
                                        .soft_wrap(false)
                                        .default_value(check.output.clone())
                                },
                            )
                        });
                        summary = summary.child(
                            div()
                                .bg(cx.theme().muted)
                                .p_1()
                                .rounded_md()
                                .text_xs()
                                .font_family("Cascadia Mono")
                                .child(div().text_color(muted).child(check.command.clone()))
                                .children(output.as_ref().map(|output| {
                                    Textarea::new(output)
                                        .readonly(true)
                                        .appearance(false)
                                        .w_full()
                                        .min_w_0()
                                        .font_family("Cascadia Mono")
                                        .text_xs()
                                        .aria_label("Kubernetes command output")
                                })),
                        );
                    }
                    content = content.child(summary);
                }
            }
        }
        if !run.complete(row) {
            content = content.child(div().p_2().text_sm().text_color(muted).child(
                if run.running() {
                    "Waiting for remaining checks…"
                } else {
                    "Some checks did not finish."
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(content)
            .child(footer)
    }

    fn kubernetes_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, panel, border) = {
            let theme = cx.theme();
            (theme.muted_foreground, theme.muted, theme.border)
        };
        let running = self
            .kubernetes_run
            .as_ref()
            .is_some_and(KubernetesRun::running);
        let contexts = self
            .kubernetes_contexts
            .as_ref()
            .and_then(|result| result.as_ref().ok());
        let total = contexts.map_or(0, Vec::len);
        let selected_count = contexts
            .into_iter()
            .flatten()
            .filter(|context| self.kubernetes_selected.contains(*context))
            .count();
        let can_run = selected_count > 0 && !running;
        let query = self
            .kubernetes_filter
            .as_ref()
            .map_or_else(String::new, |input| {
                input.read(cx).value().trim().to_lowercase()
            });
        let shown: Vec<_> = contexts
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, context)| query.is_empty() || context.to_lowercase().contains(&query))
            .collect();
        let selected_shown = shown
            .iter()
            .filter(|(_, context)| self.kubernetes_selected.contains(*context))
            .count();
        let hidden = selected_count - selected_shown;
        let clear_shown = !shown.is_empty() && selected_shown == shown.len();
        let selection_label = if hidden == 0 {
            format!("Clusters · {}/{total}", selected_count)
        } else {
            format!("{} selected · {hidden} hidden", selected_count)
        };
        let workspace = cx.entity().downgrade();
        let controls = workspace_smoke::track_kubernetes_settings(div(), cx)
            .flex()
            .items_center()
            .gap_1()
            .ml_auto()
            .child(
                Button::new("kube-refresh")
                    .small()
                    .ghost()
                    .label("Refresh")
                    .disabled(running || self.kubernetes_load.is_some())
                    .on_click(
                        cx.listener(|workspace, _, _, cx| workspace.load_kubernetes_contexts(cx)),
                    ),
            )
            .when_some(self.kubernetes_run.as_ref(), |controls, run| {
                if run.rows.len() <= 1
                    || self.kubernetes_view.layout == KubernetesResultLayout::Single
                {
                    return controls.children(
                        run.rows
                            .get(run.active)
                            .filter(|row| {
                                row.checks.as_ref().is_some_and(|checks| !checks.is_empty())
                            })
                            .map(|row| Self::kubernetes_output_toggle(row, run.active, false, cx)),
                    );
                }
                let show = !run.rows.iter().any(|row| row.compare_output_expanded);
                let label = if show {
                    "Show all output"
                } else {
                    "Hide all output"
                };
                controls.child(
                    Button::new("kube-toggle-all-output")
                        .small()
                        .ghost()
                        .icon(Icon::default().path(if show {
                            "icons/eye.svg"
                        } else {
                            "icons/eye-off.svg"
                        }))
                        .tooltip(label)
                        .accessibility_label(label)
                        .on_click(cx.listener(move |workspace, _, _, cx| {
                            if let Some(run) = &mut workspace.kubernetes_run {
                                for row in &mut run.rows {
                                    row.compare_output_expanded = show;
                                }
                                cx.notify();
                            }
                        })),
                )
            })
            .child(
                Button::new("kube-settings")
                    .small()
                    .ghost()
                    .icon(Icon::new(IconName::Settings))
                    .tooltip("Kubernetes settings")
                    .dropdown_menu({
                        let settings = workspace.clone();
                        let layout = self.kubernetes_view.layout;
                        let resize = self.kubernetes_view.resize_columns;
                        let refresh_preferences = self.kubernetes_view;
                        let change = workspace.clone();
                        let reset = workspace.clone();
                        let can_reset = !self.kubeconfig_files.is_empty();
                        move |mut menu, window, cx| {
                            let change = change.clone();
                            let reset = reset.clone();
                            for (option, label) in [
                                (KubernetesResultLayout::Single, "Single context"),
                                (KubernetesResultLayout::SideBySide, "Side by side"),
                                (KubernetesResultLayout::Grid, "Grid"),
                            ] {
                                let target = settings.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(label)
                                        .checked(layout == option)
                                        .on_click(move |_, window, cx| {
                                            let _ = target.update(cx, |workspace, cx| {
                                                workspace.kubernetes_view.layout = option;
                                                workspace.save_kubernetes_view(window, cx);
                                            });
                                        }),
                                );
                            }
                            let target = settings.clone();
                            menu = menu
                                .item(
                                    PopupMenuItem::new("Resize columns")
                                        .checked(resize)
                                        .on_click(move |_, window, cx| {
                                            let _ = target.update(cx, |workspace, cx| {
                                                workspace.kubernetes_view.resize_columns =
                                                    !workspace.kubernetes_view.resize_columns;
                                                if !workspace.kubernetes_view.resize_columns {
                                                    workspace.kubernetes_column_widths.clear();
                                                }
                                                workspace.save_kubernetes_view(window, cx);
                                            });
                                        }),
                                )
                                .separator();
                            menu = kube_refresh::settings(
                                menu,
                                refresh_preferences,
                                settings.clone(),
                                window,
                                cx,
                            )
                            .separator();
                            menu = menu.item(
                                PopupMenuItem::new("Choose kubectl.exe…")
                                    .disabled(running)
                                    .on_click(move |_, window, cx| {
                                        let _ = change.update(cx, |workspace, cx| {
                                            workspace.choose_kubectl(window, cx)
                                        });
                                    }),
                            );
                            if can_reset {
                                menu = menu.item(
                                    PopupMenuItem::new("Reset kubeconfig files")
                                        .disabled(running)
                                        .on_click(move |_, window, cx| {
                                            let _ = reset.update(cx, |workspace, cx| {
                                                workspace.set_kubeconfig_files(
                                                    Vec::new(),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }),
                                );
                            }
                            menu
                        }
                    }),
            );
        let mut list = div()
            .id("kube-sidebar-clusters")
            .flex()
            .flex_col()
            .gap_1()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        match &self.kubernetes_contexts {
            None => {
                list = list.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("Reading kubeconfig…"),
                )
            }
            Some(Err(error)) => {
                list = list.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error.to_string()),
                )
            }
            Some(Ok(contexts)) => {
                let statuses: HashMap<_, _> = self
                    .kubernetes_run
                    .iter()
                    .flat_map(|run| {
                        run.rows.iter().filter(|row| run.complete(row)).map(|row| {
                            (
                                row.context.as_str(),
                                kubernetes::Status::of(row.checks.as_deref()),
                            )
                        })
                    })
                    .collect();
                for &(index, context) in &shown {
                    let selected = self.kubernetes_selected.contains(context);
                    let status = statuses
                        .get(context.as_str())
                        .copied()
                        .unwrap_or(kubernetes::Status::Pending);
                    let target = context.clone();
                    let terminal_context = context.clone();
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .when(selected, |row| row.bg(panel))
                            .child(
                                div().flex_1().min_w_0().overflow_hidden().child(
                                    Checkbox::new(("kube-select", index))
                                        .label(context.clone())
                                        .checked(selected)
                                        .on_click(cx.listener(move |workspace, checked, _, cx| {
                                            if *checked {
                                                workspace
                                                    .kubernetes_selected
                                                    .insert(target.clone());
                                            } else {
                                                workspace.kubernetes_selected.remove(&target);
                                            }
                                            cx.notify();
                                        })),
                                ),
                            )
                            .child(
                                Button::new(("kube-terminal", index))
                                    .xsmall()
                                    .ghost()
                                    .label("Terminal")
                                    .on_click(cx.listener(move |workspace, _, window, cx| {
                                        workspace.new_tab(
                                            kubernetes::profile(
                                                &terminal_context,
                                                &workspace.kubectl_executable,
                                                workspace.kubeconfig.as_deref(),
                                            ),
                                            false,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .size(px(7.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(Self::kubernetes_status_color(status, cx)),
                            ),
                    );
                }
                if shown.is_empty() {
                    list = list.child(div().text_sm().text_color(muted).child(
                        if contexts.is_empty() {
                            "No Kubernetes contexts found."
                        } else {
                            "No matching clusters."
                        },
                    ));
                }
            }
        }
        let history: Vec<_> = self
            .kubernetes_history
            .iter()
            .map(|run| format!("{} · {} clusters", run.plan.label(), run.rows.len()))
            .collect();
        let max_width = (window.viewport_size().width * 0.55).min(px(520.));
        let min_width = px(150.).min(max_width);
        let width = self.kubernetes_sidebar_width.clamp(min_width, max_width);
        let sidebar = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .min_h_0()
            .p_1()
            .gap_1()
            .children(self.kubernetes_filter.as_ref().map(|input| {
                Input::new(input)
                    .small()
                    .prefix(Icon::new(IconName::Search))
                    .cleanable(true)
                    .aria_label("Filter clusters")
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(div().text_xs().text_color(muted).child(selection_label))
                    .child(
                        Button::new("kube-select-all")
                            .xsmall()
                            .ghost()
                            .label(match (query.is_empty(), clear_shown) {
                                (true, true) => "Clear",
                                (true, false) => "All",
                                (false, true) => "Clear shown",
                                (false, false) => "All shown",
                            })
                            .disabled(shown.is_empty())
                            .on_click(cx.listener({
                                let shown: Vec<_> = shown
                                    .into_iter()
                                    .map(|(_, context)| context.clone())
                                    .collect();
                                move |workspace, _, _, cx| {
                                    if clear_shown {
                                        for context in &shown {
                                            workspace.kubernetes_selected.remove(context);
                                        }
                                    } else {
                                        workspace.kubernetes_selected.extend(shown.iter().cloned());
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .pt_1()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        Button::new("add-kubeconfig")
                            .small()
                            .ghost()
                            .label("+ Add kubeconfig")
                            .disabled(running)
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.add_kubeconfig_files(window, cx)
                            })),
                    )
                    .child(
                        Button::new("kube-history")
                            .small()
                            .ghost()
                            .label("History")
                            .disabled(running || history.is_empty())
                            .dropdown_menu({
                                let workspace = workspace.clone();
                                move |mut menu, _, _| {
                                    for (index, label) in history.iter().enumerate() {
                                        let workspace = workspace.clone();
                                        menu =
                                            menu.item(PopupMenuItem::new(label.clone()).on_click(
                                                move |_, _, cx| {
                                                    let _ =
                                                        workspace.update(cx, |workspace, cx| {
                                                            if index
                                                                < workspace.kubernetes_history.len()
                                                            {
                                                                let run = workspace
                                                                    .kubernetes_history
                                                                    .remove(index);
                                                                if let Some(previous) = workspace
                                                                    .kubernetes_run
                                                                    .replace(run)
                                                                {
                                                                    workspace
                                                                        .kubernetes_history
                                                                        .insert(0, previous);
                                                                }
                                                                cx.notify();
                                                            }
                                                        });
                                                },
                                            ));
                                    }
                                    menu
                                }
                            }),
                    ),
            );
        let divider = div()
            .id("kubernetes-sidebar-divider")
            .w(px(5.))
            .flex_none()
            .border_l_1()
            .border_color(border)
            .occlude()
            .cursor_col_resize()
            .hover(|style| style.bg(cx.theme().ring))
            .on_drag(
                KubernetesSidebarDrag {
                    width,
                    start_x: Cell::new(px(0.)),
                },
                |drag, _, window, cx| {
                    drag.start_x.set(window.mouse_position().x);
                    cx.new(|_| drag.clone())
                },
            );
        let custom_presets = self.kubernetes_custom_presets.clone();
        let presets = Button::new("kube-presets")
            .small()
            .outline()
            .label("Presets")
            .dropdown_menu(move |mut menu, window, cx| {
                let run_item = |label, plan: kubernetes::RunPlan| {
                    let workspace = workspace.clone();
                    PopupMenuItem::new(label)
                        .disabled(!can_run)
                        .on_click(move |_, _, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.run_kubernetes(
                                    plan.clone(),
                                    workspace.kubernetes_targets(),
                                    cx,
                                );
                            });
                        })
                };
                menu = Self::custom_kubernetes_menu(
                    menu,
                    window,
                    cx,
                    workspace.clone(),
                    custom_presets.clone(),
                    can_run,
                )
                .separator()
                .item(run_item("Quick health", kubernetes::RunPlan::Health))
                .separator();
                for preset in kubernetes::Preset::ALL {
                    menu = menu.item(run_item(
                        preset.label(),
                        kubernetes::RunPlan::Preset(preset),
                    ));
                }
                menu
            });
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(panel.opacity(0.35))
            .child(presets)
            .child(
                Button::new("kube-explorer")
                    .small()
                    .ghost()
                    .label("Resources")
                    .when(self.kubernetes_explorer_open, |button| button.primary())
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.toggle_kubernetes_explorer(window, cx)
                    })),
            )
            .child(
                Button::new("kube-live-logs")
                    .small()
                    .ghost()
                    .label("Live logs")
                    .when(self.kube_logs.is_some(), |button| button.primary())
                    .on_click(cx.listener(|view, _, window, cx| view.toggle_live_logs(window, cx))),
            )
            .children(self.kubernetes_input.as_ref().map(|input| {
                let invalid = self.kubernetes_invalid;
                let suggestion = self.kubernetes_suggestion.clone();
                let command_input = input.clone();
                let field = div().flex_1().min_w_0().relative().child(
                    Input::new(input)
                        .small()
                        .bordered(!invalid)
                        .prefix(div().text_color(muted).child("kubectl"))
                        .aria_label(if invalid {
                            "Invalid kubectl command"
                        } else {
                            "Read-only kubectl command"
                        }),
                );
                let field = if invalid {
                    field
                        .border_1()
                        .border_color(cx.theme().danger)
                        .rounded_md()
                        .with_animation(
                            "invalid-kubectl-command",
                            Animation::new(Duration::from_millis(280)),
                            |field, phase| {
                                let shake = (phase * std::f32::consts::TAU * 3.).sin();
                                field.left(px(4. * (1. - phase) * shake))
                            },
                        )
                        .into_any_element()
                } else {
                    field.into_any_element()
                };
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w(px(180.))
                    .gap_1()
                    .child(field)
                    .flex_wrap()
                    .children(suggestion.map(|suggestion| {
                        div().w_full().child(
                            Button::new("apply-kubernetes-command-suggestion")
                                .xsmall()
                                .ghost()
                                .label(format!("Did you mean {suggestion}? Press Tab to accept"))
                                .on_click(move |_, window, cx| {
                                    command_input.update(cx, |input, cx| {
                                        input.set_value(suggestion.clone(), window, cx);
                                    });
                                }),
                        )
                    }))
            }))
            .child(controls);
        div()
            .id("kubernetes-tab")
            .on_drag_move(cx.listener(
                move |workspace, event: &DragMoveEvent<KubernetesSidebarDrag>, _, cx| {
                    let drag = event.drag(cx);
                    workspace.kubernetes_sidebar_width = (drag.width + event.event.position.x
                        - drag.start_x.get())
                    .clamp(min_width, max_width);
                    cx.notify();
                },
            ))
            .on_drag_move(cx.listener(
                |workspace, event: &DragMoveEvent<KubernetesColumnDrag>, _, cx| {
                    if workspace.kubernetes_view.layout != KubernetesResultLayout::SideBySide
                        || !workspace.kubernetes_view.resize_columns
                    {
                        return;
                    }
                    let drag = event.drag(cx);
                    let delta = event.event.position.x - drag.start_x.get();
                    let Some(run) = &workspace.kubernetes_run else {
                        return;
                    };
                    let Some(row) = run
                        .rows
                        .get(drag.index)
                        .filter(|row| row.compare_output_expanded)
                    else {
                        return;
                    };
                    let widths = &mut workspace.kubernetes_column_widths;
                    // Freeze the measured flex widths once so siblings never absorb the drag.
                    let initial = match drag.initial_width.get() {
                        Some(width) => width,
                        None => {
                            let bounds = workspace.kubernetes_column_bounds.borrow();
                            let Some(column) = bounds.get(drag.index) else {
                                return;
                            };
                            for (item, rect) in run.rows.iter().zip(bounds.iter()) {
                                if item.compare_output_expanded {
                                    widths.insert(item.context.clone(), rect.size.width);
                                }
                            }
                            drag.initial_width.set(Some(column.size.width));
                            column.size.width
                        }
                    };
                    let Some(width) = widths.get_mut(&row.context) else {
                        return;
                    };
                    let next = (initial + delta).max(MIN_KUBERNETES_COLUMN_WIDTH);
                    if *width == next {
                        return;
                    }
                    *width = next;
                    cx.notify();
                },
            ))
            .track_focus(&self.kubernetes_focus)
            .key_context("KubernetesTab")
            .on_action(cx.listener(|workspace, _: &RunKubernetesCommand, _, cx| {
                workspace.run_kubernetes_command(cx)
            }))
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .size_full()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(sidebar)
                            .child(divider)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .min_w_0()
                                    .child(toolbar)
                                    .when(self.kube_logs.is_none(), |body| {
                                        body.children(self.render_kubernetes_explorer(can_run, cx))
                                            .child(self.kubernetes_results(window, cx))
                                    })
                                    .when(self.kube_logs.is_some(), |body| {
                                        body.child(self.render_live_logs(cx))
                                    }),
                            ),
                    ),
            )
    }
    fn profile_folders(
        mut menu: PopupMenu,
        profiles: &ProfileGroups<Profile>,
        workspace: &WeakEntity<Self>,
        split: Option<(Placement, Option<FocusHandle>)>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        for (folder, entries) in profiles {
            let entries = entries.clone();
            let workspace = workspace.clone();
            let split = split.clone();
            menu = menu.submenu_with_icon(
                Some(Icon::default().path("icons/folder.svg")),
                folder.clone(),
                window,
                cx,
                move |menu, _, _| {
                    if entries.is_empty() {
                        menu.item(PopupMenuItem::new("No saved connections").disabled(true))
                    } else {
                        Self::shell_menu_items(menu, &entries, &workspace, split.clone())
                    }
                },
            );
        }
        menu
    }

    fn shell_menu_items(
        mut menu: PopupMenu,
        profiles: &[(bool, Profile)],
        workspace: &WeakEntity<Self>,
        split: Option<(Placement, Option<FocusHandle>)>,
    ) -> PopupMenu {
        for (managed, profile) in profiles {
            let profile = profile.clone();
            let managed = *managed;
            let workspace = workspace.clone();
            let split = split.clone();
            menu = menu.item(
                PopupMenuItem::new(profile.name.clone())
                    .icon(appearance::profile_icon(&profile.transport))
                    .on_click(move |_, window, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            if let Some((_, Some(focus))) = &split {
                                focus.focus(window, cx);
                            }
                            workspace.open_selected_profile(
                                profile.clone(),
                                managed,
                                split.as_ref().map(|(placement, _)| *placement),
                                window,
                                cx,
                            );
                        });
                    }),
            );
        }
        menu
    }

    fn tab_switcher_items(
        mut menu: PopupMenu,
        tabs: &[(EntityId, String)],
        active: usize,
        workspace: &WeakEntity<Self>,
    ) -> PopupMenu {
        for (index, (id, title)) in tabs.iter().enumerate() {
            let id = *id;
            let workspace = workspace.clone();
            menu = menu.item(
                PopupMenuItem::new(format!("{}  {}", index + 1, title))
                    .checked(index == active)
                    .on_click(move |_, window, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            if let Some(index) =
                                workspace.tabs.iter().position(|tab| tab.id() == id)
                            {
                                if workspace.profiles_open {
                                    workspace.toggle_profiles(window, cx);
                                }
                                workspace.select_tab(index, window, cx);
                            }
                        });
                    }),
            );
        }
        menu.scrollable(true)
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = div()
            .id("shared-tabs")
            .flex()
            .h_full()
            .min_w_0()
            .flex_shrink(1.)
            .max_w((window.viewport_size().width - px(330.)).max(px(0.)))
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        for (index, tab) in self.tabs.iter().enumerate() {
            let id = tab.id();
            let active = index == self.active;
            let disconnected = tab
                .terminal()
                .and_then(|tab| {
                    let dock = tab.dock.read(cx);
                    terminal_target(dock, window, cx, tab.last_focus.as_ref())
                        .and_then(|(_, id, _)| dock.panel(id))
                })
                .and_then(|panel| panel.view().downcast::<TerminalView>().ok())
                .is_some_and(|terminal| terminal.read(cx).is_disconnected());
            let accent = if disconnected {
                cx.theme().danger
            } else {
                cx.theme().ring
            };
            tabs = tabs.child(
                div()
                    .id(("workspace-tab", id))
                    .group("workspace-tab")
                    .relative()
                    .flex()
                    .items_center()
                    .occlude()
                    .h_full()
                    .flex_none()
                    .max_w(px(180.))
                    .px_1()
                    .gap_1()
                    .border_r_1()
                    .border_color(cx.theme().title_bar_border)
                    .text_sm()
                    .cursor_pointer()
                    .tab_index(0)
                    .hover(|style| style.bg(cx.theme().secondary_hover))
                    .focus_visible(|style| style.border_b_2().border_color(cx.theme().ring))
                    .text_color(if disconnected {
                        accent
                    } else if active {
                        cx.theme().tab_active_foreground
                    } else {
                        cx.theme().tab_foreground
                    })
                    .when(active, |tab| {
                        tab.bg(cx.theme().tab_active).child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.))
                                .bg(accent),
                        )
                    })
                    .when(active, |tab| {
                        let border = div().absolute().inset_0();
                        tab.child(if window.is_window_active() {
                            border
                                .with_animation(
                                    ("active-tab-fire", id),
                                    Animation::new(std::time::Duration::from_millis(1650))
                                        .repeat()
                                        .with_max_fps(24.),
                                    |border, phase| border.child(appearance::tab_fire(phase)),
                                )
                                .into_any_element()
                        } else {
                            border.child(appearance::tab_fire(0.25)).into_any_element()
                        })
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_drag(DraggedTab(id, tab.title().to_owned()), |drag, _, _, cx| {
                        cx.new(|_| drag.clone())
                    })
                    .drag_over::<DraggedTab>(|style, _, _, cx| style.bg(cx.theme().secondary_hover))
                    .on_drop(cx.listener(move |workspace, drag: &DraggedTab, _, cx| {
                        workspace.move_tab(drag.0, index, cx);
                    }))
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.select_tab(index, window, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |workspace, _, window, cx| {
                            workspace.close_tab(index, window, cx)
                        }),
                    )
                    .when(disconnected, |tab| {
                        tab.child(div().size(px(5.)).flex_none().rounded_full().bg(accent))
                    })
                    .children(tab.terminal().map(|tab| {
                        appearance::profile_icon(&tab.profile.transport)
                            .size(px(13.))
                            .flex_none()
                    }))
                    .child(div().min_w_0().truncate().child(tab.title().to_owned()))
                    .child(
                        div()
                            .flex_none()
                            .opacity(if active { 1. } else { 0. })
                            .group_hover("workspace-tab", |style| style.opacity(1.))
                            .child(
                                Button::new(("close-workspace-tab", index))
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::default().path("icons/close.svg"))
                                    .tab_stop(active)
                                    .tooltip("Close tab")
                                    .accessibility_label("Close tab")
                                    .on_click(cx.listener(move |workspace, _, window, cx| {
                                        cx.stop_propagation();
                                        workspace.close_tab(index, window, cx);
                                    })),
                            ),
                    ),
            );
        }
        let button = |id, label: &'static str, icon: Icon| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label)
                .accessibility_label(label)
        };
        TitleBar::new().h(px(30.)).pl_0().child(
            div()
                .flex()
                .items_center()
                .size_full()
                .min_w_0()
                .child(tabs)
                .child(
                    connections_smoke::track(div(), "launcher", 1, cx)
                        .id("workspace-controls")
                        .occlude()
                        .capture_any_mouse_down(cx.listener(|workspace, _, window, cx| {
                            workspace.remember_focus(window, cx);
                        }))
                        .h_full()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap_1()
                        .px_1()
                        .child(
                            button(
                                "new-tab",
                                "New tab",
                                Icon::default().path(appearance::NEW_TAB),
                            )
                            .on_click(cx.listener(
                                |workspace, _, window, cx| {
                                    workspace.open_default_profile(None, window, cx);
                                },
                            )),
                        )
                        .child(self.quick_launch_menu(cx)),
                )
                .child(
                    div()
                        .id("titlebar-drag-region")
                        .flex_1()
                        .min_w(px(12.))
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(
                    div()
                        .id("split-controls")
                        .occlude()
                        .capture_any_mouse_down(cx.listener(|workspace, _, window, cx| {
                            workspace.remember_focus(window, cx);
                        }))
                        .h_full()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap_1()
                        .px_1()
                        .child(
                            button("profiles", "Settings", Icon::new(IconName::Settings))
                                .dropdown_menu({
                                    let workspace = cx.entity().downgrade();
                                    move |menu, window, cx| {
                                        let Some(view) = workspace.upgrade() else { return menu };
                                        let state = view.read(cx);
                                        let choices = state.launcher_profiles();
                                        let selected = state.startup_profile_id.clone();
                                        let connections = workspace.clone();
                                        let recording = session_log::enabled().unwrap_or(false);
                                        let startup = workspace.clone();
                                        menu.item(PopupMenuItem::new("Connections").on_click(
                                            move |_, window, cx| {
                                                let _ = connections.update(cx, |workspace, cx| {
                                                    workspace.toggle_profiles(window, cx)
                                                });
                                            },
                                        ))
                                        .item(PopupMenuItem::new("SSH broadcast")
                                            .on_click({
                                                let workspace = workspace.clone();
                                                move |_, window, cx| {
                                                    let _ = workspace.update(cx, |workspace, cx| workspace.toggle_broadcast(window, cx));
                                                }
                                            }))
                                        .item(PopupMenuItem::new("Port forwards")
                                            .on_click({
                                                let workspace = workspace.clone();
                                                move |_, window, cx| {
                                                    let _ = workspace.update(cx, |workspace, cx| workspace.toggle_forwards(window, cx));
                                                }
                                            }))
                                        .item(PopupMenuItem::new("Open session logs").on_click({
                                            let workspace = workspace.clone();
                                            move |_, _, cx| {
                                                let result = session_log::directory().and_then(|path| {
                                                    std::fs::create_dir_all(&path)?;
                                                    std::process::Command::new("explorer.exe").arg(path).spawn()?;
                                                    Ok(())
                                                });
                                                if let Err(error) = result {
                                                    let _ = workspace.update(cx, |workspace, cx| {
                                                        workspace.config_status = Some(format!("Could not open session logs: {error}").into());
                                                        cx.notify();
                                                    });
                                                }
                                            }
                                        }))
                                        .item(PopupMenuItem::new("Record new sessions")
                                            .checked(recording)
                                            .on_click({
                                                let workspace = workspace.clone();
                                                move |_, _, cx| {
                                                    if let Err(error) = session_log::set_enabled(!recording) {
                                                        let _ = workspace.update(cx, |workspace, cx| {
                                                            workspace.config_status = Some(format!("Could not change session logging: {error}").into());
                                                            cx.notify();
                                                        });
                                                    }
                                                }
                                            }),
                                        )
                                        .submenu("Terminal theme", window, cx, |mut menu, _, cx| {
                                            use appearance::TerminalTheme;
                                            let selected = *cx.global::<TerminalTheme>();
                                            for theme in TerminalTheme::ALL {
                                                menu = menu.item(
                                                    PopupMenuItem::new(theme.label())
                                                        .checked(theme == selected)
                                                        .on_click(move |_, _, cx| {
                                                            let saved = storage::directory()
                                                                .map_err(Into::into)
                                                                .and_then(|directory| {
                                                                    std::fs::create_dir_all(&directory)?;
                                                                    write_json(&directory.join("terminal-theme.json"), &theme)
                                                                });
                                                            if let Err(error) = saved {
                                                                eprintln!("Could not save terminal theme: {error}");
                                                            }
                                                            appearance::apply_theme(theme, cx);
                                                        }),
                                                );
                                            }
                                            menu
                                        })
                                        .submenu("Terminal font", window, cx, |mut menu, _, cx| {
                                            use terminal_font::{TerminalFont, TerminalTypography};
                                            let current = TerminalTypography::current(cx);
                                            for choice in TerminalFont::ALL {
                                                menu = menu.item(
                                                    PopupMenuItem::new(choice.family())
                                                        .checked(choice == current.choice)
                                                        .on_click(move |_, _, cx| {
                                                            let result = TerminalTypography::measure(
                                                                choice, TerminalTypography::current(cx).font_size, cx,
                                                            )
                                                                .and_then(|typography| {
                                                                    let directory = storage::directory()?;
                                                                    std::fs::create_dir_all(&directory)?;
                                                                    write_json(&directory.join("terminal-font.json"), &choice)?;
                                                                    cx.set_global(typography);
                                                                    Ok(())
                                                                });
                                                            if let Err(error) = result {
                                                                eprintln!("Could not change terminal font: {error}");
                                                            }
                                                        }),
                                                );
                                            }
                                            menu
                                        })
                                        .submenu("Terminal font size", window, cx, |menu, _, cx| {
                                            use terminal_font::{
                                                DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE,
                                                TerminalTypography, set_font_size,
                                            };
                                            let current = TerminalTypography::current(cx).font_size;
                                            let larger = (current + 1).min(MAX_FONT_SIZE);
                                            let smaller = (current - 1).max(MIN_FONT_SIZE);
                                            menu.item(
                                                PopupMenuItem::new(format!("Increase to {larger} px"))
                                                    .disabled(larger == current)
                                                    .on_click(move |_, _, cx| set_font_size(larger, cx)),
                                            )
                                            .item(
                                                PopupMenuItem::new(format!("Decrease to {smaller} px"))
                                                    .disabled(smaller == current)
                                                    .on_click(move |_, _, cx| set_font_size(smaller, cx)),
                                            )
                                            .item(
                                                PopupMenuItem::new("Reset to 14 px")
                                                    .disabled(current == DEFAULT_FONT_SIZE)
                                                    .on_click(|_, _, cx| set_font_size(DEFAULT_FONT_SIZE, cx)),
                                            )
                                        })
                                        .submenu(
                                            "Default profile",
                                            window,
                                            cx,
                                            move |mut menu, _, _| {
                                                let reset = startup.clone();
                                                menu = menu
                                                    .item(
                                                        PopupMenuItem::new(
                                                            "Use configured default",
                                                        )
                                                        .checked(selected.is_none())
                                                        .on_click(move |_, window, cx| {
                                                            let _ = reset.update(
                                                                cx,
                                                                |workspace, cx| {
                                                                    workspace.set_startup_profile(
                                                                        None, window, cx,
                                                                    )
                                                                },
                                                            );
                                                        }),
                                                    )
                                                    .separator();
                                                for (_, profile) in &choices {
                                                    let id = profile.id.clone();
                                                    let selected = selected.as_deref() == Some(&id);
                                                    let target = startup.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(profile.name.clone())
                                                            .icon(appearance::profile_icon(&profile.transport))
                                                            .checked(selected)
                                                            .on_click(move |_, window, cx| {
                                                                let _ = target.update(
                                                                    cx,
                                                                    |workspace, cx| {
                                                                        workspace
                                                                            .set_startup_profile(
                                                                                Some(id.clone()),
                                                                                window,
                                                                                cx,
                                                                            )
                                                                    },
                                                                );
                                                            }),
                                                    );
                                                }
                                                menu.scrollable(true)
                                            },
                                        )
                                    }
                                }),
                        )
                        .child(
                            button(
                                "split-right",
                                "Split right",
                                Icon::new(IconName::PanelRight),
                            )
                            .on_click(cx.listener(
                                |workspace, _, window, cx| {
                                    workspace.open_default_profile(Some(Placement::Right), window, cx);
                                },
                            )),
                        )
                        .child(
                            button("split-down", "Split down", Icon::new(IconName::PanelBottom))
                                .on_click(cx.listener(|workspace, _, window, cx| {
                                    workspace.open_default_profile(Some(Placement::Bottom), window, cx);
                                })),
                        ),
                ),
        )
    }
}

impl Workspace {
    fn step_profile_focus(&self, backward: bool, window: &mut Window, cx: &mut App) {
        if let Some(editor) = self.login_editor.as_ref().filter(|editor| editor.ec2) {
            let mut fields: Vec<_> = [0, 1, 2, 3, 5]
                .into_iter()
                .map(|index| editor.fields[index].focus_handle(cx))
                .collect();
            fields.insert(0, self.profiles_folder_focus.clone());
            fields.push(editor.passphrase.focus_handle(cx));
            fields.push(self.profiles_advanced_focus.clone());
            if editor.advanced && editor.require_known_hosts {
                fields.push(editor.fields[4].focus_handle(cx));
            }
            fields.push(self.profiles_save_focus.clone());
            fields.push(self.profiles_cancel_focus.clone());
            let current = window
                .focused(cx)
                .and_then(|current| fields.iter().position(|field| field == &current));
            let index = match (current, backward) {
                (Some(index), false) => (index + 1) % fields.len(),
                (Some(index), true) => (index + fields.len() - 1) % fields.len(),
                (None, false) => 0,
                (None, true) => fields.len() - 1,
            };
            fields[index].focus(window, cx);
        } else {
            if backward {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if !self.profiles_focus.contains_focused(window, cx) {
                self.profiles_focus.focus(window, cx);
                if !backward {
                    window.focus_next(cx);
                }
            }
        }
    }

    fn edit_login(&mut self, mut editor: LoginEditor, window: &mut Window, cx: &mut Context<Self>) {
        let focus = editor.fields[0].focus_handle(cx);
        editor.folder = editor
            .original_id()
            .and_then(|id| self.saved_logins.folder_for(id))
            .map(str::to_owned);
        self.login_editor = Some(editor);
        self.login_status = None;
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    fn connection_list_label(icon: Icon, label: String) -> impl IntoElement {
        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            .child(icon.small().flex_shrink_0())
            .child(div().min_w_0().truncate().child(label))
    }

    fn connection_row(
        &self,
        profile: &Profile,
        managed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let profile = profile.clone();
        let open = profile.clone();
        let mut row = connections_smoke::track(div(), "connection actions", 1, cx)
            .flex()
            .items_center()
            .gap_1()
            .rounded_md()
            .bg(cx.theme().secondary)
            .child(
                Button::new(SharedString::from(format!("connect-{}", profile.id)))
                    .ghost()
                    .small()
                    .flex_1()
                    .min_w_0()
                    .accessibility_label(profile.name.clone())
                    .child(Self::connection_list_label(
                        appearance::profile_icon(&profile.transport),
                        profile.name.clone(),
                    ))
                    .tooltip("Open in a new tab")
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.toggle_profiles(window, cx);
                        workspace.open_selected_profile(open.clone(), managed, None, window, cx);
                    })),
            );

        if let Transport::Ssh(ssh) = &profile.transport {
            let password = ssh.password_prompt;
            let passphrase = ssh.key_passphrase_store(&profile.id).is_some();
            if managed || password || passphrase {
                let workspace = cx.entity().downgrade();
                row = row.child(
                    Button::new(SharedString::from(format!(
                        "connection-options-{}",
                        profile.id
                    )))
                    .ghost()
                    .small()
                    .flex_none()
                    .icon(Icon::default().path("icons/ellipsis.svg"))
                    .tooltip("Connection actions")
                    .accessibility_label(format!("Actions for {}", profile.name))
                    .dropdown_menu(move |mut menu, window, cx| {
                        if managed {
                            let edit = profile.clone();
                            let target = workspace.clone();
                            menu = menu.item(PopupMenuItem::new("Edit login").on_click(
                                move |_, window, cx| {
                                    let _ = target.update(cx, |workspace, cx| {
                                        let editor =
                                            LoginEditor::new(Some(edit.clone()), window, cx);
                                        workspace.edit_login(editor, window, cx);
                                    });
                                },
                            ));
                            if let Some(view) = workspace.upgrade() {
                                let saved = &view.read(cx).saved_logins;
                                let folders = saved.folders.clone();
                                let current = saved.folder_for(&profile.id).map(str::to_owned);
                                if !folders.is_empty() {
                                    let target = workspace.clone();
                                    let id = profile.id.clone();
                                    menu = menu.submenu(
                                        "Move to folder",
                                        window,
                                        cx,
                                        move |mut menu, _, _| {
                                            let locations = std::iter::once(None)
                                                .chain(folders.iter().cloned().map(Some));
                                            for folder in locations {
                                                let target = target.clone();
                                                let id = id.clone();
                                                let selected = current == folder;
                                                menu = menu.item(
                                                    PopupMenuItem::new(
                                                        folder
                                                            .as_deref()
                                                            .unwrap_or(
                                                                ProfileFolder::Default.label(),
                                                            )
                                                            .to_owned(),
                                                    )
                                                    .checked(selected)
                                                    .disabled(selected)
                                                    .on_click(move |_, _, cx| {
                                                        let _ =
                                                            target.update(cx, |workspace, cx| {
                                                                workspace.login_status = workspace
                                                                    .saved_logins
                                                                    .move_to_folder(
                                                                        &id,
                                                                        folder.as_deref(),
                                                                    )
                                                                    .err()
                                                                    .map(|error| {
                                                                        format!("{error:#}").into()
                                                                    });
                                                                cx.notify();
                                                            });
                                                    }),
                                                );
                                            }
                                            menu
                                        },
                                    );
                                }
                            }
                        }
                        for (enabled, is_password, label, cleared) in [
                            (
                                password,
                                true,
                                "Forget saved password",
                                "Saved SSH password cleared",
                            ),
                            (
                                passphrase,
                                false,
                                "Forget key passphrase",
                                "Saved key passphrase cleared",
                            ),
                        ] {
                            if !enabled {
                                continue;
                            }
                            let target = workspace.clone();
                            let profile = profile.clone();
                            menu =
                                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                    let _ = target.update(cx, |workspace, cx| {
                                    let Transport::Ssh(ssh) = &profile.transport else {
                                        return;
                                    };
                                    let credential = if is_password {
                                        Some(ssh.password_store(&profile.id))
                                    } else {
                                        ssh.key_passphrase_store(&profile.id)
                                    };
                                    if let Some(credential) = credential {
                                        workspace.login_status = Some(match credential.forget() {
                                            Ok(()) => cleared.into(),
                                            Err(error) => format!(
                                                "Could not clear saved credential: {error:#}"
                                            )
                                            .into(),
                                        });
                                        cx.notify();
                                    }
                                });
                                }));
                        }
                        if managed {
                            let remove = profile.clone();
                            let target = workspace.clone();
                            menu =
                                menu.separator()
                                    .item(PopupMenuItem::new("Remove login").on_click(
                                        move |_, window, cx| {
                                            let _ = target.update(cx, |workspace, cx| {
                                                workspace.remove_ssh_login(
                                                    remove.clone(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    ));
                        }
                        menu
                    }),
                );
            }
        }
        row.into_any_element()
    }

    fn edit_connection_folder(
        &mut self,
        original: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Folder name")
                .default_value(original.clone().unwrap_or_default())
        });
        let focus = input.focus_handle(cx);
        self.connection_folder_input = Some(ConnectionFolderEditor { original, input });
        self.login_status = None;
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    fn delete_connection_folder(
        &mut self,
        folder: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("Delete folder \"{folder}\"?");
        let choice = window.prompt(
            PromptLevel::Warning,
            &title,
            Some("Saved connections in this folder will return to their default groups."),
            &["Cancel", "Delete folder"],
            cx,
        );
        cx.spawn(async move |workspace, cx| {
            if matches!(choice.await, Ok(1)) {
                let _ = workspace.update(cx, |workspace, cx| {
                    match workspace.saved_logins.delete_folder(&folder) {
                        Ok(()) => {
                            workspace.collapsed_connection_folders.remove(&folder);
                            workspace.login_status = None;
                        }
                        Err(error) => workspace.login_status = Some(error.to_string().into()),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn connection_folder_eye(&self, name: &str, label: bool, cx: &mut Context<Self>) -> Div {
        let builtin = name == ProfileFolder::Default.label();
        let hidden = if builtin {
            self.hide_empty_default_folder
        } else {
            self.saved_logins.hides_empty_folder(name)
        };
        let action = if hidden {
            format!("Show {name} when empty")
        } else {
            format!("Hide {name} when empty")
        };
        let name = SharedString::from(name.to_owned());
        let folder_name = name.clone();
        let button = Button::new(SharedString::from(format!("empty-visibility-{name}")))
            .xsmall()
            .ghost()
            .icon(Icon::default().path(if hidden {
                "icons/eye-off.svg"
            } else {
                "icons/eye.svg"
            }))
            .when(label, |button| button.label(name))
            .tooltip(action.clone())
            .accessibility_label(action)
            .on_click(cx.listener(move |view, _, _, cx| {
                let saved = if builtin {
                    let saved =
                        view.default_folder_visibility_path
                            .as_deref()
                            .map_or(Ok(()), |path| {
                                if let Some(parent) = path.parent() {
                                    std::fs::create_dir_all(parent)?;
                                }
                                write_json(path, &!hidden)
                            });
                    if saved.is_ok() {
                        view.hide_empty_default_folder = !hidden;
                    }
                    saved
                } else {
                    view.saved_logins
                        .set_hide_empty_folder(folder_name.as_ref(), !hidden)
                };
                match saved {
                    Ok(()) => view.login_status = None,
                    Err(error) => {
                        view.login_status =
                            Some(format!("Could not save folder visibility: {error:#}").into());
                    }
                }
                cx.notify();
            }));
        let container = if builtin {
            connections_smoke::track(div(), "Default visibility", 0, cx)
        } else {
            connections_smoke::track(div(), "custom folder visibility", 0, cx)
        };
        container.child(button)
    }

    fn login_folder_picker(&self, editor: &LoginEditor, cx: &mut Context<Self>) -> Div {
        let default = ProfileFolder::Default.label();
        let selected = editor.folder.clone();
        let folders = self.saved_logins.folders.clone();
        let workspace = cx.entity().downgrade();
        let button = Button::new("login-destination-folder")
            .small()
            .track_focus(&self.profiles_folder_focus)
            .icon(Icon::new(IconName::ChevronDown))
            .label(selected.as_deref().unwrap_or(default).to_owned())
            .accessibility_label("Save login to folder")
            .dropdown_menu(move |mut menu, _, _| {
                for folder in std::iter::once(None).chain(folders.iter().cloned().map(Some)) {
                    let target = workspace.clone();
                    let label = folder.as_deref().unwrap_or(default).to_owned();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(folder == selected)
                            .on_click(move |_, _, cx| {
                                let _ = target.update(cx, |view, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.folder = folder.clone();
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            });
        connections_smoke::track(div(), "save destination", 1, cx)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_sm().child("Save to folder"))
            .child(button)
    }

    #[inline(never)]
    fn profile_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut footer = None;
        let mut drawer = div()
            .id("profile-dialog-content")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .p_3();
        if self.login_editor.is_none() {
            let workspace = cx.entity().downgrade();
            drawer = drawer.child(
                connections_smoke::track(div(), "add connection", 1, cx)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        Button::new("new-connection-folder")
                            .small()
                            .icon(Icon::default().path("icons/folder-plus.svg"))
                            .label("New folder")
                            .disabled(
                                !self.logins_writable || self.connection_folder_input.is_some(),
                            )
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.edit_connection_folder(None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("add-connection")
                            .small()
                            .primary()
                            .icon(Icon::default().path(appearance::NEW_TAB))
                            .label("Add connection")
                            .disabled(!self.logins_writable)
                            .dropdown_menu(move |mut menu, _, _| {
                                for (label, ec2) in
                                    [("Add SSH login", false), ("Add EC2 login", true)]
                                {
                                    let target = workspace.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .icon(appearance::ssh_icon(ec2))
                                            .on_click(move |_, window, cx| {
                                                let _ = target.update(cx, |workspace, cx| {
                                                    let editor = if ec2 {
                                                        LoginEditor::new_ec2(window, cx)
                                                    } else {
                                                        LoginEditor::new(None, window, cx)
                                                    };
                                                    workspace.edit_login(editor, window, cx);
                                                });
                                            }),
                                    );
                                }
                                menu = menu.separator();
                                let target = workspace.clone();
                                menu = menu.item(
                                    PopupMenuItem::new("Import OpenSSH config").on_click(
                                        move |_, window, cx| {
                                            let _ = target.update(cx, |workspace, cx| {
                                                workspace.import_openssh_config(window, cx);
                                            });
                                        },
                                    ),
                                );
                                menu
                            }),
                    ),
            );
            if let Some(editor) = &self.connection_folder_input {
                drawer = drawer.child(
                    connections_smoke::track(div(), "rename", 1, cx)
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&editor.input).small().aria_label("Folder name")),
                        )
                        .child(
                            Button::new("save-connection-folder")
                                .small()
                                .label(if editor.original.is_some() {
                                    "Rename"
                                } else {
                                    "Create"
                                })
                                .on_click(cx.listener(|workspace, _, window, cx| {
                                    let Some(editor) = &workspace.connection_folder_input else {
                                        return;
                                    };
                                    let value = editor.input.read(cx).value();
                                    let name = value.trim();
                                    let original = editor.original.clone();
                                    let reserved = ProfileFolder::ALL
                                        .iter()
                                        .any(|folder| folder.label().eq_ignore_ascii_case(name))
                                        || ["Kubernetes", "Split right", "Split down", "Open tabs"]
                                            .iter()
                                            .any(|label| label.eq_ignore_ascii_case(name));
                                    let result = if reserved {
                                        Err(anyhow::anyhow!(
                                            "Choose a name different from a built-in group"
                                        ))
                                    } else if let Some(original) = &original {
                                        workspace.saved_logins.rename_folder(original, name)
                                    } else {
                                        workspace.saved_logins.create_folder(name)
                                    };
                                    match result {
                                        Ok(()) => {
                                            if let Some(original) = original
                                                && workspace
                                                    .collapsed_connection_folders
                                                    .remove(&original)
                                            {
                                                workspace
                                                    .collapsed_connection_folders
                                                    .insert(name.into());
                                            }
                                            workspace.connection_folder_input = None;
                                            workspace.login_status = None;
                                            workspace.profiles_focus.focus(window, cx);
                                        }
                                        Err(error) => {
                                            workspace.login_status = Some(error.to_string().into())
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("cancel-connection-folder")
                                .small()
                                .ghost()
                                .label("Cancel")
                                .on_click(cx.listener(|workspace, _, window, cx| {
                                    workspace.connection_folder_input = None;
                                    workspace.profiles_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        if let Some(notice) = &self.import_notice {
            drawer = drawer.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().text_sm().child(notice.clone()))
                    .child(
                        Button::new("dismiss-import-notice")
                            .ghost()
                            .icon(Icon::default().path("icons/close.svg"))
                            .tooltip("Dismiss import message")
                            .accessibility_label("Dismiss import message")
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                workspace.clear_import_notice();
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(status) = &self.login_status {
            drawer = drawer.child(div().text_sm().child(status.clone()));
        }
        if let Some(editor) = &self.login_editor {
            drawer = drawer.child(self.login_folder_picker(editor, cx));
            if editor.ec2 {
                drawer = drawer.child(self.ec2_key_form(editor, cx));
            } else {
                for (label, input) in LOGIN_FIELDS.iter().zip(&editor.fields).take(4) {
                    drawer = drawer
                        .child(div().text_xs().child(*label))
                        .child(Input::new(input));
                }
                if !editor.iam {
                    drawer = drawer
                        .child(div().text_xs().child("Password (optional)"))
                        .child(Input::new(&editor.password).aria_label("SSH password"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground)
                            .child("Enter a password to save it in Windows Credential Manager. Leave it blank to keep a saved password or be prompted when connecting."));
                }
                drawer = drawer.child(
                    Button::new("ssh-login-advanced")
                        .track_focus(&self.profiles_advanced_focus)
                        .ghost()
                        .label(if editor.advanced {
                            "Hide advanced settings"
                        } else {
                            "Advanced settings"
                        })
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(editor) = &mut view.login_editor {
                                editor.advanced = !editor.advanced;
                                cx.notify();
                            }
                        })),
                );
                if editor.advanced {
                    drawer = drawer
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Jump host (optional)"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground)
                            .child("Connect through another SSH server. Leave the address blank for a direct connection or to use saved jump profiles."))
                        .children(JUMP_FIELDS.iter().zip(&editor.jump_fields).map(|(label, input)| {
                            div().flex().flex_col().gap_1().child(div().text_xs().child(*label)).child(Input::new(input))
                        }))
                        .child(div().text_xs().child("Jump password (optional)"))
                        .child(Input::new(&editor.jump_password).aria_label("Jump host password"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground)
                            .child("Leave the jump username blank to use your SSH username. An entered password is saved in Windows Credential Manager."));
                    drawer = drawer.child(div().text_xs().text_color(cx.theme().muted_foreground)
                        .child("Leave host verification blank to trust the first host key. To verify it in advance, enter a fingerprint or known_hosts file below."));
                    for (index, (label, input)) in
                        LOGIN_FIELDS.iter().zip(&editor.fields).enumerate().skip(4)
                    {
                        if index != 5 || editor.has_existing_private_key() {
                            drawer = drawer
                                .child(div().text_xs().child(*label))
                                .child(Input::new(input));
                        }
                    }
                    drawer = drawer
                        .child(
                            Checkbox::new("ssh-login-agent")
                                .disabled(editor.iam)
                                .label("Use SSH agent")
                                .checked(editor.agent)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.agent = *checked;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("ssh-login-interactive")
                                .disabled(editor.iam)
                                .label("Keyboard-interactive")
                                .checked(editor.interactive)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.interactive = *checked;
                                    }
                                    cx.notify();
                                })),
                        )
                        .when(editor.agent, |drawer| {
                            drawer.child(
                                Checkbox::new("ssh-login-pageant")
                                    .disabled(editor.iam)
                                    .label("Use Pageant")
                                    .checked(editor.pageant)
                                    .on_click(cx.listener(|view, checked, _, cx| {
                                        if let Some(editor) = &mut view.login_editor {
                                            editor.pageant = *checked;
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(editor.interactive, |drawer| {
                            drawer.child(
                                Checkbox::new("ssh-login-password-first")
                                    .disabled(editor.iam)
                                    .label("Send a password first")
                                    .checked(editor.password_first)
                                    .on_click(cx.listener(|view, checked, _, cx| {
                                        if let Some(editor) = &mut view.login_editor {
                                            editor.password_first = *checked;
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Checkbox::new("ssh-login-agent-forward")
                                .label("Forward local agent")
                                .checked(editor.agent_forward)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.agent_forward = *checked;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("ssh-login-share")
                                .label("Reuse SSH connection")
                                .checked(editor.reuse_session)
                                .on_click(cx.listener(|view, checked, _, cx| {
                                    if let Some(editor) = &mut view.login_editor {
                                        editor.reuse_session = *checked;
                                    }
                                    cx.notify();
                                })),
                        );
                }
            }
            footer = Some(
                connections_smoke::track(div(), "save login", 1, cx)
                    .flex()
                    .flex_none()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("cancel-ssh-login")
                            .track_focus(&self.profiles_cancel_focus)
                            .small()
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.login_editor = None;
                                view.profiles_focus.focus(window, cx);
                                view.login_status = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("save-ssh-login")
                            .track_focus(&self.profiles_save_focus)
                            .small()
                            .primary()
                            .label(if editor.ec2 || editor.iam {
                                "Save EC2 login"
                            } else {
                                "Save SSH login"
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                let Some(editor) = &view.login_editor else {
                                    return;
                                };
                                match editor.save(&mut view.saved_logins, cx) {
                                    Ok(()) => {
                                        let status = if editor.ec2 || editor.iam {
                                            "EC2 login saved"
                                        } else {
                                            "SSH login saved"
                                        };
                                        view.login_editor = None;
                                        view.profiles_focus.focus(window, cx);
                                        view.login_status = Some(status.into());
                                    }
                                    Err(error) => {
                                        view.login_status = Some(format!("{error:#}").into())
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        if self.login_editor.is_none() {
            let connections = self
                .profiles
                .profiles
                .iter()
                .filter(|profile| !matches!(profile.transport, Transport::Local { .. }))
                .map(|profile| (false, profile))
                .chain(
                    self.saved_logins
                        .profiles
                        .iter()
                        .map(|profile| (true, profile)),
                );
            let connections = grouped_profiles(
                connections,
                &self.saved_logins,
                self.hide_empty_default_folder,
            );
            if let Some(probe) = cx.try_global::<connections_smoke::Probe>() {
                probe.record_connections(&connections);
            }
            if connections.is_empty() {
                drawer = drawer.child(
                    div()
                        .py_1()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("No saved connections"),
                );
            }
            let hidden = self
                .hide_empty_default_folder
                .then(|| ProfileFolder::Default.label().to_owned())
                .into_iter()
                .chain(
                    self.saved_logins
                        .folders
                        .iter()
                        .filter(|name| self.saved_logins.hides_empty_folder(name))
                        .cloned(),
                )
                .filter(|hidden| !connections.iter().any(|(name, _)| name == hidden))
                .collect::<Vec<_>>();
            for (folder, rows) in connections {
                let collapsed = self.collapsed_connection_folders.contains(&folder);
                let custom = self.saved_logins.folders.contains(&folder);
                let builtin = folder == ProfileFolder::Default.label();
                let toggle = folder.clone();
                let actions = cx.entity().downgrade();
                let header = if custom {
                    connections_smoke::track(div(), "folder actions", 3, cx)
                } else {
                    div()
                };
                let header = header
                    .flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .bg(cx.theme().muted.opacity(0.55))
                    .child(
                        Button::new(SharedString::from(format!("connection-folder-{folder}")))
                            .small()
                            .ghost()
                            .flex_1()
                            .min_w_0()
                            .accessibility_label(folder.clone())
                            .child(Self::connection_list_label(
                                Icon::default().path(if collapsed {
                                    "icons/folder.svg"
                                } else {
                                    "icons/folder-open.svg"
                                }),
                                folder.clone(),
                            ))
                            .on_click(cx.listener(move |workspace, _, _, cx| {
                                if !workspace.collapsed_connection_folders.remove(&toggle) {
                                    workspace
                                        .collapsed_connection_folders
                                        .insert(toggle.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(rows.len().to_string()),
                    )
                    .when(custom || builtin, |header| {
                        header.child(self.connection_folder_eye(&folder, false, cx))
                    })
                    .when(builtin, |header| header.child(div().size_5()))
                    .when(custom, |header| {
                        header.child(
                            Button::new(SharedString::from(format!(
                                "connection-folder-actions-{folder}"
                            )))
                            .xsmall()
                            .ghost()
                            .icon(Icon::default().path("icons/ellipsis.svg"))
                            .accessibility_label(format!("Actions for {folder}"))
                            .disabled(
                                !self.logins_writable || self.connection_folder_input.is_some(),
                            )
                            .dropdown_menu(move |menu, _, _| {
                                let rename = actions.clone();
                                let delete = actions.clone();
                                let original = folder.clone();
                                let removed = folder.clone();
                                menu.item(PopupMenuItem::new("Rename folder").on_click(
                                    move |_, window, cx| {
                                        let _ = rename.update(cx, |workspace, cx| {
                                            workspace.edit_connection_folder(
                                                Some(original.clone()),
                                                window,
                                                cx,
                                            );
                                        });
                                    },
                                ))
                                .item(
                                    PopupMenuItem::new("Delete folder").on_click(
                                        move |_, window, cx| {
                                            let _ = delete.update(cx, |workspace, cx| {
                                                workspace.delete_connection_folder(
                                                    removed.clone(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    ),
                                )
                            }),
                        )
                    });
                let section =
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(header)
                        .when(!collapsed, |section| {
                            section.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .px_2()
                                    .gap_1()
                                    .when(rows.is_empty(), |body| {
                                        body.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child("No saved connections"),
                                        )
                                    })
                                    .children(rows.into_iter().map(|(managed, profile)| {
                                        self.connection_row(profile, managed, cx)
                                    })),
                            )
                        });
                drawer = drawer.child(section);
            }
            if !hidden.is_empty() {
                drawer = drawer.child(
                    div().flex().items_center().gap_1().flex_wrap().children(
                        hidden
                            .into_iter()
                            .map(|folder| self.connection_folder_eye(&folder, true, cx)),
                    ),
                );
            }
            if self.layout_path.is_some() {
                drawer = drawer.child(
                    Button::new("profile-save-workspace")
                        .small()
                        .ghost()
                        .label("Save workspace layout")
                        .disabled(self.saving)
                        .on_click(cx.listener(|workspace, _, _, cx| workspace.save(cx))),
                );
            }
        }
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .flex_none()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                match &self.login_editor {
                    Some(editor) if editor.ec2 || editor.iam => "EC2 login",
                    Some(_) => "SSH login",
                    None => "Connections",
                },
            ))
            .child(
                Button::new("close-profile-dialog")
                    .ghost()
                    .small()
                    .icon(Icon::default().path("icons/close.svg"))
                    .tooltip_with_action(
                        "Close connections",
                        &DismissProfiles,
                        Some("ProfilesDialog"),
                    )
                    .accessibility_label("Close connections")
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.toggle_profiles(window, cx)
                    })),
            );
        div()
            .id("profile-modal-layer")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("profile-modal-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(black().opacity(0.55))
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.toggle_profiles(window, cx)
                    })),
            )
            .child(
                div()
                    .id("profile-modal")
                    .key_context("ProfilesDialog")
                    .track_focus(&self.profiles_focus)
                    .tab_group()
                    .occlude()
                    .on_action(cx.listener(|workspace, _: &DismissProfiles, window, cx| {
                        workspace.toggle_profiles(window, cx)
                    }))
                    .w(px(if self.login_editor.is_some() {
                        510.
                    } else {
                        420.
                    }))
                    .max_w(relative(0.92))
                    .max_h(relative(0.85))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .rounded_xl()
                    .shadow_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .child(header)
                    .child(drawer)
                    .children(footer),
            )
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_kube_refresh(cx);
        let width = window.viewport_size().width;
        if self.tab_viewport_width.replace(width) != Some(width) {
            self.reveal_active_tab();
        }
        let mut root =
            div()
                .id("workspace")
                .key_context("Workspace")
                .flex()
                .flex_col()
                .size_full()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                    this.open_default_profile(None, window, cx);
                }))
                .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                    this.open_default_profile(Some(Placement::Right), window, cx);
                }))
                .on_action(cx.listener(|this, _: &SplitDown, window, cx| {
                    this.open_default_profile(Some(Placement::Bottom), window, cx);
                }))
                .on_action(cx.listener(|this, _: &ToggleProfiles, window, cx| {
                    this.toggle_profiles(window, cx);
                }))
                .on_action(cx.listener(|this, _: &SaveWorkspace, _, cx| this.save(cx)))
                .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                    this.close_tab(this.active, window, cx)
                }))
                .on_action(cx.listener(|this, _: &ClosePane, window, cx| {
                    this.close_pane(window, cx);
                }))
                .child(self.title_bar(window, cx));
        if let Some(status) = &self.config_status {
            root = root.child(div().px_2().child(status.clone()));
        }
        if let Some(status) = &self.layout_status {
            root = root.child(div().px_2().child(status.clone()));
        }
        let mut body = div()
            .flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        match self.tabs.get(self.active) {
            Some(WorkspaceTab::Terminal(tab)) => {
                body = body.child(div().flex_1().min_w_0().size_full().child(tab.dock.clone()));
            }
            Some(WorkspaceTab::Kubernetes(_)) => {
                body = body.child(self.kubernetes_picker(window, cx));
            }
            None => {}
        }
        root = root.relative().child(if self.forwards_open {
            self.render_forwards(cx)
        } else if self.broadcast_open {
            self.render_broadcast(window, cx)
        } else {
            body.into_any_element()
        });
        if self.profiles_open {
            root = root.child(self.profile_modal(cx));
        }
        root
    }
}

#[path = "../tests/smoke/connections.rs"]
mod connections_smoke;
#[path = "../tests/smoke/workspace.rs"]
mod workspace_smoke;

#[cfg(windows)]
fn attach_parent_console() {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };

    // SAFETY: these calls only read and update this process's console state.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        for std_handle in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            if !GetStdHandle(std_handle).is_null() {
                continue;
            }
            if let Ok(console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                // The handle stays open for the life of the process.
                SetStdHandle(std_handle, console.into_raw_handle());
            }
        }
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

fn main() {
    attach_parent_console();
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let workspace_smoke = std::env::args().any(|arg| arg == "--workspace-smoke");
    let migration = if smoke || workspace_smoke {
        Ok(())
    } else {
        storage::migrate()
    };
    if std::env::args_os().any(|arg| arg == "--check-saved-logins") {
        match migration
            .map_err(Into::into)
            .and_then(|()| SavedLogins::load())
        {
            Ok(logins) => println!("Loaded {} saved SSH profiles", logins.profiles.len()),
            Err(error) => {
                eprintln!("Saved SSH logins: {error:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    let split = std::env::args().any(|arg| arg == "--split");
    let (kubernetes_custom_presets, kubernetes_preset_path) = if smoke || workspace_smoke {
        (Vec::new(), None)
    } else {
        let loaded = preference_path(kubernetes::CUSTOM_PRESETS_PREFERENCE)
            .and_then(|path| read_json(&path).map(|presets| (presets, Some(path))));
        loaded.unwrap_or_else(|error| {
            eprintln!("Could not read custom Kubernetes presets: {error}");
            (Vec::new(), None)
        })
    };
    let kubernetes_view_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("kubernetes-view.json")
            .inspect_err(|error| eprintln!("Kubernetes view settings unavailable: {error}"))
            .ok()
    };
    let kubernetes_view: KubernetesView = kubernetes_view_path
        .as_deref()
        .map(read_json)
        .transpose()
        .unwrap_or_else(|error| {
            eprintln!("Could not read Kubernetes view settings: {error}");
            None
        })
        .unwrap_or_default();
    let kubeconfig_files: Vec<String> = if smoke || workspace_smoke {
        Vec::new()
    } else {
        preference_path(kubernetes::KUBECONFIG_PREFERENCE)
            .and_then(|path| read_json(&path))
            .unwrap_or_else(|error| {
                eprintln!("Could not read kubeconfig file preference: {error}");
                Vec::new()
            })
    };
    let (kubeconfig_files, kubeconfig) = match kubernetes::join_kubeconfigs(&kubeconfig_files) {
        Ok(joined) => (kubeconfig_files, joined),
        Err(error) => {
            eprintln!("Ignoring the saved kubeconfig files: {error:#}");
            (Vec::new(), None)
        }
    };
    let kubectl_executable = (!smoke && !workspace_smoke)
        .then(|| {
            preference_path(kubernetes::EXECUTABLE_PREFERENCE)
                .and_then(|path| read_json(&path))
                .unwrap_or_else(|error| {
                    eprintln!("Could not read kubectl executable preference: {error}");
                    String::new()
                })
        })
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| kubernetes::DEFAULT_EXECUTABLE.into());
    let layout_path = (!smoke && !workspace_smoke)
        .then(|| {
            std::env::args_os()
                .skip_while(|arg| arg != "--workspace")
                .nth(1)
                .map(PathBuf::from)
        })
        .flatten();
    let profiles = Profiles::default();
    let config_status = std::env::args_os().any(|arg| arg == "--profiles").then(|| {
        "The --profiles option was removed. Use Settings > Connections to manage logins.".into()
    });

    let (saved_logins, login_status, logins_writable) = if smoke || workspace_smoke {
        (SavedLogins::default(), None, false)
    } else {
        match migration
            .map_err(Into::into)
            .and_then(|()| SavedLogins::load())
        {
            Ok(logins) => (logins, None, true),
            Err(error) => (
                SavedLogins::default(),
                Some(format!("Saved SSH logins: {error:#}").into()),
                false,
            ),
        }
    };
    let startup_profile_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("startup-profile.json").ok()
    };
    let startup_profile_id = startup_profile_path.as_deref().and_then(|path| {
        read_json(path).unwrap_or_else(|error| {
            eprintln!("Could not load startup profile: {error:#}");
            None
        })
    });
    let recent_profiles_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("recent-profiles.json").ok()
    };
    let recent_profiles = recent_profiles_path
        .as_deref()
        .and_then(|path| read_json(path).ok())
        .unwrap_or_default();
    let default_folder_visibility_path = if smoke || workspace_smoke {
        None
    } else {
        preference_path("hide-empty-default-folder.json").ok()
    };
    let hide_empty_default_folder = default_folder_visibility_path
        .as_deref()
        .is_some_and(load_default_folder_visibility);
    gpui_kit::application()
        .with_assets(appearance::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            sftp_menu::init(cx);
            let terminal_theme = if smoke || workspace_smoke {
                appearance::TerminalTheme::default()
            } else {
                preference_path("terminal-theme.json")
                    .and_then(|path| read_json(&path))
                    .unwrap_or_else(|error| {
                        eprintln!("Could not load terminal theme: {error}");
                        appearance::TerminalTheme::default()
                    })
            };
            appearance::apply_theme(terminal_theme, cx);
            if !smoke && !workspace_smoke {
                terminal_view::commands::load_snippets(cx);
                command_history::init(cx);
            }
            let terminal_font = if smoke || workspace_smoke {
                terminal_font::TerminalFont::default()
            } else {
                preference_path("terminal-font.json")
                    .and_then(|path| read_json(&path))
                    .unwrap_or_else(|error| {
                        eprintln!("Could not load terminal font preference: {error}");
                        terminal_font::TerminalFont::default()
                    })
            };
            let font_size = if smoke || workspace_smoke {
                terminal_font::DEFAULT_FONT_SIZE
            } else {
                preference_path("terminal-font-size.json")
                    .and_then(|path| read_json::<Option<u16>>(&path))
                    .unwrap_or_else(|error| {
                        eprintln!("Could not load terminal font size: {error}");
                        None
                    })
                    .unwrap_or(terminal_font::DEFAULT_FONT_SIZE)
            };
            let typography = terminal_font::TerminalTypography::register_fonts(cx)
                .and_then(|()| {
                    terminal_font::TerminalTypography::measure(terminal_font, font_size, cx)
                })
                .unwrap_or_else(|error| {
                    eprintln!("Could not initialize terminal fonts: {error}");
                    terminal_font::TerminalTypography::default()
                });
            cx.set_global(typography);
            cx.bind_keys([
                KeyBinding::new("ctrl-enter", RunKubernetesCommand, Some("KubernetesTab")),
                KeyBinding::new("tab", NoAction, Some("Terminal")),
                KeyBinding::new("shift-tab", NoAction, Some("Terminal")),
                KeyBinding::new("ctrl-shift-c", CopySelection, Some("Terminal")),
                KeyBinding::new("ctrl-shift-v", Paste, Some("Terminal")),
                KeyBinding::new("ctrl-=", IncreaseTerminalFontSize, Some("Terminal")),
                KeyBinding::new("ctrl-+", IncreaseTerminalFontSize, Some("Terminal")),
                KeyBinding::new("ctrl--", DecreaseTerminalFontSize, Some("Terminal")),
                KeyBinding::new("ctrl-0", ResetTerminalFontSize, Some("Terminal")),
                KeyBinding::new("ctrl-f", Find, Some("Terminal")),
                KeyBinding::new("ctrl-shift-f", Find, Some("Terminal")),
                KeyBinding::new("escape", DismissSearch, Some("TerminalSearch")),
                KeyBinding::new("escape", DismissProfiles, Some("ProfilesDialog")),
                KeyBinding::new("ctrl-shift-q", Quit, None),
                KeyBinding::new("ctrl-shift-t", NewTab, Some("Workspace")),
                KeyBinding::new("ctrl-shift-d", SplitRight, Some("Workspace")),
                KeyBinding::new("ctrl-alt-shift-d", SplitDown, Some("Workspace")),
                KeyBinding::new("ctrl-shift-p", ToggleProfiles, Some("Workspace")),
                KeyBinding::new("ctrl-shift-s", SaveWorkspace, Some("Workspace")),
                KeyBinding::new("ctrl-shift-w", CloseTab, Some("Workspace")),
                KeyBinding::new("ctrl-alt-shift-w", ClosePane, Some("Workspace")),
            ]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            if smoke || workspace_smoke {
                let timeout = cx
                    .background_executor()
                    .timer(std::time::Duration::from_secs(if workspace_smoke {
                        // The full desktop fixture waits for paints on throttled Windows runners.
                        60
                    } else {
                        12
                    }));
                cx.spawn(async move |cx| {
                    timeout.await;
                    eprintln!("GPUI smoke check timed out");
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Relay".into()),
                    ..TitleBar::title_bar_options()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1070.), px(700.)),
                    cx,
                ))),
                window_min_size: Some(size(px(490.), px(300.))),
                ..TitleBar::window_options()
            };
            // Kit wraps the workspace in gpui-base's Root, shared by the components.
            gpui_kit::open_window(options, cx, move |window, cx| {
                #[cfg(windows)]
                if smoke || workspace_smoke {
                    match window.gpu_specs() {
                        Some(gpu) => println!(
                            "GPUI Direct3D 11 adapter: {} (software emulation: {})",
                            gpu.device_name, gpu.is_software_emulated,
                        ),
                        None => println!("GPUI did not report Direct3D 11 adapter information"),
                    }
                }
                #[cfg(windows)]
                if let Err(error) = explorer_drop::install(window, cx) {
                    eprintln!("Could not register native Explorer drops: {error:#}");
                }
                let mut startup_profiles = profiles.clone();
                startup_profiles
                    .profiles
                    .extend(saved_logins.profiles.iter().cloned());
                startup_profiles
                    .profiles
                    .extend(quick_shells().iter().cloned());
                for panel_name in [terminal_view::PANEL_NAME, "TabbyTerminal"] {
                    let startup_profiles = startup_profiles.clone();
                    let kubectl_executable = kubectl_executable.clone();
                    let kubeconfig = kubeconfig.clone();
                    register_panel(cx, panel_name, move |context, window, cx| {
                        let mut profile = match context.info() {
                            PanelInfo::Panel(value) => value.as_str().and_then(|id| {
                                startup_profiles
                                    .profiles
                                    .iter()
                                    .find(|p| p.id == id)
                                    .cloned()
                                    .or_else(|| {
                                        kubernetes::saved_profile(
                                            id,
                                            &kubectl_executable,
                                            kubeconfig.as_deref(),
                                        )
                                    })
                            }),
                            _ => None,
                        }
                        .unwrap_or_else(|| Profiles::default().default_profile().clone());
                        profile.resolve_route(startup_profiles.profiles.iter());
                        panel_handle(cx.new(|cx| TerminalView::new(profile, false, window, cx)))
                    });
                }
                let workspace = cx.new(|cx| Workspace {
                    broadcast: None,
                    broadcast_open: false,
                    forwards: None,
                    forwards_open: false,
                    kubectl_executable: kubectl_executable.clone(),
                    kubeconfig_files: kubeconfig_files.clone(),
                    kubeconfig: kubeconfig.clone(),
                    kubernetes_selected: HashSet::new(),
                    kubernetes_input: None,
                    kubernetes_explorer: None,
                    kubernetes_explorer_open: false,
                    kube_logs: None,
                    kubernetes_invalid: false,
                    kubernetes_suggestion: None,
                    _kubernetes_command_keys: None,
                    kubernetes_filter: None,
                    kubernetes_sidebar_width: px(260.),
                    kubernetes_view,
                    kube_refresh: None,
                    kubernetes_view_path: kubernetes_view_path.clone(),
                    kubernetes_column_widths: HashMap::new(),
                    kubernetes_column_bounds: Rc::default(),
                    kubernetes_custom_presets: kubernetes_custom_presets.clone(),
                    kubernetes_preset_path: kubernetes_preset_path.clone(),
                    kubernetes_run: None,
                    kubernetes_task: None,
                    kubernetes_history: Vec::new(),
                    kubernetes_contexts: None,
                    kubernetes_load: None,
                    kubernetes_focus: cx.focus_handle(),
                    tabs: Vec::new(),
                    active: 0,
                    tab_scroll: ScrollHandle::new(),
                    tab_viewport_width: None,
                    profiles,
                    startup_profile_id,
                    startup_profile_path,
                    recent_profiles,
                    recent_profiles_path,
                    config_status,
                    profiles_open: false,
                    hide_empty_default_folder,
                    default_folder_visibility_path,
                    collapsed_connection_folders: HashSet::new(),
                    connection_folder_input: None,
                    profiles_focus: cx.focus_handle(),
                    _profiles_keys: None,
                    profiles_advanced_focus: cx.focus_handle().tab_stop(true),
                    profiles_folder_focus: cx.focus_handle().tab_stop(true),
                    profiles_save_focus: cx.focus_handle().tab_stop(true),
                    profiles_cancel_focus: cx.focus_handle().tab_stop(true),
                    saved_logins,
                    login_editor: None,
                    login_status,
                    import_notice: None,
                    import_generation: 0,
                    _import_notice_timer: None,
                    logins_writable,
                    layout_path: layout_path.clone(),
                    layout_status: None,
                    saving: false,
                });
                workspace.update(cx, |workspace, cx| {
                    let restored = layout_path.as_ref().filter(|_| !split).is_some_and(|path| {
                        let result = std::fs::read(path).map_err(Into::into).and_then(|bytes| {
                            let saved =
                                serde_json::from_slice::<SavedWorkspace>(&bytes).or_else(|_| {
                                    serde_json::from_slice::<DockAreaState>(&bytes).map(|legacy| {
                                        legacy_workspace(
                                            legacy,
                                            &workspace.profiles.default_profile().id,
                                        )
                                    })
                                })?;
                            workspace.restore(saved, window, cx)
                        });
                        match result {
                            Ok(()) => true,
                            Err(error) => {
                                if !error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                                    error.kind() == std::io::ErrorKind::NotFound
                                }) {
                                    workspace.layout_status =
                                        Some(format!("Workspace: {error:#}").into());
                                }
                                false
                            }
                        }
                    });
                    if !restored {
                        let profile = workspace.default_launch_profile();
                        workspace.new_tab(profile.clone(), smoke, window, cx);
                        if split && !smoke && !workspace_smoke {
                            workspace.open(profile, Some(Placement::Right), window, cx);
                        }
                    }
                });
                if workspace_smoke {
                    workspace_smoke::run(workspace.clone(), window);
                }
                workspace
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
