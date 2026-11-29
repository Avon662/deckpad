//! deckpad: use a Steam Deck as a wired DualSense Edge controller.
//!
//! The library behind the `deckpad` binary (src/bin/deckpad): reading the
//! Deck's controller, speaking DualSense, the root-only USB side (`serve`),
//! and `gui`, the small immediate-mode GUI the window is drawn with.

pub mod deck;
pub mod dualsense;
pub mod gui;
pub mod serve;
pub mod status;
pub mod usb;
