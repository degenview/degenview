//! The phone's clipboard, for the platforms whose integration does not have one.
//!
//! `egui-winit` compiles its `arboard` backend out on Android and iOS — `clipboard.rs` guards every
//! use with `not(any(target_os = "android", target_os = "ios"))` — and falls back to a `String`
//! inside the process. The app then copies and pastes to itself: text copied from the MCP page never
//! reached another app, and text copied in another app could not be pasted in.
//!
//! Android has a real one, `ClipboardManager`, and only Java can reach it. The shell writes it
//! (`MainActivity.setClipboardText`) and this is what the app calls: [`copy`] puts text on the
//! phone's clipboard as well as egui's.
//!
//! Pasting in needs nothing here. The keyboard hands its text over through the IME's own
//! `TextInputState` (`app::input`), which is the same path typing takes, and a long-press Paste is
//! that IME committing text. What the IME was missing was a field it could read; `app::input`
//! writes its state back so it has one.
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
        // The phone's clipboard, when it takes the text. A refusal needs no report: the egui copy
        // below is made either way, which is where it would have gone before this existed.
        let _ = set_in_shell(&text);
    }
    ctx.copy_text(text);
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
        let activity =
            unsafe { jni::objects::JObject::from_raw(env, app.activity_as_ptr().cast()) };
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

/// Catches every copy egui emits and mirrors it to the phone's clipboard.
///
/// The explicit [`copy`] wrapper covers the app's own "Copy" buttons, but a copy can also come from
/// egui itself — an `Event::Copy`, a Cut, a long-press on selected text — which never goes through
/// that wrapper. On Android `egui-winit` keeps those in a process-local `String`, so nothing reaches
/// another app. An output hook sees every `OutputCommand::CopyText` at the end of a frame: mirroring
/// them here covers all paths without touching each call site. The commands are left in place, so
/// egui's in-process clipboard keeps working for pastes inside the app.
#[cfg(target_os = "android")]
pub struct SystemClipboardPlugin;

#[cfg(target_os = "android")]
impl eframe::egui::plugin::Plugin for SystemClipboardPlugin {
    fn debug_name(&self) -> &'static str {
        "degenview-system-clipboard"
    }

    fn output_hook(&mut self, _ctx: &eframe::egui::Context, output: &mut eframe::egui::FullOutput) {
        for command in &output.platform_output.commands {
            if let eframe::egui::OutputCommand::CopyText(text) = command {
                let _ = set_in_shell(text);
            }
        }
    }
}

/// Installs the clipboard hook on Android; a no-op on platforms whose clipboard already works.
#[cfg(target_os = "android")]
pub fn install(ctx: &eframe::egui::Context) {
    ctx.add_plugin(SystemClipboardPlugin);
}

#[cfg(not(target_os = "android"))]
pub fn install(_ctx: &eframe::egui::Context) {}
