use crate::broadcast::plain_rows::{self, Part};
use crate::*;

use super::command_catalog::{self as catalog, Entry, GROUPS, MY_COMMANDS};
use crate::terminal_view::commands::{
    change_saved_snippet, publish_snippets, saved_snippets, update_snippets,
};

enum Edit {
    New,
    Existing(String),
}

pub(super) struct CommandLibrary {
    workspace: WeakEntity<Workspace>,
    search: Entity<InputState>,
    editor: Entity<InputState>,
    editing: Option<Edit>,
    group: Option<&'static str>,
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search commands"));
        let editor = cx
            .new(|cx| InputState::new(window, cx).placeholder("Command or template with {{name}}"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        Self {
            workspace,
            search,
            editor,
            editing: None,
            group: None,
            selected: None,
            fields: Vec::new(),
            status: None,
        }
    }

    pub(super) fn choose(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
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
        window.on_next_frame(move |window, cx| focus.focus(window, cx));
        cx.notify();
    }

    fn delete(&mut self, command: &str, cx: &mut Context<Self>) {
        let result = preference_path("snippets.json")
            .and_then(|path| change_saved_snippet(&path, command, None));
        match result {
            Ok(saved) => {
                publish_snippets(saved, cx);
                self.selected = None;
                self.fields.clear();
                self.status = Some("Command deleted".into());
            }
            Err(error) => self.status = Some(format!("{error:#}").into()),
        }
        cx.notify();
    }

    fn save(&mut self, template: &str, window: &mut Window, cx: &mut Context<Self>) {
        let template = template.trim();
        let result = catalog::parameters(template).and_then(|_| {
            let path = preference_path("snippets.json")?;
            if let Some(Edit::Existing(original)) = &self.editing {
                let saved = change_saved_snippet(&path, original, Some(template))?;
                publish_snippets(saved, cx);
            } else {
                update_snippets(&path, template, false, cx)?;
            }
            Ok(())
        });
        match result {
            Ok(()) => {
                self.editing = None;
                self.group = Some(MY_COMMANDS);
                self.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.choose(
                    Entry {
                        name: template.into(),
                        template: template.into(),
                        group: MY_COMMANDS,
                    },
                    window,
                    cx,
                );
                self.status = Some("Saved to My commands".into());
            }
            Err(error) => self.status = Some(format!("{error:#}").into()),
        }
        cx.notify();
    }

    fn group_picker(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let selected = self.group;
        let view = cx.entity().downgrade();
        Button::new("command-library-group")
            .outline()
            .small()
            .label(selected.unwrap_or("All groups"))
            .dropdown_menu(move |menu, _, _| {
                std::iter::once(None)
                    .chain(GROUPS.into_iter().map(Some))
                    .fold(menu, |menu, group| {
                        let view = view.clone();
                        menu.item(
                            PopupMenuItem::new(group.unwrap_or("All groups"))
                                .checked(selected == group)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |library, cx| {
                                        library.group = group;
                                        cx.notify();
                                    });
                                }),
                        )
                    })
            })
    }

    fn editor(&self, cx: &mut Context<Self>) -> Div {
        let existing = matches!(self.editing, Some(Edit::Existing(_)));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Input::new(&self.editor).aria_label(if existing {
                "Edit command"
            } else {
                "New command"
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("command-library-save")
                            .small()
                            .primary()
                            .label(if existing {
                                "Save changes"
                            } else {
                                "Save to My commands"
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                let command = view.editor.read(cx).value();
                                view.save(&command, window, cx);
                            })),
                    )
                    .child(
                        Button::new("command-library-cancel")
                            .small()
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

    fn preview(&self, entry: &Entry, window: &Window, cx: &mut Context<Self>) -> Div {
        let values: Vec<_> = self
            .fields
            .iter()
            .map(|(name, input)| (name, input.read(cx).value()))
            .collect();
        let expanded = catalog::expand(&entry.template, |name| {
            values
                .iter()
                .find(|(key, _)| key.as_str() == name)
                .map(|(_, value)| value.as_ref())
        });
        let command = expanded.as_ref().ok();
        let preview: SharedString = command
            .map_or_else(|| entry.template.clone(), |command| (*command).clone())
            .into();
        let target = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).command_library_target(window, cx));
        let can_insert = target
            .as_ref()
            .is_some_and(|(_, terminal, _)| terminal.read(cx).accepts_library_command());
        let can_run =
            command.is_some_and(|command| catalog::powershell_payload(command).len() <= 30_000);
        let run = command.cloned();
        let insert = command.cloned();
        let copy = command.cloned();
        let template = entry.template.clone();
        let edit = entry.template.clone();
        let delete = entry.template.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.fields.iter().map(|(name, input)| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(name.clone())
                    .child(Input::new(input).small().aria_label(name.clone()))
            }))
            .child(plain_rows::track(
                div().py_1().font_family("Cascadia Mono").child(preview),
                Part::CommandPreview,
                cx,
            ))
            .children(expanded.err().map(|error| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(error.to_string())
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("command-library-run")
                            .small()
                            .primary()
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
                        Button::new("command-library-insert")
                            .small()
                            .outline()
                            .label("Put at the prompt")
                            .disabled(!can_insert || insert.is_none())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if let Some(command) = &insert {
                                    let _ = view.workspace.update(cx, |workspace, cx| {
                                        if let Some((index, terminal, focus)) =
                                            workspace.command_library_target(window, cx)
                                            && terminal.read(cx).accepts_library_command()
                                        {
                                            workspace.select_tab(index, window, cx);
                                            focus.focus(window, cx);
                                            terminal.update(cx, |terminal, cx| {
                                                terminal.insert_library_command(command, window, cx)
                                            });
                                        }
                                    });
                                }
                            })),
                    )
                    .child(
                        Button::new("command-library-copy")
                            .small()
                            .outline()
                            .label("Copy")
                            .disabled(copy.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(command) = &copy {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        command.clone(),
                                    ));
                                }
                            }),
                    )
                    .when(entry.group == MY_COMMANDS, |actions| {
                        actions
                            .child(
                                Button::new("command-library-edit")
                                    .small()
                                    .outline()
                                    .label("Edit")
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.begin_edit(Edit::Existing(edit.clone()), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("command-library-delete")
                                    .small()
                                    .ghost()
                                    .label("Delete")
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.delete(&delete, cx);
                                    })),
                            )
                    })
                    .when(entry.group != MY_COMMANDS, |actions| {
                        actions.child(
                            Button::new("command-library-save-copy")
                                .small()
                                .ghost()
                                .label("Copy to My commands")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.save(&template, window, cx)
                                })),
                        )
                    }),
            )
    }
}

