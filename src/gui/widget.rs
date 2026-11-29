//! Widgets: state and animation in, draw nodes out.

use crate::gui::anim::{Keyframes, Spring, ease_out, lerp};
use crate::gui::draw::{
    Color, ColorStop, DrawList, Effect, Fade, Fill, Gradient, Paint, Rect, Shape, StrokeAlign,
};
use crate::gui::layout::{Canvas, slanted_contains};
use crate::gui::text::{FontId, Fonts};
use crate::gui::theme;

/// A filament catching: a quick flash, a dip, then full (seconds, level).
const LAMP_ON: Keyframes = Keyframes(&[(0.0, 0.0), (0.09, 0.9), (0.14, 0.62), (0.25, 1.0)]);
/// How long the lamp takes to fade when focus leaves, seconds.
const LAMP_OFF: f32 = 0.08;
/// When the glint starts after lighting, and how long it crosses.
const GLINT_DELAY: f32 = 0.14;
const GLINT_TIME: f32 = 0.9;
/// Checker drift, design units per second, unlit and lit.
const SCROLL_IDLE: f32 = 4.4;
const SCROLL_LIT: f32 = 15.0;
const CHECKER_CELL: f32 = 20.0;

/// The light inside a focusable widget: flickers on when it gains focus,
/// fades quickly when it loses it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lamp {
    lit: bool,
    /// Seconds since it lit.
    lit_time: f32,
    /// Brightness while fading out.
    fading: f32,
}

impl Lamp {
    pub fn update(&mut self, lit: bool, dt: f32) {
        if lit && !self.lit {
            self.lit_time = 0.0;
        }
        if !lit && self.lit {
            self.fading = self.level();
        }
        self.lit = lit;
        self.lit_time += dt;
        self.fading *= (-dt / LAMP_OFF).exp();
    }

    /// Brightness, 0 to 1.
    pub fn level(&self) -> f32 {
        if self.lit {
            LAMP_ON.sample(self.lit_time)
        } else {
            self.fading
        }
    }

    pub fn is_lit(&self) -> bool {
        self.lit
    }

    /// Seconds since it last lit.
    pub fn lit_time(&self) -> f32 {
        self.lit_time
    }
}

/// Where the parts of a lamp button sit, in design units from its top-left.
#[derive(Clone, Copy, Debug)]
struct Metrics {
    /// Bulb x, y, diameter.
    bulb: [f32; 3],
    /// Label x, baseline, size.
    label: [f32; 3],
    /// Description baseline and size; `None` hides it.
    meta: Option<[f32; 2]>,
    /// Hint inset from the right edge, y, diameter, letter size.
    hint: [f32; 4],
    /// A big faded tag (like "01"): inset from the right edge, baseline,
    /// size. `None` hides it.
    tag: Option<[f32; 3]>,
    /// How far it rises when lit.
    lift: f32,
}

const LARGE: Metrics = Metrics {
    bulb: [34.0, 26.0, 64.0],
    label: [120.0, 63.0, 46.0],
    meta: Some([89.0, 16.5]),
    hint: [64.0, 41.0, 34.0, 15.0],
    tag: None,
    lift: 7.0,
};

const COMPACT: Metrics = Metrics {
    bulb: [22.0, 13.0, 38.0],
    label: [76.0, 42.0, 26.0],
    meta: None,
    hint: [46.0, 18.0, 28.0, 12.5],
    tag: None,
    lift: 5.0,
};

const TILE: Metrics = Metrics {
    bulb: [28.0, 28.0, 56.0],
    label: [30.0, 268.0, 38.0],
    meta: Some([296.0, 15.5]),
    hint: [58.0, 30.0, 30.0, 13.0],
    tag: Some([22.0, 214.0, 150.0]),
    lift: 9.0,
};

/// How a lit button lights its surroundings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Glow {
    /// Light pours out from the bulb and fades along the button.
    Lamp,
    /// The outline itself glows: a bright rim and a soft halo hugging it.
    #[default]
    Edge,
}

#[derive(Clone, Copy, Debug)]
pub struct LampFonts {
    pub label: FontId,
    pub meta: FontId,
    pub hint: FontId,
}

