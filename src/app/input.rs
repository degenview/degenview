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
        events.push(eframe::egui::Event::Ime(eframe::egui::ImeEvent::Commit(
            typed,
        )));
    }
    events
}

/// The field text as it was last frame, so the next frame can tell what changed.
///
/// Also remembers whether a field had focus last frame. egui lays out whatever is focused, and a
/// field that was just left still holds its text: without this the next field's contents would be
/// read as a change against the previous field's, and typing in an empty field would first delete
/// the length of the one before it.
#[cfg(target_os = "android")]
struct Last {
    text: Vec<char>,
    was_focused: bool,
}

#[cfg(target_os = "android")]
fn last() -> &'static std::sync::Mutex<Option<Last>> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<Option<Last>>> = std::sync::OnceLock::new();
    LAST.get_or_init(|| std::sync::Mutex::new(None))
}

/// What the IME's field says now, against what it said last frame: the text appended, and how many
/// characters were removed.
///
/// Compared by character, not by byte: a Chinese character is three bytes, so a byte offset would
/// count one deletion as three and could slice a character in half.
///
/// A change that is not at the end — a selection replaced, the caret moved into the middle of the
/// field — cannot be expressed as "typed this many, deleted that many", and sending the whole field
/// would append it to what egui already holds. Those frames report nothing and reset the memory to
/// what the field now says, so the next frame is compared from the right place. The text a person
/// replaced is the one case this cannot carry, which is worth less than corrupting the field on
/// every ordinary keystroke.
///
/// `None` when there is no shell to ask, which is what a test sees.
#[cfg(target_os = "android")]
fn typed_since_last_frame() -> Option<(String, usize)> {
    let app = crate::paths::android_app()?;
    let state = app.text_input_state();
    let now: Vec<char> = state.text.chars().collect();
    // Give the IME back what it just told us, at the caret it reported. That is what makes a
    // long-press Paste work: the IME reads `getTextBeforeCursor` out of the state it was handed, and
    // with the field's own text there it pastes into the right place instead of deciding there is
    // nothing to paste into. Written here rather than from egui because egui keeps a `TextEdit`'s
    // text on the widget, not somewhere a frame can read it from the outside.
    publish_ime_text(&state.text, state.selection.end);
    let focused = egui_has_focus();
    let mut guard = last().lock().ok()?;

    let typed = match guard.as_ref() {
        // A field that was not focused last frame has no history to compare against: whatever it
        // holds now was there before, so it is remembered and nothing is reported.
        Some(previous) if previous.was_focused => {
            if now.len() >= previous.text.len() && now.starts_with(&previous.text) {
                let tail: String = now[previous.text.len()..].iter().collect();
                let deleted = 0;
                *guard = Some(Last {
                    text: now,
                    was_focused: focused,
                });
                return Some((tail, deleted));
            }
            if now.len() < previous.text.len() && previous.text.starts_with(&now) {
                let deleted = previous.text.len() - now.len();
                *guard = Some(Last {
                    text: now,
                    was_focused: focused,
                });
                return Some((String::new(), deleted));
            }
            // Changed somewhere other than the end: remember it, report nothing.
            *guard = Some(Last {
                text: now,
                was_focused: focused,
            });
            return Some((String::new(), 0));
        }
        _ => String::new(),
    };
    *guard = Some(Last {
        text: now,
        was_focused: focused,
    });
    Some((typed, 0))
}

/// Whether any egui widget held the keyboard focus when the last frame ended.
///
/// `raw_input_hook` runs before this frame's widgets exist, so it cannot ask egui "what is focused
/// now" — and it does not need to. A field that had focus a moment ago still holds its text; a
/// field that did not was not being typed into, so its contents must not be read as a change. The
/// answer from the end of the last frame is exactly that distinction.
#[cfg(target_os = "android")]
fn egui_has_focus() -> bool {
    FOCUSED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether egui had a focused widget when the last frame ended, set once a frame by
/// `raw_input_hook` (`app/mod.rs`) from the context it is handed.
#[cfg(target_os = "android")]
pub static FOCUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the IME should treat as the text being edited, kept in step from what it reports.
///
/// The IME reads the text around the caret out of its own `Editable` (`getTextBeforeCursor`,
/// `getTextAfterCursor`) before it pastes: with nothing there it decides there is no field to paste
/// into and does nothing, which is why a long-press Paste in a field never inserted anything even
/// once typing worked. `GameActivity` fills that `Editable` from the `TextInputState` the app writes
/// back, so what the IME has told us is written straight back: the field it is editing holds exactly
/// what the IME last committed, and egui applies the same text to the widget.
///
/// Written only when it differs from the last push — the state sits behind a lock in
/// `android-activity` and an unchanged write would still cross JNI every frame.
#[cfg(target_os = "android")]
static PUSHED: std::sync::Mutex<Option<(String, usize)>> = std::sync::Mutex::new(None);

/// Writes `text` back as the IME's editing state, so it can paste into the field.
///
/// `caret` is where the caret sits in `text`, in characters: the IME counts characters, and egui
/// counts bytes, so a Chinese character would otherwise put the caret three times too far along and
/// a paste would land in the middle of one.
#[cfg(target_os = "android")]
pub fn publish_ime_text(text: &str, caret: usize) {
    let Some(app) = crate::paths::android_app() else {
        return;
    };
    let Ok(mut pushed) = PUSHED.lock() else {
        return;
    };
    let caret = caret.min(text.chars().count());
    // Include the caret: moving it without changing a character must still be written back, or the
    // IME keeps the old position and the next paste or keystroke lands in the wrong place.
    let key = (text.to_owned(), caret);
    if pushed.as_ref() == Some(&key) {
        return;
    }
    *pushed = Some(key);
    drop(pushed);
    app.set_text_input_state(android_activity::input::TextInputState {
        text: text.to_owned(),
        selection: android_activity::input::TextSpan {
            start: caret,
            end: caret,
        },
        compose_region: None,
    });
}

/// Nothing to report: a desktop keyboard writes into egui directly.
#[cfg(not(target_os = "android"))]
pub fn typed_events() -> Vec<eframe::egui::Event> {
    Vec::new()
}
