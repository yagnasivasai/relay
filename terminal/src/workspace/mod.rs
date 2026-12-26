//! Root workspace state and view composition.

use crate::*;

pub(crate) struct Workspace {
    pub(crate) broadcast: Option<broadcast::Broadcast>,
    pub(crate) forwards: Option<forwards::Manager>,
    pub(crate) kube_forwards: Option<forwards::Manager>,
    pub(crate) tool_returns: HashMap<EntityId, EntityId>,
    pub(crate) kubectl_executable: String,
    pub(crate) kubeconfig_files: Vec<String>,
    pub(crate) kubeconfig: Option<String>,
    pub(crate) kubernetes_selected: HashSet<String>,
    pub(crate) kubernetes_input: Option<Entity<InputState>>,
    pub(crate) kubernetes_explorer: Option<resource_explorer::Explorer>,
    pub(crate) kubernetes_explorer_open: bool,
    pub(crate) kube_logs: Option<kube_logs::LiveLogs>,
    pub(crate) kubernetes_invalid: bool,
    pub(crate) kubernetes_suggestion: Option<String>,
    pub(crate) _kubernetes_command_keys: Option<Subscription>,
    pub(crate) kubernetes_filter: Option<Entity<InputState>>,
    pub(crate) kubernetes_sidebar_width: Pixels,
    pub(crate) kubernetes_view: KubernetesView,
    pub(crate) kube_refresh: Option<kube_refresh::Refresh>,
    pub(crate) kubernetes_view_path: Option<PathBuf>,
    pub(crate) kubernetes_column_widths: HashMap<String, Pixels>,
    pub(crate) kubernetes_column_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    pub(crate) kubernetes_custom_presets: Vec<kubernetes::CustomPreset>,
    pub(crate) kubernetes_preset_path: Option<PathBuf>,
    pub(crate) kubernetes_run: Option<KubernetesRun>,
    pub(crate) kubernetes_collapsed_contexts: HashSet<String>,
    pub(crate) kubernetes_task: Option<Task<()>>,
    pub(crate) kubernetes_history: Vec<KubernetesRun>,
    pub(crate) kubernetes_contexts: Option<anyhow::Result<Vec<String>>>,
    pub(crate) kubernetes_load: Option<Task<()>>,
    pub(crate) kubernetes_focus: FocusHandle,
    pub(crate) tabs: Vec<WorkspaceTab>,
    pub(crate) active: usize,
    pub(crate) tab_scroll: ScrollHandle,
    pub(crate) tab_hover: chrome::TabHover,
    pub(crate) tab_reorder: Option<chrome::TabReorder>,
    pub(crate) new_tab_ripple: Option<Instant>,
    pub(crate) tab_viewport_width: Option<Pixels>,
    pub(crate) profiles: Profiles,
    pub(crate) startup_profile_id: Option<String>,
    pub(crate) startup_profile_path: Option<PathBuf>,
    pub(crate) recent_profiles: Vec<String>,
    pub(crate) recent_profiles_path: Option<PathBuf>,
    pub(crate) saved_logins: SavedLogins,
    pub(crate) login_editor: Option<LoginEditor>,
    pub(crate) login_status: Option<SharedString>,
    pub(crate) import_notice: Option<SharedString>,
    pub(crate) import_generation: u64,
    pub(crate) _import_notice_timer: Option<Task<()>>,
    pub(crate) logins_writable: bool,
    pub(crate) profiles_open: bool,
    pub(crate) connection_drawer_width: Option<Pixels>,
    pub(crate) connection_list_width: Pixels,
    pub(crate) settings_sidebar_width: Pixels,
    pub(crate) settings_sidebar_width_path: Option<std::path::PathBuf>,
    pub(crate) connection_search: Entity<InputState>,
    pub(crate) selected_connection: Option<(bool, String)>,
    pub(crate) connection_details_open: bool,
    pub(crate) connection_selection_task: Option<Task<()>>,
    pub(crate) hidden_connection_folders_open: bool,
    pub(crate) hide_empty_default_folder: bool,
    pub(crate) default_folder_visibility_path: Option<PathBuf>,
    pub(crate) collapsed_connection_folders: HashSet<String>,
    pub(crate) connection_folder_input: Option<ConnectionFolderEditor>,
    pub(crate) profiles_focus: FocusHandle,
    pub(crate) launcher_focus: FocusHandle,
    pub(crate) _profiles_keys: Option<Subscription>,
    pub(crate) profiles_advanced_focus: FocusHandle,
    pub(crate) profiles_folder_focus: FocusHandle,
    pub(crate) profiles_save_focus: FocusHandle,
    pub(crate) profiles_cancel_focus: FocusHandle,
    pub(crate) config_status: Option<SharedString>,
    pub(crate) layout_path: Option<PathBuf>,
    pub(crate) layout_status: Option<SharedString>,
    pub(crate) saving: bool,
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
                .capture_key_down(|event, window, cx| {
                    // Cancel before the focused terminal can forward Esc to its shell.
                    if event.keystroke.key == "escape" && cx.stop_active_drag(window) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                })
                .on_drag_move(cx.listener(
                    |view, event: &DragMoveEvent<connections::ConnectionDividerDrag>, _, cx| {
                        let drag = event.drag(cx);
                        drag.resize(view, event.event.position.x - drag.start_x.get());
                        cx.notify();
                    },
                ))
                .on_drop(
                    cx.listener(|view, drag: &connections::ConnectionDividerDrag, _, _| {
                        drag.save_width(view);
                    }),
                )
                .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                    this.open_default_profile(None, window, cx);
                }))
                .on_action(cx.listener(|this, _: &FocusWorkspaceLauncher, window, cx| {
                    this.remember_focus(window, cx);
                    this.launcher_focus.focus(window, cx);
                }))
                .on_action(cx.listener(|this, _: &FocusWorkspaceContent, window, cx| {
                    this.focus_active(window, cx);
                }))
                .on_action(cx.listener(|this, _: &NextWorkspaceTab, window, cx| {
                    if this.tabs.len() > 1 {
                        this.select_tab((this.active + 1) % this.tabs.len(), window, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &PreviousWorkspaceTab, window, cx| {
                    if this.tabs.len() > 1 {
                        this.select_tab(
                            (this.active + this.tabs.len() - 1) % this.tabs.len(),
                            window,
                            cx,
                        );
                    }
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
            root = root.child(div().px(ui::space::SM).child(status.clone()));
        }
        if let Some(status) = &self.layout_status {
            root = root.child(div().px(ui::space::SM).child(status.clone()));
        }
        let mut body = div()
            .flex()
            .size_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden();
        match self.tabs.get(self.active) {
            Some(WorkspaceTab::Terminal(tab)) => {
                body = body.child(div().flex_1().min_w_0().size_full().child(tab.dock.clone()));
            }
            Some(WorkspaceTab::Kubernetes(_)) => {
                body = body.child(self.kubernetes_picker(window, cx));
            }
            Some(WorkspaceTab::Settings(tab)) => {
                body = body.child(self.render_settings(tab, window, cx));
            }
            Some(tool @ (WorkspaceTab::Broadcast(_) | WorkspaceTab::Forwards(..))) => {
                let forwarding = matches!(tool, WorkspaceTab::Forwards(..));
                let panel = match tool {
                    WorkspaceTab::Forwards(_, kube) => self.render_forwards(*kube, cx),
                    _ => self.render_broadcast(window, cx),
                };
                body = body.child(crate::ui::fade_in(
                    div()
                        .id("workspace-tool")
                        .key_context("WorkspaceTool")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .on_action(cx.listener(
                            |workspace, _: &DismissWorkspaceTool, window, cx| {
                                // Esc closes the tool tab and returns to the tab it came from.
                                workspace.close_tab(workspace.active, window, cx);
                            },
                        ))
                        .child(panel),
                    if forwarding {
                        "forwards-enter"
                    } else {
                        "broadcast-enter"
                    },
                    cx,
                ));
            }
            None => {}
        }
        root = root.relative().child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(body)
                .when(
                    self.profiles_open && !self.settings_connections_visible(cx),
                    |row| row.child(self.connection_drawer(window, cx)),
                ),
        );
        root
    }
}

pub(crate) mod chrome;
pub(crate) mod panes;
