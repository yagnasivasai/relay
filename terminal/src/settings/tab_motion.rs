//! Shared active-tab animation preferences and the slider dialog.

use crate::ui::RelayStyle as _;
use crate::*;
use appearance::TabAnimation;
use gpui_component::slider::{Slider, SliderState};

#[path = "../../../tests/smoke/tab_motion.rs"]
pub(crate) mod smoke;

// Retain the old preference path so saved Wave values become the shared values.
const PREFERENCE: &str = "wave-settings.json";
const MIN: u16 = 50;
const MAX_SIZE: u16 = 150;
const MAX_SPEED: u16 = 200;

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(crate) struct TabMotionSettings {
    pub(crate) effect: Option<TabAnimation>,
    size: u16,
    speed: u16,
}

impl Default for TabMotionSettings {
    fn default() -> Self {
        Self {
            effect: None,
            size: 100,
            speed: 100,
        }
    }
}

impl Global for TabMotionSettings {}

impl TabMotionSettings {
    pub(crate) fn load() -> gpui_kit::Result<Self> {
        let settings: Self = read_json(&preference_path(PREFERENCE)?)?;
        Ok(Self {
            effect: settings.effect,
            size: settings.size.clamp(MIN, MAX_SIZE),
            speed: settings.speed.clamp(MIN, MAX_SPEED),
        })
    }

    pub(crate) fn scale(self) -> f32 {
        f32::from(self.size) / 100.
    }

    pub(crate) fn duration(self, base_millis: u64) -> Duration {
        Duration::from_millis(base_millis * 100 / u64::from(self.speed))
    }
}

pub(crate) struct TabMotionSliders {
    path: Option<PathBuf>,
    effect: TabAnimation,
    size: Entity<SliderState>,
    speed: Entity<SliderState>,
}

impl TabMotionSliders {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let settings = *cx.global::<TabMotionSettings>();
        let effect = *cx.global::<TabAnimation>();
        let size = cx.new(|_| {
            SliderState::new()
                .min(f32::from(MIN))
                .max(f32::from(MAX_SIZE))
                .step(5.)
                .default_value(f32::from(settings.size))
        });
        let speed = cx.new(|_| {
            SliderState::new()
                .min(f32::from(MIN))
                .max(f32::from(MAX_SPEED))
                .step(5.)
                .default_value(f32::from(settings.speed))
        });
        cx.observe(&size, |_, _, cx| cx.notify()).detach();
        cx.observe(&speed, |_, _, cx| cx.notify()).detach();
        Self {
            path: None,
            effect,
            size,
            speed,
        }
    }

    fn settings(&self, cx: &App) -> TabMotionSettings {
        TabMotionSettings {
            effect: Some(self.effect),
            size: self.size.read(cx).value().end() as u16,
            speed: self.speed.read(cx).value().end() as u16,
        }
    }

    fn select_effect(&mut self, effect: TabAnimation, cx: &mut Context<Self>) {
        self.effect = effect;
        cx.notify();
    }
}

impl Render for TabMotionSliders {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings(cx);
        let accent = cx.theme().ring;
        let effect = self.effect;
        let controls = cx.entity().downgrade();
        let row = |label: &'static str, percentage: u16, state: &Entity<SliderState>| {
            div()
                .flex()
                .flex_col()
                .gap(ui::space::SM)
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(label)
                        .child(format!("{percentage}%")),
                )
                .child(Slider::new(state).w_full().accessibility_label(label))
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::density(cx).section_gap())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(ui::space::SM)
                    .child(
                        connections_smoke::track(div(), "cancel tab animation", 0, cx).child(
                            ui::button("cancel-tab-motion")
                                .label("Cancel")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    let settings = *cx.global::<TabMotionSettings>();
                                    view.effect = *cx.global::<TabAnimation>();
                                    view.size.update(cx, |state, cx| {
                                        state.set_value(f32::from(settings.size), window, cx)
                                    });
                                    view.speed.update(cx, |state, cx| {
                                        state.set_value(f32::from(settings.speed), window, cx)
                                    });
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        connections_smoke::track(div(), "apply tab animation", 0, cx).child(
                            ui::button("apply-tab-motion")
                                .primary()
                                .label("Apply")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    let settings = view.settings(cx);
                                    let result = view
                                        .path
                                        .clone()
                                        .map_or_else(|| preference_path(PREFERENCE), Ok)
                                        .and_then(|path| {
                                            if let Some(parent) = path.parent() {
                                                std::fs::create_dir_all(parent)?;
                                            }
                                            write_json(&path, &settings)
                                        });
                                    if let Err(error) = result {
                                        crate::ui::toast(
                                            window,
                                            cx,
                                            gpui_component::notification::NotificationType::Error,
                                            &format!(
                                                "Could not save tab animation settings: {error}"
                                            ),
                                        );
                                        return;
                                    }
                                    cx.set_global(settings);
                                    cx.set_global(view.effect);
                                    cx.refresh_windows();
                                })),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::space::XS)
                    .child(div().field_label().child("Effect"))
                    .child(
                        connections_smoke::track(div(), "tab animation effect", 0, cx).child(
                            ui::button("tab-motion-effect")
                                .outline()
                                .label(effect.label())
                                .icon(Icon::new(IconName::ChevronDown))
                                .accessibility_label(format!("Effect, {}", effect.label()))
                                .dropdown_menu(move |mut menu, _, _| {
                                    for option in TabAnimation::ALL {
                                        let controls = controls.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(option.label())
                                                .checked(effect == option)
                                                .on_click(move |_, _, cx| {
                                                    let _ = controls.update(cx, |view, cx| {
                                                        view.select_effect(option, cx)
                                                    });
                                                }),
                                        );
                                    }
                                    menu
                                }),
                        ),
                    ),
            )
            .child(
                div()
                    .h(px(28.))
                    .overflow_hidden()
                    .rounded(ui::tokens::CONTROL_RADIUS)
                    .bg(cx.theme().tab_active)
                    .map(|preview| {
                        if effect != TabAnimation::Off && !cx.reduce_motion() {
                            preview
                                .with_animation(
                                    ("tab-motion-preview", effect as usize),
                                    effect.animation(settings),
                                    move |preview, phase| {
                                        preview.child(effect.effect(
                                            phase,
                                            accent,
                                            settings.scale(),
                                        ))
                                    },
                                )
                                .into_any_element()
                        } else {
                            let phase = if effect == TabAnimation::Lightning {
                                0.12
                            } else {
                                0.5
                            };
                            preview
                                .child(effect.effect(phase, accent, settings.scale()))
                                .into_any_element()
                        }
                    }),
            )
            .child(row("Size", settings.size, &self.size))
            .child(row("Speed", settings.speed, &self.speed))
    }
}
