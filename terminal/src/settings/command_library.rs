use crate::panel_layout::{self, Part};
use crate::ui::RelayStyle as _;
use crate::*;
use gpui_kit::component::Selectable;

use super::command_catalog::{self as catalog, Entry, GROUPS, MY_COMMANDS};
use crate::terminal_view::commands::{
    SnippetChange, publish_snippets, save_snippets, saved_snippets,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Saved,
    Recent,
    Custom(usize),
    Group(&'static str),
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct CommandTabs {
    names: Vec<String>,
    #[serde(default)]
    last_tab: Option<String>,
    #[serde(default)]
    order: Vec<String>,
    assignments: std::collections::BTreeMap<String, usize>,
}

impl Global for CommandTabs {}

#[path = "../../../tests/smoke/command_library.rs"]
mod smoke;
pub(crate) use smoke::TabSmoke;

fn tab_path(cx: &App) -> gpui_kit::Result<std::path::PathBuf> {
    if let Some(fixture) = cx.try_global::<TabSmoke>() {
        return Ok(fixture.path.clone());
    }
    preference_path("command-tabs.json")
}

impl CommandTabs {
    fn restored_section(&self, empty_saved: bool) -> Section {
        match self.last_tab.as_deref() {
            None if empty_saved => Section::Recent,
            Some(label) => self
                .ordered_tabs()
                .into_iter()
                .find(|(_, name)| *name == label)
                .map_or(Section::Saved, |(section, _)| section),
            None => Section::Saved,
        }
    }

    fn remember(&mut self, section: Section) {
        self.last_tab = self
            .ordered_tabs()
            .into_iter()
            .find(|(tab, _)| *tab == section)
            .map(|(_, name)| name.to_owned());
    }

    fn ordered_tabs(&self) -> Vec<(Section, &str)> {
        // Assignments use creation indices. Only reorder the presentation.
        let mut tabs: Vec<_> = [(Section::Saved, MY_COMMANDS), (Section::Recent, "Recent")]
            .into_iter()
            .chain(
                GROUPS
                    .into_iter()
                    .map(|group| (Section::Group(group), group)),
            )
            .chain(
                self.names
                    .iter()
                    .enumerate()
                    .map(|(index, name)| (Section::Custom(index), name.as_str())),
            )
            .collect();
        tabs.sort_by_key(|(_, label)| {
            self.order
                .iter()
                .position(|name| name == label)
                .unwrap_or(usize::MAX)
        });
        tabs
    }

    fn reorder(&mut self, source: &str, target: &str) -> bool {
        let mut order: Vec<_> = self
            .ordered_tabs()
            .into_iter()
            .map(|(_, label)| label.to_owned())
            .collect();
        let Some(from) = order.iter().position(|name| name == source) else {
            return false;
        };
        let Some(to) = order.iter().position(|name| name == target) else {
            return false;
        };
        if from == to {
            return false;
        }
        let moved = order.remove(from);
        order.insert(to, moved);
        self.order = order;
        true
    }

    fn section(&self, command: &str) -> Section {
        self.assignments
            .get(command)
            .filter(|&&index| index < self.names.len())
            .map_or(Section::Saved, |&index| Section::Custom(index))
    }

    fn validate_name(&self, name: &str, current: Option<usize>) -> anyhow::Result<()> {
        let name = name.trim();
        anyhow::ensure!(
            !name.is_empty() && name.chars().count() <= 32 && !name.chars().any(char::is_control),
            "Enter a tab name of 1 to 32 characters."
        );
        let folded = name.to_lowercase();
        let reserved = [MY_COMMANDS, "Recent", "New tab", "New command"]
            .into_iter()
            .chain(GROUPS);
        anyhow::ensure!(
            !reserved
                .chain(
                    self.names
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| Some(*index) != current)
                        .map(|(_, name)| name.as_str())
                )
                .any(|other| other.to_lowercase() == folded),
            "That tab name is already in use."
        );
        Ok(())
    }

    fn rename(&mut self, index: usize, name: &str) -> anyhow::Result<()> {
        self.validate_name(name, Some(index))?;
        let current = self
            .names
            .get_mut(index)
            .ok_or_else(|| anyhow::anyhow!("Tab no longer exists"))?;
        if let Some(label) = self.order.iter_mut().find(|label| *label == current) {
            *label = name.trim().to_owned();
        }
        if self.last_tab.as_ref() == Some(current) {
            self.last_tab = Some(name.trim().to_owned());
        }
        *current = name.trim().to_owned();
        Ok(())
    }

    fn delete(&mut self, index: usize) -> anyhow::Result<()> {
        anyhow::ensure!(index < self.names.len(), "Tab no longer exists");
        let removed = self.names.remove(index);
        self.order.retain(|label| label != &removed);
        if self.last_tab.as_ref() == Some(&removed) {
            self.last_tab = Some(MY_COMMANDS.to_owned());
        }
        self.assignments.retain(|_, assigned| {
            if *assigned == index {
                return false;
            }
            if *assigned > index {
                *assigned -= 1;
            }
            true
        });
        Ok(())
    }

    fn create(&mut self, name: &str) -> anyhow::Result<Section> {
        self.validate_name(name, None)?;
        self.names.push(name.trim().to_owned());
        Ok(Section::Custom(self.names.len() - 1))
    }

    fn store(self, cx: &mut App) -> gpui_kit::Result<()> {
        self.persist(cx)?;
        cx.set_global(self);
        Ok(())
    }

    fn persist(&self, cx: &App) -> gpui_kit::Result<()> {
        write_json(&tab_path(cx)?, self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabAction {
    Create,
    Rename,
    Delete,
}

#[derive(Clone)]
struct TabDrag(String);

impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(ui::space::SM)
            .py(ui::space::XS)
            .rounded(ui::tokens::CONTROL_RADIUS)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .child(self.0.clone())
    }
}

// Snippets and tab assignments live in separate files. A tab write can fail
// after the command has been committed, so report that outcome separately.
fn save_command(
    path: &std::path::Path,
    original: Option<&str>,
    template: &str,
    section: Section,
    tabs: &mut CommandTabs,
    persist: impl FnOnce(&CommandTabs) -> gpui_kit::Result<()>,
) -> gpui_kit::Result<(Vec<String>, Option<anyhow::Error>)> {
    catalog::parameters(template)?;
    let (saved, destination) = if let Some(original) = original {
        let saved = save_snippets(
            path,
            SnippetChange::Edit {
                original,
                replacement: template,
            },
        )?;
        (saved, tabs.assignments.remove(original))
    } else {
        let saved = save_snippets(path, SnippetChange::Add(template))?;
        let destination = match section {
            Section::Custom(index) => Some(index),
            _ => None,
        };
        (saved, destination)
    };
    let tab_error = if let Some(index) = destination {
        tabs.assignments.insert(template.to_owned(), index);
        persist(tabs).err()
    } else {
        None
    };
    Ok((saved, tab_error))
}

enum Edit {
    New,
    Existing(String),
}

pub(crate) struct CommandLibrary {
    pane: Option<WeakEntity<TerminalView>>,
    workspace: WeakEntity<Workspace>,
    search: Entity<InputState>,
    tab_name: Entity<InputState>,
    tab_action: Option<TabAction>,
    tab_count: usize,
    editor: Entity<InputState>,
    editing: Option<Edit>,
    section: Section,
    selected: Option<Entry>,
    fields: Vec<(String, Entity<InputState>)>,
    status: Option<SharedString>,
}

impl CommandLibrary {
    pub(super) fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if cx.try_global::<CommandTabs>().is_none() {
            let tabs = tab_path(cx)
                .and_then(|path| read_json::<CommandTabs>(&path))
                .unwrap_or_default();
            cx.set_global(tabs);
        }
        cx.observe_global::<CommandTabs>(|view, cx| {
            let count = cx.global::<CommandTabs>().names.len();
            // A deletion shifts tab indices in other open libraries.
            if count < view.tab_count && matches!(view.section, Section::Custom(_)) {
                view.switch_section(Section::Saved, cx);
            }
            view.tab_count = count;
            cx.notify();
        })
        .detach();
        let tab_name = cx.new(|cx| InputState::new(window, cx).placeholder("Tab name"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search commands"));
        let editor = cx
            .new(|cx| InputState::new(window, cx).placeholder("Command or template with {{name}}"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        Self {
            workspace,
            pane: None,
            tab_name,
            tab_action: None,
            tab_count: cx.global::<CommandTabs>().names.len(),
            search,
            editor,
            editing: None,
            section: cx.global::<CommandTabs>().restored_section(false),
            selected: None,
            fields: Vec::new(),
            status: None,
        }
    }

    pub(crate) fn floating(
        workspace: WeakEntity<Workspace>,
        pane: WeakEntity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut library = Self::new(workspace, window, cx);
        library.pane = Some(pane);
        library.section = cx
            .global::<CommandTabs>()
            .restored_section(saved_snippets(cx).is_empty());
        library.focus_search(window, cx);
        library
    }

    fn terminal(&self, window: &Window, cx: &App) -> Option<Entity<TerminalView>> {
        if let Some(pane) = &self.pane {
            return pane.upgrade();
        }
        self.workspace
            .upgrade()?
            .read(cx)
            .command_library_target(window, cx)
            .map(|(_, terminal, _)| terminal)
    }

    fn send_to_terminal(
        &self,
        command: &str,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = &self.pane {
            let _ = pane.update(cx, |terminal, cx| {
                terminal.dismiss_command_library(window, cx);
                terminal.apply_library_command(command, run, window, cx);
            });
        } else {
            let _ = self.workspace.update(cx, |workspace, cx| {
                workspace.use_terminal_command(command, run, window, cx)
            });
        }
    }

    fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.search.focus_handle(cx);
        ui::focus_next_frame(window, focus);
    }

    pub(super) fn choose(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        self.section = match entry.group {
            MY_COMMANDS => cx.global::<CommandTabs>().section(&entry.template),
            "Recent" => Section::Recent,
            group => Section::Group(group),
        };
        self.fields.clear();
        self.status = None;
        match catalog::parameters(&entry.template) {
            Ok(names) => {
                for name in names {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    cx.observe(&input, |_, _, cx| cx.notify()).detach();
                    self.fields.push((name.to_owned(), input));
                }
            }
            Err(error) => self.status = Some(error.to_string().into()),
        }
        self.selected = Some(entry);
        cx.notify();
    }

    fn begin_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let value = match &edit {
            Edit::New => "",
            Edit::Existing(original) => original.as_str(),
        };
        self.editor
            .update(cx, |input, cx| input.set_value(value, window, cx));
        self.editing = Some(edit);
        self.status = None;
        let focus = self.editor.focus_handle(cx);
        ui::focus_next_frame(window, focus);
        cx.notify();
    }

    fn select_tab(&mut self, section: Section, cx: &mut Context<Self>) {
        self.switch_section(section, cx);
        let mut tabs = cx.global::<CommandTabs>().clone();
        tabs.remember(section);
        if tabs.last_tab != cx.global::<CommandTabs>().last_tab {
            // Keep the selection for this session even if the preference directory is unavailable.
            let result = tabs.persist(cx);
            cx.set_global(tabs);
            if let Err(error) = result {
                self.status = Some(format!("Could not remember tab: {error}").into());
            }
        }
    }

    fn clear_selection(&mut self) {
        self.selected = None;
        self.fields.clear();
    }

    fn switch_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        self.tab_action = None;
        self.clear_selection();
        self.editing = None;
        self.status = None;
        cx.notify();
    }

    fn start_tab_action(&mut self, action: TabAction, window: &mut Window, cx: &mut Context<Self>) {
        let name = match (action, self.section) {
            (TabAction::Create, _) => String::new(),
            (_, Section::Custom(index)) => cx.global::<CommandTabs>().names[index].clone(),
            _ => return,
        };
        self.tab_action = Some(action);
        self.status = None;
        self.tab_name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        if action != TabAction::Delete {
            let focus = self.tab_name.focus_handle(cx);
            ui::focus_next_frame(window, focus);
        }
        cx.notify();
    }

    fn apply_tab_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut tabs = cx.global::<CommandTabs>().clone();
        let name = self.tab_name.read(cx).value();
        let result = (|| -> anyhow::Result<Section> {
            let section = match (self.tab_action, self.section) {
                (Some(TabAction::Create), _) => tabs.create(&name)?,
                (Some(TabAction::Rename), Section::Custom(index)) => {
                    tabs.rename(index, &name)?;
                    self.section
                }
                (Some(TabAction::Delete), Section::Custom(index)) => {
                    tabs.delete(index)?;
                    Section::Saved
                }
                _ => return Ok(self.section),
            };
            tabs.remember(section);
            tabs.store(cx)?;
            Ok(section)
        })();
        match result {
            Ok(section) => {
                self.switch_section(section, cx);
                for field in [&self.tab_name, &self.search] {
                    field.update(cx, |input, cx| input.set_value("", window, cx));
                }
            }
            Err(error) => {
                self.status = Some(error.to_string().into());
                cx.notify();
            }
        }
    }

    fn move_command(
        &mut self,
        command: &str,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut tabs = cx.global::<CommandTabs>().clone();
        match section {
            Section::Custom(index) => {
                tabs.assignments.insert(command.to_owned(), index);
            }
            Section::Saved => {
                tabs.assignments.remove(command);
            }
            _ => return,
        }
        match tabs.store(cx) {
            Ok(()) => {
                self.switch_section(section, cx);
                self.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            Err(error) => self.status = Some(error.to_string().into()),
        }
        cx.notify();
    }

    fn delete(&mut self, command: &str, cx: &mut Context<Self>) {
        let result = preference_path("snippets.json")
            .and_then(|path| save_snippets(&path, SnippetChange::Delete(command)));
        match result {
            Ok(saved) => {
                publish_snippets(saved, cx);
                self.clear_selection();
                let mut tabs = cx.global::<CommandTabs>().clone();
                self.status = Some(
                    if tabs.assignments.remove(command).is_some()
                        && let Err(error) = tabs.store(cx)
                    {
                        error.to_string().into()
                    } else {
                        "Command deleted".into()
                    },
                );
            }
            Err(error) => self.status = Some(format!("{error:#}").into()),
        }
        cx.notify();
    }

    fn save(&mut self, template: &str, window: &mut Window, cx: &mut Context<Self>) {
        let template = template.trim();
        let mut tabs = cx.global::<CommandTabs>().clone();
        let original = match &self.editing {
            Some(Edit::Existing(command)) => Some(command.as_str()),
            _ => None,
        };
        let result = preference_path("snippets.json").and_then(|path| {
            save_command(&path, original, template, self.section, &mut tabs, |tabs| {
                tabs.persist(cx)
            })
        });
        match result {
            Ok((saved, tab_error)) => {
                publish_snippets(saved, cx);
                let section = tabs.section(template);
                cx.set_global(tabs);
                if let Some(error) = tab_error {
                    // The snippet is already on disk. Retry against its new name.
                    self.editing = Some(Edit::Existing(template.to_owned()));
                    self.status = Some(format!("Command saved. Tab assignment could not be saved: {error:#}. Save changes to retry.").into());
                } else {
                    self.switch_section(section, cx);
                    self.search
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    self.focus_search(window, cx);
                    self.status = Some("Command saved".into());
                }
            }
            Err(error) => self.status = Some(format!("{error:#}").into()),
        }
        cx.notify();
    }

    fn editor(&self, cx: &mut Context<Self>) -> Div {
        let existing = matches!(self.editing, Some(Edit::Existing(_)));
        ui::preference_stack()
            .child(ui::preference_field(
                cx,
                if existing {
                    "Edit command"
                } else {
                    "New command"
                },
                "Use double braces around a parameter, for example {{container}}.",
                &self.editor,
            ))
            .child(
                ui::preference_actions(cx)
                    .child(
                        ui::button("command-library-save")
                            .primary()
                            .label(if existing {
                                "Save changes"
                            } else {
                                "Save to Saved"
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                let command = view.editor.read(cx).value();
                                view.save(&command, window, cx);
                            })),
                    )
                    .child(
                        ui::button("command-library-cancel")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.editing = None;
                                view.status = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn expanded_command(&self, entry: &Entry, cx: &App) -> anyhow::Result<String> {
        let values: Vec<_> = self
            .fields
            .iter()
            .map(|(name, input)| (name, input.read(cx).value()))
            .collect();
        catalog::expand(&entry.template, |name| {
            values
                .iter()
                .find(|(key, _)| key.as_str() == name)
                .map(|(_, value)| value.as_ref())
        })
    }

    fn preview(&self, entry: &Entry, window: &Window, cx: &mut Context<Self>) -> Div {
        let expanded = self.expanded_command(entry, cx);
        let (command, error) = match expanded {
            Ok(command) => (Some(SharedString::from(command)), None),
            Err(error) => (None, Some(error)),
        };
        let template = SharedString::from(entry.template.clone());
        let preview = command.clone().unwrap_or_else(|| template.clone());
        let can_insert = self
            .terminal(window, cx)
            .is_some_and(|terminal| terminal.read(cx).accepts_library_command());
        let can_run = command.as_deref().is_some_and(catalog::payload_fits);
        let run = command.clone();
        let execute = command.clone();
        let insert = command.clone();
        let copy = command;
        let edit = template.clone();
        let delete = template.clone();
        ui::preference_stack()
            .children(self.fields.iter().map(|(name, input)| {
                ui::setting_row(
                    cx,
                    name.clone(),
                    "Replaces the placeholder in the command.",
                    ui::preference_control(ui::input(input).aria_label(name.clone())),
                )
            }))
            .child(panel_layout::track(
                ui::settings_card(cx)
                    .flex()
                    .flex_col()
                    .gap(ui::space::SM)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .caption_text()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Command preview"),
                            )
                            .child(
                                ui::button("command-library-copy")
                                    .ghost()
                                    .icon(Icon::new(IconName::Copy))
                                    .tooltip("Copy command")
                                    .accessibility_label("Copy command")
                                    .disabled(copy.is_none())
                                    .on_click(move |_, _, cx| {
                                        if let Some(command) = &copy {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                command.to_string(),
                                            ));
                                        }
                                    }),
                            ),
                    )
                    .child(ui::code_output(cx).min_w_0().child(preview)),
                Part::CommandPreview,
                cx,
            ))
            .children(error.map(|error| ui::helper(cx).child(error.to_string())))
            .child(
                ui::preference_actions(cx)
                    .child(
                        ui::button("command-library-terminal-run")
                            .primary()
                            .label("Run in terminal")
                            .disabled(!can_insert || execute.is_none())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(command) = &execute {
                                    view.send_to_terminal(command, true, window, cx);
                                }
                            })),
                    )
                    .child(
                        ui::button("command-library-run")
                            .outline()
                            .label("Run in local PowerShell")
                            .disabled(!can_run)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(command) = &run {
                                    let _ = view.workspace.update(cx, |workspace, cx| {
                                        workspace.run_library_command(command, window, cx)
                                    });
                                }
                            })),
                    )
                    .child(
                        ui::button("command-library-insert")
                            .outline()
                            .label("Put at the prompt")
                            .disabled(!can_insert || insert.is_none())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(command) = &insert {
                                    view.send_to_terminal(command, false, window, cx);
                                }
                            })),
                    )
                    .when(entry.group == MY_COMMANDS, |actions| {
                        actions
                            .child(
                                ui::button("command-library-edit")
                                    .outline()
                                    .label("Edit")
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.begin_edit(
                                            Edit::Existing(edit.to_string()),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                ui::button("command-library-delete")
                                    .ghost()
                                    .label("Delete")
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.delete(&delete, cx);
                                    })),
                            )
                    })
                    .when(entry.group != MY_COMMANDS, |actions| {
                        actions.child(
                            ui::button("command-library-save-copy")
                                .ghost()
                                .label("Copy to Saved")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.save(&template, window, cx)
                                })),
                        )
                    }),
            )
    }
    fn tab_toolbar(
        &self,
        target: Option<Entity<TerminalView>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tabs = cx.global::<CommandTabs>();
        let ordered = tabs
            .ordered_tabs()
            .into_iter()
            .map(|(section, label)| (section, label.to_owned()))
            .collect::<Vec<_>>();
        let recent = self.section == Section::Recent;
        let tab_button =
            |id: &'static str, label: &'static str, action: TabAction| {
                ui::button(id)
                    .when(action == TabAction::Delete, |button| button.ghost())
                    .when(action != TabAction::Delete, |button| button.outline())
                    .label(label)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.start_tab_action(action, window, cx)
                    }))
            };
        ui::toolbar(cx)
            .children(
                ordered
                    .into_iter()
                    .enumerate()
                    .map(|(index, (section, label))| {
                        let destination = label.clone();
                        div()
                            .when(
                                section == Section::Group("Docker") && cx.has_global::<TabSmoke>(),
                                |row| {
                                    row.on_children_prepainted(|children, _, cx| {
                                        cx.global::<TabSmoke>()
                                            .docker
                                            .set(children.first().map(Bounds::center));
                                    })
                                },
                            )
                            .id(("library-tab-drag", index))
                            .cursor_grab()
                            .rounded(ui::tokens::CONTROL_RADIUS)
                            .on_drag(TabDrag(label.clone()), |drag, _, _, cx| {
                                cx.new(|_| drag.clone())
                            })
                            .drag_over::<TabDrag>(|style, _, _, cx| {
                                style.bg(cx.theme().ring.opacity(0.3))
                            })
                            .on_drop(cx.listener(move |view, drag: &TabDrag, _, cx| {
                                let mut tabs = cx.global::<CommandTabs>().clone();
                                if tabs.reorder(&drag.0, &destination) {
                                    view.status =
                                        tabs.store(cx).err().map(|error| error.to_string().into());
                                    cx.notify();
                                }
                            }))
                            .child(
                                ui::button(("library-tab", index))
                                    .outline()
                                    .selected(self.section == section)
                                    .label(label)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.select_tab(section, cx);
                                    })),
                            )
                    }),
            )
            .child(tab_button(
                "library-add-tab",
                "+ New tab",
                TabAction::Create,
            ))
            .when(matches!(self.section, Section::Custom(_)), |row| {
                row.child(tab_button("rename-tab", "Rename tab", TabAction::Rename))
                    .child(tab_button("delete-tab", "Delete tab", TabAction::Delete))
            })
            .when(recent, |row| {
                row.child(
                    ui::button("library-clear")
                        .ghost()
                        .label("Clear history")
                        .disabled(target.is_none())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(terminal) = &target {
                                terminal.read(cx).clear_recent_commands();
                                view.clear_selection();
                                cx.notify();
                            }
                        })),
                )
            })
            .when(
                matches!(self.section, Section::Saved | Section::Custom(_)),
                |row| {
                    row.child(
                        ui::button("command-library-new")
                            .outline()
                            .label("New command")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.begin_edit(Edit::New, window, cx);
                            })),
                    )
                },
            )
    }

    fn tab_editor(&self, action: TabAction, cx: &mut Context<Self>) -> impl IntoElement {
        ui::toolbar(cx)
            .when(action == TabAction::Delete, |row| {
                row.child("Delete this tab and move its commands back to Saved?")
            })
            .when(action != TabAction::Delete, |row| {
                row.child(div().flex_1().min_w_0().child(ui::input(&self.tab_name)))
            })
            .child(
                ui::button("confirm-tab-action")
                    .primary()
                    .label(match action {
                        TabAction::Create => "Create tab",
                        TabAction::Rename => "Save name",
                        TabAction::Delete => "Delete tab",
                    })
                    .on_click(cx.listener(|view, _, window, cx| view.apply_tab_action(window, cx))),
            )
            .child(
                ui::button("cancel-tab")
                    .ghost()
                    .label("Cancel")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.tab_action = None;
                        view.status = None;
                        cx.notify();
                    })),
            )
    }

    fn command_list(
        &self,
        entries: Vec<Entry>,
        target: Option<Entity<TerminalView>>,
        empty_message: &'static str,
        names: &[String],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let recent = self.section == Section::Recent;
        let muted = cx.theme().muted_foreground;
        div()
            .flex_1()
            .min_h(px(132.))
            .flex()
            .flex_col()
            .gap(ui::space::XS)
            .when(entries.is_empty(), |list| {
                list.child(ui::empty_state(cx).child(empty_message))
            })
            .children(entries.into_iter().enumerate().map(|(index, entry)| {
                let selected = self.selected.as_ref() == Some(&entry);
                let caption = if recent {
                    target
                        .as_ref()
                        .and_then(|terminal| terminal.read(cx).recent_timestamp(&entry.template))
                        .unwrap_or_else(|| "Recent".into())
                } else {
                    match self.section {
                        Section::Custom(index) => names[index].clone(),
                        _ => entry.group.to_owned(),
                    }
                };
                ui::settings_card(cx)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui::space::SM)
                    .py(ui::density(cx).control_gap())
                    .cursor_pointer()
                    .hover(|style| style.bg(cx.theme().secondary_hover))
                    .when(selected, |row| {
                        row.bg(cx.theme().ring.opacity(0.14))
                            .border_color(cx.theme().ring)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .section_heading(cx)
                                    .child(entry.name.clone()),
                            )
                            .when(entry.name != entry.template, |label| {
                                label.child(
                                    div()
                                        .truncate()
                                        .body_text(cx)
                                        .text_color(muted)
                                        .font_family(ui::tokens::CODE_FONT)
                                        .child(entry.template.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .body_text(cx)
                            .text_color(muted)
                            .flex_none()
                            .child(caption.clone()),
                    )
                    .when(!selected && index == 1, |row| {
                        panel_layout::track(row, Part::CommandEntry, cx)
                    })
                    .map(|row| {
                        crate::terminal_view::commands::smoke::track_suggestion(
                            row,
                            &entry.template,
                            !recent,
                            recent.then_some(&caption),
                            cx,
                        )
                    })
                    .id(("command-library-entry", index))
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        view.editing = None;
                        if event.click_count() != 2 || view.selected.as_ref() != Some(&entry) {
                            view.choose(entry.clone(), window, cx);
                            return;
                        }
                        let Ok(command) = view.expanded_command(&entry, cx) else {
                            if let Some((_, input)) = view
                                .fields
                                .iter()
                                .find(|(_, input)| input.read(cx).value().is_empty())
                            {
                                input.focus_handle(cx).focus(window, cx);
                            }
                            return;
                        };
                        if view
                            .terminal(window, cx)
                            .is_some_and(|terminal| terminal.read(cx).accepts_library_command())
                        {
                            view.send_to_terminal(&command, true, window, cx);
                        } else {
                            view.status =
                                Some("Open a connected terminal to run this command.".into());
                            cx.notify();
                        }
                    }))
            }))
            .map(|list| panel_layout::track(list, Part::CommandList, cx))
            .id("command-library-list")
            .overflow_y_scroll()
    }
}

