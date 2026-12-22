//! Shared active-tab animation preferences and the slider dialog.

use crate::*;
use appearance::TabAnimation;
use gpui_component::{
    dialog::{DialogAction, DialogClose, DialogFooter},
    slider::{Slider, SliderState},
};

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

struct TabMotionPreview(Option<TabMotionSettings>);

impl Global for TabMotionPreview {}

impl TabMotionSettings {
    pub(crate) fn current(cx: &App) -> Self {
        cx.try_global::<TabMotionPreview>()
            .and_then(|preview| preview.0)
            .unwrap_or_else(|| *cx.global::<Self>())
    }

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

    pub(crate) fn preview_effect(cx: &App) -> Option<TabAnimation> {
        cx.try_global::<TabMotionPreview>()
            .and_then(|preview| preview.0)
            .and_then(|settings| settings.effect)
    }

    pub(crate) fn duration(self, base_millis: u64) -> Duration {
        Duration::from_millis(base_millis * 100 / u64::from(self.speed))
    }
}

struct TabMotionSliders {
    effect: TabAnimation,
    size: Entity<SliderState>,
    speed: Entity<SliderState>,
}

impl TabMotionSliders {
    fn new(settings: TabMotionSettings, effect: TabAnimation, cx: &mut Context<Self>) -> Self {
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
        cx.observe(&size, |view, _, cx| view.preview(cx)).detach();
        cx.observe(&speed, |view, _, cx| view.preview(cx)).detach();
        Self {
            effect,
            size,
            speed,
        }
    }

    fn preview(&self, cx: &mut Context<Self>) {
        cx.set_global(TabMotionPreview(Some(self.settings(cx))));
        cx.refresh_windows();
        cx.notify();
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
        self.preview(cx);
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
                .gap_2()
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
            .gap_4()
            .child(
                div().flex().flex_col().gap_2().child("Effect").child(
                    connections_smoke::track(div(), "tab animation effect", 0, cx).child(
                        Button::new("tab-motion-effect")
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
                    .rounded_md()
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

pub(crate) fn open(window: &mut Window, cx: &mut App) {
    // Let the Settings menu close before moving focus into the dialog.
    window.defer(cx, |window, cx| match preference_path(PREFERENCE) {
        Ok(path) => {
            open_dialog(path, window, cx);
        }
        Err(error) => crate::ui::toast(
            window,
            cx,
            gpui_component::notification::NotificationType::Error,
            &format!("Could not open tab animation settings: {error}"),
        ),
    });
}

fn open_dialog(path: PathBuf, window: &mut Window, cx: &mut App) -> Entity<TabMotionSliders> {
    let settings = *cx.global::<TabMotionSettings>();
    let effect = *cx.global::<TabAnimation>();
    let controls = cx.new(|cx| TabMotionSliders::new(settings, effect, cx));
    window.open_dialog(cx, {
        let controls = controls.clone();
        move |dialog, _, cx| {
            let controls = controls.clone();
            let path = path.clone();
            dialog
                .title("Animation settings")
                .child(controls.clone())
                .footer(
                    DialogFooter::new()
                        .child(
                            connections_smoke::track(div(), "cancel tab animation", 0, cx)
                                .child(DialogClose::new().trigger(|button| button.label("Cancel"))),
                        )
                        .child(
                            connections_smoke::track(div(), "apply tab animation", 0, cx).child(
                                DialogAction::new().child(
                                    Button::new("apply-tab-motion").primary().label("Apply"),
                                ),
                            ),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    let settings = controls.read(cx).settings(cx);
                    let saved = path
                        .parent()
                        .map(std::fs::create_dir_all)
                        .transpose()
                        .map_err(Into::into)
                        .and_then(|_| write_json(&path, &settings));
                    if let Err(error) = saved {
                        crate::ui::toast(
                            window,
                            cx,
                            gpui_component::notification::NotificationType::Error,
                            &format!("Could not save tab animation settings: {error}"),
                        );
                        return false;
                    }
                    cx.set_global(settings);
                    cx.set_global(controls.read(cx).effect);
                    window.refresh();
                    true
                })
                .on_close(|_, window, cx| {
                    cx.set_global(TabMotionPreview(None));
                    window.refresh();
                })
        }
    });
    controls
}
