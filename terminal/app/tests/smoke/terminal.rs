use super::*;

fn marker_row(frame: &Frame) -> Option<usize> {
    frame
        .cells
        .chunks_exact(frame.viewport?.columns)
        .position(|row| {
            row.iter()
                .take(SMOKE_MARKER.len())
                .map(|cell| cell.character)
                .eq(SMOKE_MARKER.chars())
        })
}

pub(super) fn check_painted_marker(
    frame: &mut Frame,
    grid: &WeakEntity<TerminalGrid>,
    window: &mut Window,
) {
    if !frame.smoke_reported && marker_row(frame).is_some() {
        frame.smoke_reported = true;
        let grid = grid.clone();
        window.on_next_frame(move |window, cx| {
            // The first viewport resize can change cell indices between paint and this callback.
            let position = grid
                .read_with(cx, |grid, _| {
                    let frame = grid.frame.borrow();
                    let row = marker_row(&frame)?;
                    let origin = frame.bounds?.origin;
                    let cell = frame.typography.cell;
                    Some(point(
                        origin.x + cell.width * 0.5,
                        origin.y + cell.height * (row as f32 + 0.5),
                    ))
                })
                .ok()
                .flatten();
            let Some(position) = position else {
                eprintln!("GPUI smoke marker is no longer visible");
                cx.quit();
                return;
            };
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
            match grid.read_with(cx, |grid, _| {
                grid.selection
                    .and_then(|(start, end)| {
                        grid.frame.borrow().cells.get(start..=end).map(|cells| {
                            cells
                                .iter()
                                .map(|cell| cell.character)
                                .eq(SMOKE_MARKER.chars())
                        })
                    })
                    .unwrap_or(false)
            }) {
                Ok(true) => {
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
}