/// The menu button: frosted acrylic at rest; on focus a lamp inside warms up
/// with a flicker, a glint crosses, it lifts toward you, and the checker
/// drifts faster. Pressing sinks it briefly.
#[derive(Clone, Debug)]
pub struct LampButton {
    pub label: String,
    pub meta: String,
    pub tag: String,
    metrics: Metrics,
    lamp: Lamp,
    lift: Spring,
    press: Spring,
    scroll: f32,
    pub glow: Glow,
}

impl LampButton {
    pub fn new(label: impl Into<String>, meta: impl Into<String>) -> LampButton {
        LampButton {
            label: label.into(),
            meta: meta.into(),
            tag: String::new(),
            metrics: LARGE,
            lamp: Lamp::default(),
            lift: Spring::new(0.0, 16.0, 0.55),
            press: Spring::new(0.0, 26.0, 0.7),
            scroll: 0.0,
            glow: Glow::default(),
        }
    }

    /// The short version: one line, smaller bulb, for secondary actions
    /// laid out 64 units tall.
    pub fn compact(label: impl Into<String>) -> LampButton {
        LampButton {
            metrics: COMPACT,
            ..LampButton::new(label, "")
        }
    }

    /// A tall card for choosing between a few big options, laid out
    /// 300 by 330 units, with a big faded `tag` like "01".
    pub fn tile(
        label: impl Into<String>,
        meta: impl Into<String>,
        tag: impl Into<String>,
    ) -> LampButton {
        LampButton {
            metrics: TILE,
            tag: tag.into(),
            ..LampButton::new(label, meta)
        }
    }

    pub fn update(&mut self, lit: bool, dt: f32) {
        self.lamp.update(lit, dt);
        self.lift.target = if lit { 1.0 } else { 0.0 };
        self.lift.step(dt);
        self.press.step(dt);
        self.scroll += dt * lerp(SCROLL_IDLE, SCROLL_LIT, self.lamp());
    }

    /// Kicks the press animation: it sinks, then springs back.
    pub fn press(&mut self) {
        self.press.value = 1.0;
        self.press.target = 0.0;
    }

    /// Lamp brightness, 0 to 1.
    pub fn lamp(&self) -> f32 {
        self.lamp.level()
    }

    /// Whether `point` (design units) is on the button laid out at `rect`.
    pub fn contains(&self, rect: Rect, point: [f32; 2]) -> bool {
        slanted_contains(rect, theme::slant(), point)
    }

    /// Draws at `rect` (design units).
    pub fn draw(
        &self,
        list: &mut DrawList,
        fonts: &mut Fonts,
        font: LampFonts,
        canvas: Canvas,
        rect: Rect,
    ) {
        let lamp = self.lamp();
        let press = self.press.value.max(0.0);
        let lift = self.lift.value - 0.75 * press;
        let s = canvas.scale;
        let m = self.metrics;
        // Glow and shadow scale with the button's height.
        let k = rect.h / 116.0;

        // Lift toward the viewer: up and a touch larger, around the center.
        let grow = 1.0 + 0.035 * lift;
        let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0 - m.lift * lift);
        let r = Rect::new(
            cx - rect.w * grow / 2.0,
            cy - rect.h * grow / 2.0,
            rect.w * grow,
            rect.h * grow,
        );
        let px = canvas.rect(r);
        let at = |x: f32, y: f32| canvas.point([r.x + x * grow, r.y + y * grow]);
        let lit_alpha = |c: Color| c.alpha(c.a * lamp);

        // Glint: a bright band crossing once, shortly after lighting up.
        let glint_t = (self.lamp.lit_time() - GLINT_DELAY) / GLINT_TIME;
        let glint = if self.lamp.is_lit() && (0.0..1.0).contains(&glint_t) {
            1.0
        } else {
            0.0
        };
        let g = lerp(-0.3, 1.3, ease_out(glint_t));

