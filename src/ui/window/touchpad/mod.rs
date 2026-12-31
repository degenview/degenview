//! A Windows precision touchpad, read through DirectManipulation.
//!
//! Windows turns a two-finger swipe into plain mouse-wheel messages for a program that does not
//! ask for more, and those stop when the fingers do: a flick does not coast. DirectManipulation,
//! which browsers use, reports the fingers and then the coasting after them. A window hands it
//! every touchpad contact and this gives egui what it says, as the wheel and pinch events a Mac's
//! trackpad sends. A mouse wheel and a touch screen are not affected.
//!
//! If any step fails, or the window of a contact cannot be told, the contact is left to Windows
//! and the wheel messages arrive as before.

#[cfg(any(windows, test))]
mod gesture;
#[cfg(windows)]
mod windows_dm;

#[cfg(windows)]
pub use windows_dm::install;

/// Only Windows needs this: elsewhere the windowing library reports a trackpad whole.
#[cfg(not(windows))]
pub fn install(_ctx: &eframe::egui::Context) {}
