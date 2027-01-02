#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod app;
mod connections;
mod forwarding;
mod kubernetes;
mod settings;
pub mod sftp;
mod ssh;
mod terminal;
pub mod terminal_core;
mod themes;
mod ui;
mod workspace;

use connections::launcher;
use connections::profiles;
use connections::saved as saved_logins;
use forwarding as forwards;
use kubernetes::dashboard as kubernetes_dashboard;
use kubernetes::logs as kube_logs;
use kubernetes::refresh as kube_refresh;
use kubernetes::resources as resource_explorer;
use settings::preferences;
use settings::storage;
use sftp::browser as sftp_browser;
#[cfg(windows)]
use sftp::explorer_drop;
pub use sftp::menu as sftp_menu;
use ssh::broadcast;
use ssh::credentials;
#[cfg(windows)]
use ssh::ec2_key_picker;
use ssh::openssh_import;
use terminal::command_history;
use terminal::font as terminal_font;
use terminal::grid as terminal_element;
use terminal::session_log;
use terminal::view as terminal_view;
use themes as appearance;
use workspace::panes;

use gpui_kit::base::Placement;
use gpui_kit::component::{
    self as gpui_component, ActiveTheme, Disableable, Icon, IconName, Sizable, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    dock::{
        DockArea, DockAreaState, DockLayout, DockPlacement, DockSkin, InsertTarget, PaneRef,
        PanelId, PanelInfo, PanelState, panel_handle, register_panel,
    },
    input::{InputEvent, InputState, Textarea, TextareaState},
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
        OpenCommandLibrary,
        OpenQuickSwitcher,
        CopySelection,
        Paste,
        IncreaseTerminalFontSize,
        DecreaseTerminalFontSize,
        ResetTerminalFontSize,
        Find,
        DismissSearch,
        Quit,
        NewTab,
        NextWorkspaceTab,
        PreviousWorkspaceTab,
        DismissWorkspaceTool,
        ToggleSftp,
        DismissSftp,
        FocusKubernetesCommand,
        FocusWorkspaceLauncher,
        FocusWorkspaceContent,
        ReadTerminalOutput,
        DismissTerminalOutput,
        DismissKubernetesPanel,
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

use connections::{
    ConnectionFolderEditor, ProfileFolder, ProfileGroups, grouped_profiles,
    load_default_folder_visibility,
};
use kubernetes_dashboard::{
    KubernetesColumnDrag, KubernetesResultLayout, KubernetesRun, KubernetesRunRow,
    KubernetesSidebarDrag, KubernetesView, MIN_KUBERNETES_COLUMN_WIDTH,
};
use launcher::quick_shells;
#[cfg(test)]
use panes::{SavedWorkspace, legacy_workspace};
use panes::{WorkspaceTab, terminal_target};
use preferences::{preference_path, read_json, write_json};
use workspace::Workspace;

#[cfg(test)]
#[path = "../../tests/unit/workspace.rs"]
mod workspace_tests;

#[path = "../../tests/smoke/connections.rs"]
mod connections_smoke;
#[path = "../../tests/smoke/dropdown.rs"]
mod dropdown_smoke;
#[path = "../../tests/smoke/panel_layout.rs"]
mod panel_layout;
#[path = "../../tests/smoke/settings_sidebar.rs"]
mod settings_sidebar_smoke;
#[path = "../../tests/smoke/workspace.rs"]
mod workspace_smoke;

#[cfg(all(test, windows))]
#[path = "../../tests/smoke/mixed_workload.rs"]
mod mixed_workload;

fn main() {
    app::run();
}
