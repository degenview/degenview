//! The phone's clipboard, for the platforms whose integration does not have one.
//!
//! `egui-winit` compiles its `arboard` backend out on Android and iOS — `clipboard.rs` guards every
//! use with `not(any(target_os = "android", target_os = "ios"))` — and falls back to a `String`
//! inside the process. The app then copies and pastes to itself: text copied from the MCP page never
//! reaches another app, and text copied in another app can never be pasted in.
//!
//! Android has a real one, `ClipboardManager`, and only Java can reach it. The shell writes and reads
//! it (`MainActivity.setClipboardText` / `getClipboardText`), and this is the pair the app calls:
//! [`copy`] puts text on the phone's clipboard as well as egui's, and [`paste`] answers what the
//! phone holds so a field can be given it.
//!
//! Every other platform keeps what its integration does. A desktop's `arboard` is a real clipboard
//! already, so its `copy` is egui's own.

/// Copy `text` where the platform can reach it, then hand it to egui as before.
///
/// The egui side stays on every platform: it is what a paste inside the app reads when the system
/// clipboard refused the write, and what a desktop has always used.
pub fn copy(ctx: &eframe::egui::Context, text: impl Into<String>) {
    let text = text.into();
    #[cfg(target_os = "android")]
    {
        // The shell answers whether the text reached the phone's clipboard. A copy that did not is
        // still made inside egui, which is where it would have gone before this existed.
        if !set_in_shell(&text) {
            log::debug!(
                "the phone's clipboard refused {len} characters",
                len = text.chars().count()
            );
        }
    }
    ctx.copy_text(text);
}

/// What the phone's clipboard holds, for a paste egui's integration could not read.
///
/// `None` on every platform but Android, where [`copy`] is what puts text there in the first place
/// and a desktop's integration already reads its own.
#[cfg(target_os = "android")]
pub fn paste() -> Option<String> {
    read_from_shell()
}

/// Nothing to read: a desktop's integration reads its own clipboard.
#[cfg(not(target_os = "android"))]
pub fn paste() -> Option<String> {
    None
}

/// The activity the shell's statics live on, as a JNI environment sees it.
///
/// `JavaVM::from_raw` answers the VM itself rather than a `Result`, and `attach_current_thread`
/// hands the `Env` to a closure instead of returning it (jni 0.22). Both wrappers are here so the two
/// calls below read as one line each.
#[cfg(target_os = "android")]
fn with_shell<T>(
    body: impl FnOnce(&mut jni::Env<'_>, &jni::objects::JClass<'_>) -> jni::errors::Result<T>,
) -> Option<T> {
    let app = crate::paths::android_app()?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<T> {
        // The activity *is* `MainActivity`, so its own class is the one the statics are on. A raw
        // reference has to name the `Env` it came from.
        let activity = unsafe { jni::objects::JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let class = env.get_object_class(&activity)?;
        body(env, &class)
    })
    .ok()
}

/// Puts `text` on the phone's clipboard; `false` when the shell could not.
#[cfg(target_os = "android")]
fn set_in_shell(text: &str) -> bool {
    with_shell(|env, class| {
        let string = env.new_string(text)?;
        env.call_static_method(
            class,
            jni::jni_str!("setClipboardText"),
            jni::jni_sig!("(Ljava/lang/String;)Z"),
            &[jni::objects::JValue::Object(&string)],
        )?
        .z()
    })
    .unwrap_or(false)
}

/// What the phone's clipboard holds as text; `None` when it holds none.
#[cfg(target_os = "android")]
fn read_from_shell() -> Option<String> {
    with_shell(|env, class| {
        let value = env.call_static_method(
            class,
            jni::jni_str!("getClipboardText"),
            jni::jni_sig!("()Ljava/lang/String;"),
            &[],
        )?;
        let object = value.l()?;
        if object.as_raw().is_null() {
            return Ok(None);
        }
        let text = unsafe { jni::objects::JString::from_raw(env, object.into_raw()) };
        Ok(Some(text.try_to_string(env)?))
    })
    .flatten()
}
