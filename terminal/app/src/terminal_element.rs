use crate::terminal_font::TerminalTypography;
use gpui_kit::*;
use relay_terminal_core::{CellFlags, CursorShape, DisplayCell, Session, Viewport};
use std::{cell::RefCell, rc::Rc, sync::Arc};

const HORIZONTAL_GUTTER: Pixels = px(5.);
const VERTICAL_GUTTER: Pixels = px(2.);

fn grid_bounds(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let x = HORIZONTAL_GUTTER.min(bounds.size.width / 2.);
    let y = VERTICAL_GUTTER.min(bounds.size.height / 2.);
    Bounds::new(
        point(bounds.origin.x + x, bounds.origin.y + y),
        size(bounds.size.width - x * 2., bounds.size.height - y * 2.),
    )
}
pub(crate) fn grid_size(bounds: Bounds<Pixels>, cell: Size<Pixels>) -> relay_terminal_core::Size {
    let bounds = grid_bounds(bounds);
    relay_terminal_core::Size {
        columns: ((bounds.size.width / cell.width) as u16).clamp(2, 500),
        rows: ((bounds.size.height / cell.height) as u16).clamp(1, 300),
    }
}

pub const SMOKE_MARKER: &str = "__RELAY_GPUI_SMOKE__";

#[derive(Default)]
pub struct Frame {
    pub typography: TerminalTypography,
    pub viewport: Option<Viewport>,
    pub cells: Vec<DisplayCell>,
    pub bounds: Option<Bounds<Pixels>>,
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
        let size = grid_size(bounds, frame.typography.cell);
        let bounds = grid_bounds(bounds);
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
        _: &mut App,
    ) {
        let frame = self.frame.borrow();
        let Some(view) = frame.viewport else {
            return;
        };
        let cell = frame.typography.cell;
        if let Some((row, col, shape)) = view.cursor
            && (self.cursor_visible || !view.cursor_blinking)
        {
            let grid = grid_bounds(bounds);
            let origin = point(
                grid.origin.x + cell.width * col as f32,
                grid.origin.y + cell.height * row as f32,
            );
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
    if let Some(grid) = smoke
        && !frame.smoke_reported
        && let Some(view) = frame.viewport
        && let Some(row) = frame.cells.chunks_exact(view.columns).position(|row| {
            row.iter()
                .take(SMOKE_MARKER.len())
                .map(|cell| cell.character)
                .eq(SMOKE_MARKER.chars())
        })
    {
        frame.smoke_reported = true;
        let cell = frame.typography.cell;
        let origin = grid_bounds(bounds).origin;
        let position = point(
            origin.x + cell.width * 0.5,
            origin.y + cell.height * (row as f32 + 0.5),
        );
        let start = row * view.columns;
        let expected = Some((start, start + SMOKE_MARKER.len() - 1));
        let grid = grid.clone();
        window.on_next_frame(move |window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::none(),
                    click_count: 2,
                    first_mouse: false,
                }),
                cx,
            );
            match grid.read_with(cx, |grid, _| grid.selection) {
                Ok(selection) if selection == expected => {
                    println!("GPUI double-click selected the ConPTY smoke marker");
                }
                result => {
                    eprintln!("GPUI double-click selection failed: {result:?}");
                    cx.quit();
                    return;
                }
            }
            println!("GPUI painted the ConPTY smoke marker");
            cx.quit();
        });
    }
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let default_background = frame
            .viewport
            .map_or(crate::appearance::TERMINAL_BACKGROUND, |view| {
                view.background
            });
        window.paint_quad(fill(bounds, rgb(default_background)));
        let bounds = grid_bounds(bounds);
        let Some(view) = frame.viewport else { return };
        let typography = frame.typography;
        let font = typography.font();
        let mut text = String::with_capacity(view.columns);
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
                &mut text,
                default_background,
                index,
                selection,
            );
        }
    });
}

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
) {
    let cell_size = typography.cell;
    // Keep selection visible on terminal content without coloring its empty padding.
    // The selection range itself still includes blank lines when copied.
    let selection = selection.filter(|&(start, end)| start < first + cells.len() && end >= first);
    let text_end = selection.and_then(|_| {
        cells.iter().rposition(|cell| {
            cell.character != ' '
                || cell.combining[0] != '\0'
                || cell.background != default_background
                || cell.flags.contains(CellFlags::UNDERLINE)
        })
    });
    let background = |column: usize| {
        if text_end.is_some_and(|end| column <= end)
            && selection.is_some_and(|(start, end)| (start..=end).contains(&(first + column)))
        {
            0x294969
        } else {
            cells[column].background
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
        if cell.character.is_ascii() && cell.combining[0] == '\0' {
            while let Some(next) = cells.get(column).copied() {
                if !next.character.is_ascii()
                    || next.combining[0] != '\0'
                    || next.foreground != cell.foreground
                    || next.flags.difference(ignored_font_styles)
                        != cell.flags.difference(ignored_font_styles)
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
        let color = rgb(cell.foreground).into();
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
