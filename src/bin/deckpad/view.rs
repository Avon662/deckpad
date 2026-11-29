//! The screen: the Deck drawn to scale from Valve's CAD with every control
//! live, a connection lamp, a switch for which controller the PC sees, and
//! Start/Stop, Screen off and Quit buttons. Laid out
//! on the GUI's 720-unit-tall canvas; the Deck's 1280x800 is 1152 units wide.
//!
//! Geometry comes from Valve's Steam Deck reference CAD (gitlab.steamos.cloud
//! SteamHardware/SteamDeck, CC BY-NC-SA 4.0): millimetres from the front
//! face's center, y up, measured by slicing the shell's STL.
//!
//! Input: touch and mouse always; keys; and the Deck's own controller only
//! while it isn't connected to a PC, so playing never presses our buttons.

use std::path::PathBuf;

use deckpad::deck::{Buttons, DeckState};
use deckpad::gui::anim::Spring;
use deckpad::gui::draw::{
    Color, ColorStop, DrawList, Effect, Fill, Gradient, Paint, Rect, Shape, StrokeAlign,
};
use deckpad::gui::focus::{FocusList, spatial_step};
use deckpad::gui::layout::Canvas;
use deckpad::gui::text::{FontId, Fonts};

use crate::service::{Link, Service};
use crate::source::{self, Source};
use crate::typeface::FontSet;
use crate::ui::frame::GuiFrame;
use crate::volume::VolumeWatch;

/// The content column, centered in whatever width the window has.
const CONTENT_W: f32 = 1100.0;
/// Design units per millimetre of Deck.
const K: f32 = 3.4;
/// Where the Deck's top edge (y = 58.86 mm) sits on the canvas.
const DECK_TOP: f32 = 158.0;
const DECK_TOP_MM: f32 = 58.86;
/// How fast a released control's light fades, seconds.
const GLOW_FADE: f32 = 0.12;
/// Gyro bars reach the end at this rate, degrees per second.
const GYRO_FULL: f32 = 250.0;

/// Steam's accent blue, for anything pressed or primary.
const ACCENT: Color = Color::hex(0x1a9fff);
const ACCENT_HI: Color = Color::hex(0x7cc8ff);
/// Plastic.
const SHELL: Color = Color::hex(0x1b1d22);
const FACE: Color = Color::hex(0x25282e);
const KEY_TOP: Color = Color::hex(0x3d424b);
const KEY_BOTTOM: Color = Color::hex(0x2a2e35);

/// Every control that lights up, in `lit()` order.
#[derive(Clone, Copy)]
enum C {
    A,
    B,
    X,
    Y,
    Up,
    Down,
    Left,
    Right,
    L1,
    R1,
    L3,
    R3,
    L4,
    L5,
    R4,
    R5,
    View,
    Menu,
    Steam,
    Qam,
    LClick,
    RClick,
    LTouch,
    RTouch,
}
const CONTROLS: usize = 24;

fn lit(b: &Buttons) -> [bool; CONTROLS] {
    [
        b.a,
        b.b,
        b.x,
        b.y,
        b.up,
        b.down,
        b.left,
        b.right,
        b.l1,
        b.r1,
        b.l3,
        b.r3,
        b.l4,
        b.l5,
        b.r4,
        b.r5,
        b.view,
        b.menu,
        b.steam,
        b.qam,
        b.lpad_click,
        b.rpad_click,
        b.lpad_touch,
        b.rpad_touch,
    ]
}

const START: usize = 0;
const SCREEN: usize = 1;
const QUIT: usize = 2;
/// The DualSense Edge / DualSense switch, top center.
const MODE: usize = 3;
const ITEMS: usize = 4;

/// Screen off: seconds to fade to black, and how long the wake hint shows.
const BLANK_FADE: f32 = 0.25;
const HINT_FOR: f32 = 2.0;

/// A flat, Steam-style button: a dark plate that turns white with dark ink
/// when focused, and dips slightly when pressed.
struct Button {
    label: String,
    focus: Spring,
    press: Spring,
}

impl Button {
    fn new(label: &str) -> Button {
        Button {
            label: label.into(),
            focus: Spring::new(0.0, 28.0, 1.0),
            press: Spring::new(0.0, 30.0, 0.8),
        }
    }

    fn update(&mut self, focused: bool, dt: f32) {
        self.focus.target = if focused { 1.0 } else { 0.0 };
        self.focus.step(dt);
        self.press.step(dt);
    }

    fn press(&mut self) {
        self.press.value = 1.0;
        self.press.target = 0.0;
    }

    fn contains(rect: Rect, p: [f32; 2]) -> bool {
        p[0] >= rect.x && p[0] <= rect.x + rect.w && p[1] >= rect.y && p[1] <= rect.y + rect.h
    }
}

pub struct Ui {
    pub fonts: Fonts,
    f: FontSet,
    pub list: DrawList,
    pub frame: GuiFrame,
    source: Source,
    pub service: Service,
    demo: bool,
    buttons: [Button; ITEMS],
    rects: [Rect; ITEMS],
    /// Where the mode switch's knob sits: 0 on DualSense Edge, 1 on DualSense.
    knob: Spring,
    /// Screen off: whether it's on, when it started, and how dark it is.
    blank: bool,
    blank_at: f32,
    dark: f32,
    volume: Option<VolumeWatch>,
    focus: FocusList,
    glow: [f32; CONTROLS],
    t: f32,
    canvas: Canvas,
    prev: Buttons,
    battery: Option<u8>,
    battery_at: f32,
    /// Pointer in design units, and which button a press started on.
    pointer: Option<[f32; 2]>,
    pressed_on: Option<usize>,
    pub quit: bool,
    /// For screenshots: show this link state instead of the real one, and
    /// pretend the controller is missing.
    pub forced: Option<Link>,
    pub no_controller: bool,
}

