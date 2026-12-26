use super::{Broadcast, Row};
use crate::*;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Part {
    BroadcastColumns,
    BroadcastOutput(usize),
    BroadcastHeader(usize),
    TunnelForm,
    TunnelFields,
    KubernetesResourceRow,
    KubernetesPortRow,
    ForwardList,
    ForwardHeading,
    ForwardRow(usize),
    ForwardActions(usize),
    SettingsPage(&'static str),
    SettingsStack(&'static str),
    SettingsOption(&'static str),
    ConnectionFolder,
    CommandList,
    CommandEntry,
    CommandPreview,
    ToolResult,
    Toolbar,
    ContextCard(usize),
    ContextHeader(usize),
    PodRow,
    CheckSummary,
    CommandOutput,
}

#[derive(Default)]
struct PlainRows {
    checks: RefCell<HashMap<Part, bool>>,
    status_left: RefCell<HashMap<Part, Pixels>>,
    child_bounds: RefCell<HashMap<Part, Vec<Bounds<Pixels>>>>,
}
impl Global for PlainRows {}

pub(crate) fn begin(cx: &mut App) {
    cx.set_global(PlainRows::default());
}

pub(crate) fn seed_broadcast(panel: &mut Broadcast) {
    panel.rows = [
        ("Fixture A", "Exit 0", "sample output"),
        ("Fixture B", "Exit 1", "sample error"),
    ]
    .map(|(label, status, text)| Row {
        label: label.into(),
        result: Some((status.into(), text.into())),
    })
    .into();
}

// Inspect the actual row styles, then require a layout pass with visible children.
// Selection, status colors and resizable splitters are separate child elements.
pub(crate) fn track(mut element: Div, part: Part, cx: &App) -> Div {
    if !cx.has_global::<PlainRows>() {
        return element;
    }
    let style = element.style();
    let plain = style.background.is_none()
        && style.border_widths.top.is_none()
        && style.border_widths.bottom.is_none()
        && style.border_widths.left.is_none()
        && style.border_widths.right.is_none()
        && style.corner_radii.top_left.is_none()
        && style.corner_radii.top_right.is_none()
        && style.corner_radii.bottom_left.is_none()
        && style.corner_radii.bottom_right.is_none();
    element.on_children_prepainted(move |bounds, _, cx| {
        let visible = |rect: &Bounds<Pixels>| rect.size.width > px(0.) && rect.size.height > px(0.);
        let layout = match part {
            Part::BroadcastColumns => matches!(bounds.as_slice(), [first, second, ..]
                if visible(first) && visible(second) && first.right() < second.left()),
            Part::SettingsPage(_) => matches!(bounds.as_slice(), [title, panel]
                if visible(title) && visible(panel)
                    && (panel.top() - title.bottom() - crate::ui::density(cx).section_gap()).abs() <= px(1.)
                    && (title.left() - panel.left()).abs() <= px(1.)),
            Part::SettingsStack(_) => {
                bounds.len() >= 2
                    && bounds.iter().all(visible)
                    && bounds
                        .windows(2)
                        .all(|pair| pair[0].bottom() < pair[1].top())
            }
            Part::CommandList => matches!(bounds.as_slice(), [first, second, ..]
                if visible(first) && visible(second) && first.bottom() <= second.top() + px(1.)),
            Part::SettingsOption(_) | Part::CommandPreview | Part::ToolResult => {
                matches!(bounds.as_slice(), [content] if visible(content))
            }
            Part::ConnectionFolder | Part::CommandEntry => {
                matches!(bounds.as_slice(), [label, detail, ..]
                    if visible(label) && visible(detail) && label.right() <= detail.left()
                        && (label.center().y - detail.center().y).abs() <= px(1.))
            }
            Part::BroadcastHeader(_) | Part::ForwardHeading | Part::ForwardRow(_) => {
                matches!(bounds.as_slice(), [label, status]
                if visible(label) && visible(status) && label.right() < status.left()
                    && (label.center().y - status.center().y).abs() <= px(1.))
            }
            Part::TunnelForm | Part::ForwardList => {
                matches!(bounds.as_slice(), [first, second, third, ..]
                if visible(first) && visible(second) && visible(third)
                    && first.bottom() < second.top() && second.bottom() < third.top())
            }
            Part::TunnelFields | Part::KubernetesResourceRow | Part::KubernetesPortRow => {
                // The picker and port fields may wrap onto a second line.
                bounds.len() >= 3
                    && bounds.iter().all(visible)
                    && bounds.windows(2).all(|pair| {
                        pair[0].right() <= pair[1].left() + px(1.)
                            || pair[0].bottom() <= pair[1].top() + px(1.)
                    })
            }
            Part::ForwardActions(0) => matches!(bounds.as_slice(), [status, stop]
                if visible(status) && visible(stop) && status.right() < stop.left()
                    && (status.center().y - stop.center().y).abs() <= px(1.)),
            Part::ForwardActions(_) => matches!(bounds.as_slice(), [status] if visible(status)),
            Part::BroadcastOutput(_)
            | Part::ContextCard(_)
            | Part::CheckSummary
            | Part::CommandOutput => matches!(bounds.as_slice(), [header, body, ..]
                    if visible(header) && visible(body) && header.bottom() <= body.top() + px(1.)),
            Part::PodRow => {
                bounds.len() == 6
                    && bounds.iter().all(visible)
                    && bounds
                        .windows(2)
                        .all(|pair| pair[0].right() <= pair[1].left() + px(1.))
            }
            Part::ContextHeader(_) | Part::Toolbar => {
                bounds.len() >= 3 && bounds.iter().take(3).all(visible)
            }
        };
        let probe = cx.global::<PlainRows>();
        if let (Part::ForwardHeading | Part::ForwardRow(_), Some(status)) = (part, bounds.get(1)) {
            probe.status_left.borrow_mut().insert(part, status.left());
        }
        if matches!(
            part,
            Part::SettingsPage(_)
                | Part::SettingsStack(_)
                | Part::SettingsOption(_)
                | Part::BroadcastColumns
                | Part::TunnelFields
                | Part::KubernetesResourceRow
        ) {
            probe.child_bounds.borrow_mut().insert(part, bounds);
        }
        probe.checks.borrow_mut().insert(part, plain && layout);
    })
}

pub(crate) fn check_settings_alignment(
    cx: &App,
    page: &'static str,
    content: Bounds<Pixels>,
) -> anyhow::Result<Bounds<Pixels>> {
    let geometry = cx.global::<PlainRows>().child_bounds.borrow();
    let panel = geometry
        .get(&Part::SettingsPage(page))
        .and_then(|children| children.get(1))
        .copied()
        .ok_or_else(|| anyhow::anyhow!("Missing Settings panel for {page}"))?;
    let left = panel.left() - content.left();
    let right = content.right() - panel.right();
    anyhow::ensure!(
        left > px(0.) && right > px(0.) && (left - right).abs() <= px(2.),
        "{page} has uneven content margins: left {left:?}, right {right:?}"
    );
    // A capped reading column has additional outer space on large displays.
    if content.size.width <= crate::ui::tokens::SETTINGS_CONTENT {
        anyhow::ensure!(
            (left - crate::ui::density(cx).page()).abs() <= px(2.),
            "{page} has unexpected page padding: {left:?} at {:?}",
            content.size.width
        );
    }
    for (part, children) in geometry.iter() {
        if !matches!(part, Part::SettingsStack(_) | Part::SettingsOption(_)) {
            continue;
        }
        for (index, row) in children.iter().enumerate() {
            // Settings scrolls vertically; horizontal drift and clipping are regressions.
            anyhow::ensure!(
                (row.left() - panel.left()).abs() <= px(1.)
                    && row.right() <= panel.right() + px(1.),
                "{page}: {part:?} row {index} is misaligned or too wide: {row:?}, panel {panel:?}"
            );
        }
    }
    Ok(panel)
}

pub(crate) fn require(cx: &App, part: Part) -> anyhow::Result<()> {
    let rows = cx.global::<PlainRows>().checks.borrow();
    anyhow::ensure!(
        rows.get(&part) == Some(&true),
        "Plain row check failed for {part:?}: expected visible, aligned content without a panel border, fill or rounded corners. Recorded: {rows:?}"
    );
    Ok(())
}

pub(crate) async fn verify_responsive(
    cx: &mut AsyncWindowContext,
    forwarding: Option<bool>,
) -> anyhow::Result<()> {
    let original = cx.update(|window, _| window.viewport_size())?;
    let mut wide = None;
    let wide_width = f32::from(crate::workspace_smoke::WIDE_WIDTH);
    for width in [wide_width, 620., wide_width] {
        cx.update(|window, cx| {
            begin(cx);
            window.refresh();
        })?;
        crate::workspace_smoke::resize_and_paint(cx, size(px(width), original.height)).await?;
        cx.update(|window, cx| {
            let probe = cx.global::<PlainRows>();
            let geometry = probe.child_bounds.borrow();
            let viewport = window.viewport_size().width;
            let metric = if let Some(kube) = forwarding {
                check_forwards(cx, kube)?;
                let fields = if kube {
                    Part::KubernetesResourceRow
                } else {
                    Part::TunnelFields
                };
                require(cx, fields)?;
                let controls = &geometry[&fields];
                anyhow::ensure!(
                    controls
                        .iter()
                        .all(|field| field.left() >= px(0.) && field.right() <= viewport + px(1.))
                        && (width > 620.
                            || controls
                                .iter()
                                .any(|field| field.top() >= controls[0].bottom())),
                    "{fields:?} clipped or failed to wrap at {width}px"
                );
                probe.status_left.borrow()[&Part::ForwardHeading]
            } else {
                check_broadcast(cx)?;
                let columns = &geometry[&Part::BroadcastColumns];
                anyhow::ensure!(
                    (columns[0].size.width - columns[1].size.width).abs() <= px(1.)
                        && (columns[0].top() - columns[1].top()).abs() <= px(1.)
                        && (columns[0].bottom() - columns[1].bottom()).abs() <= px(1.),
                    "Broadcast output columns are uneven at {width}px"
                );
                columns[0].size.width
            };
            let initial = *wide.get_or_insert(metric);
            anyhow::ensure!(
                if width < wide_width {
                    metric < initial
                } else {
                    (metric - initial).abs() <= px(2.)
                },
                "Panel geometry failed to resize or recover at {width}px: {metric:?} vs {initial:?}"
            );
            Ok::<_, anyhow::Error>(())
        })??;
    }
    crate::workspace_smoke::resize_and_paint(cx, original).await
}

pub(crate) fn check_forwards(cx: &App, kube: bool) -> anyhow::Result<()> {
    if kube {
        require(cx, Part::KubernetesResourceRow)?;
        require(cx, Part::KubernetesPortRow)?;
    } else {
        require(cx, Part::TunnelForm)?;
    }
    require(cx, Part::ForwardList)?;
    require(cx, Part::ForwardHeading)?;
    let positions = cx.global::<PlainRows>().status_left.borrow();
    let heading = positions[&Part::ForwardHeading];
    for index in 0..2 {
        require(cx, Part::ForwardRow(index))?;
        require(cx, Part::ForwardActions(index))?;
        anyhow::ensure!(
            (positions[&Part::ForwardRow(index)] - heading).abs() <= px(1.),
            "Forward row {index} did not align with the Status heading: {positions:?}"
        );
    }
    println!("GPUI {} plain rows passed", crate::forwarding::title(kube));
    Ok(())
}

pub(crate) fn check_broadcast(cx: &App) -> anyhow::Result<()> {
    require(cx, Part::BroadcastColumns)?;
    for index in 0..2 {
        require(cx, Part::BroadcastHeader(index))?;
        require(cx, Part::BroadcastOutput(index))?;
    }
    println!("GPUI SSH broadcast plain rows passed");
    Ok(())
}

pub(crate) fn check_dashboard(cx: &App) -> anyhow::Result<()> {
    for part in [
        Part::Toolbar,
        Part::PodRow,
        Part::CheckSummary,
        Part::CommandOutput,
    ] {
        require(cx, part)?;
    }
    for index in 0..4 {
        require(cx, Part::ContextHeader(index))?;
        require(cx, Part::ContextCard(index))?;
    }
    println!("GPUI Kubernetes dashboard plain rows passed");
    Ok(())
}
