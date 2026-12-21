use super::*;
use anyhow::Context as _;
use std::{
    collections::VecDeque,
    io::{self, Read},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

const MAX_STREAMS: usize = 6;
const MAX_CONTEXTS: usize = 16;
const TAIL_BYTES: usize = 64 * 1024;
const PICKER_LIMIT: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pod {
    context: String,
    namespace: String,
    name: String,
    container: String,
}

impl Pod {
    fn label(&self) -> String {
        format!(
            "{} / {}/{} / {}",
            self.context, self.namespace, self.name, self.container
        )
    }

    fn command(&self, exe: &str, kubeconfig: Option<&str>) -> Command {
        let mut command = kubernetes::command(exe, kubeconfig);
        command.args([
            &format!("--context={}", self.context),
            &format!("--namespace={}", self.namespace),
            "logs",
            "--follow",
            "--tail=100",
            "--timestamps",
            &format!("--container={}", self.container),
            &format!("pod/{}", self.name),
        ]);
        command
    }
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

fn parse_pods(context: &str, bytes: &[u8]) -> Vec<Pod> {
    String::from_utf8_lossy(bytes)
        .lines()
        .flat_map(|line| {
            let mut fields = line.split('\t');
            let Some(namespace) = fields.next().filter(|name| valid_name(name)) else {
                return Vec::new();
            };
            let Some(name) = fields.next().filter(|name| valid_name(name)) else {
                return Vec::new();
            };
            fields
                .next()
                .unwrap_or_default()
                .split_ascii_whitespace()
                .filter(|name| valid_name(name))
                .map(|container| Pod {
                    context: context.into(),
                    namespace: namespace.into(),
                    name: name.into(),
                    container: container.into(),
                })
                .collect::<Vec<_>>()
        })
        .take(2000)
        .collect()
}

fn discover(
    exe: &str,
    kubeconfig: Option<&str>,
    context: &str,
    namespace: &str,
    cancel: &AtomicBool,
) -> anyhow::Result<Vec<Pod>> {
    let mut command = kubernetes::command(exe, kubeconfig);
    command.args([
        &format!("--context={context}"),
        "--request-timeout=10s",
        "get",
        "pods",
    ]);
    if namespace.is_empty() {
        command.arg("--all-namespaces");
    } else {
        command.arg(format!("--namespace={namespace}"));
    }
    command.args(["-o",r#"jsonpath={range .items[*]}{.metadata.namespace}{"\t"}{.metadata.name}{"\t"}{range .spec.containers[*]}{.name}{" "}{end}{"\n"}{end}"#]);
    let (success, stdout, stderr) =
        kubernetes::capture(&mut command, Duration::from_secs(12), || {
            cancel.load(Ordering::Relaxed)
        })?;
    anyhow::ensure!(
        success,
        "{}",
        clean(&stderr).chars().take(300).collect::<String>()
    );
    Ok(parse_pods(context, &stdout))
}

pub(super) struct LiveLogs {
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

#[derive(Default)]
struct Tail {
    text: VecDeque<u8>,
    revised: bool,
    truncated: bool,
}

impl Tail {
    fn append(&mut self, bytes: &[u8]) {
        let overflow = (self.text.len() + bytes.len()).saturating_sub(TAIL_BYTES);
        self.truncated |= overflow != 0;
        if overflow >= self.text.len() {
            let skip = overflow - self.text.len();
            self.text.clear();
            self.text.extend(&bytes[skip..]);
        } else {
            self.text.drain(..overflow);
            self.text.extend(bytes);
        }
        self.revised = true;
    }
    fn updated(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.revised) {
            return None;
        }
        let mut result = if self.truncated {
            "[Earlier output discarded]\n".to_owned()
        } else {
            String::new()
        };
        result.push_str(&clean(self.text.make_contiguous()));
        Some(result)
    }
}

fn clean(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .filter(|c| !c.is_control() || matches!(*c, '\n' | '\t'))
        .collect()
}

enum Update {
    Output(String),
    End(SharedString, Option<String>),
}

fn follow(
    mut command: Command,
    stop: &mpsc::Receiver<()>,
    send: &async_channel::Sender<Update>,
) -> anyhow::Result<()> {
    let (mut reader, writer) = io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let mut child = command.spawn().context("Could not start kubectl logs")?;
    drop(command);
    let job = match crate::forwards::Job::attach(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Could not manage kubectl logs");
        }
    };
    let tail = Arc::new(Mutex::new(Tail::default()));
    let buffer = tail.clone();
    let read = thread::Builder::new()
        .name("relay-pod-log-reader".into())
        .spawn(move || -> io::Result<()> {
            let mut chunk = [0_u8; 8192];
            loop {
                let size = reader.read(&mut chunk)?;
                if size == 0 {
                    return Ok(());
                }
                buffer.lock().unwrap().append(&chunk[..size]);
            }
        });
    let result = read
        .as_ref()
        .map_err(|error| anyhow::anyhow!("Could not read logs: {error}"))
        .and_then(|_| {
            loop {
                if send.is_closed() {
                    return Ok(SharedString::from("Stopped"));
                }
                if let Some(status) = child.try_wait()? {
                    return Ok(if status.success() {
                        "Ended".into()
                    } else {
                        format!("kubectl exited {status}").into()
                    });
                }
                if !send.is_full()
                    && let Some(text) = tail.lock().unwrap().updated()
                {
                    let _ = send.try_send(Update::Output(text));
                }
                if !matches!(
                    stop.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return Ok(SharedString::from("Stopped"));
                }
            }
        });
    drop(job);
    let _ = child.wait();
    if let Ok(read) = read {
        read.join()
            .map_err(|_| anyhow::anyhow!("Log reader stopped unexpectedly"))??;
    }
    let text = tail.lock().unwrap().updated();
    let _ = send.send_blocking(Update::End(result?, text));
    Ok(())
}

impl Workspace {
    pub(super) fn toggle_live_logs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kube_logs.take().is_none() {
            let namespace =
                cx.new(|cx| InputState::new(window, cx).placeholder("Namespace (optional)"));
            let filter = cx.new(|cx| {
                InputState::new(window, cx).placeholder("Filter context, pod, or container")
            });
            cx.subscribe(&filter, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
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
                    if let Some(logs) = workspace.kube_logs.as_mut().filter(|logs| logs.id == id)
                        && logs
                            .load
                            .as_ref()
                            .is_some_and(|load| Arc::ptr_eq(&load.0, &supervisor))
                    {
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
                if let Some(logs) = workspace.kube_logs.as_mut().filter(|logs| logs.id == id)
                    && logs
                        .load
                        .as_ref()
                        .is_some_and(|load| Arc::ptr_eq(&load.0, &supervisor))
                {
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

    pub(super) fn render_live_logs(&self, cx: &mut Context<Self>) -> Div {
        let logs = self.kube_logs.as_ref().expect("Open live logs");
        let filter = logs.filter.read(cx).value().to_lowercase();
        let targets = self.kubernetes_targets();
        let matching: Vec<_> = logs
            .pods
            .iter()
            .filter(|pod| targets.contains(&pod.context))
            .filter_map(|pod| {
                let label = pod.label();
                (filter.is_empty() || label.to_lowercase().contains(&filter))
                    .then_some((pod, label))
            })
            .take(PICKER_LIMIT + 1)
            .collect();
        let border = cx.theme().border;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p_1()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(div().w(px(175.)).child(Input::new(&logs.namespace).small()))
                    .child(
                        Button::new("reload-log-pods")
                            .small()
                            .label(if logs.load.is_some() {
                                "Loading pods"
                            } else {
                                "Find pods"
                            })
                            .disabled(logs.load.is_some() || targets.is_empty())
                            .on_click(cx.listener(|view, _, _, cx| view.load_log_pods(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.))
                            .child(Input::new(&logs.filter).small()),
                    )
                    .child(
                        Button::new("close-live-pod-logs")
                            .small()
                            .ghost()
                            .label("Close logs")
                            .on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.toggle_live_logs(window, cx)
                                }),
                            ),
                    ),
            )
            .children(logs.errors.iter().take(3).map(|error| {
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
            }))
            .child(
                div()
                    .id("log-pod-picker")
                    .max_h(px(155.))
                    .overflow_y_scroll()
                    .when(matching.is_empty(), |list| {
                        list.child(if targets.is_empty() {
                            "Select contexts to find pods."
                        } else if logs.load.is_some() {
                            "Loading pods..."
                        } else {
                            "No matching pods. Check your selection or click Find pods."
                        })
                    })
                    .children(matching.iter().take(PICKER_LIMIT).enumerate().map(
                        |(index, (pod, label))| {
                            let pod = (*pod).clone();
                            let disabled = logs.streams.len() >= MAX_STREAMS
                                || logs.streams.iter().any(|stream| stream.pod == pod);
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .px_1()
                                .child(div().min_w_0().truncate().text_xs().child(label.clone()))
                                .child(
                                    Button::new(("follow-pod", index))
                                        .small()
                                        .ghost()
                                        .label("Follow")
                                        .disabled(disabled)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.start_pod_log(pod.clone(), window, cx)
                                        })),
                                )
                        },
                    ))
                    .when(matching.len() > PICKER_LIMIT, |list| {
                        list.child(div().text_xs().child("Filter to find more pods."))
                    }),
            )
            .child(
                div()
                    .id("live-log-columns")
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .gap_1()
                    .when(logs.streams.is_empty(), |row| {
                        row.child(
                            div()
                                .text_sm()
                                .child("Select Follow beside a container to open its log stream."),
                        )
                    })
                    .children(logs.streams.iter().map(|stream| {
                        let id = stream.id;
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(305.))
                            .min_h_0()
                            .border_1()
                            .border_color(border)
                            .child(div().px_1().truncate().text_sm().child(stream.pod.label()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_1()
                                    .child(div().text_xs().child(stream.status.clone()))
                                    .when(stream.stop.is_some(), |bar| {
                                        bar.child(
                                            Button::new(("stop-pod-log", id))
                                                .xsmall()
                                                .ghost()
                                                .label("Stop")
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
                                            Button::new(("remove-pod-log", id))
                                                .xsmall()
                                                .ghost()
                                                .label("Remove")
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
                                        .h_full()
                                        .font_family("Cascadia Mono")
                                        .text_xs(),
                                ),
                            )
                    }))
                    .overflow_x_scrollbar(),
            )
    }
}

#[cfg(test)]
#[path = "../tests/unit/kube_logs.rs"]
mod tests;