fn mode_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/deckpad/mode"))
}

fn saved_edge() -> bool {
    mode_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_none_or(|m| m.trim() != "plain")
}

fn save_edge(edge: bool) {
    if let Some(p) = mode_file() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, if edge { "edge\n" } else { "plain\n" });
    }
}

impl Ui {
    /// `demo` scripts both the controller and the daemon, for previews.
    pub fn new(demo: bool) -> Ui {
        let mut fonts = Fonts::default();
        let f = FontSet::load(&mut fonts);
        let edge = saved_edge();
        let mut service = if demo {
            Service::demo(edge)
        } else {
            Service::new(edge)
        };
        // Launching is starting, as it was with the plain launch script.
        if !service.running() {
            service.start(0.0);
        }
        Ui {
            fonts,
            f,
            list: DrawList::default(),
            frame: GuiFrame::default(),
            source: if demo { Source::Demo } else { Source::live() },
            service,
            demo,
            buttons: [
                Button::new("Stop"),
                Button::new("Screen off"),
                Button::new("Quit"),
                Button::new(""),
            ],
            rects: [Rect::new(0.0, 0.0, 0.0, 0.0); ITEMS],
            knob: Spring::new(if edge { 0.0 } else { 1.0 }, 26.0, 0.9),
            blank: false,
            blank_at: 0.0,
            dark: 0.0,
            volume: (!demo).then(VolumeWatch::start),
            focus: FocusList::new(ITEMS),
            glow: [0.0; CONTROLS],
            t: 0.0,
            canvas: Canvas::fit(1280.0, 800.0),
            prev: Buttons::default(),
            battery: None,
            battery_at: -100.0,
            pointer: None,
            pressed_on: None,
            quit: false,
            forced: None,
            no_controller: false,
        }
    }

    fn activate(&mut self, i: usize) {
        self.buttons[i].press();
        match i {
            START if self.service.running() => self.service.stop(),
            START => self.service.start(self.t),
            SCREEN => self.screen_off(),
            MODE => self.set_edge(!self.service.edge),
            QUIT => self.quit = true,
            _ => {}
        }
    }

    fn set_edge(&mut self, edge: bool) {
        if edge == self.service.edge {
            return;
        }
        self.service.set_edge(edge, self.t);
        if !self.demo && self.service.edge == edge {
            save_edge(edge);
        }
    }

    fn button_at(&self, p: [f32; 2]) -> Option<usize> {
        (0..ITEMS).find(|&i| Button::contains(self.rects[i], p))
    }

    /// Blanks the screen to solid black until the volume changes.
    pub fn screen_off(&mut self) {
        self.blank = true;
        self.blank_at = self.t;
        self.pressed_on = None;
        if let Some(v) = &self.volume {
            v.arm();
        }
    }

    pub fn wake(&mut self) {
        if self.blank {
            self.blank = false;
            if let Some(v) = &self.volume {
                v.disarm();
            }
        }
    }

    pub fn blank(&self) -> bool {
        self.blank
    }

    /// Whether the screen is fully black and settled, so frames can be rare.
    pub fn idle_black(&self) -> bool {
        self.blank && self.dark >= 1.0 && self.t - self.blank_at > HINT_FOR + 0.5
    }

    pub fn pointer_moved(&mut self, px: [f32; 2]) {
        let p = self.canvas.from_pixels(px);
        self.pointer = Some(p);
        if !self.blank
            && let Some(i) = self.button_at(p)
        {
            self.focus.set(i);
        }
    }

    pub fn pointer_down(&mut self) {
        if self.blank {
            return;
        }
        self.pressed_on = self.pointer.and_then(|p| self.button_at(p));
    }

    pub fn pointer_up(&mut self) {
        let Some(p) = self.pointer else { return };
        let over = self.button_at(p);
        if let Some(i) = self.pressed_on.take()
            && over == Some(i)
        {
            if i == MODE {
                // A tap picks the side it lands on.
                let r = self.rects[MODE];
                self.buttons[MODE].press();
                self.set_edge(p[0] < r.x + r.w / 2.0);
            } else {
                self.activate(i);
            }
        }
    }

    /// Touch has no hover: a tap is a move, a press and a release.
    pub fn touch(&mut self, px: [f32; 2], started: bool) {
        self.pointer_moved(px);
        if started {
            self.pointer_down();
        } else {
            self.pointer_up();
            self.pointer = None;
        }
    }

    pub fn step_focus(&mut self, step: isize) {
        if !self.blank {
            self.focus.step(step);
        }
    }

    /// Moves focus by direction, like `[0.0, -1.0]` for up. Left and right
    /// on the mode switch pick that side.
    pub fn move_focus(&mut self, dir: [f32; 2]) {
        if self.blank {
            return;
        }
        if self.focus.index == MODE && dir[0] != 0.0 {
            self.set_edge(dir[0] < 0.0);
            return;
        }
        if let Some(i) = spatial_step(&self.rects, self.focus.index, dir) {
            self.focus.set(i);
        }
    }

    pub fn activate_focused(&mut self) {
        if !self.blank {
            self.activate(self.focus.index);
        }
    }

