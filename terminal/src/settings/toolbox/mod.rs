use crate::broadcast::plain_rows::{self, Part};
use crate::*;
use gpui_component::switch::Switch;

mod calculators;
mod network;

use calculators::{CRON_PRESETS, Cron, Subnet};
use network::{METHODS, Request};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tool {
    Network,
    Subnet,
    Api,
    Cron,
}

impl Tool {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Network => "Ping and traceroute",
            Self::Subnet => "Subnet calculator",
            Self::Api => "API tester",
            Self::Cron => "Cron helper",
        }
    }
}

pub(super) struct Toolbox {
    tool: Tool,
    host: Entity<InputState>,
    subnet: Entity<InputState>,
    member: Entity<InputState>,
    split: Entity<InputState>,
    url: Entity<InputState>,
    headers: Entity<TextareaState>,
    body: Entity<TextareaState>,
    method: &'static str,
    redirects: bool,
    schedule: Entity<InputState>,
    command: Entity<InputState>,
    results: HashMap<Tool, SharedString>,
    pending: Option<Tool>,
}

impl Toolbox {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder, value, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        Self {
            tool: Tool::Network,
            host: input("Host name or address", "", window, cx),
            subnet: input(
                "Address with prefix or netmask",
                "192.168.1.0/24",
                window,
                cx,
            ),
            member: input("Address to check", "", window, cx),
            split: input("Split prefix, e.g. 26", "", window, cx),
            url: input("https://", "", window, cx),
            headers: cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6)),
            body: cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 8)),
            method: "GET",
            redirects: false,
            schedule: input("minute hour day month weekday", "30 2 * * *", window, cx),
            command: input("Command", "", window, cx),
            results: HashMap::new(),
            pending: None,
        }
    }

    pub(super) fn select(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = tool;
        cx.notify();
    }

    pub(super) fn result(
        &mut self,
        tool: Tool,
        result: anyhow::Result<String>,
        cx: &mut Context<Self>,
    ) {
        self.results.insert(
            tool,
            result.unwrap_or_else(|error| format!("{error:#}")).into(),
        );
        cx.notify();
    }

    fn start(
        &mut self,
        tool: Tool,
        run: impl FnOnce() -> anyhow::Result<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() {
            return;
        }
        self.pending = Some(tool);
        self.results.remove(&tool);
        let work = cx.background_executor().spawn(async move { run() });
        cx.spawn(async move |toolbox, cx| {
            let result = work.await;
            let _ = toolbox.update(cx, |toolbox, cx| {
                toolbox.pending = None;
                toolbox.result(tool, result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn request(&self, cx: &App) -> anyhow::Result<Request> {
        Request::new(
            self.method,
            &self.url.read(cx).value(),
            &self.headers.read(cx).value(),
            &self.body.read(cx).value(),
            self.redirects,
        )
    }

    fn cron_line(&self, cx: &App) -> anyhow::Result<String> {
        let schedule = self.schedule.read(cx).value();
        Cron::parse(&schedule)?;
        let command = self.command.read(cx).value();
        anyhow::ensure!(
            !command.trim().is_empty() && !command.contains(['\n', '\r']),
            "Enter a single cron command"
        );
        Ok(format!("{} {}", schedule.trim(), command.trim()))
    }

    fn network_panel(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(field("Host name or address", &self.host))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children(
                        [(false, "Ping"), (true, "Traceroute")].map(|(trace, label)| {
                            Button::new(label)
                                .outline()
                                .label(label)
                                .disabled(self.pending.is_some())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    let host = view.host.read(cx).value().to_string();
                                    view.start(
                                        Tool::Network,
                                        move || network::diagnostic(&host, trace),
                                        cx,
                                    );
                                }))
                        }),
                    ),
            )
    }

    fn subnet_panel(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(field("Address with prefix or netmask", &self.subnet))
            .child(field("Membership address (optional)", &self.member))
            .child(field("Split prefix (optional)", &self.split))
            .child(
                Button::new("calculate-subnet")
                    .primary()
                    .label("Calculate")
                    .on_click(cx.listener(|view, _, _, cx| {
                        let result =
                            Subnet::parse(&view.subnet.read(cx).value()).and_then(|subnet| {
                                subnet.describe(
                                    &view.member.read(cx).value(),
                                    &view.split.read(cx).value(),
                                )
                            });
                        view.result(Tool::Subnet, result, cx);
                    })),
            )
    }

    fn api_panel(&self, cx: &mut Context<Self>) -> Div {
        let entity = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("api-method")
                            .outline()
                            .label(self.method)
                            .dropdown_menu(move |menu, _, _| {
                                METHODS.into_iter().fold(menu, |menu, method| {
                                    let entity = entity.clone();
                                    menu.item(PopupMenuItem::new(method).on_click(
                                        move |_, _, cx| {
                                            let _ = entity.update(cx, |view, cx| {
                                                view.method = method;
                                                cx.notify();
                                            });
                                        },
                                    ))
                                })
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.url).small().aria_label("Request URL")),
                    ),
            )
            .child(
                div()
                    .child("Headers, one per line")
                    .child(Textarea::new(&self.headers).aria_label("Request headers")),
            )
            .child(
                div()
                    .child("Request body")
                    .child(Textarea::new(&self.body).aria_label("Request body")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("Follow redirects")
                    .child(
                        Switch::new("api-redirects")
                            .checked(self.redirects)
                            .accessibility_label("Follow redirects")
                            .on_change(cx.listener(|view, enabled: &bool, _, cx| {
                                view.redirects = *enabled;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("api-send")
                            .primary()
                            .label("Send")
                            .disabled(self.pending.is_some())
                            .on_click(cx.listener(|view, _, _, cx| match view.request(cx) {
                                Ok(request) => view.start(Tool::Api, move || request.send(), cx),
                                Err(error) => view.result(Tool::Api, Err(error), cx),
                            })),
                    )
                    .child(
                        Button::new("api-copy")
                            .outline()
                            .label("Copy as curl")
                            .on_click(cx.listener(|view, _, _, cx| match view.request(cx) {
                                Ok(request) => {
                                    let config = request.config().replace('\'', "''");
                                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                        "'{config}' | curl.exe -q --config -"
                                    )));
                                }
                                Err(error) => view.result(Tool::Api, Err(error), cx),
                            })),
                    ),
            )
    }

    fn cron_panel(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(field(
                "Schedule (minute, hour, day, month, weekday)",
                &self.schedule,
            ))
            .child(div().flex().flex_wrap().gap_1().children(CRON_PRESETS.map(
                |(label, schedule)| {
                    Button::new(label)
                        .small()
                        .outline()
                        .label(label)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.schedule
                                .update(cx, |input, cx| input.set_value(schedule, window, cx));
                            view.results.remove(&Tool::Cron);
                            cx.notify();
                        }))
                },
            )))
            .child(field("Command", &self.command))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("cron-preview")
                            .primary()
                            .label("Preview next runs")
                            .on_click(cx.listener(|view, _, _, cx| {
                                let result =
                                    Cron::parse(&view.schedule.read(cx).value()).map(|schedule| {
                                        let Some(schedule) = schedule else {
                                            return "Runs when the cron daemon starts.".into();
                                        };
                                        let runs =
                                            schedule.next(time::OffsetDateTime::now_utc(), 6);
                                        if runs.is_empty() {
                                            return "No runs found in the next eight years (UTC)."
                                                .into();
                                        }
                                        let mut summary = String::from("Next runs (UTC)");
                                        for run in runs {
                                            summary.push_str(&format!(
                                                "\n{} {:02}:{:02}",
                                                run.date(),
                                                run.hour(),
                                                run.minute()
                                            ));
                                        }
                                        summary
                                    });
                                view.result(Tool::Cron, result, cx);
                            })),
                    )
                    .child(
                        Button::new("cron-copy")
                            .outline()
                            .label("Copy crontab line")
                            .on_click(cx.listener(|view, _, _, cx| match view.cron_line(cx) {
                                Ok(line) => cx.write_to_clipboard(ClipboardItem::new_string(line)),
                                Err(error) => view.result(Tool::Cron, Err(error), cx),
                            })),
                    ),
            )
    }
}

fn field(label: &'static str, state: &Entity<InputState>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(label)
        .child(Input::new(state).small().aria_label(label))
}

impl Render for Toolbox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = match self.tool {
            Tool::Network => self.network_panel(cx),
            Tool::Subnet => self.subnet_panel(cx),
            Tool::Api => self.api_panel(cx),
            Tool::Cron => self.cron_panel(cx),
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(plain_rows::track(
                panel,
                Part::SettingsStack(self.tool.label()),
                cx,
            ))
            .when(self.pending == Some(self.tool), |panel| {
                panel.child("Running…")
            })
            .when_some(self.results.get(&self.tool).cloned(), |panel, result| {
                let copied = result.clone();
                panel
                    .child(
                        Button::new("copy-toolbox-result")
                            .small()
                            .ghost()
                            .label("Copy result")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string()))
                            }),
                    )
                    .child(plain_rows::track(
                        div().font_family("Cascadia Mono").text_sm().child(result),
                        Part::ToolResult,
                        cx,
                    ))
            })
            .map(|body| plain_rows::track(body, Part::SettingsStack("Tool results"), cx))
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/toolbox.rs"]
mod tests;
