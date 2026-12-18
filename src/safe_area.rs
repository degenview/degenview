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

/// Physical pixels, as egui wants them: points, and only when there is room to keep.
#[cfg(target_os = "android")]
fn insets_from(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    density: f32,
) -> Option<eframe::egui::SafeAreaInsets> {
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
    Some(eframe::egui::SafeAreaInsets(
        eframe::egui::epaint::MarginF32 {
            left,
            right,
            top,
            bottom,
        },
    ))
}

/// The insets, read from the shell at most once a frame.
///
/// `read_from_shell` costs a JNI attach, a class lookup and five static calls. The bars change size
/// on a rotation, a keyboard, or a fold — not between two frames of a pan — so the answer is kept
/// for the whole pass and asked for once. `insets` and `phone_insets` both go through this, which
/// is what makes a pass cost one round trip instead of two.
///
/// `pass` is egui's own pass counter (`Context::cumulative_pass_nr`), so a new pass asks again and
/// a second call in the same pass does not.
#[cfg(target_os = "android")]
fn shell_cached(pass: u64) -> Option<(i32, i32, i32, i32, f32)> {
    // The last answer and the pass it was read in. A poisoned lock only means the cache is
    // skipped: the shell is asked again, which is what happens on the first call of a pass.
    static CACHE: std::sync::Mutex<Option<(u64, Option<(i32, i32, i32, i32, f32)>)>> =
        std::sync::Mutex::new(None);
    if let Ok(guard) = CACHE.lock()
        && let Some((at, value)) = guard.as_ref()
        && *at == pass
    {
        return *value;
    }
    let value = read_from_shell();
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some((pass, value));
    }
    value
}

/// Where the pass counter comes from: the app sets this once, from the context it is handed, so
/// this module never needs a `Context` and the phone layout can call it from anywhere.
///
/// A counter that has not been set reads as `0`, which only means the first pass asks the shell
/// twice instead of once.
#[cfg(target_os = "android")]
pub static PASS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The insets, from this pass's cache.
#[cfg(target_os = "android")]
pub fn insets_cached() -> Option<eframe::egui::SafeAreaInsets> {
    let pass = PASS.load(std::sync::atomic::Ordering::Relaxed);
    let (left, top, right, bottom, density) = shell_cached(pass)?;
    insets_from(left, top, right, bottom, density)
}

/// Nothing to report: a desktop window's frame already keeps the system's bars out.
#[cfg(not(target_os = "android"))]
pub fn insets_cached() -> Option<eframe::egui::SafeAreaInsets> {
    None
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
            .call_static_method(
                &class,
                jni::jni_str!("getInsetLeft"),
                jni::jni_sig!("()I"),
                &[],
            )?
            .i()?;
        let top = env
            .call_static_method(
                &class,
                jni::jni_str!("getInsetTop"),
                jni::jni_sig!("()I"),
                &[],
            )?
            .i()?;
        let right = env
            .call_static_method(
                &class,
                jni::jni_str!("getInsetRight"),
                jni::jni_sig!("()I"),
                &[],
            )?
            .i()?;
        let bottom = env
            .call_static_method(
                &class,
                jni::jni_str!("getInsetBottom"),
                jni::jni_sig!("()I"),
                &[],
            )?
            .i()?;
        let density = env
            .call_static_method(
                &class,
                jni::jni_str!("getDensity"),
                jni::jni_sig!("()F"),
                &[],
            )?
            .f()?;

        Ok((left, top, right, bottom, density))
    })
    .ok()
}

/// The room the system's bars take on each side, in points, for the phone layout to place itself
/// around: the status bar above, the gesture bar below, and on a landscape notch or a folded screen
/// the left/right cutouts too. All four sides matter — dropping left/right let content run under a
/// landscape camera cutout or a fold.
///
/// `(0, 0, 0, 0)` on a platform without them, and on Android before the shell has measured them, so
/// a layout that asks always gets usable numbers rather than an `Option` to unwrap at each use.
#[cfg(target_os = "android")]
pub fn phone_insets() -> (f32, f32, f32, f32) {
    let pass = PASS.load(std::sync::atomic::Ordering::Relaxed);
    match shell_cached(pass) {
        Some((left, top, right, bottom, density)) if density > 0.0 => (
            (left as f32 / density).max(0.0),
            (top as f32 / density).max(0.0),
            (right as f32 / density).max(0.0),
            (bottom as f32 / density).max(0.0),
        ),
        _ => (0.0, 0.0, 0.0, 0.0),
    }
}

/// Nothing to place around: a desktop window's frame already keeps the system's bars out.
#[cfg(not(target_os = "android"))]
pub fn phone_insets() -> (f32, f32, f32, f32) {
    (0.0, 0.0, 0.0, 0.0)
}