        let checker = |colors: [Color; 2], opacity: f32| Fill {
            paint: Paint::Checker {
                a: colors[0],
                b: colors[1],
                cell: CHECKER_CELL * s,
                offset: [-self.scroll * s, 0.0],
            },
            opacity,
            fade: Some(Fade {
                from: [0.42, 0.0],
                to: [1.0, 0.0],
            }),
        };
        if self.glow == Glow::Lamp {
            let bulb_x = (m.bulb[0] + m.bulb[2] / 2.0) / rect.w;
            bloom(list, canvas, r, bulb_x, lamp, k);
        }
        let edge = if self.glow == Glow::Edge { lamp } else { 0.0 };
        list.node(Shape::slanted(px, theme::slant()))
            // Edge glow: a wide soft halo, then a tight bright rim.
            .effect(Effect::DropShadow {
                color: Color::hex(0xf59632).alpha(0.6 * edge),
                offset: [0.0, 0.0],
                blur: 34.0 * k * s,
                spread: 2.0 * k * s,
            })
            .effect(Effect::DropShadow {
                color: Color::hex(0xffc070).alpha(edge),
                offset: [0.0, 0.0],
                blur: 9.0 * k * s,
                spread: 3.0 * k * s,
            })
            .effect(Effect::DropShadow {
                color: Color::hex(0x081c46)
                    .lerp(Color::hex(0x5a2808), lamp)
                    .alpha(lerp(0.4, 0.35, lamp)),
                offset: [0.0, lerp(10.0, 20.0, lift.max(0.0)) * k * s],
                blur: lerp(22.0, 32.0, lift.max(0.0)) * k * s,
                spread: -5.0 * k * s,
            })
            .fill(Paint::Linear {
                from: [0.0, 0.0],
                to: [0.0, 1.0],
                gradient: theme::frost(),
            })
            .fill(checker(theme::CHECKER_IDLE, 1.0 - lamp))
            .fill(Fill {
                paint: Paint::Linear {
                    from: [0.0, 0.0],
                    to: [1.0, 0.0],
                    gradient: theme::lamp_gradient(),
                },
                opacity: lamp,
                fade: None,
            })
            .fill(Fill {
                paint: Paint::Radial {
                    center: [0.15, 0.5],
                    radius: [0.42, 1.5],
                    gradient: theme::hot_spot(),
                },
                opacity: lamp,
                fade: None,
            })
            .fill(checker(theme::CHECKER_LIT, lamp))
            .fill(Fill {
                paint: Paint::Linear {
                    from: [0.0, 0.0],
                    to: [1.0, 0.25],
                    gradient: Gradient::new(&[
                        ColorStop::new(g - 0.12, Color::WHITE.alpha(0.0)),
                        ColorStop::new(g, Color::WHITE.alpha(0.75)),
                        ColorStop::new(g + 0.12, Color::WHITE.alpha(0.0)),
                    ]),
                },
                opacity: glint,
                fade: None,
            })
            .effect(Effect::InnerShadow {
                color: Color::hex(0x8296b4)
                    .lerp(Color::hex(0xb45000), lamp)
                    .alpha(lerp(0.3, 0.4, lamp)),
                offset: [0.0, -lerp(1.0, 3.0, lamp) * s],
                blur: lerp(2.0, 8.0, lamp) * s,
                spread: 0.0,
            })
            .stroke(
                Paint::Solid(Color::WHITE.alpha(lerp(0.9, 1.0, lamp))),
                lerp(1.0, 1.5, lamp) * s,
                StrokeAlign::Inside,
            );

        // Bulb: frosted at rest, a glowing lamp when lit.
        let [bx, by, bd] = m.bulb;
        let bulb = Rect::new(r.x + bx * grow, r.y + by * grow, bd * grow, bd * grow);
        list.node(Shape::rounded(canvas.rect(bulb), bd / 2.0 * grow * s))
            .effect(Effect::DropShadow {
                color: Color::hex(0xffaa46).alpha(0.9 * lamp),
                offset: [0.0, 0.0],
                blur: 26.0 * s,
                spread: 0.0,
            })
            .effect(Effect::DropShadow {
                color: Color::hex(0x3c2814).alpha(0.16 * (1.0 - lamp)),
                offset: [0.0, 3.0 * s],
                blur: 8.0 * s,
                spread: 0.0,
            })
            .fill(Paint::Radial {
                center: [0.42, 0.35],
                radius: [0.75, 0.75],
                gradient: Gradient::new(&[
                    ColorStop::new(0.0, Color::WHITE),
                    ColorStop::new(0.6, Color::hex(0xf2eee8)),
                    ColorStop::new(1.0, Color::hex(0xe1dbd2)),
                ]),
            })
            .fill(Fill {
                paint: Paint::Radial {
                    center: [0.45, 0.42],
                    radius: [0.6, 0.6],
                    gradient: Gradient::new(&[
                        ColorStop::new(0.0, Color::WHITE),
                        ColorStop::new(0.3, Color::hex(0xfff4dc)),
                        ColorStop::new(0.7, Color::hex(0xffd08a)),
                        ColorStop::new(1.0, Color::hex(0xf3a548)),
                    ]),
                },
                opacity: lamp,
                fade: None,
            })
            .stroke(Paint::Solid(Color::WHITE), s, StrokeAlign::Inside);

