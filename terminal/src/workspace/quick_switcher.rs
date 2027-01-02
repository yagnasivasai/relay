//! Search and open existing workspace destinations from one dialog.

use super::WorkspaceTool;
use crate::ui::RelayStyle as _;
use crate::*;
use gpui_kit::component::{
    IndexPath,
    dialog::DialogEntrance,
    list::{List, ListDelegate, ListItem, ListState},
};

#[derive(Clone)]
enum Destination {
    Tab(EntityId),
    Action(SwitcherAction),
}

#[derive(Clone, Copy)]
pub(crate) enum SwitcherAction {
    CommandLibrary,
    Open(WorkspaceTool),
    SaveWorkspace,
}

struct ActionMetadata {
    key: &'static str,
    title: &'static str,
    keywords: &'static str,
    icon: IconName,
}

impl SwitcherAction {
    pub(crate) const ALL: [Self; 6] = [
        Self::CommandLibrary,
        Self::Open(WorkspaceTool::Kubernetes),
        Self::Open(WorkspaceTool::KubernetesForwards),
        Self::SaveWorkspace,
        Self::Open(WorkspaceTool::Broadcast),
        Self::Open(WorkspaceTool::Tunnels),
    ];

    fn metadata(self) -> ActionMetadata {
        match self {
            Self::CommandLibrary => ActionMetadata {
                key: "commands",
                title: "Open command library",
                keywords: "snippets history",
                icon: IconName::BookOpen,
            },
            Self::Open(WorkspaceTool::Kubernetes) => ActionMetadata {
                key: "kubernetes",
                title: "Open Kubernetes dashboard",
                keywords: "kubectl clusters",
                icon: IconName::LayoutDashboard,
            },
            Self::Open(WorkspaceTool::KubernetesForwards) => ActionMetadata {
                key: "kubernetes-forwards",
                title: "Open Kubernetes port forwarding",
                keywords: "kubectl service pod forwards",
                icon: IconName::LayoutDashboard,
            },
            Self::Open(WorkspaceTool::Broadcast) => ActionMetadata {
                key: "ssh-broadcast",
                title: "Open SSH broadcast",
                keywords: "broadcasting send command",
                icon: IconName::HardDrive,
            },
            Self::Open(WorkspaceTool::Tunnels) => ActionMetadata {
                key: "ssh-tunnels",
                title: "Open SSH tunnels",
                keywords: "tunneling port forwarding local remote socks",
                icon: IconName::HardDrive,
            },
            Self::SaveWorkspace => ActionMetadata {
                key: "save",
                title: "Save workspace",
                keywords: "layout",
                icon: IconName::HardDrive,
            },
        }
    }

    pub(crate) fn key(self) -> &'static str {
        self.metadata().key
    }

    fn available(self, workspace: &Workspace) -> bool {
        match self {
            Self::SaveWorkspace => workspace.layout_path.is_some() && !workspace.saving,
            Self::CommandLibrary | Self::Open(WorkspaceTool::Kubernetes) => true,
            // These commands toggle tabs. Offer only the tab once it exists.
            Self::Open(tool) => tool.tab_index(workspace).is_none(),
        }
    }

    pub(crate) fn title(self) -> &'static str {
        self.metadata().title
    }

    fn entry(self) -> Entry {
        let ActionMetadata {
            title,
            keywords,
            icon,
            ..
        } = self.metadata();
        Entry::new(
            Destination::Action(self),
            title,
            "Action",
            keywords,
            Icon::new(icon),
        )
    }

    fn run(self, workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        match self {
            Self::Open(tool) => tool.open(workspace, window, cx),
            Self::CommandLibrary => workspace.open_command_library(window, cx),
            Self::SaveWorkspace => workspace.save(cx),
        }
    }
}

struct Entry {
    destination: Destination,
    title: SharedString,
    detail: SharedString,
    icon: Icon,
    title_key: String,
    search_key: String,
}

impl Entry {
    fn new(
        destination: Destination,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        keywords: &str,
        icon: Icon,
    ) -> Self {
        let title = title.into();
        let detail = detail.into();
        let title_key = title.to_lowercase();
        let search_key = format!("{title_key} {detail} {keywords}").to_lowercase();
        Self {
            destination,
            title,
            detail,
            icon,
            title_key,
            search_key,
        }
    }
}

fn ranked_matches(entries: &[Entry], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let terms: Vec<_> = query.split_whitespace().collect();
    let mut matches: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| terms.iter().all(|term| entry.search_key.contains(term)))
        .map(|(index, entry)| {
            let rank = if entry.title_key == query {
                0
            } else if entry.title_key.starts_with(&query) {
                1
            } else if terms.iter().all(|term| entry.title_key.contains(term)) {
                2
            } else {
                3
            };
            (rank, index)
        })
        .collect();
    matches.sort_unstable();
    matches.into_iter().map(|(_, index)| index).collect()
}

