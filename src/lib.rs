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

use std::sync::{Mutex, MutexGuard};

/// Locks `m`, even if a thread panicked while holding it. The data behind
/// every lock here is plain state (the latest report, a counter), still
/// usable after a panic, and one thread's panic must not take down the
/// threads that put the USB port back.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