        // Label and description, over a big faded tag.
        let ink = theme::IDLE_INK.lerp(theme::LIT_INK, lamp);
        if let Some([inset, baseline, size]) = m.tag {
            let width = fonts.measure(font.label, size, &self.tag);
            list.text(
                fonts,
                font.label,
                size * grow * s,
                at(r.w / grow - inset - width, baseline),
                &self.tag,
            )
            .fill(Paint::Solid(ink.alpha(lerp(0.07, 0.12, lamp))));
        }
        let [lx, ly, lsize] = m.label;
        list.text(fonts, font.label, lsize * grow * s, at(lx, ly), &self.label)
            .effect(Effect::DropShadow {
                color: lit_alpha(Color::hex(0xffe6c0).alpha(0.55)),
                offset: [0.0, s],
                blur: 0.0,
                spread: 0.0,
            })
            .fill(Paint::Solid(ink));
        if let Some([my, msize]) = m.meta {
            list.text(fonts, font.meta, msize * grow * s, at(lx, my), &self.meta)
                .fill(Paint::Solid(ink.alpha(lerp(0.66, 0.78, lamp))));
        }

        // Face-button hint, only on the lit button, sliding in.
        let show = self.lift.value.clamp(0.0, 1.0);
        if show > 0.01 {
            let [inset, hy, hd, hsize] = m.hint;
            let x = r.w / grow - inset - 8.0 * (1.0 - show);
            let hint = Rect::new(r.x + x * grow, r.y + hy * grow, hd * grow, hd * grow);
            list.node(Shape::rounded(canvas.rect(hint), hd / 2.0 * grow * s))
                .opacity(show)
                .effect(Effect::DropShadow {
                    color: Color::hex(0x783c0a).alpha(0.3),
                    offset: [0.0, 2.0 * s],
                    blur: 6.0 * s,
                    spread: 0.0,
                })
                .fill(Paint::Radial {
                    center: [0.5, 0.4],
                    radius: [0.7, 0.7],
                    gradient: Gradient::new(&[
                        ColorStop::new(0.0, Color::WHITE),
                        ColorStop::new(1.0, Color::hex(0xf1ebe2)),
                    ]),
                });
            // The A sits optically centered in its circle.
            let letter = at(x + hd / 2.0 - hsize * 0.36, hy + hd / 2.0 + hsize * 0.36);
            list.text(fonts, font.hint, hsize * grow * s, letter, "A")
                .opacity(show)
                .fill(Paint::Solid(theme::IDLE_INK));
        }
    }
}

/// Light the lamp throws onto the scene behind a lit slab: brightest around
/// the bulb (`center_x`, a fraction across) and falling off along the
/// button, rather than an even halo. `k` scales with the button's height.
fn bloom(list: &mut DrawList, canvas: Canvas, rect: Rect, center_x: f32, lamp: f32, k: f32) {
    if lamp <= 0.0 {
        return;
    }
    let s = canvas.scale;
    let (ix, iy) = (16.0 * k, 12.0 * k);
    let area = Rect::new(
        rect.x - ix,
        rect.y - iy,
        rect.w + 2.0 * ix,
        rect.h + 2.0 * iy,
    );
    let cx = (center_x * rect.w + ix) / area.w;
    list.node(Shape::slanted(canvas.rect(area), theme::slant()))
        .fill(Paint::Radial {
            center: [cx, 0.5],
            radius: [0.62, 0.95],
            gradient: Gradient::new(&[
                ColorStop::new(0.0, Color::hex(0xf59632).alpha(0.85)),
                ColorStop::new(0.55, Color::hex(0xdc6e14).alpha(0.34)),
                ColorStop::new(1.0, Color::hex(0xdc6e14).alpha(0.0)),
            ]),
        })
        .effect(Effect::LayerBlur {
            radius: 20.0 * k * s,
        })
        .opacity(lamp);
}