impl Render for CommandLibrary {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value();
        let entries: Vec<_> = catalog::entries(saved_snippets(cx))
            .filter(|entry| catalog::matches(entry, &query, self.group))
            .collect();
        let muted = cx.theme().muted_foreground;
        let details = if self.editing.is_some() {
            Some(self.editor(cx))
        } else {
            self.selected
                .as_ref()
                .map(|entry| self.preview(entry, window, cx))
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w(px(160.)).child(
                            Input::new(&self.search)
                                .small()
                                .aria_label("Search commands"),
                        ),
                    )
                    .child(self.group_picker(cx))
                    .child(
                        Button::new("command-library-new")
                            .small()
                            .outline()
                            .label("New command")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.begin_edit(Edit::New, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .max_h(px(340.))
                    .when(entries.is_empty(), |list| {
                        list.child(div().py_2().text_color(muted).child("No matching commands"))
                    })
                    .children(entries.into_iter().enumerate().map(|(index, entry)| {
                        let selected = self.selected.as_ref() == Some(&entry);
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_1()
                            .py_2()
                            .cursor_pointer()
                            .hover(|style| style.bg(cx.theme().secondary))
                            .when(selected, |row| row.bg(cx.theme().secondary))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(entry.name.clone()),
                                    )
                                    .when(entry.name != entry.template, |label| {
                                        label.child(
                                            div()
                                                .truncate()
                                                .text_sm()
                                                .text_color(muted)
                                                .font_family("Cascadia Mono")
                                                .child(entry.template.clone()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted)
                                    .flex_none()
                                    .child(entry.group),
                            )
                            .when(!selected && index == 1, |row| {
                                plain_rows::track(row, Part::CommandEntry, cx)
                            })
                            .id(("command-library-entry", index))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.editing = None;
                                view.choose(entry.clone(), window, cx);
                            }))
                    }))
                    .map(|list| plain_rows::track(list, Part::CommandList, cx))
                    .id("command-library-list")
                    .overflow_y_scroll(),
            )
            .children(details)
            .children(
                self.status
                    .clone()
                    .map(|status| div().text_sm().text_color(muted).child(status)),
            )
    }
}

impl Workspace {
    fn command_library_target(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<(usize, Entity<TerminalView>, FocusHandle)> {
        let current = self.tabs.get(self.active)?.id();
        let origin = self.tool_returns.get(&current)?;
        let index = self.tabs.iter().position(|tab| tab.id() == *origin)?;
        let tab = self.tabs[index].terminal()?;
        let dock = tab.dock.read(cx);
        let (_, id, focus) = terminal_target(dock, window, cx, tab.last_focus.as_ref())?;
        let terminal = dock.panel(id)?.view().downcast::<TerminalView>().ok()?;
        Some((index, terminal, focus))
    }

    fn run_library_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::terminal_view::commands::valid_snippet(command) {
            return;
        }
        let payload = catalog::powershell_payload(command);
        if payload.len() > 30_000 {
            return;
        }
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