    /// Advances `dt` seconds and builds the frame for a `width` x `height`
    /// pixel window into `self.frame`.
    pub fn frame(&mut self, dt: f32, width: u32, height: u32) {
        self.t += dt;
        self.canvas = Canvas::fit(width as f32, height as f32);
        self.service.update();
        let link = self
            .forced
            .clone()
            .unwrap_or_else(|| self.service.link(self.t));
        let state = self.source.state(self.t).filter(|_| !self.no_controller);

        if self.volume.as_ref().is_some_and(VolumeWatch::take_change) {
            self.wake();
        }
        let fade = dt / BLANK_FADE;
        self.dark = if self.blank { self.dark + fade } else { self.dark - fade }.clamp(0.0, 1.0);

        if let Some(s) = state {
            let (b, p) = (s.buttons, self.prev);
            let connected = matches!(link, Link::Connected { .. });
            if !self.demo && !connected && !self.blank {
                let edge = |now: bool, was: bool| now && !was;
                if edge(b.left, p.left) {
                    self.move_focus([-1.0, 0.0]);
                }
                if edge(b.right, p.right) {
                    self.move_focus([1.0, 0.0]);
                }
                if edge(b.up, p.up) {
                    self.move_focus([0.0, -1.0]);
                }
                if edge(b.down, p.down) {
                    self.move_focus([0.0, 1.0]);
                }
                if b.a && !p.a {
                    self.activate(self.focus.index);
                }
            }
            self.prev = b;
        }
        let on = state.map_or([false; CONTROLS], |s| lit(&s.buttons));
        for (g, on) in self.glow.iter_mut().zip(on) {
            *g = if on { 1.0 } else { *g * (-dt / GLOW_FADE).exp() };
        }
        if self.t - self.battery_at > 10.0 {
            self.battery = if self.demo {
                Some(74)
            } else {
                source::battery()
            };
            self.battery_at = self.t;
        }

        let stopped = matches!(link, Link::Stopped | Link::NotInstalled | Link::Failed(_));
        self.buttons[START].label = if stopped { "Start" } else { "Stop" }.into();
        self.knob.target = if self.service.edge { 0.0 } else { 1.0 };
        self.knob.step(dt);
        for (i, b) in self.buttons.iter_mut().enumerate() {
            b.update(i == self.focus.index, dt);
        }

        self.list.clear();
        if self.dark < 1.0 {
            self.draw(&link, state, stopped);
        }
        if self.dark > 0.0 {
            self.blackout();
        }
        self.frame.clear();
        self.frame.draw_list(&self.list, self.fonts.atlas());
    }

    fn draw(&mut self, link: &Link, state: Option<DeckState>, stopped: bool) {
        let c = self.canvas;
        let ox = ((c.size[0] - CONTENT_W) / 2.0).max(0.0);
        let mut p = Painter {
            list: &mut self.list,
            fonts: &mut self.fonts,
            c,
            ox,
            f: self.f,
        };
        p.sky();
        p.header();
        p.status(link, self.service.edge, self.t);
        p.deck(state, &self.glow, self.battery, self.service.edge);

        // Which controller the PC sees, top center.
        let (w, h) = (300.0, 38.0);
        let r = Rect::new((CONTENT_W - w) / 2.0, 30.0, w, h);
        self.rects[MODE] = Rect::new(ox + r.x, r.y, r.w, r.h);
        p.mode_switch(&self.buttons[MODE], r, self.knob.value);

        // The buttons, centered under the Deck.
        let (w, gap, y, h) = (236.0, 18.0, 610.0, 56.0);
        let x0 = (CONTENT_W - (3.0 * w + 2.0 * gap)) / 2.0;
        for i in [START, SCREEN, QUIT] {
            let r = Rect::new(x0 + i as f32 * (w + gap), y, w, h);
            self.rects[i] = Rect::new(ox + r.x, r.y, r.w, r.h);
            let primary = i == START && stopped;
            p.button(&self.buttons[i], r, primary);
        }
    }

    /// Screen off: a black quad over everything, with a short hint on how
    /// to wake it.
    fn blackout(&mut self) {
        let c = self.canvas;
        let whole = c.rect(Rect::new(0.0, 0.0, c.size[0], c.size[1]));
        self.list
            .node(Shape::rect(whole))
            .fill(Paint::Solid(Color::BLACK))
            .opacity(self.dark);
        let since = self.t - self.blank_at;
        let hint = if self.blank {
            (1.0 - (since - HINT_FOR + 0.5) / 0.5).clamp(0.0, 1.0) * self.dark
        } else {
            0.0
        };
        if hint > 0.0 {
            let ox = ((c.size[0] - CONTENT_W) / 2.0).max(0.0);
            let mut p = Painter {
                list: &mut self.list,
                fonts: &mut self.fonts,
                c,
                ox,
                f: self.f,
            };
            let f = p.f;
            p.text_centered(
                f.medium,
                17.0,
                CONTENT_W / 2.0,
                c.size[1] / 2.0,
                "Press a volume button to wake",
                Color::WHITE.alpha(0.45 * hint),
            );
        }
    }
}

/// Draws in content units: x from the left of the centered column, y from
/// the top of the 720-unit canvas. `mm_*` place things on the Deck.
struct Painter<'a> {
    list: &'a mut DrawList,
    fonts: &'a mut Fonts,
    c: Canvas,
    ox: f32,
    f: FontSet,
}

fn stop(at: f32, color: Color) -> ColorStop {
    ColorStop::new(at, color)
}

fn accent_fill(opacity: f32) -> Fill {
    Fill {
        paint: Paint::Linear {
            from: [0.0, 0.0],
            to: [0.0, 1.0],
            gradient: Gradient::new(&[stop(0.0, ACCENT_HI), stop(1.0, ACCENT)]),
        },
        opacity,
        fade: None,
    }
}

