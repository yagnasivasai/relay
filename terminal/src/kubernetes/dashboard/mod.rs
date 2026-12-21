//! Kubernetes dashboard state and command lifecycle.

use crate::*;

mod picker;
mod results;

pub(crate) struct KubernetesRun {
    pub(crate) plan: kubernetes::RunPlan,
    pub(crate) rows: Vec<KubernetesRunRow>,
    pub(crate) active: usize,
    pub(crate) started: Instant,
    pub(crate) elapsed: Option<Duration>,
    pub(crate) log: Option<KubernetesRunLog>,
}

pub(crate) struct KubernetesRunLog {
    pub(crate) paths: Rc<RefCell<HashMap<String, PathBuf>>>,
    pub(crate) entries: async_channel::Sender<session_log::KubernetesLogEntry>,
}

pub(crate) struct KubernetesRunRow {
    pub(crate) context: String,
    pub(crate) checks: Option<Vec<kubernetes::CheckResult>>,
    pub(crate) single_output_expanded: bool,
    pub(crate) compare_output_expanded: bool,
}

impl KubernetesRunRow {
    pub(crate) fn output_expanded(&self, compare: bool) -> bool {
        if compare {
            self.compare_output_expanded
        } else {
            self.single_output_expanded
        }
    }
}

#[derive(Clone)]
pub(crate) struct KubernetesSidebarDrag {
    pub(crate) width: Pixels,
    pub(crate) start_x: Cell<Pixels>,
}

impl Render for KubernetesSidebarDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(crate) const MIN_KUBERNETES_COLUMN_WIDTH: Pixels = px(320.);
pub(crate) const COLLAPSED_KUBERNETES_COLUMN_WIDTH: Pixels = px(180.);

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct KubernetesView {
    pub(crate) layout: KubernetesResultLayout,
    pub(crate) resize_columns: bool,
    pub(crate) auto_refresh: bool,
    pub(crate) refresh_interval: kube_refresh::Interval,
}

impl Default for KubernetesView {
    fn default() -> Self {
        Self {
            layout: KubernetesResultLayout::Single,
            resize_columns: true,
            auto_refresh: false,
            refresh_interval: kube_refresh::Interval::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KubernetesResultLayout {
    Single,
    SideBySide,
    Grid,
}

#[derive(Clone)]
pub(crate) struct KubernetesColumnDrag {
    pub(crate) index: usize,
    pub(crate) initial_width: Cell<Option<Pixels>>,
    pub(crate) start_x: Cell<Pixels>,
}

impl Render for KubernetesColumnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl KubernetesRun {
    pub(crate) fn running(&self) -> bool {
        self.elapsed.is_none()
    }

    pub(crate) fn complete(&self, row: &KubernetesRunRow) -> bool {
        row.checks
            .as_ref()
            .is_some_and(|checks| checks.len() == self.plan.check_count())
    }

    pub(crate) fn can_retry(&self) -> bool {
        self.rows
            .iter()
            .any(|row| !self.complete(row) || row.checks.iter().flatten().any(|check| check.failed))
    }

    pub(crate) fn status(&self, row: &KubernetesRunRow) -> kubernetes::Status {
        if self.complete(row) {
            kubernetes::Status::of(row.checks.as_deref())
        } else {
            kubernetes::Status::Pending
        }
    }

    pub(crate) fn log_path(&self, index: usize) -> Option<PathBuf> {
        let context = &self.rows.get(index)?.context;
        self.log.as_ref()?.paths.borrow().get(context).cloned()
    }
}

mod contexts;
mod controls;
mod output;
mod presets;
mod runs;
mod sidebar;
mod toolbar;
