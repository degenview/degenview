//! Native user-notification delivery. Bundled macOS builds use `UNUserNotificationCenter` and
//! Windows its toast notifications; tests, unbundled macOS development binaries and other platforms
//! use a no-op implementation.

use crate::model::alert::AlertNotificationPermission;
use crate::model::alert::notification::NotificationContent;
use std::sync::Arc;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const SOUND_NAME: &str = "Glass";

pub fn is_disabled() -> bool {
    cfg!(test)
        || std::env::var_os("DEGENVIEW_NO_NOTIFICATIONS").is_some()
        || std::env::var_os("DEGENVIEW_NO_KEYCHAIN").is_some()
}

pub trait Notifier: Send + Sync {
    fn available(&self) -> bool {
        true
    }
    fn deliver(&self, content: &NotificationContent) -> Result<(), String>;

    fn permission(&self) -> AlertNotificationPermission {
        AlertNotificationPermission::Unknown
    }

    fn request_authorization(&self) -> Result<AlertNotificationPermission, String> {
        Ok(self.permission())
    }
}

pub struct NullNotifier;

impl Notifier for NullNotifier {
    fn available(&self) -> bool {
        false
    }
    fn deliver(&self, _: &NotificationContent) -> Result<(), String> {
        Ok(())
    }
}

pub fn default_notifier() -> Arc<dyn Notifier> {
    if is_disabled() || !platform::is_bundled() {
        Arc::new(NullNotifier)
    } else {
        Arc::new(platform::NativeNotifier::new())
    }
}

pub fn notify_async(
    notifier: Arc<dyn Notifier>,
    content: NotificationContent,
    done: impl FnOnce(&NotificationContent, Result<(), String>) + Send + 'static,
) {
    std::thread::spawn(move || {
        let outcome = notifier.deliver(&content);
        done(&content, outcome);
    });
}

/// The longest tag that works. Windows refuses more than 64 characters, and takes exactly 64 but
/// then fails to read the tag back.
#[cfg(any(windows, test))]
const TOAST_TAG_CHARS: usize = 63;