/// The row's lit-acrylic background.
fn plate(list: &mut DrawList, canvas: Canvas, rect: Rect, lamp: f32) {
    let s = canvas.scale;
    let px = canvas.rect(rect);
    // Edge glow, like the lamp buttons.
    let k = rect.h / 116.0 * 1.6;
    list.node(Shape::slanted(px, theme::slant()))
        .effect(Effect::DropShadow {
            color: Color::hex(0xf59632).alpha(0.6 * lamp),
            offset: [0.0, 0.0],
            blur: 34.0 * k * s,
            spread: 2.0 * k * s,
        })
        .effect(Effect::DropShadow {
            color: Color::hex(0xffc070).alpha(lamp),
            offset: [0.0, 0.0],
            blur: 9.0 * k * s,
            spread: 3.0 * k * s,
        })
        .effect(Effect::DropShadow {
            color: Color::hex(0x081c46).alpha(0.25),
            offset: [0.0, 5.0 * s],
            blur: 12.0 * s,
            spread: -3.0 * s,
        })
        .fill(Paint::Linear {
            from: [0.0, 0.0],
            to: [0.0, 1.0],
            gradient: Gradient::new(&[
                ColorStop::new(0.0, Color::WHITE.alpha(0.7)),
                ColorStop::new(1.0, Color::hex(0xe8eef8).alpha(0.58)),
            ]),
        })
        .fill(Fill {
            paint: Paint::Linear {
                from: [0.0, 0.0],
                to: [1.0, 0.0],
                gradient: theme::lamp_gradient(),
            },
            opacity: lamp,
            fade: None,
        })
        .fill(Fill {
            paint: Paint::Radial {
                center: [0.05, 0.5],
                radius: [0.3, 2.0],
                gradient: theme::hot_spot(),
            },
            opacity: lamp,
            fade: None,
        })
        .stroke(
            Paint::Solid(Color::WHITE.alpha(lerp(0.7, 1.0, lamp))),
            s,
            StrokeAlign::Inside,
        );
}

/// What a settings row holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    /// One of several named values, cycled with left and right.
    Choice(Vec<String>),
    /// 0 to `steps`, shown as a bar and a percentage.
    Slider { steps: u32 },
    /// Opens something, like control remapping.
    Action,
}

/// One line of settings: a label on the left, its value on the right. Lit
/// like a lamp button when focused; left and right change the value.
#[derive(Clone, Debug)]
pub struct SettingRow {
    pub label: String,
    pub setting: Setting,
    pub value: u32,
    lamp: Lamp,
    /// Kicked by changes so the value nudges the way it moved.
    nudge: Spring,
}

impl SettingRow {
    pub fn choice(label: impl Into<String>, values: &[&str], value: u32) -> SettingRow {
        SettingRow::new(
            label,
            Setting::Choice(values.iter().map(|v| v.to_string()).collect()),
            value,
        )
    }

    pub fn slider(label: impl Into<String>, steps: u32, value: u32) -> SettingRow {
        SettingRow::new(label, Setting::Slider { steps }, value)
    }

    pub fn action(label: impl Into<String>) -> SettingRow {
        SettingRow::new(label, Setting::Action, 0)
    }

    fn new(label: impl Into<String>, setting: Setting, value: u32) -> SettingRow {
        SettingRow {
            label: label.into(),
            setting,
            value,
            lamp: Lamp::default(),
            nudge: Spring::new(0.0, 30.0, 0.6),
        }
    }

    pub fn update(&mut self, lit: bool, dt: f32) {
        self.lamp.update(lit, dt);
        self.nudge.step(dt);
    }

    /// Steps the value: choices wrap, sliders stop at the ends. Returns
    /// whether it changed.
    pub fn adjust(&mut self, delta: i32) -> bool {
        let before = self.value;
        match &self.setting {
            Setting::Choice(values) => {
                self.value = (self.value as i32 + delta).rem_euclid(values.len() as i32) as u32;
            }
            Setting::Slider { steps } => {
                self.value = (self.value as i32 + delta).clamp(0, *steps as i32) as u32
            }
            Setting::Action => {}
        }
        if self.value != before {
            self.nudge.value = delta.signum() as f32;
            self.nudge.target = 0.0;
        }
        self.value != before
    }

    /// The value as shown.
    pub fn value_text(&self) -> String {
        match &self.setting {
            Setting::Choice(values) => values[self.value as usize].clone(),
            Setting::Slider { steps } => format!("{}%", self.value * 100 / steps.max(&1)),
            Setting::Action => "Open".to_string(),
        }
    }

