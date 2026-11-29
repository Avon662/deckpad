//! Where the controller state on screen comes from: the Deck's own
//! controller over hidraw (readable by the `deck` user on SteamOS, and
//! shared, so the daemon reads it at the same time), or a scripted demo for
//! previews off the Deck.

use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use deckpad::deck::{self, Buttons, DeckState};

pub enum Source {
    Live(Arc<Mutex<Option<(DeckState, Instant)>>>),
    Demo,
}

impl Source {
    pub fn live() -> Source {
        let latest = Arc::new(Mutex::new(None));
        let shared = latest.clone();
        thread::spawn(move || {
            loop {
                if let Ok(mut c) = deck::Controller::open() {
                    while let Ok(read) = c.read() {
                        if let Some(s) = read {
                            *shared.lock().unwrap() = Some((s, Instant::now()));
                        }
                    }
                }
                thread::sleep(Duration::from_secs(1));
            }
        });
        Source::Live(latest)
    }

    /// The controller right now, or `None` if it isn't reporting. `t` is
    /// seconds since start (drives the demo).
    pub fn state(&self, t: f32) -> Option<DeckState> {
        match self {
            Source::Live(latest) => {
                let latest = *latest.lock().unwrap();
                latest
                    .filter(|(_, at)| at.elapsed() < Duration::from_millis(500))
                    .map(|(s, _)| s)
            }
            Source::Demo => Some(demo(t)),
        }
    }
}

/// A few seconds of someone playing, looped: sticks circling, triggers
/// squeezing, a thumb on the right pad, buttons in turn.
fn demo(t: f32) -> DeckState {
    let wave = |speed: f32, phase: f32| (t * speed + phase).sin();
    let axis = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16;
    let trigger = |v: f32| (v.clamp(0.0, 1.0) * 32767.0) as u16;
    // One button at a time, a third of a second each.
    let beat = (t * 3.0) as u32 % 16;
    let on = |n: u32| beat == n;
    let buttons = Buttons {
        a: on(0) || on(8),
        b: on(1),
        x: on(2),
        y: on(3),
        r1: on(4),
        l1: on(5),
        r4: on(6),
        l5: on(7),
        up: on(9),
        right: on(10),
        down: on(11),
        left: on(12),
        menu: on(13),
        r3: on(14),
        rpad_touch: (t % 4.0) > 1.5,
        rpad_click: (t % 4.0) > 3.4,
        ..Buttons::default()
    };
    DeckState {
        buttons,
        lx: axis(0.8 * wave(1.3, 0.0)),
        ly: axis(0.8 * wave(1.3, 1.57)),
        rx: axis(0.55 * wave(0.7, 0.4)),
        ry: axis(0.35 * wave(1.9, 0.0)),
        lt: trigger(wave(0.9, 0.0) * 0.6 + 0.4),
        rt: trigger(wave(1.7, 2.0) * 0.7 + 0.3),
        rpad_x: axis(0.45 * wave(2.1, 0.0)),
        rpad_y: axis(0.4 * wave(1.4, 0.8)),
        accel: [0, 16384, 0],
        gyro: [
            (wave(1.1, 0.0) * 1400.0) as i16,
            (wave(0.6, 1.0) * 2600.0) as i16,
            (wave(1.8, 2.0) * 700.0) as i16,
        ],
        ..DeckState::default()
    }
}

/// The Deck's battery, percent. `None` off a Deck.
pub fn battery() -> Option<u8> {
    let text = std::fs::read_to_string("/sys/class/power_supply/BAT1/capacity").ok()?;
    text.trim().parse().ok()
}
