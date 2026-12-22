use crate::terminal_core::{CellFlags, CursorShape, DisplayCell, Session, Viewport};
use crate::terminal_font::TerminalTypography;
use gpui_kit::component::ActiveTheme;
use gpui_kit::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

const HORIZONTAL_GUTTER: Pixels = px(3.);
const VERTICAL_GUTTER: Pixels = px(1.);

fn grid_bounds(bounds: Bounds<Pixels>, typography: TerminalTypography) -> Bounds<Pixels> {
    let padding = px(f32::from(typography.layout.padding));
    let x = (HORIZONTAL_GUTTER + padding).min(bounds.size.width / 2.);
    let y = (VERTICAL_GUTTER + padding).min(bounds.size.height / 2.);
    Bounds::new(
        point(bounds.origin.x + x, bounds.origin.y + y),
        size(bounds.size.width - x * 2., bounds.size.height - y * 2.),
    )
}
pub(crate) fn grid_size(
    bounds: Bounds<Pixels>,
    typography: TerminalTypography,
) -> crate::terminal_core::Size {
    let bounds = grid_bounds(bounds, typography);
    let cell = typography.cell;
    crate::terminal_core::Size {
        columns: ((bounds.size.width / cell.width) as u16).clamp(2, 500),
        rows: ((bounds.size.height / cell.height) as u16).clamp(1, 300),
    }
}

#[path = "../../../tests/smoke/terminal.rs"]
mod terminal_smoke;

pub const SMOKE_MARKER: &str = "__RELAY_GPUI_SMOKE__";

#[derive(Default)]
pub struct Frame {
    pub typography: TerminalTypography,
    pub viewport: Option<Viewport>,
    pub cells: Vec<DisplayCell>,
    pub bounds: Option<Bounds<Pixels>>,
    paint_text: String,
    resizing: bool,
    requested_size: Option<(u16, u16)>,
    smoke_reported: bool,
}

impl Frame {
    pub fn new(typography: TerminalTypography) -> Self {
        Self {
            typography,
            ..Self::default()
        }
    }

    pub fn has_blinking_cursor(&self) -> bool {
        self.viewport
            .is_some_and(|view| view.cursor.is_some() && view.cursor_blinking && !view.ended)
    }
}

pub struct TerminalOverlay {
    pub session: Arc<Session>,
    pub frame: Rc<RefCell<Frame>>,
    pub cursor_visible: bool,
    pub suggestion: Option<SharedString>,
}

impl Element for TerminalOverlay {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.).into(), relative(1.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut frame = self.frame.borrow_mut();
        let size = grid_size(bounds, frame.typography);
        let bounds = grid_bounds(bounds, frame.typography);
        frame.bounds = Some(bounds);
        let desired = (size.columns, size.rows);
        if !frame.resizing
            && frame.requested_size != Some(desired)
            && frame.viewport.is_some_and(|view| {
                !view.ended
                    && (view.columns, view.rows) != (usize::from(desired.0), usize::from(desired.1))
            })
        {
            frame.resizing = true;
            frame.requested_size = Some(desired);
            let frame = self.frame.clone();
            let session = Arc::downgrade(&self.session);
            let pane = window.current_view();
            let resize = cx.background_executor().spawn(async move {
                if let Some(session) = session.upgrade() {
                    session.resize(desired.0, desired.1)
                } else {
                    Ok(())
                }
            });
            window
                .spawn(cx, async move |cx| {
                    if let Err(error) = resize.await {
                        eprintln!("Terminal resize: {error}");
                    }
                    frame.borrow_mut().resizing = false;
                    let _ = cx.update(|_, cx| cx.notify(pane));
                })
                .detach();
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let frame = self.frame.borrow();
        let Some(view) = frame.viewport else {
            return;
        };
        let cell = frame.typography.cell;
        if let Some((row, col, shape)) = view.cursor {
            let grid = grid_bounds(bounds, frame.typography);
            let origin = point(
                grid.origin.x + cell.width * col as f32,
                grid.origin.y + cell.height * row as f32,
            );
            if let Some(text) = &self.suggestion {
                let run = TextRun {
                    len: text.len(),
                    font: frame.typography.font(),
                    color: Hsla::from(rgb(view.cursor_color)).opacity(0.55),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    text.clone(),
                    frame.typography.font_size_px(),
                    &[run],
                    Some(cell.width),
                );
                window.with_content_mask(Some(ContentMask { bounds: grid }), |window| {
                    let _ = line.paint(origin, cell.height, TextAlign::Left, None, window, cx);
                });
            }
            if !self.cursor_visible && view.cursor_blinking {
                return;
            }
            let cursor = match shape {
                CursorShape::Beam => Bounds::new(origin, size(px(2.), cell.height)),
                CursorShape::Underline => Bounds::new(
                    point(origin.x, origin.y + cell.height - px(2.)),
                    size(cell.width, px(2.)),
                ),
                _ => Bounds::new(origin, cell),
            };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(fill(cursor, rgba((view.cursor_color << 8) | 0x80)));
            });
        }
    }
}

pub struct TerminalGrid {
    pub frame: Rc<RefCell<Frame>>,
    pub selection: Option<(usize, usize)>,
    pub smoke: bool,
}

impl Render for TerminalGrid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame.clone();
        let selection = self.selection;
        let smoke = self.smoke.then(|| cx.entity().downgrade());
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                paint_grid(
                    &mut frame.borrow_mut(),
                    selection,
                    smoke.as_ref(),
                    bounds,
                    window,
                    cx,
                )
            },
        )
        .size_full()
    }
}