    pub fn contains(&self, rect: Rect, point: [f32; 2]) -> bool {
        slanted_contains(rect, theme::slant(), point)
    }

    /// Stacked layout for narrow columns, about 50 tall: the label small
    /// above, the value centered between arrows.
    pub fn draw_compact(
        &self,
        list: &mut DrawList,
        fonts: &mut Fonts,
        label_font: FontId,
        value_font: FontId,
        canvas: Canvas,
        rect: Rect,
    ) {
        let lamp = self.lamp.level();
        let s = canvas.scale;
        let at = |x: f32, y: f32| canvas.point([rect.x + x, rect.y + y]);
        let ink = theme::IDLE_INK.lerp(theme::LIT_INK, lamp);
        plate(list, canvas, rect, lamp);
        list.text(
            fonts,
            label_font,
            11.5 * s,
            at(20.0, 17.0),
            &self.label.to_uppercase(),
        )
        .fill(Paint::Solid(ink.alpha(0.6)));
        let arrows = ink.alpha(lerp(0.3, 0.9, lamp));
        let baseline = rect.h - 11.0;
        list.text(
            fonts,
            value_font,
            20.0 * s,
            at(14.0, baseline + 1.0),
            "\u{2039}",
        )
        .fill(Paint::Solid(arrows));
        list.text(
            fonts,
            value_font,
            20.0 * s,
            at(rect.w - 24.0, baseline + 1.0),
            "\u{203a}",
        )
        .fill(Paint::Solid(arrows));
        let text = self.value_text();
        let w = fonts.measure(value_font, 17.0, &text);
        let nudge = self.nudge.value * 10.0;
        list.text(
            fonts,
            value_font,
            17.0 * s,
            at((rect.w - w) / 2.0 + nudge, baseline),
            &text,
        )
        .fill(Paint::Solid(ink));
    }

    /// Draws at `rect` (design units), about 52 tall.
    /// A slider's track, for the row laid out at `rect` (design units).
    fn track(rect: Rect) -> Rect {
        let (area_x, area_w) = (rect.w - 286.0, 260.0);
        Rect::new(
            rect.x + area_x,
            rect.y + rect.h / 2.0 - 3.0,
            area_w - 70.0,
            6.0,
        )
    }

    pub fn is_slider(&self) -> bool {
        matches!(self.setting, Setting::Slider { .. })
    }

    /// For a slider, jumps to the step nearest `x` (design units) along its
    /// track, as when clicked or dragged. Returns whether the value changed.
    pub fn slide_to(&mut self, rect: Rect, x: f32) -> bool {
        let Setting::Slider { steps } = self.setting else {
            return false;
        };
        let track = SettingRow::track(rect);
        let value = (((x - track.x) / track.w).clamp(0.0, 1.0) * steps as f32).round() as u32;
        let changed = value != self.value;
        self.value = value;
        changed
    }

