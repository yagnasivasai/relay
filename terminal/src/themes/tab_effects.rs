//! Flame silhouettes and lightning for the active workspace tab.

use gpui_kit::{IntoElement, PathBuilder, Point, Rgba, Styled, canvas, point, px};
use std::f32::consts::TAU;

pub(super) fn tab_flames(phase: f32, scale: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = f32::from(bounds.size.width);
            let steps = (width / 2.).ceil() as usize;
            let base = bounds.bottom() - px(1.);
            let time = phase * TAU;
            let max_height = f32::from(bounds.size.height) * 0.42 * scale;
            for (layer, shift, color) in [
                (
                    1.,
                    0.,
                    Rgba {
                        r: 0.93,
                        g: 0.19,
                        b: 0.04,
                        a: 0.83,
                    },
                ),
                (
                    0.68,
                    0.5,
                    Rgba {
                        r: 1.,
                        g: 0.43,
                        b: 0.03,
                        a: 0.95,
                    },
                ),
                (
                    0.34,
                    0.9,
                    Rgba {
                        r: 1.,
                        g: 0.78,
                        b: 0.19,
                        a: 0.95,
                    },
                ),
            ] {
                let mut flame = PathBuilder::fill();
                flame.move_to(point(bounds.left(), base));
                for step in 0..=steps {
                    let x = width * step as f32 / steps.max(1) as f32;
                    let tongues = (x * 0.37 / scale + 0.65 * (time * 2. + x * 0.09).sin() + shift)
                        .sin()
                        .max(0.)
                        .powi(3);
                    let flicker = 0.74 + 0.26 * (time * 3. + x * 0.21).sin();
                    let height = max_height * layer * (0.18 + 0.82 * tongues * flicker);
                    flame.line_to(point(bounds.left() + px(x), base - px(height)));
                }
                flame.line_to(point(bounds.right(), base));
                flame.close();
                if let Ok(flame) = flame.build() {
                    window.paint_path(flame, color);
                }
            }
        },
    )
    .size_full()
}

pub(super) fn tab_lightning(phase: f32, scale: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let flash = (1. - (phase - 0.12).abs() / 0.12)
                .max(0.)
                .max(0.65 * (1. - (phase - 0.31).abs() / 0.11).max(0.));
            if flash == 0. {
                return;
            }
            let width = f32::from(bounds.size.width);
            let height = (f32::from(bounds.size.height).min(30.) * scale)
                .min(f32::from(bounds.size.height) * 1.4);
            let segments = (width / 8.).ceil().max(2.) as usize;
            let strike = if phase < 0.23 { 0. } else { 2. };
            let bolt = |index: usize| -> Point<_> {
                let progress = index as f32 / segments as f32;
                let jitter = (index as f32 * 12.9898 + strike).sin();
                point(
                    bounds.left() + px(2. + (width - 4.).max(0.) * progress),
                    bounds.bottom() - px(height * (0.22 + 0.12 * jitter)),
                )
            };
            for (stroke, color) in [
                (
                    4.,
                    Rgba {
                        r: 0.17,
                        g: 0.49,
                        b: 1.,
                        a: 0.45 * flash,
                    },
                ),
                (
                    1.3,
                    Rgba {
                        r: 0.75,
                        g: 0.94,
                        b: 1.,
                        a: flash,
                    },
                ),
            ] {
                let mut path = PathBuilder::stroke(px(stroke * scale));
                path.move_to(bolt(0));
                for index in 1..=segments {
                    path.line_to(bolt(index));
                }
                let fork = bolt(segments / 2);
                path.move_to(fork);
                path.line_to(fork + point(px(width * 0.1), px(-height * 0.10)));
                path.line_to(fork + point(px(width * 0.17), px(-height * 0.33)));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size_full()
}