fn paint_grid(
    frame: &mut Frame,
    selection: Option<(usize, usize)>,
    smoke: Option<&WeakEntity<TerminalGrid>>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(grid) = smoke {
        terminal_smoke::check_painted_marker(frame, grid, window);
    }
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let background = frame
            .viewport
            .map_or(cx.theme().background, |view| rgb(view.background).into());
        window.paint_quad(fill(bounds, background));
        let bounds = grid_bounds(bounds, frame.typography);
        let Some(view) = frame.viewport else { return };
        let default_background = view.background;
        let typography = frame.typography;
        let font = typography.font();
        let selection_colors = view.selection_color.map(|background| {
            let red = background >> 16 & 0xff;
            let green = background >> 8 & 0xff;
            let blue = background & 0xff;
            let foreground = if 299 * red + 587 * green + 114 * blue >= 145_000 {
                0x000000
            } else {
                0xffffff
            };
            (background, foreground)
        });
        let text = &mut frame.paint_text;
        for (row, cells) in frame.cells.chunks_exact(view.columns).enumerate() {
            let index = row * view.columns;
            let y = bounds.origin.y + typography.cell.height * row as f32;
            paint_row(
                window,
                cx,
                point(bounds.origin.x, y),
                cells,
                &font,
                typography,
                text,
                default_background,
                index,
                selection,
                selection_colors,
            );
        }
    });
}

#[allow(
    clippy::too_many_arguments,
    reason = "Pass the row's borrowed paint inputs directly"
)]
fn paint_row(
    window: &mut Window,
    cx: &mut App,
    origin: Point<Pixels>,
    cells: &[DisplayCell],
    base_font: &Font,
    typography: TerminalTypography,
    text: &mut String,
    default_background: u32,
    first: usize,
    selection: Option<(usize, usize)>,
    selection_colors: Option<(u32, u32)>,
) {
    let cell_size = typography.cell;
    // Keep selection visible on terminal content without coloring its empty padding.
    // The selection range itself still includes blank lines when copied.
    let selection = selection.filter(|&(start, end)| start < first + cells.len() && end >= first);
    let selection = selection.and_then(|(start, end)| {
        let text_end = cells.iter().rposition(|cell| {
            cell.character != ' '
                || cell.combining[0] != '\0'
                || cell.background != default_background
                || cell.flags.contains(CellFlags::UNDERLINE)
        })?;
        let start = start.saturating_sub(first);
        let end = (end - first).min(text_end);
        (start <= end).then_some(start..=end)
    });
    let is_selected = |column: usize| {
        selection
            .as_ref()
            .is_some_and(|range| range.contains(&column))
    };
    let background = |column: usize| {
        if is_selected(column) {
            selection_colors.map_or(0x294969, |(background, _)| background)
        } else {
            cells[column].background
        }
    };
    let foreground = |column: usize| {
        if let Some((_, foreground)) = selection_colors
            && is_selected(column)
        {
            foreground
        } else {
            cells[column].foreground
        }
    };
    let mut column = 0;
    while column < cells.len() {
        let start = column;
        let color = background(start);
        column += 1;
        while column < cells.len() && background(column) == color {
            column += 1;
        }
        if color != default_background {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + cell_size.width * start as f32, origin.y),
                    size(cell_size.width * (column - start) as f32, cell_size.height),
                ),
                rgb(color),
            ));
        }
    }

    // Backgrounds and selection are already painted. Leave the trailing
    // text-free cells out of shaping, even when they have their own background.
    let Some(last_text_column) = cells.iter().rposition(|cell| has_visible_text(*cell)) else {
        return;
    };
    let cells = &cells[..=last_text_column];
    let ignored_font_styles = CellFlags::BOLD | CellFlags::ITALIC;
    let mut column = 0;
    while let Some(cell) = cells.get(column).copied() {
        let start = column;
        column += 1;
        if !has_visible_text(cell) {
            continue;
        }
        text.clear();
        cell.append_text(text);
        let foreground_color = foreground(start);
        let flags = cell.flags.difference(ignored_font_styles);
        if cell.character.is_ascii() && cell.combining[0] == '\0' {
            while let Some(next) = cells.get(column).copied() {
                if !next.character.is_ascii()
                    || next.combining[0] != '\0'
                    || foreground(column) != foreground_color
                    || next.flags.difference(ignored_font_styles) != flags
                {
                    break;
                }
                next.append_text(text);
                column += 1;
            }
            if !cell.flags.contains(CellFlags::UNDERLINE) {
                text.truncate(text.trim_end_matches(' ').len());
            }
        }
        let color = rgb(foreground_color).into();
        let run = TextRun {
            len: text.len(),
            font: base_font.clone(),
            color,
            background_color: None,
            underline: cell
                .flags
                .contains(CellFlags::UNDERLINE)
                .then(|| UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.),
                    wavy: false,
                }),
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            text.as_str().into(),
            typography.font_size_px(),
            &[run],
            text.is_ascii().then_some(cell_size.width),
        );
        let _ = line.paint(
            point(origin.x + cell_size.width * start as f32, origin.y),
            cell_size.height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

fn has_visible_text(cell: DisplayCell) -> bool {
    !cell.is_spacer()
        && !cell.flags.contains(CellFlags::HIDDEN)
        && (cell.character != ' '
            || cell.combining[0] != '\0'
            || cell.flags.contains(CellFlags::UNDERLINE))
}
