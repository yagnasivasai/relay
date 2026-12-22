//! Run scheduling, cancellation, results, and session recording.

use super::KubernetesRunLog;
use crate::*;

impl Workspace {
    pub(crate) fn kubernetes_targets(&self) -> Vec<String> {
        match &self.kubernetes_contexts {
            Some(Ok(contexts)) => contexts
                .iter()
                .filter(|context| self.kubernetes_selected.contains(*context))
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn run_kubernetes(
        &mut self,
        plan: kubernetes::RunPlan,
        targets: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty()
            || self
                .kubernetes_run
                .as_ref()
                .is_some_and(KubernetesRun::running)
        {
            return;
        }
        let rows = targets
            .into_iter()
            .map(|context| KubernetesRunRow {
                context,
                checks: None,
                single_output_expanded: matches!(plan, kubernetes::RunPlan::Custom { .. }),
                compare_output_expanded: false,
            })
            .collect();
        if let Some(previous) = self.kubernetes_run.take() {
            self.kubernetes_history.insert(0, previous);
            self.kubernetes_history.truncate(12);
        }
        let log = Self::start_kubernetes_log(&plan, cx);
        self.kubernetes_run = Some(KubernetesRun {
            plan,
            rows,
            active: 0,
            started: Instant::now(),
            elapsed: None,
            log: Some(log),
        });
        self.start_kubernetes_checks(cx);
    }

    fn start_kubernetes_log(
        plan: &kubernetes::RunPlan,
        cx: &mut Context<Self>,
    ) -> KubernetesRunLog {
        let (entries, pending) = async_channel::unbounded();
        let (ready, paths_ready) = async_channel::unbounded();
        let paths = Rc::new(RefCell::new(HashMap::new()));
        let saved_paths = Rc::clone(&paths);
        let label = plan.label().to_owned();
        let scope = plan.scope().to_owned();
        let recording = cx
            .background_executor()
            .spawn(session_log::record_kubernetes_run(
                label, scope, pending, ready,
            ));
        cx.spawn(async move |workspace, cx| {
            while let Ok((context, path)) = paths_ready.recv().await {
                saved_paths.borrow_mut().insert(context, path);
                let _ = workspace.update(cx, |_, cx| cx.notify());
            }
            if let Err(error) = recording.await {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.config_status =
                        Some(format!("Could not record Kubernetes run: {error}").into());
                    cx.notify();
                });
            }
        })
        .detach();
        KubernetesRunLog { paths, entries }
    }

    pub(crate) fn retry_kubernetes_checks(&mut self, cx: &mut Context<Self>) {
        let Some(run) = &mut self.kubernetes_run else {
            return;
        };
        if run.running() || !run.can_retry() {
            return;
        }
        for checks in run.rows.iter_mut().filter_map(|row| row.checks.as_mut()) {
            checks.retain(|check| !check.failed);
        }
        self.start_kubernetes_checks(cx);
    }

    pub(crate) fn stop_kubernetes_checks(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &mut self.kubernetes_run
            && run.running()
        {
            self.kubernetes_task = None;
            run.elapsed = Some(run.started.elapsed());
            cx.notify();
        }
    }

    fn start_kubernetes_checks(&mut self, cx: &mut Context<Self>) {
        self.kube_refresh = None;
        let Some(run) = &mut self.kubernetes_run else {
            return;
        };
        let mut jobs = Vec::new();
        for index in 0..run.plan.check_count() {
            for (row_index, row) in run.rows.iter().enumerate() {
                if !row
                    .checks
                    .iter()
                    .flatten()
                    .any(|check| check.index == index)
                {
                    jobs.push((row_index, row.context.clone(), index));
                }
            }
        }
        run.started = Instant::now();
        run.elapsed = None;
        let updates = kube_refresh::dispatch_checks(
            jobs,
            run.plan.clone(),
            self.kubectl_executable.clone(),
            self.kubeconfig.clone(),
            cx,
        );
        let log_results = run.log.as_ref().map(|log| log.entries.clone());
        self.kubernetes_task = Some(cx.spawn(async move |workspace, cx| {
            while let Ok((row_index, check)) = updates.recv().await {
                if workspace
                    .update(cx, |workspace, cx| {
                        if let Some(row) = workspace
                            .kubernetes_run
                            .as_mut()
                            .and_then(|run| run.rows.get_mut(row_index))
                        {
                            if let Some(log_results) = &log_results
                                && !log_results.is_closed()
                            {
                                let _ = log_results.try_send(session_log::KubernetesLogEntry {
                                    context: row.context.clone(),
                                    command: check.command.clone(),
                                    summary: check.summary.clone(),
                                    output: check.output.clone(),
                                });
                            }
                            let checks = row.checks.get_or_insert_with(Vec::new);
                            let position =
                                checks.partition_point(|result| result.index < check.index);
                            checks.insert(position, check);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = workspace.update(cx, |workspace, cx| {
                if let Some(run) = &mut workspace.kubernetes_run {
                    run.elapsed = Some(run.started.elapsed());
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(crate) fn run_kubernetes_command(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.kubernetes_input else {
            return;
        };
        let value = input.read(cx).value();
        if kubernetes::command_suggestion(&value).is_none()
            && let Ok(plan) = kubernetes::custom_plan(&value)
        {
            workspace_smoke::record_kubernetes_command_submission(cx);
            self.run_kubernetes(plan, self.kubernetes_targets(), cx);
        }
    }
}
