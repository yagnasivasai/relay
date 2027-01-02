//! Terminal pane targeting, tab lifecycle, and persisted workspace layouts.

use crate::*;

pub(crate) enum WorkspaceTab {
    Terminal(Box<TerminalTab>),
    Kubernetes(EntityId),
    /// SSH broadcast, identified by its command input.
    Broadcast(EntityId),
    /// Port forwards, identified by its destination input.
    Forwards(EntityId, bool),
    Settings(Entity<settings::tab::SettingsTab>),
}

impl WorkspaceTab {
    pub(crate) fn id(&self) -> EntityId {
        match self {
            Self::Terminal(tab) => tab.dock.entity_id(),
            Self::Kubernetes(id) | Self::Broadcast(id) | Self::Forwards(id, _) => *id,
            Self::Settings(tab) => tab.entity_id(),
        }
    }

    pub(crate) fn title(&self) -> &str {
        match self {
            Self::Terminal(tab) => tab
                .organization
                .title
                .as_deref()
                .unwrap_or(&tab.profile.name),
            Self::Kubernetes(_) => "Kubernetes",
            Self::Broadcast(_) => "SSH broadcast",
            Self::Forwards(_, kube) => forwards::title(*kube),
            Self::Settings(_) => "Settings",
        }
    }

    pub(crate) fn terminal(&self) -> Option<&TerminalTab> {
        match self {
            Self::Terminal(tab) => Some(tab),
            _ => None,
        }
    }

    pub(crate) fn is_pinned(&self) -> bool {
        self.terminal().is_some_and(|tab| tab.organization.pinned)
    }
}

pub(crate) struct TerminalTab {
    pub(crate) dock: Entity<DockArea>,
    pub(crate) profile: Profile,
    pub(crate) last_focus: Option<FocusHandle>,
    pub(super) organization: TabOrganization,
}

