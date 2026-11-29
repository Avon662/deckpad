//! Colors, slant and material numbers shared by every widget.

use crate::gui::draw::{Color, ColorStop, Gradient};

/// Every slanted element leans this far, top to the right.
pub const SLANT_DEGREES: f32 = 9.0;

pub fn slant() -> f32 {
    SLANT_DEGREES.to_radians()
}

/// Lit text: deep brown on amber.
pub const LIT_INK: Color = Color::hex(0x2a1200);
/// Unlit text on frosted acrylic.
pub const IDLE_INK: Color = Color::hex(0x2b2a31);

/// The lamp's base, warm at the bulb to deep amber at the far end.
pub fn lamp_gradient() -> Gradient {
    Gradient::new(&[
        ColorStop::new(0.0, Color::hex(0xf9c47c)),
        ColorStop::new(0.45, Color::hex(0xee9e45)),
        ColorStop::new(1.0, Color::hex(0xd9761c)),
    ])
}

/// The hot spot behind the icon.
pub fn hot_spot() -> Gradient {
    Gradient::new(&[
        ColorStop::new(0.0, Color::hex(0xffe7bf)),
        ColorStop::new(0.3, Color::hex(0xfab254).alpha(0.95)),
        ColorStop::new(0.6, Color::hex(0xec8c28).alpha(0.55)),
        ColorStop::new(1.0, Color::hex(0xe6821e).alpha(0.0)),
    ])
}

/// Frosted acrylic, top to bottom.
pub fn frost() -> Gradient {
    Gradient::new(&[
        ColorStop::new(0.0, Color::WHITE.alpha(0.86)),
        ColorStop::new(1.0, Color::hex(0xe8eef8).alpha(0.74)),
    ])
}

/// Checker colors: unlit (printed into frost) and lit (lamp through it).
pub const CHECKER_IDLE: [Color; 2] = [Color::hex(0x28203a).alpha(0.085), Color::WHITE.alpha(0.22)];
pub const CHECKER_LIT: [Color; 2] = [
    Color::hex(0x782d00).alpha(0.2),
    Color::hex(0xffe4b9).alpha(0.26),
];

/// A sky-blue backdrop gradient.
pub fn sky() -> Gradient {
    Gradient::new(&[
        ColorStop::new(0.0, Color::hex(0x2272cc)),
        ColorStop::new(0.38, Color::hex(0x1559b0)),
        ColorStop::new(0.72, Color::hex(0x0d4290)),
        ColorStop::new(1.0, Color::hex(0x0a3374)),
    ])
}
