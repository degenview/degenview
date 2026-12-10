//! What the soft keyboard typed, handed to egui as events.
//!
//! egui takes typed characters as `egui::Event::Ime(ImeEvent::Commit(_))`; everything else a text
//! field receives is a physical key, and a phone has none. Without those events a field can be
//! focused, the keyboard can appear, and no character ever arrives — which is exactly what happens
//! on Android: winit's Android backend answers "allow IME" by showing the keyboard, and never turns
//! what the keyboard composes into a `winit::event::Ime`, so egui-winit has nothing to forward.
//!
//! The text is read from `android-activity`'s `TextInputState` instead, which the IME keeps up to
//! date (`GameActivity` feeds its own `InputConnection` into it). Each frame the whole field text is
//! compared with what was seen last frame, and the difference is what was typed, pasted or deleted.
//! That is the shape the state comes in — a snapshot of the field — so it is also the shape that
//! needs no JNI of its own.
//!
//! Only Android has any of this; a desktop keyboard writes into egui directly.

/// The characters typed since the last frame, as the events egui knows how to read.
///
/// Empty on every platform but Android, where there is no other way to type.
#[cfg(target_os = "android")]
pub fn typed_events() -> Vec<eframe::egui::Event> {
    let Some((typed, deleted)) = typed_since_last_frame() else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for _ in 0..deleted {
        // The key egui's own fields delete on: `Backspace`, pressed.
        events.push(eframe::egui::Event::Key {
            key: eframe::egui::Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: eframe::egui::Modifiers::NONE,
        });
    }
    if !typed.is_empty() {
        events.push(eframe::egui::Event::Ime(eframe::egui::ImeEvent::Commit(typed)));
    }
    events
}

/// The field text as it was last frame, so the next frame can tell what changed.
#[cfg(target_os = "android")]
fn last_text() -> &'static std::sync::Mutex<String> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();
    LAST.get_or_init(|| std::sync::Mutex::new(String::new()))
}

/// What the IME's field says now, against what it said last frame: the text appended, and how many
/// characters were removed.
///
/// `None` when there is no shell to ask, which is what a test sees.
#[cfg(target_os = "android")]
fn typed_since_last_frame() -> Option<(String, usize)> {
    let app = crate::paths::android_app()?;
    let now = app.text_input_state().text;
    let mut last = last_text().lock().ok()?;
    // Only the tail that grew matters: a field that was `abc` and is now `abcd` gained `d`, and one
    // that shrank lost characters from wherever the cursor was. Comparing lengths is what the
    // snapshot allows, and it covers typing, backspace and paste alike.
    let (typed, deleted) = if now.len() >= last.len() && now.starts_with(last.as_str()) {
        (now[last.len()..].to_owned(), 0)
    } else if now.len() < last.len() {
        (String::new(), last.chars().count().saturating_sub(now.chars().count()))
    } else {
        // The text changed in the middle (a selection was replaced): take the whole new field and
        // let egui's field reconcile it. Sending the difference would land in the wrong place.
        (now.clone(), 0)
    };
    *last = now;
    Some((typed, deleted))
}

/// Nothing to report: a desktop keyboard writes into egui directly.
#[cfg(not(target_os = "android"))]
pub fn typed_events() -> Vec<eframe::egui::Event> {
    Vec::new()
}
