use crate::ui::RelayStyle as _;
use crate::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread;

const MAX_STREAMS: usize = 6;
const MAX_CONTEXTS: usize = 16;
const TAIL_BYTES: usize = 64 * 1024;
const PICKER_LIMIT: usize = 80;
const FILTER_THRESHOLD: usize = 10;

pub(crate) struct LiveLogs {
    namespace: Entity<InputState>,
    filter: Entity<InputState>,
    pods: Vec<Pod>,
    streams: Vec<Stream>,
    errors: Vec<String>,
    load: Option<Discovery>,
    id: EntityId,
    next_id: usize,
}

struct Discovery(Arc<AtomicBool>);
impl Drop for Discovery {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

struct Stream {
    id: usize,
    pod: Pod,
    stop: Option<mpsc::Sender<()>>,
    output: Entity<TextareaState>,
    status: SharedString,
}

mod discovery;
#[path = "../../../../tests/smoke/log_picker.rs"]
pub(crate) mod picker_smoke;
mod worker;

#[cfg(test)]
use discovery::parse_pods;
use discovery::{Pod, discover, valid_name};
#[cfg(test)]
use worker::Tail;
use worker::{Update, follow};

// The picker is bounded; allocate owned labels and pod copies only for the
// rows it can actually display, not for every nonmatching discovered container.
fn matching_pods(
    pods: &[Pod],
    targets: &[String],
    filter: &str,
    streams: &[Stream],
) -> Vec<(Pod, String, bool)> {
    let mut label = String::new();
    let mut folded = String::new();
    pods.iter()
        .filter(|pod| targets.contains(&pod.context))
        .filter_map(|pod| {
            pod.write_label(&mut label);
            if !ui::matches_filter(&label, filter, &mut folded) {
                return None;
            }
            let disabled =
                streams.len() >= MAX_STREAMS || streams.iter().any(|stream| &stream.pod == pod);
            Some((pod.clone(), label.clone(), disabled))
        })
        .take(PICKER_LIMIT + 1)
        .collect()
}

impl Workspace {
    fn current_log_discovery(
        &mut self,
        id: EntityId,
        cancel: &Arc<AtomicBool>,
    ) -> Option<&mut LiveLogs> {
        self.kube_logs.as_mut().filter(|logs| {
            logs.id == id
                && logs
                    .load
                    .as_ref()
                    .is_some_and(|load| Arc::ptr_eq(&load.0, cancel))
        })
    }

    pub(crate) fn toggle_live_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kube_logs.take().is_none() {
            let namespace =
                cx.new(|cx| InputState::new(window, cx).placeholder("Namespace (optional)"));
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter results"));
            ui::notify_on_input_change(&filter, cx);
            let id = namespace.entity_id();
            self.kube_logs = Some(LiveLogs {
                namespace,
                filter,
                pods: Vec::new(),
                streams: Vec::new(),
                errors: Vec::new(),
                load: None,
                id,
                next_id: 0,
            });
            if !self.kubernetes_targets().is_empty() {
                self.load_log_pods(cx);
            }
        }
        let focus = self
            .kube_logs
            .as_ref()
            .map(|logs| logs.namespace.focus_handle(cx))
            .or_else(|| {
                self.kubernetes_input
                    .as_ref()
                    .map(|input| input.focus_handle(cx))
            });
        if let Some(focus) = focus {
            ui::focus_next_frame(window, focus);
        }
        cx.notify();
    }

