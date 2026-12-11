//! A hold on macOS's power management for as long as the process has work that must run on time.
//!
//! A background app whose windows are all covered or hidden is put to "App Nap": the system
//! stretches its timers and the network traffic of its threads, so a quote round that is due
//! every half minute comes every quarter of an hour. That is right for an app that only shows
//! things, and wrong for one that watches a price for someone. [`Activity`] says to the system
//! that the work is the user's and goes on; it ends when the value is dropped. Elsewhere there
//! is no such thing to hold and nothing is done.

#[cfg(target_os = "macos")]
use objc2::rc::Retained;
#[cfg(target_os = "macos")]
use objc2::runtime::ProtocolObject;
#[cfg(target_os = "macos")]
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, NSString};

/// A running activity: App Nap is off for the process while this lives. The system may still
/// put an idle machine to sleep (`UserInitiatedAllowingIdleSystemSleep`), so an alert does not
/// keep a laptop awake.
pub struct Activity {
    #[cfg(target_os = "macos")]
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Activity {
    /// Starts an activity, `reason` being what the system shows of it.
    #[cfg(target_os = "macos")]
    pub fn begin(reason: &str) -> Self {
        let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &NSString::from_str(reason),
        );
        Self { token }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn begin(_reason: &str) -> Self {
        Self {}
    }
}

#[cfg(target_os = "macos")]
impl Drop for Activity {
    fn drop(&mut self) {
        // SAFETY: `token` is what `beginActivityWithOptions:reason:` returned, ended once.
        unsafe { NSProcessInfo::processInfo().endActivity(&self.token) };
    }
}

/// An [`Activity`] held while something needs it: [`Hold::set`] begins one the first time it is
/// asked for and ends it when it is no longer.
#[derive(Default)]
pub struct Hold {
    activity: Option<Activity>,
}

impl Hold {
    /// Holds the activity (`reason` is shown by the system) when `needed`, lets it go when not.
    pub fn set(&mut self, needed: bool, reason: &str) {
        match (needed, self.activity.is_some()) {
            (true, false) => self.activity = Some(Activity::begin(reason)),
            (false, true) => self.activity = None,
            _ => {}
        }
    }

    /// Whether an activity is being held.
    #[cfg(test)]
    pub fn is_held(&self) -> bool {
        self.activity.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_activity_is_held_while_needed_and_let_go_after() {
        let mut hold = Hold::default();
        assert!(!hold.is_held());
        hold.set(false, "test");
        assert!(!hold.is_held());
        hold.set(true, "test");
        assert!(hold.is_held());
        // Asked again, it is the same one: nothing starts twice.
        hold.set(true, "test");
        assert!(hold.is_held());
        hold.set(false, "test");
        assert!(!hold.is_held());
    }
}
