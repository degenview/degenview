//! Which layout the app draws: one native window per tab, or the phone's one page and three
//! tabs. Saved, and read before the first window is built: the two layouts need opposite root
//! viewports (the desktop root is a hidden coordinator, the phone's is the whole screen), so a
//! change takes effect at the next start.

use serde::{Deserialize, Serialize};

/// The setting's key in the `setting` table.
pub const KEY: &str = "ui.mode";

/// What the person chose, before the device has a say.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum UiMode {
    /// The device decides: [`UiMode::Phone`] on Android, [`UiMode::Desktop`] everywhere else.
    #[default]
    Auto,
    /// One native window per tab, the tab strip along its top.
    Desktop,
    /// One full-screen page over two tabs at the bottom: Watchlist and Chart.
    Phone,
}

impl UiMode {
    /// What this launch draws. The phone layout is the only one an Android build can show: the
    /// platform has a single surface, so every "window" the desktop layout asks for would be the
    /// same one.
    pub fn resolved(self) -> Self {
        match self {
            Self::Auto if cfg!(target_os = "android") => Self::Phone,
            Self::Auto => Self::Desktop,
            chosen => chosen,
        }
    }

    /// Whether this launch draws the phone layout.
    pub fn is_phone(self) -> bool {
        self.resolved() == Self::Phone
    }

    pub const ALL: [Self; 3] = [Self::Auto, Self::Desktop, Self::Phone];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => crate::i18n::tr!("Follow the device"),
            Self::Desktop => crate::i18n::tr!("Desktop"),
            Self::Phone => crate::i18n::tr!("Phone"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_follows_the_platform() {
        let expected = if cfg!(target_os = "android") {
            UiMode::Phone
        } else {
            UiMode::Desktop
        };
        assert_eq!(UiMode::Auto.resolved(), expected);
        assert_eq!(UiMode::Auto.is_phone(), cfg!(target_os = "android"));
    }

    #[test]
    fn a_chosen_mode_is_not_overridden() {
        assert_eq!(UiMode::Desktop.resolved(), UiMode::Desktop);
        assert_eq!(UiMode::Phone.resolved(), UiMode::Phone);
        assert!(UiMode::Phone.is_phone());
        assert!(!UiMode::Desktop.is_phone());
    }

    #[test]
    fn every_mode_has_a_label_and_the_default_is_auto() {
        assert_eq!(UiMode::default(), UiMode::Auto);
        for mode in UiMode::ALL {
            assert!(!mode.label().is_empty());
        }
    }
}