    pub fn draw(
        &self,
        list: &mut DrawList,
        fonts: &mut Fonts,
        label_font: FontId,
        value_font: FontId,
        canvas: Canvas,
        rect: Rect,
    ) {
        let lamp = self.lamp.level();
        let s = canvas.scale;
        let at = |x: f32, y: f32| canvas.point([rect.x + x, rect.y + y]);
        let ink = theme::IDLE_INK.lerp(theme::LIT_INK, lamp);
        let baseline = rect.h / 2.0 + 7.0;

        plate(list, canvas, rect, lamp);
        list.text(fonts, label_font, 19.0 * s, at(28.0, baseline), &self.label)
            .fill(Paint::Solid(ink));

        // The value area: the right 260 units.
        let (area_x, area_w) = (rect.w - 286.0, 260.0);
        let nudge = self.nudge.value * 10.0;
        match &self.setting {
            Setting::Choice(_) => {
                let arrows = ink.alpha(lerp(0.3, 0.9, lamp));
                list.text(
                    fonts,
                    value_font,
                    22.0 * s,
                    at(area_x, baseline + 1.0),
                    "\u{2039}",
                )
                .fill(Paint::Solid(arrows));
                list.text(
                    fonts,
                    value_font,
                    22.0 * s,
                    at(area_x + area_w - 8.0, baseline + 1.0),
                    "\u{203a}",
                )
                .fill(Paint::Solid(arrows));
                let text = self.value_text();
                let w = fonts.measure(value_font, 18.0, &text);
                list.text(
                    fonts,
                    value_font,
                    18.0 * s,
                    at(area_x + (area_w - w) / 2.0 + nudge, baseline),
                    &text,
                )
                .fill(Paint::Solid(ink));
            }
            Setting::Slider { steps } => {
                let frac = self.value as f32 / *steps.max(&1) as f32;
                let track = SettingRow::track(rect);
                list.node(Shape::rounded(canvas.rect(track), 3.0 * s))
                    .fill(Paint::Solid(ink.alpha(0.16)));
                let fill = Rect::new(track.x, track.y, track.w * frac, track.h);
                let bar = Color::hex(0xd9761c).lerp(theme::LIT_INK, lamp);
                list.node(Shape::rounded(canvas.rect(fill), 3.0 * s))
                    .fill(Paint::Solid(bar));
                let knob = Rect::new(track.x + track.w * frac - 8.0, track.y - 5.0, 16.0, 16.0);
                list.node(Shape::rounded(canvas.rect(knob), 8.0 * s))
                    .effect(Effect::DropShadow {
                        color: Color::hex(0x2a1200).alpha(0.3),
                        offset: [0.0, 1.5 * s],
                        blur: 4.0 * s,
                        spread: 0.0,
                    })
                    .fill(Paint::Solid(Color::WHITE));
                let text = self.value_text();
                let w = fonts.measure(value_font, 18.0, &text);
                list.text(
                    fonts,
                    value_font,
                    18.0 * s,
                    at(area_x + area_w - w, baseline),
                    &text,
                )
                .fill(Paint::Solid(ink));
            }
            Setting::Action => {
                let text = "Open  \u{203a}";
                let w = fonts.measure(value_font, 18.0, text);
                list.text(
                    fonts,
                    value_font,
                    18.0 * s,
                    at(area_x + area_w - w, baseline),
                    text,
                )
                .fill(Paint::Solid(ink));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_wrap_choices_and_clamp_sliders() {
        let mut c = SettingRow::choice("Display", &["Fullscreen", "Windowed"], 0);
        assert!(c.adjust(-1));
        assert_eq!(c.value_text(), "Windowed");
        let mut v = SettingRow::slider("Volume", 10, 9);
        assert!(v.adjust(1));
        assert!(!v.adjust(1));
        assert_eq!(v.value_text(), "100%");
        assert!(!SettingRow::action("Remap").adjust(1));
    }

    use super::*;

    #[test]
    fn lamp_flickers_on_and_fades_off() {
        let mut b = LampButton::new("Solo", "");
        b.update(true, 0.09);
        assert!((b.lamp() - 0.9).abs() < 1e-4, "flash: {}", b.lamp());
        b.update(true, 0.05);
        assert!(b.lamp() < 0.7, "dip: {}", b.lamp());
        b.update(true, 0.5);
        assert_eq!(b.lamp(), 1.0);
        b.update(false, 0.0);
        assert_eq!(b.lamp(), 1.0);
        b.update(false, 0.3);
        assert!(b.lamp() < 0.05, "faded: {}", b.lamp());
    }

    #[test]
    fn lift_overshoots_and_press_sinks() {
        let mut b = LampButton::new("Solo", "");
        let mut peak: f32 = 0.0;
        for _ in 0..60 {
            b.update(true, 1.0 / 60.0);
            peak = peak.max(b.lift.value);
        }
        assert!(peak > 1.0, "lift should overshoot: {peak}");
        b.press();
        assert!(b.lift.value - 0.75 * b.press.value < 0.4);
        for _ in 0..60 {
            b.update(true, 1.0 / 60.0);
        }
        assert!(b.press.value.abs() < 0.01);
    }

    #[test]
    fn slider_follows_the_pointer() {
        let mut row = SettingRow::slider("Music", 10, 3);
        let rect = Rect::new(0.0, 0.0, 700.0, 50.0);
        let track = SettingRow::track(rect);
        assert!(row.slide_to(rect, track.x + track.w * 0.71));
        assert_eq!(row.value, 7);
        assert!(!row.slide_to(rect, track.x + track.w * 0.69));
        row.slide_to(rect, -100.0);
        assert_eq!(row.value, 0);
        row.slide_to(rect, 5000.0);
        assert_eq!(row.value, 10);
        assert!(!SettingRow::choice("Mode", &["A", "B"], 0).slide_to(rect, 600.0));
    }
}
