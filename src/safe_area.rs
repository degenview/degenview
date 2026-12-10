//! How much of the screen the system's own bars take, for the layout to keep clear of.
//!
//! A phone draws the app edge to edge, under the status bar at the top and the gesture bar at the
//! bottom. egui knows how to leave that room — `RawInput::safe_area_insets` is subtracted from the
//! viewport's rectangle to give `Context::content_rect` — but it cannot ask Android itself, so the
//! number comes here and is handed over in `eframe::App::raw_input_hook`.
//!
//! The NDK is no help: `AndroidApp::content_rect` reports the window's content area, which for an
//! edge-to-edge window is the whole window, so its difference from the size is zero and the app
//! paints over the bars. `WindowInsets` is the API that knows, and only Java can read it, so the
//! shell measures it (`MainActivity.java`) and this reads the numbers back through JNI.
//!
//! Only Android answers. Every other platform's windows are already inside their own frame, and the
//! insets stay empty, which leaves the desktop's root viewport exactly as it was.

/// The room the status bar, the gesture bar, a notch or a rounded corner take, as egui wants it.
///
/// `None` on a platform with none to report, and on Android before the shell has measured them (the
/// first frames of a launch), so a stale rectangle is never kept.
#[cfg(target_os = "android")]
pub fn insets() -> Option<eframe::egui::SafeAreaInsets> {
    let (left, top, right, bottom, density) = read_from_shell()?;
    if density <= 0.0 {
        return None;
    }
    // The shell measures in physical pixels; egui counts in points.
    let (left, top, right, bottom) = (
        left as f32 / density,
        top as f32 / density,
        right as f32 / density,
        bottom as f32 / density,
    );
    if left <= 0.5 && top <= 0.5 && right <= 0.5 && bottom <= 0.5 {
        return None;
    }
    Some(eframe::egui::SafeAreaInsets(eframe::egui::epaint::MarginF32 {
        left,
        right,
        top,
        bottom,
    }))
}

/// The four insets and the display density the shell last measured, in physical pixels.
///
/// `None` when the shell cannot be reached, which is what a test or a build without the activity
/// sees. Any JNI failure answers `None` rather than a guess: a layout that keeps no room is better
/// than one that keeps the wrong room.
#[cfg(target_os = "android")]
fn read_from_shell() -> Option<(i32, i32, i32, i32, f32)> {
    let app = crate::paths::android_app()?;
    // `JavaVM::from_raw` answers the VM itself, not a `Result` (jni 0.22).
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    // `attach_current_thread` hands the `Env` to a closure rather than returning it, and the local
    // frame it opens is popped when the closure returns.
    vm.attach_current_thread(|env| -> jni::errors::Result<_> {
        // The activity *is* `MainActivity`, the class the shell's statics live on, so its own class
        // is the one to ask. A raw reference has to name the `Env` it came from (jni 0.22).
        let activity =
            unsafe { jni::objects::JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let class = env.get_object_class(&activity)?;

        // One getter per number: an `int[]` would need the array unwrapped through a raw reference
        // for no gain, and `i32` is what JNI's `int` already is.
        let left = env
            .call_static_method(&class, jni::jni_str!("getInsetLeft"), jni::jni_sig!("()I"), &[])?
            .i()?;
        let top = env
            .call_static_method(&class, jni::jni_str!("getInsetTop"), jni::jni_sig!("()I"), &[])?
            .i()?;
        let right = env
            .call_static_method(&class, jni::jni_str!("getInsetRight"), jni::jni_sig!("()I"), &[])?
            .i()?;
        let bottom = env
            .call_static_method(&class, jni::jni_str!("getInsetBottom"), jni::jni_sig!("()I"), &[])?
            .i()?;
        let density = env
            .call_static_method(&class, jni::jni_str!("getDensity"), jni::jni_sig!("()F"), &[])?
            .f()?;

        Ok((left, top, right, bottom, density))
    })
    .ok()
}

/// Nothing to report: a desktop window's frame already keeps the system's bars out.
#[cfg(not(target_os = "android"))]
pub fn insets() -> Option<eframe::egui::SafeAreaInsets> {
    None
}

/// The top and bottom room the system's bars take, in points, for the phone layout to place itself
/// around: the status bar above, the gesture bar below.
///
/// `(0.0, 0.0)` on a platform without them, and on Android before the shell has measured them, so a
/// layout that asks always gets a usable pair rather than an `Option` to unwrap at each use.
#[cfg(target_os = "android")]
pub fn phone_insets() -> (f32, f32) {
    match read_from_shell() {
        Some((_, top, _, bottom, density)) if density > 0.0 => (
            (top as f32 / density).max(0.0),
            (bottom as f32 / density).max(0.0),
        ),
        _ => (0.0, 0.0),
    }
}

/// Nothing to place around: a desktop window's frame already keeps the system's bars out.
#[cfg(not(target_os = "android"))]
pub fn phone_insets() -> (f32, f32) {
    (0.0, 0.0)
}