    fn load_log_pods(&mut self, cx: &mut Context<Self>) {
        let contexts = self.kubernetes_targets();
        let Some(logs) = &mut self.kube_logs else {
            return;
        };
        logs.load = None;
        logs.errors.clear();
        logs.pods.clear();
        let namespace = logs.namespace.read(cx).value().trim().to_owned();
        if contexts.is_empty()
            || contexts.len() > MAX_CONTEXTS
            || (!namespace.is_empty() && !valid_name(&namespace))
        {
            logs.errors.push(format!("Select 1 to {MAX_CONTEXTS} contexts and enter a valid namespace, or leave it blank."));
            cx.notify();
            return;
        }
        let id = logs.id;
        let cancel = Arc::new(AtomicBool::new(false));
        logs.load = Some(Discovery(cancel.clone()));
        let exe = self.kubectl_executable.clone();
        let kubeconfig = self.kubeconfig.clone();
        let supervisor = cancel.clone();
        let (send, receive) = async_channel::bounded(MAX_CONTEXTS);
        let jobs = async_channel::unbounded();
        for context in contexts {
            let _ = jobs.0.try_send(context);
        }
        jobs.0.close();
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let (cancel, send, jobs, exe, kubeconfig, namespace) = (
                    cancel.clone(),
                    send.clone(),
                    jobs.1.clone(),
                    exe.clone(),
                    kubeconfig.clone(),
                    namespace.clone(),
                );
                cx.background_executor().spawn(async move {
                    while let Ok(context) = jobs.recv().await {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let result =
                            discover(&exe, kubeconfig.as_deref(), &context, &namespace, &cancel);
                        if send.send((context, result)).await.is_err() {
                            break;
                        }
                    }
                })
            })
            .collect();
        drop(send);
        cx.spawn(async move |view, cx| {
            let _workers = workers;
            while let Ok((context, result)) = receive.recv().await {
                let _ = view.update(cx, |workspace, cx| {
                    if let Some(logs) = workspace.current_log_discovery(id, &supervisor) {
                        match result {
                            Ok(mut pods) => {
                                logs.pods.append(&mut pods);
                                logs.pods.sort_unstable_by(|a, b| {
                                    (&a.context, &a.namespace, &a.name, &a.container).cmp(&(
                                        &b.context,
                                        &b.namespace,
                                        &b.name,
                                        &b.container,
                                    ))
                                });
                            }
                            Err(error) => logs.errors.push(format!("{context}: {error}")),
                        }
                        cx.notify();
                    }
                });
            }
            let _ = view.update(cx, |workspace, cx| {
                if let Some(logs) = workspace.current_log_discovery(id, &supervisor) {
                    logs.load = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn start_pod_log(&mut self, pod: Pod, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.kubernetes_targets();
        let Some(logs) = &mut self.kube_logs else {
            return;
        };
        if !targets.contains(&pod.context)
            || logs.streams.len() >= MAX_STREAMS
            || logs.streams.iter().any(|s| s.pod == pod)
        {
            return;
        }
        let (stop, cancel) = mpsc::channel();
        let (sender, updates) = async_channel::bounded(2);
        let command = pod.command(&self.kubectl_executable, self.kubeconfig.as_deref());
        let output = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(false));
        let panel_id = logs.id;
        let id = logs.next_id;
        logs.next_id += 1;
        let worker = thread::Builder::new()
            .name("relay-pod-log".into())
            .spawn(move || {
                if let Err(error) = follow(command, &cancel, &sender) {
                    let _ = sender
                        .send_blocking(Update::End("Failed".into(), Some(format!("{error:#}"))));
                }
            });
        match worker {
            Ok(_) => logs.streams.push(Stream {
                id,
                pod,
                stop: Some(stop),
                output,
                status: "Following".into(),
            }),
            Err(error) => {
                logs.errors.push(error.to_string());
                cx.notify();
                return;
            }
        }
        window
            .spawn(cx, {
                let view = cx.entity().downgrade();
                async move |cx| {
                    while let Ok(update) = updates.recv().await {
                        let result = cx.update(|window, cx| {
                            view.update(cx, |workspace, cx| {
                                let Some(stream) = workspace
                                    .kube_logs
                                    .as_mut()
                                    .filter(|logs| logs.id == panel_id)
                                    .and_then(|logs| {
                                        logs.streams.iter_mut().find(|stream| stream.id == id)
                                    })
                                else {
                                    return false;
                                };
                                let text = match update {
                                    Update::Output(text) => Some(text),
                                    Update::End(status, text) => {
                                        stream.status = status;
                                        stream.stop = None;
                                        text
                                    }
                                };
                                if let Some(text) = text {
                                    stream.output.update(cx, |output, cx| {
                                        output.set_value(text, window, cx);
                                        output.set_scroll_y_f64(-10_000_000., cx);
                                    });
                                }
                                cx.notify();
                                true
                            })
                        });
                        if !matches!(result, Ok(Ok(true))) {
                            break;
                        }
                    }
                }
            })
            .detach();
        cx.notify();
    }

    pub(crate) fn render_live_logs(&self, cx: &mut Context<Self>) -> Div {
        let logs = self.kube_logs.as_ref().expect("Open live logs");
        let filter = logs.filter.read(cx).value().to_lowercase();
        let targets = self.kubernetes_targets();
        let mut menu_items = matching_pods(&logs.pods, &targets, &filter, &logs.streams);
        let more_pods = menu_items.len() > PICKER_LIMIT;
        let matching_count = menu_items.len();
        menu_items.truncate(PICKER_LIMIT);
        // Keep an active query editable even when it matches no containers.
        let show_filter = !filter.is_empty() || matching_count > FILTER_THRESHOLD;
        let picker_min = px(208.);
        let pods_label = match menu_items.len() {
            0 => "Pods".to_owned(),
            1 => "Pods · 1 container".to_owned(),
            count if more_pods => format!("Pods · {count}+ containers"),
            count => format!("Pods · {count} containers"),
        };
        let hint = if targets.is_empty() {
            Some("Select a cluster to find pods.")
        } else if !menu_items.is_empty() {
            logs.streams
                .is_empty()
                .then_some("Select a container from Pods to follow its logs.")
        } else if logs.load.is_some() {
            Some("Looking for pods…")
        } else if !filter.is_empty() {
            Some("No matches. Clear the filter or try a different name.")
        } else {
            logs.errors
                .is_empty()
                .then_some("No pods found. Check the namespace and select Find pods.")
        };
        let workspace = cx.entity().downgrade();
        crate::panel_layout::track(div(), crate::panel_layout::Part::LiveLogsPanel, cx)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p(ui::space::XS)
            .gap(ui::space::XS)
            .child(
                picker_smoke::track_toolbar(div(), cx)
                    .flex()
                    .flex_wrap()
                    .gap(ui::space::XS)
                    .items_center()
                    .child(
                        div()
                            .w(px(175.))
                            .child(ui::input(&logs.namespace).aria_label("Pod namespace")),
                    )
                    .child(
                        ui::button("reload-log-pods")
                            .label(if logs.load.is_some() {
                                "Loading pods"
                            } else {
                                "Find pods"
                            })
                            .disabled(logs.load.is_some() || targets.is_empty())
                            .on_click(cx.listener(|view, _, _, cx| view.load_log_pods(cx))),
                    )
                    .child(
                        div().flex_1().min_w(picker_min).max_w(px(460.)).child(
                            ui::button("log-pod-menu")
                                .min_w(picker_min)
                                .w_full()
                                .outline()
                                .icon(Icon::new(IconName::ChevronDown))
                                .label(pods_label)
                                .accessibility_label("Choose a container to follow")
                                .disabled(menu_items.is_empty())
                                .dropdown_menu(move |mut menu, window, cx| {
                                    for (pod, label, disabled) in &menu_items {
                                        let (pod, workspace) = (pod.clone(), workspace.clone());
                                        menu = menu.item(
                                            dropdown_smoke::menu_item(label, cx)
                                                .disabled(*disabled)
                                                .on_click(move |_, window, cx| {
                                                    let _ = workspace.update(cx, |view, cx| {
                                                        view.start_pod_log(pod.clone(), window, cx)
                                                    });
                                                }),
                                        );
                                    }
                                    if more_pods {
                                        menu = menu.item(
                                            PopupMenuItem::new(
                                                "Filter results to see more containers.",
                                            )
                                            .disabled(true),
                                        );
                                    }
                                    let viewport = window.viewport_size();
                                    let width =
                                        (viewport.width - ui::space::XL).clamp(px(0.), px(760.));
                                    menu.min_w(width)
                                        .max_w(width)
                                        .max_h((viewport.height * 0.65).min(px(560.)))
                                        .scrollable(true)
                                }),
                        ),
                    )
                    .when(show_filter, |bar| {
                        bar.child(
                            div().w(px(224.)).min_w_0().child(
                                ui::search(
                                    &logs.filter,
                                    "Filter by context, namespace, pod, or container",
                                )
                                .cleanable(true),
                            ),
                        )
                    })
                    .child(
                        ui::button("close-live-pod-logs")
                            .ghost()
                            .label("Close logs")
                            .on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.toggle_live_logs(window, cx)
                                }),
                            ),
                    ),
            )
            .children(hint.map(|message| ui::empty_state(cx).child(message)))
            .children(logs.errors.iter().take(3).map(|error| {
                div()
                    .caption_text()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            }))
            .child(
                div()
                    .id("live-log-columns")
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .gap(ui::density(cx).section_gap())
                    .children(logs.streams.iter().map(|stream| {
                        let id = stream.id;
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(305.))
                            .min_h_0()
                            .gap(ui::space::XS)
                            .child(
                                div()
                                    .px(ui::space::XS)
                                    .truncate()
                                    .section_heading(cx)
                                    .child(stream.pod.label()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px(ui::space::XS)
                                    .child(div().caption_text().child(stream.status.clone()))
                                    .when(stream.stop.is_some(), |bar| {
                                        bar.child(
                                            ui::button(("stop-pod-log", id))
                                                .xsmall()
                                                .ghost()
                                                .label("Stop")
                                                .accessibility_label(format!(
                                                    "Stop logs for {}",
                                                    stream.pod.label()
                                                ))
                                                .disabled(stream.status.as_str() == "Stopping")
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    if let Some(stream) =
                                                        view.kube_logs.as_mut().and_then(|logs| {
                                                            logs.streams
                                                                .iter_mut()
                                                                .find(|stream| stream.id == id)
                                                        })
                                                        && let Some(stop) = &stream.stop
                                                    {
                                                        let _ = stop.send(());
                                                        stream.status = "Stopping".into();
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                    })
                                    .when(stream.stop.is_none(), |bar| {
                                        bar.child(
                                            ui::button(("remove-pod-log", id))
                                                .xsmall()
                                                .ghost()
                                                .label("Remove")
                                                .accessibility_label(format!(
                                                    "Remove logs for {}",
                                                    stream.pod.label()
                                                ))
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    if let Some(logs) = &mut view.kube_logs {
                                                        logs.streams
                                                            .retain(|stream| stream.id != id);
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                div().flex_1().min_h_0().child(
                                    Textarea::new(&stream.output)
                                        .readonly(true)
                                        .appearance(false)
                                        .aria_label(format!("Logs for {}", stream.pod.label()))
                                        .h_full()
                                        .font_family(ui::tokens::CODE_FONT)
                                        .caption_text(),
                                ),
                            )
                    }))
                    .overflow_x_scrollbar(),
            )
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kube_logs.rs"]
mod tests;