impl Render for CommandLibrary {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = cx.global::<CommandTabs>();
        let query = self.search.read(cx).value();
        let target = self.terminal(window, cx);
        let empty_message = if self.section == Section::Recent && target.is_none() {
            "Open the library from a terminal to see its history."
        } else if query.trim().is_empty() && matches!(self.section, Section::Custom(_)) {
            "Select a saved command and use Move to, or create a new command here."
        } else if query.trim().is_empty() && self.section == Section::Saved {
            "Choose a command from another tab and copy it to Saved, or create a new command."
        } else {
            "No matching commands"
        };
        let mut search = catalog::Search::new(&query);
        let entries: Vec<_> = match self.section {
            Section::Recent => target
                .as_ref()
                .map(|terminal| terminal.read(cx).recent_commands())
                .unwrap_or_default()
                .into_iter()
                .filter(|command| {
                    search.matches(
                        catalog::EntryRef {
                            name: command,
                            template: command,
                            group: "Recent",
                        },
                        None,
                    )
                })
                .map(|command| Entry {
                    name: command.clone(),
                    template: command,
                    group: "Recent",
                })
                .collect(),
            Section::Saved | Section::Custom(_) => catalog::entries(saved_snippets(cx))
                .filter(|entry| {
                    entry.group == MY_COMMANDS && tabs.section(entry.template) == self.section
                })
                .filter(|entry| search.matches(*entry, Some(MY_COMMANDS)))
                .map(catalog::EntryRef::into_owned)
                .collect(),
            Section::Group(group) => catalog::entries(&[])
                .filter(|entry| search.matches(*entry, Some(group)))
                .map(catalog::EntryRef::into_owned)
                .collect(),
        };
        let names = tabs.names.clone();
        let movable = self.selected.as_ref().filter(|entry| {
            entries.contains(entry)
                && entry.group == MY_COMMANDS
                && self.editing.is_none()
                && !names.is_empty()
        });
        let muted = cx.theme().muted_foreground;
        let details = if self.editing.is_some() {
            Some(self.editor(cx))
        } else {
            self.selected
                .as_ref()
                .filter(|entry| entries.contains(entry))
                .map(|entry| self.preview(entry, window, cx))
        };
        ui::preference_stack()
            .gap(px(6.))
            .size_full()
            .min_h_0()
            .min_w_0()
            .when(self.pane.is_some(), |panel| {
                panel.child(
                    div()
                        .flex_none()
                        .border_1()
                        .rounded(ui::tokens::CONTROL_RADIUS)
                        .border_color(cx.theme().border)
                        .child(ui::search(&self.search, "Search commands").appearance(false)),
                )
            })
            .when(self.pane.is_none(), |panel| {
                panel.child(ui::setting_row(
                    cx,
                    "Search commands",
                    "Search by name or template.",
                    ui::preference_control(ui::search(&self.search, "Search commands")),
                ))
            })
            .child(self.tab_toolbar(target.clone(), cx))
            .when_some(self.tab_action, |panel, action| {
                panel.child(self.tab_editor(action, cx))
            })
            .child(self.command_list(entries, target, empty_message, &names, cx))
            .when_some(movable, |panel, entry| {
                panel.child(
                    ui::toolbar(cx).child("Move to").children(
                        std::iter::once((Section::Saved, MY_COMMANDS))
                            .chain(
                                names
                                    .iter()
                                    .enumerate()
                                    .map(|(index, name)| (Section::Custom(index), name.as_str())),
                            )
                            .enumerate()
                            .filter(|(_, (section, _))| *section != self.section)
                            .map(|(index, (section, name))| {
                                let command = entry.template.clone();
                                ui::button(("library-move", index))
                                    .outline()
                                    .label(name.to_owned())
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.move_command(&command, section, window, cx)
                                    }))
                            }),
                    ),
                )
            })
            .children(details.map(|panel| panel.flex_none()))
            .children(
                self.status
                    .clone()
                    .map(|status| div().body_text(cx).text_color(muted).child(status)),
            )
    }
}