/// Content x of a Deck x in mm.
fn mx(x: f32) -> f32 {
    CONTENT_W / 2.0 + x * K
}

/// Canvas y of a Deck y in mm (y up).
fn my(y: f32) -> f32 {
    DECK_TOP + (DECK_TOP_MM - y) * K
}

/// A box on the Deck: center and size in mm, as content units [x, y, w, h].
fn mm_box(cx: f32, cy: f32, w: f32, h: f32) -> [f32; 4] {
    [mx(cx) - w * K / 2.0, my(cy) - h * K / 2.0, w * K, h * K]
}

impl Painter<'_> {
    fn px(&self, r: [f32; 4]) -> Rect {
        self.c.rect(Rect::new(self.ox + r[0], r[1], r[2], r[3]))
    }

    fn s(&self) -> f32 {
        self.c.scale
    }

    fn text(&mut self, font: FontId, size: f32, x: f32, baseline: f32, text: &str, color: Color) {
        let origin = self.c.point([self.ox + x, baseline]);
        self.list
            .text(self.fonts, font, size * self.c.scale, origin, text)
            .fill(Paint::Solid(color));
    }

    fn width(&mut self, font: FontId, size: f32, text: &str) -> f32 {
        self.fonts.measure(font, size * self.c.scale, text) / self.c.scale
    }

    fn text_centered(&mut self, font: FontId, size: f32, cx: f32, cy: f32, text: &str, color: Color) {
        let w = self.width(font, size, text);
        self.text(font, size, cx - w / 2.0, cy + size * 0.36, text, color);
    }

    fn text_right(&mut self, font: FontId, size: f32, right: f32, baseline: f32, text: &str, color: Color) {
        let w = self.width(font, size, text);
        self.text(font, size, right - w, baseline, text, color);
    }

    /// `text` cut with an ellipsis to fit `max` units.
    fn fit(&mut self, font: FontId, size: f32, text: &str, max: f32) -> String {
        if self.width(font, size, text) <= max {
            return text.to_string();
        }
        let mut chars: Vec<char> = text.chars().collect();
        while !chars.is_empty() {
            chars.pop();
            let t: String = chars.iter().collect::<String>() + "…";
            if self.width(font, size, &t) <= max {
                return t;
            }
        }
        String::new()
    }

    /// Plain black, full window.
    fn sky(&mut self) {
        let screen = self.c.rect(Rect::new(0.0, 0.0, self.c.size[0], self.c.size[1]));
        self.list
            .node(Shape::rect(screen))
            .fill(Paint::Solid(Color::BLACK));
    }

    fn header(&mut self) {
        let f = self.f;
        self.text(f.title, 30.0, 4.0, 62.0, "Deckpad", Color::WHITE);
    }

    /// The connection lamp, top right.
    fn status(&mut self, link: &Link, edge: bool, t: f32) {
        let s = self.s();
        let f = self.f;

        let product = if edge { "DualSense Edge" } else { "DualSense" };
        let (color, pulse, title, detail) = match link {
            Link::Connected { .. } => (0x3ddc84, false, "Connected".to_string(), product.to_string()),
            Link::Waiting => (
                0xffb347,
                true,
                "Waiting for your PC".into(),
                "Plug the Deck in with a USB-C cable".into(),
            ),
            Link::Starting => (
                0x7cc4ff,
                true,
                "Starting…".into(),
                "Switching the USB port to device mode".into(),
            ),
            Link::Stopped => (
                0x9aa0aa,
                false,
                "Stopped".into(),
                "Press Start to be a controller again".into(),
            ),
            Link::NotInstalled => (
                0xff5a5a,
                false,
                "Not installed".into(),
                "In Konsole, run:  sudo ./install.sh".into(),
            ),
            Link::Failed(e) => (0xff5a5a, false, "Couldn't start".into(), e.clone()),
        };
        let color = Color::hex(color);
        let level = if pulse {
            0.55 + 0.45 * (t * 4.0).sin().abs()
        } else {
            1.0
        };
        let right = CONTENT_W - 4.0;
        let detail = self.fit(f.medium, 14.0, &detail, 360.0);
        let w = self.width(f.semibold, 17.0, &title).max(self.width(f.medium, 14.0, &detail));
        let d = 12.0;
        let dot = self.px([right - w - 14.0 - d, 46.0 - d / 2.0, d, d]);
        self.list
            .node(Shape::rounded(dot, d / 2.0 * s))
            .fill(Paint::Solid(color))
            .effect(Effect::DropShadow {
                color: color.alpha(0.7 * level),
                offset: [0.0, 0.0],
                blur: 10.0 * s * level,
                spread: 0.0,
            })
            .opacity(0.5 + 0.5 * level);
        let x = right - w;
        self.text(f.semibold, 17.0, x, 52.0, &title, Color::WHITE);
        self.text(f.medium, 14.0, x, 72.0, &detail, Color::WHITE.alpha(0.5));
    }

    fn button(&mut self, b: &Button, r: Rect, primary: bool) {
        let s = self.s();
        let f = self.f;
        let focus = b.focus.value.clamp(0.0, 1.0);
        let dip = b.press.value.max(0.0) * 3.0;
        let rr = [r.x + dip, r.y + dip, r.w - 2.0 * dip, r.h - 2.0 * dip];
        let px = self.px(rr);
        let radius = 6.0 * s;
        let plate = if primary {
            self.list
                .node(Shape::rounded(px, radius))
                .fill(accent_fill(1.0))
        } else {
            self.list
                .node(Shape::rounded(px, radius))
                .fill(Paint::Solid(Color::hex(0x23262e).alpha(0.92)))
        };
        plate
            .stroke(Paint::Solid(Color::WHITE.alpha(0.1)), 1.0 * s, StrokeAlign::Inside)
            .effect(Effect::DropShadow {
                color: Color::hex(0x020814).alpha(0.35),
                offset: [0.0, 4.0 * s],
                blur: 12.0 * s,
                spread: 0.0,
            });
        if focus > 0.01 {
            self.list
                .node(Shape::rounded(px, radius))
                .fill(Fill {
                    paint: Paint::Solid(Color::hex(0xeef1f4)),
                    opacity: focus,
                    fade: None,
                })
                .effect(Effect::DropShadow {
                    color: Color::WHITE.alpha(0.35 * focus),
                    offset: [0.0, 0.0],
                    blur: 16.0 * s,
                    spread: 1.0 * s,
                });
        }
        let ink = Color::WHITE.lerp(Color::hex(0x0e141b), focus);
        let (cx, cy) = (rr[0] + rr[2] / 2.0, rr[1] + rr[3] / 2.0);
        self.text_centered(f.bold, 21.0, cx, cy, &b.label, ink);
        // The controller hint, on the focused button only.
        if focus > 0.5 {
            let d = 24.0;
            let hx = rr[0] + rr[2] - 16.0 - d;
            let hint = self.px([hx, cy - d / 2.0, d, d]);
            self.list
                .node(Shape::rounded(hint, d / 2.0 * s))
                .fill(Paint::Solid(Color::hex(0x0e141b)))
                .opacity((focus - 0.5) * 2.0);
            self.text_centered(f.bold, 14.0, hx + d / 2.0, cy, "A", Color::WHITE);
        }
    }

    /// A two-way switch: DualSense Edge on the left, DualSense on the right.
    /// `knob` slides 0 to 1; focus rings it in white.
    fn mode_switch(&mut self, b: &Button, r: Rect, knob: f32) {
        let s = self.s();
        let f = self.f;
        let focus = b.focus.value.clamp(0.0, 1.0);
        let track = self.px([r.x, r.y, r.w, r.h]);
        self.list
            .node(Shape::rounded(track, r.h / 2.0 * s))
            .fill(Paint::Solid(Color::hex(0x16181d)))
            .stroke(
                Paint::Solid(Color::WHITE.alpha(0.1).lerp(Color::WHITE.alpha(0.85), focus)),
                (1.0 + focus) * s,
                StrokeAlign::Outside,
            );
        let inset = 3.0;
        let half = r.w / 2.0 - inset;
        let dip = b.press.value.max(0.0) * 1.5;
        let kx = r.x + inset + knob * half;
        let k = self.px([kx + dip, r.y + inset + dip, half - 2.0 * dip, r.h - 2.0 * inset - 2.0 * dip]);
        self.list
            .node(Shape::rounded(k, (r.h / 2.0 - inset) * s))
            .fill(accent_fill(1.0));
        let cy = r.y + r.h / 2.0;
        for (i, label) in ["DualSense Edge", "DualSense"].into_iter().enumerate() {
            let on = 1.0 - (knob - i as f32).abs().min(1.0);
            let ink = Color::WHITE.alpha(0.5 + 0.5 * on);
            let cx = r.x + inset + half * (i as f32 + 0.5);
            self.text_centered(f.semibold, 15.0, cx, cy, label, ink);
        }
    }

    /// A key on the Deck: dark plastic, lit Steam blue while pressed.
    fn key(&mut self, r: [f32; 4], radius: f32, label: &str, size: f32, glow: f32) {
        let s = self.s();
        let f = self.f;
        let px = self.px(r);
        self.list
            .node(Shape::rounded(px, radius * s))
            .fill(Paint::Linear {
                from: [0.0, 0.0],
                to: [0.0, 1.0],
                gradient: Gradient::new(&[stop(0.0, KEY_TOP), stop(1.0, KEY_BOTTOM)]),
            })
            .stroke(Paint::Solid(Color::WHITE.alpha(0.07)), 1.0 * s, StrokeAlign::Inside)
            .effect(Effect::DropShadow {
                color: Color::BLACK.alpha(0.45),
                offset: [0.0, 2.0 * s],
                blur: 4.0 * s,
                spread: 0.0,
            });
        if glow > 0.01 {
            self.list
                .node(Shape::rounded(px, radius * s))
                .fill(accent_fill(glow))
                .effect(Effect::DropShadow {
                    color: ACCENT.alpha(0.8 * glow),
                    offset: [0.0, 0.0],
                    blur: 16.0 * s,
                    spread: 1.0 * s,
                });
        }
        if !label.is_empty() {
            let ink = Color::WHITE.alpha(0.82).lerp(Color::WHITE, glow);
            self.text_centered(
                f.bold,
                size,
                r[0] + r[2] / 2.0,
                r[1] + r[3] / 2.0,
                label,
                ink,
            );
        }
    }

    /// A recess in the face: a stick well or trackpad bed.
    fn recess(&mut self, r: [f32; 4], radius: f32, color: Color) {
        let s = self.s();
        let px = self.px(r);
        self.list
            .node(Shape::rounded(px, radius * s))
            .fill(Paint::Solid(color))
            .stroke(Paint::Solid(Color::WHITE.alpha(0.05)), 1.0 * s, StrokeAlign::Outside)
            .effect(Effect::InnerShadow {
                color: Color::BLACK.alpha(0.7),
                offset: [0.0, 2.5 * s],
                blur: 7.0 * s,
                spread: 0.0,
            });
    }

    /// Thumbstick: a Ø21.2 mm cap in a Ø31 mm well, with a Ø14 mm dish.
    fn stick(&mut self, x_mm: f32, y_mm: f32, x: i16, y: i16, glow: f32) {
        let s = self.s();
        let (well, cap, dish, travel) = (31.0, 21.2, 14.0, 5.0);
        let wr = mm_box(x_mm, y_mm, well, well);
        self.recess(wr, well / 2.0 * K, Color::hex(0x101216));
        let (dx, dy) = (
            x as f32 / 32767.0 * travel,
            y as f32 / 32767.0 * travel,
        );
        let (cx, cy) = (x_mm + dx, y_mm + dy);
        let cr = self.px(mm_box(cx, cy, cap, cap));
        self.list
            .node(Shape::rounded(cr, cap / 2.0 * K * s))
            .fill(Paint::Radial {
                center: [0.42, 0.3],
                radius: [0.85, 0.85],
                gradient: Gradient::new(&[stop(0.0, Color::hex(0x585e69)), stop(1.0, KEY_BOTTOM)]),
            })
            .effect(Effect::DropShadow {
                color: Color::BLACK.alpha(0.6),
                offset: [0.0, 5.0 * s],
                blur: 10.0 * s,
                spread: 0.0,
            });
        let dr = self.px(mm_box(cx, cy, dish, dish));
        self.list
            .node(Shape::rounded(dr, dish / 2.0 * K * s))
            .fill(Paint::Solid(Color::hex(0x22252b)))
            .effect(Effect::InnerShadow {
                color: Color::BLACK.alpha(0.6),
                offset: [0.0, 2.0 * s],
                blur: 5.0 * s,
                spread: 0.0,
            });
        if glow > 0.01 {
            self.list
                .node(Shape::rounded(cr, cap / 2.0 * K * s))
                .fill(accent_fill(glow))
                .effect(Effect::DropShadow {
                    color: ACCENT.alpha(0.8 * glow),
                    offset: [0.0, 0.0],
                    blur: 16.0 * s,
                    spread: 1.0 * s,
                });
        }
    }

    /// A 33.1 mm square trackpad with the thumb's position on it.
    fn trackpad(&mut self, x_mm: f32, y_mm: f32, x: i16, y: i16, touch: f32, click: f32) {
        let s = self.s();
        let size = 33.1;
        let r = mm_box(x_mm, y_mm, size, size);
        self.recess(r, 4.0 * K, Color::hex(0x1a1c21));
        let px = self.px(r);
        if click > 0.01 {
            self.list
                .node(Shape::rounded(px, 4.0 * K * s))
                .fill(accent_fill(0.45 * click));
        }
        if touch > 0.01 {
            let u = x as f32 / 65535.0 * size;
            let v = y as f32 / 65535.0 * size;
            let d = 7.0;
            let dot = self.px(mm_box(x_mm + u, y_mm + v, d, d));
            self.list
                .node(Shape::rounded(dot, d / 2.0 * K * s))
                .fill(Paint::Radial {
                    center: [0.5, 0.5],
                    radius: [0.5, 0.5],
                    gradient: Gradient::new(&[
                        stop(0.0, Color::hex(0xe8f5ff)),
                        stop(0.55, ACCENT_HI),
                        stop(1.0, ACCENT.alpha(0.0)),
                    ]),
                })
                .effect(Effect::DropShadow {
                    color: ACCENT.alpha(0.7),
                    offset: [0.0, 0.0],
                    blur: 18.0 * s,
                    spread: 0.0,
                })
                .opacity(touch);
        }
    }

    /// An analog trigger: a bar that fills as it's squeezed.
    fn trigger(&mut self, r: [f32; 4], label: &str, value: u16, flip: bool) {
        let s = self.s();
        let f = self.f;
        let t = value as f32 / 32767.0;
        let px = self.px(r);
        let radius = 4.0 * s;
        self.list
            .node(Shape::rounded(px, radius))
            .fill(Paint::Solid(Color::WHITE.alpha(0.06)))
            .stroke(Paint::Solid(Color::WHITE.alpha(0.14)), 1.0 * s, StrokeAlign::Inside);
        if t > 0.01 {
            let w = (r[2] * t).max(8.0);
            let x = if flip { r[0] + r[2] - w } else { r[0] };
            let bar = self.px([x, r[1], w, r[3]]);
            self.list
                .node(Shape::rounded(bar, radius))
                .fill(accent_fill(1.0))
                .effect(Effect::DropShadow {
                    color: ACCENT.alpha(0.6 * t),
                    offset: [0.0, 0.0],
                    blur: 14.0 * s,
                    spread: 0.0,
                });
        }
        let base = r[1] + r[3] / 2.0 + 4.5;
        let ink = Color::WHITE.alpha(0.9);
        if flip {
            self.text_right(f.bold, 12.0, r[0] + r[2] - 8.0, base, label, ink);
        } else {
            self.text(f.bold, 12.0, r[0] + 8.0, base, label, ink);
        }
    }

    /// The Deck, front view, to scale.
    fn deck(
        &mut self,
        state: Option<DeckState>,
        glow: &[f32; CONTROLS],
        battery: Option<u8>,
        edge: bool,
    ) {
        let s = self.s();
        let g = |c: C| glow[c as usize];
        let st = state.unwrap_or_default();

        // Shoulders, seen over the top edge: triggers above, bumpers below.
        for (side, label, value, flip) in [(-1.0, "L2", st.lt, false), (1.0, "R2", st.rt, true)] {
            let r = mm_box(side * 118.0, DECK_TOP_MM + 11.5, 54.0, 5.5);
            self.trigger(r, label, value, flip);
        }
        self.key(mm_box(-118.0, DECK_TOP_MM + 3.5, 48.0, 5.0), 2.5 * K, "L1", 11.0, g(C::L1));
        self.key(mm_box(118.0, DECK_TOP_MM + 3.5, 48.0, 5.0), 2.5 * K, "R1", 11.0, g(C::R1));

        // Silhouette: 298.3 x 116.5 mm, tight corners on top, round below.
        let body = self.px(mm_box(0.0, 0.6, 298.26, 116.51));
        let rad = |mm: f32| mm * K * s;
        self.list
            .node(Shape::Box {
                rect: body,
                radii: [rad(16.0), rad(16.0), rad(30.0), rad(30.0)],
                slant: 0.0,
                rotation: 0.0,
            })
            .fill(Paint::Solid(SHELL))
            .stroke(Paint::Solid(Color::WHITE.alpha(0.1)), 1.0 * s, StrokeAlign::Inside);
        // Face plate: full width (±142 mm) down to y = 2, then tapering to
        // ±101 mm at the bottom; built from a box and two mirrored slanted
        // boxes, all one flat color so the seams don't show.
        let upper = self.px(mm_box(0.0, 29.2, 284.0, 54.3));
        self.list
            .node(Shape::Box {
                rect: upper,
                radii: [rad(14.0), rad(14.0), 0.0, 0.0],
                slant: 0.0,
                rotation: 0.0,
            })
            .fill(Paint::Solid(FACE));
        let (h, w) = (64.3, 150.0);
        let slant = (20.15f32 / (h / 2.0)).atan();
        for side in [-1.0f32, 1.0] {
            let r = self.px(mm_box(side * 46.15, 8.0 - h / 2.0, w, h));
            let radii = if side < 0.0 {
                [0.0, 0.0, 0.0, rad(12.0)]
            } else {
                [0.0, 0.0, rad(12.0), 0.0]
            };
            self.list
                .node(Shape::Box {
                    rect: r,
                    radii,
                    // Outer edges lean out at the top: left negative, right positive.
                    slant: side * slant,
                    rotation: 0.0,
                })
                .fill(Paint::Solid(FACE));
        }

        // Speaker grilles: 3.5 x 1.3 mm slots, three rows each side.
        for side in [-1.0f32, 1.0] {
            for (y, xs) in [
                (-34.03, &[91.30, 95.76, 100.23, 104.70][..]),
                (-37.23, &[89.07, 93.53, 98.00, 102.46][..]),
                (-40.44, &[91.30, 95.76, 100.23][..]),
            ] {
                for &x in xs {
                    let r = self.px(mm_box(side * x, y, 3.49, 1.27));
                    self.list
                        .node(Shape::rounded(r, 0.63 * K * s))
                        .fill(Paint::Solid(Color::hex(0x0b0c0f)));
                }
            }
        }

        // Left: d-pad (22 mm cross), stick, trackpad, View, Steam.
        let (dx, dy, arm) = (-131.71, 39.59, 7.8);
        for r in [mm_box(dx, dy, 22.0, arm), mm_box(dx, dy, arm, 22.0)] {
            self.key(r, 1.5 * K, "", 0.0, 0.0);
        }
        let reach = (22.0 - arm) / 2.0;
        for (c, ox, oy) in [
            (C::Up, 0.0, 1.0),
            (C::Down, 0.0, -1.0),
            (C::Left, -1.0, 0.0),
            (C::Right, 1.0, 0.0),
        ] {
            let glow = g(c);
            if glow > 0.01 {
                let (w, h) = if ox != 0.0 { (reach + 1.0, arm) } else { (arm, reach + 1.0) };
                let off = arm / 2.0 + reach / 2.0 - 0.5;
                let r = self.px(mm_box(dx + ox * off, dy + oy * off, w, h));
                self.list
                    .node(Shape::rounded(r, 1.5 * K * s))
                    .fill(accent_fill(glow))
                    .effect(Effect::DropShadow {
                        color: ACCENT.alpha(0.8 * glow),
                        offset: [0.0, 0.0],
                        blur: 16.0 * s,
                        spread: 1.0 * s,
                    });
            }
        }
        self.stick(-102.83, 34.5, st.lx, st.ly, g(C::L3));
        self.trackpad(-105.78, 1.34, st.lpad_x, st.lpad_y, g(C::LTouch), g(C::LClick));
        self.key(mm_box(-115.12, 51.85, 9.51, 4.23), 2.1 * K, "", 0.0, g(C::View));
        self.key(mm_box(-97.65, -24.09, 16.85, 7.12), 3.56 * K, "STEAM", 8.5, g(C::Steam));

        // Right: face buttons (Ø9.3 mm), stick, trackpad, Menu, Quick Access.
        for (c, label, x, y) in [
            (C::Y, "Y", 131.71, 48.33),
            (C::A, "A", 131.71, 30.84),
            (C::X, "X", 122.95, 39.59),
            (C::B, "B", 140.44, 39.59),
        ] {
            self.key(mm_box(x, y, 9.33, 9.33), 4.67 * K, label, 15.0, g(c));
        }
        self.stick(102.83, 34.5, st.rx, st.ry, g(C::R3));
        self.trackpad(105.78, 1.34, st.rpad_x, st.rpad_y, g(C::RTouch), g(C::RClick));
        self.key(mm_box(115.12, 51.85, 9.51, 4.23), 2.1 * K, "", 0.0, g(C::Menu));
        self.key(mm_box(97.65, -24.09, 16.85, 7.12), 3.56 * K, "···", 13.0, g(C::Qam));

        self.screen(state, battery);

        // Back buttons, seen through the shell: 21 x 20.5 mm pads on the
        // rear of each grip (L4 behind the left trackpad, L5 below it).
        for (c, label, x, y) in [
            (C::L4, "L4", -109.4, -0.25),
            (C::L5, "L5", -109.4, -22.75),
            (C::R4, "R4", 109.4, -0.25),
            (C::R5, "R5", 109.4, -22.75),
        ] {
            self.back_button(mm_box(x, y, 21.0, 20.5), label, g(c), edge);
        }
    }

    /// A control on the back, drawn as a translucent panel over the face.
    /// A plain DualSense has nothing to map them to, so they're faint then.
    fn back_button(&mut self, r: [f32; 4], label: &str, glow: f32, mapped: bool) {
        let s = self.s();
        let f = self.f;
        let px = self.px(r);
        let radius = 3.0 * K * s;
        let glow = if mapped { glow } else { 0.0 };
        let dim = if mapped { 1.0 } else { 0.35 };
        let fill = Color::WHITE.alpha(0.07 * dim).lerp(ACCENT.alpha(0.4), glow);
        let line = Color::WHITE.alpha(0.28 * dim).lerp(ACCENT_HI, glow);
        self.list
            .node(Shape::rounded(px, radius))
            .fill(Paint::Solid(fill))
            .stroke(Paint::Solid(line), 1.0 * s, StrokeAlign::Inside);
        if glow > 0.01 {
            self.list
                .node(Shape::rounded(px, radius))
                .fill(Fill {
                    paint: Paint::Solid(Color::WHITE.alpha(0.0)),
                    opacity: 0.0,
                    fade: None,
                })
                .effect(Effect::DropShadow {
                    color: ACCENT.alpha(0.5 * glow),
                    offset: [0.0, 0.0],
                    blur: 14.0 * s,
                    spread: 0.0,
                });
        }
        let ink = Color::WHITE.alpha(0.7 * dim).lerp(Color::WHITE, glow);
        self.text(f.bold, 12.0, r[0] + 7.0, r[1] + 17.0, label, ink);
    }

    /// Cover glass (173.7 x 106.7 mm) and the 151.7 x 95.2 mm display in
    /// it, showing motion, battery and what the PC is getting.
    fn screen(&mut self, state: Option<DeckState>, battery: Option<u8>) {
        let s = self.s();
        let f = self.f;
        let glass = self.px(mm_box(0.0, 0.0, 173.66, 106.66));
        self.list
            .node(Shape::rounded(glass, 2.5 * K * s))
            .fill(Paint::Solid(Color::hex(0x050608)))
            .stroke(Paint::Solid(Color::BLACK.alpha(0.8)), 1.0 * s, StrokeAlign::Outside);
        let [x, y, w, h] = mm_box(0.0, 1.73, 151.7, 95.2);
        let display = self.px([x, y, w, h]);
        self.list
            .node(Shape::rounded(display, 1.0 * s))
            .fill(Paint::Linear {
                from: [0.0, 0.0],
                to: [0.0, 1.0],
                gradient: Gradient::new(&[stop(0.0, Color::hex(0x0e1622)), stop(1.0, Color::hex(0x080b10))]),
            });

        let dim = Color::WHITE.alpha(0.5);
        let ink = Color::WHITE.alpha(0.88);
        let (l, r) = (x + 28.0, x + w - 28.0);
        let batt = battery.map_or("Battery —".to_string(), |b| format!("Battery {b}%"));
        self.text(f.medium, 15.0, l, y + 38.0, &batt, dim);

        let Some(st) = state else {
            self.text_centered(f.bold, 22.0, x + w / 2.0, y + h / 2.0 - 12.0, "Controller not found", ink);
            self.text_centered(
                f.medium,
                15.0,
                x + w / 2.0,
                y + h / 2.0 + 20.0,
                "Deckpad reads the Deck's own controls",
                dim,
            );
            return;
        };
        let track_x = l + 30.0;
        let track_w = w - 56.0 - 30.0 - 100.0;
        for (i, (name, v)) in ["X", "Y", "Z"].iter().zip(st.gyro).enumerate() {
            let row = y + 122.0 + i as f32 * 60.0;
            let dps = v as f32 / 16.0;
            self.text(f.bold, 15.0, l, row + 5.0, name, dim);
            let track = self.px([track_x, row - 5.0, track_w, 10.0]);
            self.list
                .node(Shape::rounded(track, 5.0 * s))
                .fill(Paint::Solid(Color::WHITE.alpha(0.07)));
            let mid = track_x + track_w / 2.0;
            let tick = self.px([mid - 1.0, row - 10.0, 2.0, 20.0]);
            self.list
                .node(Shape::rect(tick))
                .fill(Paint::Solid(Color::WHITE.alpha(0.25)));
            let t = (dps / GYRO_FULL).clamp(-1.0, 1.0);
            let len = t.abs() * track_w / 2.0;
            if len > 1.0 {
                let bx = if t > 0.0 { mid } else { mid - len };
                let bar = self.px([bx, row - 5.0, len, 10.0]);
                self.list
                    .node(Shape::rounded(bar, 5.0 * s))
                    .fill(accent_fill(1.0))
                    .effect(Effect::DropShadow {
                        color: ACCENT.alpha(0.5),
                        offset: [0.0, 0.0],
                        blur: 10.0 * s,
                        spread: 0.0,
                    });
            }
            self.text_right(f.semibold, 15.0, r, row + 5.0, &format!("{dps:+.0}°/s"), ink);
        }

    }
}