struct Switcher {
    workspace: WeakEntity<Workspace>,
    entries: Vec<Entry>,
    matches: Vec<usize>,
    selected: Option<IndexPath>,
}

impl ListDelegate for Switcher {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.matches = ranked_matches(&self.entries, query);
        // A query can bring results back after the list's rendered rows were empty.
        cx.defer_in(window, |list, window, cx| {
            let first = (!list.delegate().matches.is_empty()).then(IndexPath::default);
            list.set_selected_index(first, window, cx);
            cx.notify();
        });
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.matches.len()
    }

    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let entry = self.entries.get(*self.matches.get(index.row)?)?;
        Some(
            ListItem::new(("quick-switcher-result", index.row))
                .accessibility_label(format!("{}, {}", entry.title, entry.detail))
                .h(px(44.))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(ui::space::SM)
                        .child(entry.icon.clone().size(px(16.)).flex_none())
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_ellipsis()
                                        .body_text(cx)
                                        .child(entry.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_ellipsis()
                                        .caption_text()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(entry.detail.clone()),
                                ),
                        ),
                ),
        )
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        ui::empty_state(cx)
            .px(ui::space::SM)
            .child("No matching tabs or actions")
    }

    fn set_selected_index(
        &mut self,
        index: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = index;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(destination) = self
            .selected
            .and_then(|index| self.matches.get(index.row))
            .map(|&index| self.entries[index].destination.clone())
        else {
            return;
        };
        window.close_dialog(cx);
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.open_switcher_destination(destination, window, cx)
        });
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        window.close_dialog(cx);
    }
}

impl Workspace {
    fn switcher_entries(&self, cx: &App) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let mut detail = format!("Tab {}", index + 1);
                if index == self.active {
                    detail.push_str(" · Current");
                }
                if tab.is_pinned() {
                    detail.push_str(" · Pinned");
                }
                if let Some(terminal) = tab.terminal()
                    && terminal.organization.title.is_some()
                {
                    detail.push_str(" · ");
                    detail.push_str(&terminal.profile.name);
                }
                let icon = tab.terminal().map_or_else(
                    || Icon::new(IconName::Square),
                    |tab| appearance::profile_icon(&tab.profile.transport),
                );
                Entry::new(
                    Destination::Tab(tab.id()),
                    tab.title().to_owned(),
                    detail,
                    "open tab",
                    icon,
                )
            })
            .collect();
        entries.extend(
            SwitcherAction::ALL
                .into_iter()
                .filter(|action| {
                    crate::settings::tab::feature_enabled(action.key(), cx)
                        && action.available(self)
                })
                .map(SwitcherAction::entry),
        );
        entries
    }

    pub(super) fn open_quick_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::settings::tab::feature_enabled(crate::settings::tab::QUICK_SWITCHER, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        self.remember_focus(window, cx);
        let entries = self.switcher_entries(cx);
        let search = Switcher {
            matches: (0..entries.len()).collect(),
            workspace: cx.weak_entity(),
            entries,
            selected: None,
        };
        let list = cx.new(|cx| ListState::new(search, window, cx).searchable(true));
        smoke::track(&list, cx);
        list.update(cx, |list, cx| {
            list.set_selected_index(Some(IndexPath::default()), window, cx)
        });
        let first_paint = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first_paint.replace(false) {
                list.focus_handle(cx).focus(window, cx);
            }
            let height = (window.viewport_size().height * 0.55).clamp(px(135.), px(360.));
            dialog
                .title("Quick switcher")
                .w(px(560.))
                .entrance(DialogEntrance::None)
                .child(
                    div()
                        .h(height)
                        .child(List::new(&list).search_placeholder("Search tabs and actions")),
                )
                .child(
                    div()
                        .caption_text()
                        .text_color(cx.theme().muted_foreground)
                        .child("↑ ↓ Select    Enter Open    Esc Close"),
                )
        });
    }

    fn open_switcher_destination(
        &mut self,
        target: Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            Destination::Tab(id) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id() == id) {
                    if self.profiles_open {
                        self.toggle_profiles(window, cx);
                    }
                    self.select_tab(index, window, cx);
                }
            }
            Destination::Action(action) => action.run(self, window, cx),
        }
    }
}

#[path = "../../../tests/smoke/quick_switcher.rs"]
pub(crate) mod smoke;

#[cfg(test)]
#[path = "../../../tests/unit/quick_switcher.rs"]
mod tests;