impl Workspace {
    fn use_terminal_command(
        &mut self,
        command: &str,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((index, terminal, focus)) = self.command_library_target(window, cx) else {
            return;
        };
        if !terminal.read(cx).accepts_library_command() {
            return;
        }
        self.select_tab(index, window, cx);
        focus.focus(window, cx);
        terminal.update(cx, |terminal, cx| {
            terminal.apply_library_command(command, run, window, cx);
        });
    }

    fn command_library_target(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<(usize, Entity<TerminalView>, FocusHandle)> {
        let current = self.tabs.get(self.active)?.id();
        let origin = self.tool_returns.get(&current)?;
        let index = self.tabs.iter().position(|tab| tab.id() == *origin)?;
        let tab = self.tabs[index].terminal()?;
        let (terminal, focus) = tab.target_view(window, cx)?;
        Some((index, terminal, focus))
    }

    fn run_library_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::terminal_view::commands::valid_snippet(command) {
            return;
        }
        if !catalog::payload_fits(command) {
            return;
        }
        let payload = catalog::powershell_payload(command);
        if let Some(mut profile) = quick_shells()
            .iter()
            .find(|profile| profile.id == "builtin-powershell")
            .cloned()
            && let Transport::Local { args, .. } = &mut profile.transport
        {
            *args = vec![
                "-NoLogo".into(),
                "-NoExit".into(),
                "-EncodedCommand".into(),
                payload,
            ];
            self.new_tab(profile, false, window, cx);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/command_tabs.rs"]
mod tab_tests;
