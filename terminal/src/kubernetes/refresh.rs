use crate::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Interval {
    Five,
    Ten,
    #[default]
    Thirty,
    Sixty,
}

impl Interval {
    pub(crate) fn seconds(self) -> u64 {
        match self {
            Self::Five => 5,
            Self::Ten => 10,
            Self::Thirty => 30,
            Self::Sixty => 60,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RunKey {
    started: Instant,
    interval: Interval,
}

pub(crate) struct Refresh {
    key: RunKey,
    _task: Task<()>,
}

impl Workspace {
    fn kube_refresh_key(&self) -> Option<RunKey> {
        if !self.kubernetes_view.auto_refresh
            || !matches!(
                self.tabs.get(self.active),
                Some(WorkspaceTab::Kubernetes(_))
            )
            || self.broadcast_open
            || self.forwards_open
            || self.profiles_open
            || self.kube_logs.is_some()
            || self.kubernetes_load.is_some()
        {
            return None;
        }
        let run = self.kubernetes_run.as_ref()?;
        let Some(Ok(contexts)) = &self.kubernetes_contexts else {
            return None;
        };
        if run.running()
            || run.rows.is_empty()
            || run.rows.iter().any(|row| {
                !run.complete(row)
                    || !self.kubernetes_selected.contains(&row.context)
                    || !contexts.contains(&row.context)
            })
            || self.kubernetes_selected.len() != run.rows.len()
        {
            return None;
        }
        Some(RunKey {
            started: run.started,
            interval: self.kubernetes_view.refresh_interval,
        })
    }

    pub(crate) fn sync_kube_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.kube_refresh_key() else {
            self.kube_refresh = None;
            return;
        };
        if self
            .kube_refresh
            .as_ref()
            .is_some_and(|refresh| refresh.key == key)
        {
            return;
        }
        let tick = cx
            .background_executor()
            .timer(Duration::from_secs(key.interval.seconds()));
        self.kube_refresh = Some(Refresh {
            key,
            _task: cx.spawn(async move |view, cx| {
                tick.await;
                let started = Instant::now();
                let Ok(Some((count, updates))) = view.update(cx, |workspace, cx| {
                    if workspace.kube_refresh_key() != Some(key) {
                        return None;
                    }
                    let run = workspace.kubernetes_run.as_ref()?;
                    let count = run.rows.len();
                    let mut jobs = Vec::new();
                    for index in 0..run.plan.check_count() {
                        jobs.extend(
                            run.rows
                                .iter()
                                .enumerate()
                                .map(|(row_index, row)| (row_index, row.context.clone(), index)),
                        );
                    }
                    Some((
                        count,
                        dispatch_checks(
                            jobs,
                            run.plan.clone(),
                            workspace.kubectl_executable.clone(),
                            workspace.kubeconfig.clone(),
                            cx,
                        ),
                    ))
                }) else {
                    return;
                };
                // Keep current results, layout, and selected context visible during the refresh.
                let mut checks: Vec<Vec<_>> = (0..count).map(|_| Vec::new()).collect();
                while let Ok((row, check)) = updates.recv().await {
                    checks[row].push(check);
                }
                let _ = view.update(cx, |workspace, cx| {
                    if workspace.kube_refresh_key() != Some(key) {
                        return;
                    }
                    if let Some(run) = &mut workspace.kubernetes_run {
                        for (row, mut checks) in run.rows.iter_mut().zip(checks) {
                            checks.sort_unstable_by_key(|check| check.index);
                            row.checks = Some(checks);
                        }
                        run.started = started;
                        run.elapsed = Some(started.elapsed());
                        cx.notify();
                    }
                });
            }),
        });
    }
}

pub(crate) fn dispatch_checks(
    jobs: Vec<(usize, String, usize)>,
    plan: kubernetes::RunPlan,
    executable: String,
    kubeconfig: Option<String>,
    cx: &App,
) -> async_channel::Receiver<(usize, kubernetes::CheckResult)> {
    let (queue, tasks) = async_channel::unbounded();
    let (results, updates) = async_channel::unbounded();
    let workers = jobs.len().min(4);
    for job in jobs {
        let _ = queue.try_send(job);
    }
    queue.close();
    for _ in 0..workers {
        let (tasks, results) = (tasks.clone(), results.clone());
        let (plan, executable, kubeconfig) = (plan.clone(), executable.clone(), kubeconfig.clone());
        cx.background_executor()
            .spawn(async move {
                while let Ok((row, context, index)) = tasks.recv().await {
                    if results.is_closed() {
                        break;
                    }
                    let check = kubernetes::run_check(
                        &executable,
                        kubeconfig.as_deref(),
                        &context,
                        &plan,
                        index,
                        || results.is_closed(),
                    );
                    if results.send((row, check)).await.is_err() {
                        break;
                    }
                }
            })
            .detach();
    }
    updates
}

pub(crate) fn settings(
    menu: PopupMenu,
    current: KubernetesView,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let toggle = workspace.clone();
    menu.item(
        PopupMenuItem::new("Auto-refresh")
            .checked(current.auto_refresh)
            .on_click(move |_, window, cx| {
                let _ = toggle.update(cx, |view, cx| {
                    view.kubernetes_view.auto_refresh = !view.kubernetes_view.auto_refresh;
                    view.save_kubernetes_view(window, cx);
                });
            }),
    )
    .submenu(
        format!("Refresh interval ({}s)", current.refresh_interval.seconds()),
        window,
        cx,
        move |menu, _, _| {
            [
                Interval::Five,
                Interval::Ten,
                Interval::Thirty,
                Interval::Sixty,
            ]
            .into_iter()
            .fold(menu, |menu, interval| {
                let workspace = workspace.clone();
                menu.item(
                    PopupMenuItem::new(format!("{} seconds", interval.seconds()))
                        .checked(current.refresh_interval == interval)
                        .on_click(move |_, window, cx| {
                            let _ = workspace.update(cx, |view, cx| {
                                view.kubernetes_view.refresh_interval = interval;
                                view.save_kubernetes_view(window, cx);
                            });
                        }),
                )
            })
        },
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/app/kube_refresh.rs"]
mod tests;