/// A toast's tag: the identifier, or a digest of one too long for Windows (a broker's partial
/// fill), so a resend still replaces its toast and two events stay two toasts.
#[cfg(any(windows, test))]
fn toast_tag(identifier: &str) -> String {
    use sha2::{Digest, Sha256};
    if identifier.encode_utf16().count() <= TOAST_TAG_CHARS {
        return identifier.to_owned();
    }
    // 16 bytes as hex: 32 characters.
    Sha256::digest(identifier.as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The URL protocol a click on a toast opens. Windows starts the registered program with
/// [`FROM_NOTIFICATION`], which works after the program that showed the toast has quit.
#[cfg(any(windows, test))]
const TOAST_PROTOCOL: &str = "degenview-notification";

/// The argument of a start that a clicked notification asked for.
#[cfg(windows)]
pub const FROM_NOTIFICATION: &str = "--from-notification";

/// The toast, its two lines empty: [`platform`] fills them with text nodes, so a title or message
/// needs no escaping. `sound` off is for a trigger that plays its own: no system chime.
#[cfg(any(windows, test))]
fn toast_xml(sound: bool) -> String {
    let audio = if sound {
        ""
    } else {
        r#"<audio silent="true"/>"#
    };
    format!(
        r#"<toast activationType="protocol" launch="{TOAST_PROTOCOL}:"><visual><binding template="ToastGeneric"><text/><text/></binding></visual>{audio}</toast>"#
    )
}

/// What one line of a toast may hold, cut to `limit` characters. Windows refuses the whole toast
/// for a control character or for more than about 12 KB of XML, and shows only a few lines anyway.
#[cfg(any(windows, test))]
fn toast_line(text: &str, limit: usize) -> String {
    let mut chars = text.chars().filter(|&c| {
        matches!(c, '\t' | '\n' | '\r') || !(c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}'))
    });
    let mut line: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        line.pop();
        line.push('…');
    }
    line
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, define_class, msg_send};
    use objc2_foundation::{NSError, NSObject, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent,
        UNNotification, UNNotificationPresentationOptions, UNNotificationRequest,
        UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use std::ptr::NonNull;
    use std::sync::mpsc;
    use std::sync::{Mutex, Once};
    use std::time::Duration;

    const CALLBACK_TIMEOUT: Duration = Duration::from_secs(3);
    static INSTALL_DELEGATE: Once = Once::new();

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and this class owns no ivars.
        #[unsafe(super = NSObject)]
        #[name = "DegenViewNotificationDelegate"]
        #[ivars = ()]
        struct NotificationDelegate;

        // SAFETY: NSObjectProtocol has no additional invariants.
        unsafe impl NSObjectProtocol for NotificationDelegate {}

        // SAFETY: both method signatures are copied from the generated protocol bindings.
        unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                completion.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                _response: &UNNotificationResponse,
                completion: &DynBlock<dyn Fn()>,
            ) {
                let _ = std::process::Command::new("/usr/bin/open")
                    .args(["-b", "es.nico.degenview"])
                    .spawn();
                completion.call(());
            }
        }
    );

    impl NotificationDelegate {
        fn new() -> Retained<Self> {
            let this = Self::alloc().set_ivars(());
            // SAFETY: NSObject's initializer has the generated Objective-C signature.
            unsafe { msg_send![super(this), init] }
        }
    }

    fn center() -> Retained<UNUserNotificationCenter> {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        INSTALL_DELEGATE.call_once(|| {
            let delegate = NotificationDelegate::new();
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // The center's delegate is weak. This process-lifetime object is intentionally kept
            // alive so notification activation can open the GUI from the background helper.
            let _ = Retained::into_raw(delegate);
        });
        center
    }

    fn error_message(error: *mut NSError) -> Option<String> {
        NonNull::new(error).map(|error| {
            // SAFETY: the callback promises a live NSError for the duration of the call.
            unsafe { error.as_ref() }.localizedDescription().to_string()
        })
    }

    fn map_permission(status: UNAuthorizationStatus) -> AlertNotificationPermission {
        match status {
            UNAuthorizationStatus::NotDetermined => AlertNotificationPermission::NotDetermined,
            UNAuthorizationStatus::Denied => AlertNotificationPermission::Denied,
            UNAuthorizationStatus::Authorized => AlertNotificationPermission::Authorized,
            UNAuthorizationStatus::Provisional => AlertNotificationPermission::Provisional,
            UNAuthorizationStatus::Ephemeral => AlertNotificationPermission::Ephemeral,
            _ => AlertNotificationPermission::Unknown,
        }
    }

    pub fn is_bundled() -> bool {
        std::env::current_exe().ok().is_some_and(|executable| {
            executable
                .ancestors()
                .any(|path| path.extension().is_some_and(|extension| extension == "app"))
        })
    }

    pub struct NativeNotifier {
        permission: Arc<Mutex<AlertNotificationPermission>>,
    }

    impl NativeNotifier {
        pub fn new() -> Self {
            let _ = center();
            let notifier = Self {
                permission: Arc::new(Mutex::new(AlertNotificationPermission::Unknown)),
            };
            notifier.refresh_permission();
            notifier
        }

        fn refresh_permission(&self) {
            let permission = Arc::clone(&self.permission);
            let completion = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
                // SAFETY: UserNotifications passes a live settings object to this callback.
                let status = unsafe { settings.as_ref() }.authorizationStatus();
                if let Ok(mut cached) = permission.lock() {
                    *cached = map_permission(status);
                }
            });
            center().getNotificationSettingsWithCompletionHandler(&completion);
        }
    }

    impl Notifier for NativeNotifier {
        fn deliver(&self, value: &NotificationContent) -> Result<(), String> {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&value.title));
            content.setBody(&NSString::from_str(&value.body));
            content.setThreadIdentifier(&NSString::from_str("degenview-alerts"));
            if value.sound {
                let sound = UNNotificationSound::soundNamed(&NSString::from_str(SOUND_NAME));
                content.setSound(Some(&sound));
            }
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSString::from_str(&value.identifier),
                &content,
                None,
            );
            let (sender, receiver) = mpsc::channel();
            let completion = RcBlock::new(move |error: *mut NSError| {
                let _ = sender.send(match error_message(error) {
                    Some(error) => Err(error),
                    None => Ok(()),
                });
            });
            center().addNotificationRequest_withCompletionHandler(&request, Some(&completion));
            receiver
                .recv_timeout(CALLBACK_TIMEOUT)
                .map_err(|_| "Notification Center did not answer".to_owned())?
        }

        fn permission(&self) -> AlertNotificationPermission {
            self.refresh_permission();
            self.permission
                .lock()
                .map(|value| *value)
                .unwrap_or_default()
        }

        fn request_authorization(&self) -> Result<AlertNotificationPermission, String> {
            let (sender, receiver) = mpsc::channel();
            let permission = Arc::clone(&self.permission);
            let completion = RcBlock::new(move |granted: Bool, error: *mut NSError| {
                let result = match error_message(error) {
                    Some(error) => Err(error),
                    None if granted.as_bool() => Ok(AlertNotificationPermission::Authorized),
                    None => Ok(AlertNotificationPermission::Denied),
                };
                if let Ok(value) = &result
                    && let Ok(mut cached) = permission.lock()
                {
                    *cached = *value;
                }
                let _ = sender.send(result);
            });
            center().requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &completion,
            );
            receiver
                .recv_timeout(CALLBACK_TIMEOUT)
                .map_err(|_| "Notification authorization did not answer".to_owned())?
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::build_info::{APP_ICON_PNG, APP_ID};
    use crate::i18n::tr;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{
        NotificationSetting, ToastNotification, ToastNotificationManager, ToastNotifier,
    };
    use windows::core::HSTRING;

    const GROUP: &str = "degenview-alerts";
    const TITLE_CHARS: usize = 200;
    const BODY_CHARS: usize = 1_000;

    /// Windows has no app bundle to be inside: every build can notify.
    pub fn is_bundled() -> bool {
        true
    }

    pub struct NativeNotifier;

    impl NativeNotifier {
        pub fn new() -> Self {
            register_app_id();
            register_protocol();
            Self
        }
    }

    /// A program no installer registered shows toasts under [`APP_ID`] only once the id has a name
    /// (and an icon) under `HKCU\Software\Classes\AppUserModelId`. Written at each start, so the
    /// icon follows a move of the data folder.
    fn register_app_id() {
        let key = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
        set_value(&key, "DisplayName", "DegenView");
        if let Some(icon) = icon_path() {
            set_value(&key, "IconUri", &icon.to_string_lossy());
        }
    }

    /// Makes [`TOAST_PROTOCOL`] start this program. Written at each start, so it follows the
    /// program to wherever an update or a move put it.
    fn register_protocol() {
        let Ok(program) = std::env::current_exe() else {
            return;
        };
        let key = format!(r"Software\Classes\{TOAST_PROTOCOL}");
        set_value(&key, "", "URL:DegenView");
        set_value(&key, "URL Protocol", "");
        set_value(
            &format!(r"{key}\shell\open\command"),
            "",
            &format!(r#""{}" {FROM_NOTIFICATION}"#, program.display()),
        );
    }

    /// The registry takes an icon by file path, so the embedded icon is written to the data folder.
    fn icon_path() -> Option<std::path::PathBuf> {
        let path = crate::paths::data_dir()?.join("notification-icon.png");
        let current = std::fs::metadata(&path).ok().map(|meta| meta.len());
        if current != Some(APP_ICON_PNG.len() as u64) {
            std::fs::write(&path, APP_ICON_PNG).ok()?;
        }
        Some(path)
    }

    fn set_value(key: &str, name: &str, value: &str) {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
        let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (key, name, value) = (wide(key), wide(name), wide(value));
        // SAFETY: all three are NUL-terminated UTF-16 strings alive for the call; the byte count
        // includes the trailing NUL.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            );
        }
    }

    fn notifier() -> windows::core::Result<ToastNotifier> {
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))
    }

    fn setting() -> windows::core::Result<NotificationSetting> {
        notifier()?.Setting()
    }

    fn toast(value: &NotificationContent) -> windows::core::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(value.sound)))?;
        let lines = xml.GetElementsByTagName(&HSTRING::from("text"))?;
        let texts = [
            toast_line(&value.title, TITLE_CHARS),
            toast_line(&value.body, BODY_CHARS),
        ];
        for (index, text) in texts.iter().enumerate() {
            let node = xml.CreateTextNode(&HSTRING::from(text.as_str()))?;
            lines.Item(index as u32)?.AppendChild(&node)?;
        }
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        // Resending a trigger replaces its toast instead of adding a second one.
        toast.SetTag(&HSTRING::from(toast_tag(&value.identifier)))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        notifier()?.Show(&toast)
    }

    impl Notifier for NativeNotifier {
        fn deliver(&self, value: &NotificationContent) -> Result<(), String> {
            // `Show` answers ok for a toast Windows then drops, so ask first. An error here is not
            // a no: Windows may have no setting to give before the app's first toast.
            if matches!(setting(), Ok(setting) if setting != NotificationSetting::Enabled) {
                return Err(tr!("Notifications are turned off").to_owned());
            }
            toast(value).map_err(|error| error.message())
        }

        /// Denied when the person turned DegenView's notifications off in Windows Settings (or a
        /// policy did), so the Alerts window can say so.
        fn permission(&self) -> AlertNotificationPermission {
            match setting() {
                Ok(NotificationSetting::Enabled) => AlertNotificationPermission::Authorized,
                Ok(_) => AlertNotificationPermission::Denied,
                Err(_) => AlertNotificationPermission::Unknown,
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::*;

    pub fn is_bundled() -> bool {
        false
    }

    pub struct NativeNotifier;

    impl NativeNotifier {
        pub fn new() -> Self {
            Self
        }
    }

    impl Notifier for NativeNotifier {
        fn deliver(&self, _: &NotificationContent) -> Result<(), String> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::mpsc::channel;

    fn content(sound: bool) -> NotificationContent {
        NotificationContent {
            title: "BTC price alert".into(),
            body: "Reached $70,000.00".into(),
            identifier: "42".into(),
            sound,
            user_info: vec![("alertID".into(), "7".into())],
        }
    }

    #[test]
    fn a_clicked_toast_starts_the_app_and_only_a_quiet_one_is_silent() {
        for sound in [true, false] {
            let xml = toast_xml(sound);
            assert!(xml.contains(r#"activationType="protocol" launch="degenview-notification:""#));
            assert_eq!(xml.contains("silent"), !sound);
        }
    }

    #[test]
    fn under_test_the_default_notifier_posts_nothing() {
        assert!(is_disabled());
        assert!(default_notifier().deliver(&content(true)).is_ok());
    }

    struct Recording(Mutex<Vec<String>>, Result<(), String>);

    impl Notifier for Recording {
        fn deliver(&self, content: &NotificationContent) -> Result<(), String> {
            self.0.lock().unwrap().push(content.identifier.clone());
            self.1.clone()
        }
    }

    #[test]
    fn the_async_post_reports_back_with_the_outcome() {
        let ok = Arc::new(Recording(Mutex::new(Vec::new()), Ok(())));
        let (sender, receiver) = channel();
        let sent = sender.clone();
        notify_async(ok.clone(), content(false), move |content, outcome| {
            let _ = sent.send((content.identifier.clone(), outcome));
        });
        let (identifier, outcome) = receiver
            .recv_timeout(crate::service::work_queue::JOB_DEADLINE)
            .unwrap();
        assert_eq!((identifier.as_str(), outcome), ("42", Ok(())));
        assert_eq!(*ok.0.lock().unwrap(), vec!["42".to_owned()]);

        let failing = Arc::new(Recording(Mutex::new(Vec::new()), Err("denied".into())));
        notify_async(failing, content(false), move |_, outcome| {
            let _ = sender.send(("x".into(), outcome));
        });
        let (_, outcome) = receiver
            .recv_timeout(crate::service::work_queue::JOB_DEADLINE)
            .unwrap();
        assert_eq!(outcome, Err("denied".to_owned()));
    }

    #[test]
    fn stable_identifiers_and_sound_choice_are_kept_in_content() {
        assert_eq!(content(true).identifier, "42");
        assert!(content(true).sound);
        assert!(!content(false).sound);
        assert_eq!(SOUND_NAME, "Glass");
    }

    /// Windows throws the toast away for a longer tag, and a broker's partial fill of an order
    /// with a UUID id makes one.
    #[test]
    fn a_long_identifier_still_makes_a_tag_windows_takes() {
        assert_eq!(toast_tag("42"), "42");
        let fill =
            |size| format!("broker-0f8fad5b-d9cb-469f-a165-708677289501-PartiallyFilled-{size}");
        let (first, later) = (
            toast_tag(&fill("0.00012345")),
            toast_tag(&fill("0.00024690")),
        );
        assert!(fill("0.00012345").len() > TOAST_TAG_CHARS);
        assert!(first.len() <= TOAST_TAG_CHARS);
        assert_eq!(first, toast_tag(&fill("0.00012345")));
        assert_ne!(first, later);
    }

    /// Windows refuses the whole toast for a control character or an oversized payload.
    #[test]
    fn a_toast_line_holds_only_what_windows_takes() {
        assert_eq!(toast_line("a\u{1}b\u{FFFF}c\nd <&>", 100), "abc\nd <&>");
        assert_eq!(toast_line("abcd", 4), "abcd");
        assert_eq!(toast_line("abcde", 4), "abc…");
    }

    /// The installer names the same id as the app, so that uninstalling removes what
    /// `register_app_id` wrote.
    #[test]
    fn the_uninstaller_removes_the_notification_registration() {
        let script = include_str!("../../../packaging/windows/degenview.iss");
        let key = format!(
            r"Software\Classes\AppUserModelId\{}",
            crate::build_info::APP_ID
        );
        assert!(script.contains(&key));
    }
}
