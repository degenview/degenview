//! Signal selection and notification frequency, independent of the Pine VM and its host.

use serde::{Deserialize, Serialize};

/// How the script produced a signal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PineAlertSignalKind {
    AlertCall,
    Condition,
}

/// Which signals an alert accepts from one frozen version of a script.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PineAlertSelector {
    #[default]
    AnyAlertCall,
    /// The condition's UTF-16 source offset in this version of the script.
    Condition(usize),
    /// Preserve the behavior of an alert saved before a signal had to be selected.
    LegacyAll,
}

impl PineAlertSelector {
    pub fn matches(self, kind: PineAlertSignalKind, site: usize) -> bool {
        match self {
            Self::AnyAlertCall => kind == PineAlertSignalKind::AlertCall,
            Self::Condition(selected) => kind == PineAlertSignalKind::Condition && selected == site,
            Self::LegacyAll => true,
        }
    }
}

/// A subscription's delivery policy, after the script's own frequency has been applied.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PineAlertFrequency {
    OnlyOnce,
    OncePerBar,
    #[default]
    OncePerBarClose,
    All,
}

impl PineAlertFrequency {
    /// Whether a matching signal may be delivered given its execution phase and durable claims.
    pub fn accepts(
        self,
        is_confirmed: bool,
        already_triggered: bool,
        already_triggered_this_bar: bool,
    ) -> bool {
        match self {
            Self::OnlyOnce => !already_triggered,
            Self::OncePerBar => !already_triggered_this_bar,
            Self::OncePerBarClose => is_confirmed && !already_triggered_this_bar,
            Self::All => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PineAlertSignalKind::{AlertCall, Condition};
    use super::{PineAlertFrequency as Frequency, PineAlertSelector as Selector};

    #[test]
    fn named_conditions_use_their_source_identity_and_signal_kind() {
        assert!(Selector::Condition(42).matches(Condition, 42));
        assert!(!Selector::Condition(42).matches(Condition, 88));
        assert!(!Selector::Condition(42).matches(AlertCall, 42));
        assert!(Selector::AnyAlertCall.matches(AlertCall, 42));
        assert!(!Selector::AnyAlertCall.matches(Condition, 42));
        assert!(Selector::LegacyAll.matches(Condition, 42));
        assert!(Selector::LegacyAll.matches(AlertCall, 42));
    }

    #[test]
    fn bar_close_requires_a_confirmed_signal_and_a_new_bar_claim() {
        assert!(!Frequency::OncePerBarClose.accepts(false, false, false));
        assert!(Frequency::OncePerBarClose.accepts(true, true, false));
        assert!(!Frequency::OncePerBarClose.accepts(true, true, true));
        assert!(Frequency::OncePerBar.accepts(false, true, false));
        assert!(!Frequency::OncePerBar.accepts(false, true, true));
        assert!(Frequency::OnlyOnce.accepts(false, false, false));
        assert!(!Frequency::OnlyOnce.accepts(true, true, false));
        assert!(Frequency::All.accepts(false, true, true));
    }
}