impl TerminalTab {
    pub(crate) fn target_view(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<(Entity<TerminalView>, FocusHandle)> {
        let dock = self.dock.read(cx);
        let (_, id, focus) = terminal_target(dock, window, cx, self.last_focus.as_ref())?;
        let view = dock.panel(id)?.view().downcast::<TerminalView>().ok()?;
        Some((view, focus))
    }

    pub(super) fn ssh_state(&self, cx: &App) -> Option<terminal_view::SshTabState> {
        let dock = self.dock.read(cx);
        dock.layout(DockPlacement::Center)?
            .panels()
            .filter_map(|id| dock.panel(id)?.view().downcast::<TerminalView>().ok())
            .filter_map(|pane| pane.read(cx).ssh_tab_state())
            .max()
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct TabOrganization {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) title: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedWorkspace {
    pub(crate) active: usize,
    pub(crate) tabs: Vec<SavedTab>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedTab {
    pub(crate) profile: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dock: Option<DockAreaState>,
    #[serde(flatten)]
    organization: TabOrganization,
}

const KUBERNETES_TAB_PROFILE: &str = "builtin-kubernetes-dashboard";

fn new_dock(window: &mut Window, cx: &mut App) -> Entity<DockArea> {
    let (dock, skin) = DockSkin::dock_area("relay-splits", Some(1), window, cx);
    skin.set_split_divider_line_visible(true, cx);
    dock.update(cx, |dock, cx| dock.set_locked(true, window, cx));
    dock
}

pub(crate) fn terminal_target(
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
                if panel_contains_focus(panel.as_ref(), &handle, window, cx) {
                    focused = Some((node.id(), id, handle));
                } else if remembered == Some(&handle) {
                    previous = Some((node.id(), id, handle));
                } else if first.is_none() {
                    first = Some((node.id(), id, handle));
                }
            }
        });
    focused.or(previous).or(first)
}

fn panel_contains_focus(
    panel: &dyn gpui_kit::component::dock::BasePanelView,
    terminal_focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> bool {
    terminal_focus.contains_focused(window, cx)
        || panel
            .view()
            .downcast::<TerminalView>()
            .is_ok_and(|view| view.read(cx).contains_pane_focus(window, cx))
}

pub(crate) fn legacy_workspace(mut dock: DockAreaState, default: &str) -> SavedWorkspace {
    pub(crate) fn profile(state: &PanelState) -> Option<&str> {
        match &state.info {
            PanelInfo::Panel(value) => terminal_view::local_directory::panel_profile(value),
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
        // Clone only the empty layout shell, never the other tabs' panel trees.
        let panels = std::mem::take(&mut dock.center.children);
        dock.center.info = PanelInfo::tabs(0);
        let tabs = panels
            .into_iter()
            .map(|panel| {
                let profile = profile(&panel).unwrap_or(default).to_owned();
                let mut layout = dock.clone();
                layout.center.children.push(panel);
                SavedTab {
                    profile,
                    dock: Some(layout),
                    organization: TabOrganization::default(),
                }
            })
            .collect();
        SavedWorkspace {
            active: active_index,
            tabs,
        }
    } else {
        let key = profile(&dock.center).unwrap_or(default).to_owned();
        split_legacy_groups(&mut dock.center);
        SavedWorkspace {
            active: 0,
            tabs: vec![SavedTab {
                profile: key,
                dock: Some(dock),
                organization: TabOrganization::default(),
            }],
        }
    }
}

// Only tabs crossed by the dragged tab shift by one position.
fn active_after_move(active: usize, source: usize, destination: usize) -> usize {
    if active == source {
        destination
    } else if source < active && active <= destination {
        active - 1
    } else if destination <= active && active < source {
        active + 1
    } else {
        active
    }
}

impl Workspace {
    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(path) = self.layout_path.clone() else {
            return;
        };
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

    pub(crate) fn snapshot_for_restart(&self, cx: &mut App) -> SavedWorkspace {
        // Bound the automatic workspace's output even when many panes are open.
        cx.set_global(terminal_view::ScrollbackCapture(Cell::new(4 * 1024 * 1024)));
        let snapshot = self.snapshot(cx);
        cx.remove_global::<terminal_view::ScrollbackCapture>();
        snapshot
    }

    pub(crate) fn snapshot(&self, cx: &App) -> SavedWorkspace {
        let mut tabs = Vec::with_capacity(self.tabs.len());
        let mut before_active = 0;
        for (index, tab) in self.tabs.iter().enumerate() {
            let saved = match tab {
                WorkspaceTab::Terminal(tab) => SavedTab {
                    profile: tab.profile.id.clone(),
                    dock: Some(tab.dock.read(cx).dump(cx)),
                    organization: tab.organization.clone(),
                },
                WorkspaceTab::Kubernetes(_) => SavedTab {
                    profile: KUBERNETES_TAB_PROFILE.into(),
                    dock: None,
                    organization: TabOrganization::default(),
                },
                WorkspaceTab::Broadcast(_)
                | WorkspaceTab::Forwards(..)
                | WorkspaceTab::Settings(_) => continue,
            };
            if index < self.active {
                before_active += 1;
            }
            tabs.push(saved);
        }
        SavedWorkspace {
            active: before_active.min(tabs.len().saturating_sub(1)),
            tabs,
        }
    }

    pub(crate) fn restore_file(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Result<bool> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let saved = serde_json::from_slice::<SavedWorkspace>(&bytes).or_else(|_| {
            serde_json::from_slice::<DockAreaState>(&bytes)
                .map(|dock| legacy_workspace(dock, &self.profiles.default_profile().id))
        })?;
        // Closing every terminal deliberately leaves no previous tabs to reopen.
        if saved.tabs.is_empty() {
            return Ok(false);
        }
        self.restore(saved, window, cx)?;
        Ok(true)
    }

    pub(crate) fn restore(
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
            let profile = connection_profiles(&self.profiles, &self.saved_logins)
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
                organization: TabOrganization {
                    title: tab.organization.title.as_deref().and_then(clean_tab_title),
                    ..tab.organization
                },
            })));
        }
        let active = tabs
            .get(saved.active.min(tabs.len().saturating_sub(1)))
            .map(WorkspaceTab::id);
        tabs.sort_by_key(|tab| !tab.is_pinned());
        self.active = active
            .and_then(|id| tabs.iter().position(|tab| tab.id() == id))
            .unwrap_or(0);
        self.tabs = tabs;
        self.tool_returns.clear();
        self.reveal_active_tab();
        self.focus_active(window, cx);
        if has_kubernetes {
            self.load_kubernetes_contexts(cx);
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn remember_focus(&mut self, window: &Window, cx: &App) {
        if let Some(WorkspaceTab::Terminal(tab)) = self.tabs.get_mut(self.active)
            && let dock = tab.dock.read(cx)
            && let Some((_, id, focus)) = terminal_target(dock, window, cx, None)
            && let Some(panel) = dock.panel(id)
            && panel_contains_focus(panel.as_ref(), &focus, window, cx)
        {
            tab.last_focus = Some(focus);
        }
    }

    pub(crate) fn focus_active(&self, window: &mut Window, cx: &mut App) {
        let focus = match self.tabs.get(self.active) {
            Some(WorkspaceTab::Kubernetes(_)) => Some(self.kubernetes_focus.clone()),
            Some(WorkspaceTab::Settings(tab)) => Some(tab.read(cx).focus.clone()),
            Some(WorkspaceTab::Broadcast(_)) => {
                self.broadcast.as_ref().map(|panel| panel.focus_handle(cx))
            }
            Some(WorkspaceTab::Forwards(_, kube)) => self
                .forward_manager(*kube)
                .map(|manager| manager.focus_handle(cx)),
            Some(WorkspaceTab::Terminal(tab)) => tab.last_focus.clone().or_else(|| {
                terminal_target(tab.dock.read(cx), window, cx, None).map(|(_, _, focus)| focus)
            }),
            None => Some(self.launcher_focus.clone()),
        };
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    }

    pub(crate) fn reveal_active_tab(&self) {
        if self.tabs.get(self.active).is_some() {
            let (scroll, index) = self.tab_scroll_slot(self.active);
            scroll.scroll_to_item(index);
        } else {
            self.tab_scroll.set_offset(point(px(0.), px(0.)));
            self.pinned_tab_scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    pub(super) fn pinned_tab_count(&self) -> usize {
        self.tabs.iter().take_while(|tab| tab.is_pinned()).count()
    }

    pub(super) fn tab_scroll_slot(&self, index: usize) -> (&ScrollHandle, usize) {
        let pinned = self.pinned_tab_count();
        if index < pinned {
            (&self.pinned_tab_scroll, index)
        } else {
            (&self.tab_scroll, index - pinned)
        }
    }

    pub(crate) fn close_active_health(&self, cx: &mut App) {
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

    pub(super) fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tabs.len();
        if count > 1 {
            let step = if forward { 1 } else { count - 1 };
            self.select_tab((self.active + step) % count, window, cx);
        }
    }

    pub(crate) fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn append_tab(&mut self, tab: WorkspaceTab, cx: &App) {
        self.tabs.push(tab);
        self.new_tab_ripple = appearance::TabAnimation::motion_allowed(cx).then(Instant::now);
    }

    pub(crate) fn append_and_select_tab(
        &mut self,
        tab: WorkspaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.append_tab(tab, cx);
        self.select_tab(self.tabs.len() - 1, window, cx);
    }

    /// Adds a broadcast or forwarding tab next to the others and switches to it.
    pub(crate) fn open_tool_tab(
        &mut self,
        tab: WorkspaceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(current) = self.tabs.get(self.active) {
            self.tool_returns.insert(tab.id(), current.id());
        }
        self.append_and_select_tab(tab, window, cx);
    }

    pub(crate) fn move_tab(
        &mut self,
        source: EntityId,
        destination: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.tabs.iter().position(|tab| tab.id() == source) else {
            return;
        };
        if source == destination
            || self
                .tabs
                .get(destination)
                .is_none_or(|tab| tab.is_pinned() != self.tabs[source].is_pinned())
        {
            return;
        }
        self.animate_tab_reorder(source, destination, cx);
        self.relocate_tab(source, destination);
        self.reveal_active_tab();
        cx.notify();
    }

    fn relocate_tab(&mut self, source: usize, destination: usize) {
        let tab = self.tabs.remove(source);
        self.tabs.insert(destination, tab);
        self.active = active_after_move(self.active, source, destination);
    }

    pub(crate) fn toggle_tab_pin(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let boundary = self.pinned_tab_count();
        let Some(index) = self.tabs.iter().position(|tab| tab.id() == id) else {
            return;
        };
        let WorkspaceTab::Terminal(tab) = &mut self.tabs[index] else {
            return;
        };
        let destination = boundary - usize::from(tab.organization.pinned);
        tab.organization.pinned = !tab.organization.pinned;
        self.tab_reorder = None;
        self.relocate_tab(index, destination);
        self.reveal_active_tab();
        if !self.tabs[self.active].is_pinned() && self.tabs[destination].is_pinned() {
            self.pinned_tab_scroll.scroll_to_item(destination);
        }
        cx.notify();
    }

    pub(crate) fn set_tab_title(&mut self, id: EntityId, title: &str, cx: &mut Context<Self>) {
        if let Some(WorkspaceTab::Terminal(tab)) = self.tabs.iter_mut().find(|tab| tab.id() == id) {
            tab.organization.title = clean_tab_title(title);
            cx.notify();
        }
    }

    pub(crate) fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if matches!(self.tabs[index], WorkspaceTab::Kubernetes(_)) {
            self.kube_logs = None;
        }
        // Closing a tool tab returns to the tab it was opened from.
        let closed = self.tabs[index].id();
        let origin = self.tool_returns.remove(&closed);
        self.tool_returns.retain(|_, previous| {
            if *previous != closed {
                return true;
            }
            if let Some(origin) = origin {
                *previous = origin;
            }
            origin.is_some()
        });
        let return_to = origin.filter(|_| index == self.active);
        self.tabs.remove(index);
        if self.active > index {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        if let Some(position) =
            return_to.and_then(|id| self.tabs.iter().position(|tab| tab.id() == id))
        {
            self.active = position;
        }
        self.reveal_active_tab();
        self.focus_active(window, cx);
        cx.notify();
    }

    pub(crate) fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn open_selected_profile(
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
                .child(ui::input(&address).aria_label("EC2 address"))
                .children(address_error.borrow().clone().map(|error| {
                    ui::error_text(cx)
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

    pub(crate) fn open(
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
            profile.resolve_route(connection_profiles(&self.profiles, &self.saved_logins));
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

    pub(crate) fn new_tab(
        &mut self,
        profile: Profile,
        smoke: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_focus(window, cx);
        let dock = new_dock(window, cx);
        let mut profile = profile;
        profile.resolve_route(connection_profiles(&self.profiles, &self.saved_logins));
        let terminal = cx.new(|cx| TerminalView::new(profile.clone(), smoke, window, cx));
        let focus = terminal.focus_handle(cx);
        let layout = DockLayout::tabs().panel_view(panel_handle(terminal), cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        self.close_active_health(cx);
        self.active = self.tabs.len();
        self.append_tab(
            WorkspaceTab::Terminal(Box::new(TerminalTab {
                dock,
                profile,
                last_focus: Some(focus.clone()),
                organization: TabOrganization::default(),
            })),
            cx,
        );
        self.reveal_active_tab();
        focus.focus(window, cx);
        cx.notify();
    }
}

fn connection_profiles<'a>(
    configured: &'a Profiles,
    saved: &'a SavedLogins,
) -> impl Iterator<Item = &'a Profile> + Clone {
    configured.profiles.iter().chain(&saved.profiles)
}

fn clean_tab_title(title: &str) -> Option<String> {
    let title = title.trim();
    (!title.is_empty() && !title.chars().any(char::is_control)).then(|| title.to_owned())
}

#[cfg(test)]
#[path = "../../../tests/unit/tab_reorder.rs"]
mod reorder_tests;
