//! When to ask the system how the login item stands. Each question makes macOS verify the
//! signatures of the whole app again, reading it from disk, so it is asked only when the answer can
//! have changed: DegenView registered the item, or the user was somewhere else and could have
//! switched it in System Settings. Who runs the alerts does not wait for it: an agent that was
//! switched off is missed by its heartbeat.

use crate::model::alert::AlertServiceState;

/// The least time between two questions, and from a registration to the first look at it.
const MIN_GAP_MS: u64 = 2_000;
/// Away for less than this is the focus going from one of DegenView's windows to another, not a
/// visit to System Settings.
const AWAY_MS: u64 = 1_000;
/// The longest wait between two questions while the user may be switching the item. Each wait is
/// twice the one before, so they end after about two minutes; coming back to DegenView asks again.
const LAST_WAIT_MS: u64 = 64_000;

/// What of DegenView the user has in front of them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InView {
    /// One of its windows has the focus.
    pub app: bool,
    /// The Alerts window, which shows the status, is open.
    pub alerts_window: bool,
    /// The Settings window, which shows the status, is open.
    pub settings_window: bool,
}

/// Decides when the next status query is due. Times are the caller's clock, in milliseconds.
#[derive(Debug)]
pub struct StatusChecks {
    in_view: InView,
    /// The last time the app was seen with the focus.
    last_in_front_ms: i64,
    last_asked_ms: i64,
    /// Something happened after which the last answer may be wrong.
    wanted: bool,
    /// While the user may be switching the item: how long after the last question to ask again.
    wait_ms: Option<u64>,
    /// The user was sent to where the item is switched, so the wait goes on whatever the answer:
    /// the first one comes before they have done anything.
    sent_to_settings: bool,
}

impl StatusChecks {
    /// The caller has just registered the item or asked how it stands.
    pub fn new(now_ms: i64) -> Self {
        Self {
            in_view: InView::default(),
            last_in_front_ms: now_ms,
            last_asked_ms: now_ms,
            wanted: false,
            wait_ms: Some(MIN_GAP_MS),
            sent_to_settings: false,
        }
    }

    /// DegenView registered the item, which told how it stands now. That is looked at once more,
    /// and for a while longer if the user has to approve it.
    pub fn registered(&mut self, now_ms: i64) {
        self.last_asked_ms = now_ms;
        self.wanted = false;
        self.wait_ms = Some(MIN_GAP_MS);
        self.sent_to_settings = false;
    }

    /// The user was sent to System Settings, where the item is approved, switched on or off. They
    /// may do it with DegenView's status in view beside it, so that is looked at for a while.
    pub fn sent_to_settings(&mut self) {
        self.wait_ms = Some(MIN_GAP_MS);
        self.sent_to_settings = true;
    }

    /// The question got no answer: it is asked again.
    pub fn unanswered(&mut self) {
        self.wanted = true;
    }

    /// Takes what is in view this frame. Coming back to DegenView, and opening a window that shows
    /// the status, ask for it again. Frames that did not run (a napped app, a sleeping Mac) count
    /// as time away.
    pub fn look(&mut self, now_ms: i64, in_view: InView) {
        if in_view.app {
            self.wanted |= now_ms.abs_diff(self.last_in_front_ms) >= AWAY_MS;
            self.last_in_front_ms = now_ms;
        }
        self.wanted |= (in_view.alerts_window && !self.in_view.alerts_window)
            || (in_view.settings_window && !self.in_view.settings_window);
        self.in_view = in_view;
    }

    /// Whether to ask now. `abs_diff`, so a clock set back does not silence the questions.
    pub fn due(&self, now_ms: i64) -> bool {
        let since = now_ms.abs_diff(self.last_asked_ms);
        (self.wanted && since >= MIN_GAP_MS) || self.wait_ms.is_some_and(|wait| since >= wait)
    }

    /// The question was sent.
    pub fn asked(&mut self, now_ms: i64) {
        self.last_asked_ms = now_ms;
        self.wanted = false;
        self.wait_ms = self
            .wait_ms
            .map(|wait| wait * 2)
            .filter(|wait| *wait <= LAST_WAIT_MS);
    }

    /// The answer came. Only an item that needs approval, or a user who was sent to switch it, is
    /// worth waiting for.
    pub fn answered(&mut self, state: AlertServiceState) {
        if state != AlertServiceState::RequiresApproval && !self.sent_to_settings {
            self.wait_ms = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_700_000_000_000;
    const FRAME_MS: i64 = 250;
    const HOUR_MS: i64 = 3_600_000;
    const IN_FRONT: InView = InView {
        app: true,
        alerts_window: false,
        settings_window: false,
    };
    const AWAY: InView = InView {
        app: false,
        ..IN_FRONT
    };

    /// Runs the app's frames over `from..to` with `in_view`, each question answered by `state`.
    /// Returns when the questions were asked, counted from `from`.
    fn run(
        checks: &mut StatusChecks,
        from: i64,
        to: i64,
        in_view: InView,
        state: AlertServiceState,
    ) -> Vec<i64> {
        let mut asked = Vec::new();
        let mut now = from;
        while now < to {
            checks.look(now, in_view);
            if checks.due(now) {
                checks.asked(now);
                checks.answered(state);
                asked.push(now - from);
            }
            now += FRAME_MS;
        }
        asked
    }

    /// Checks whose start-up look is done, with the app in front until `T0`.
    fn settled() -> StatusChecks {
        let mut checks = StatusChecks::new(T0 - 10_000);
        let asked = run(
            &mut checks,
            T0 - 10_000,
            T0,
            IN_FRONT,
            AlertServiceState::Enabled,
        );
        assert_eq!(asked, [2_000], "the start is looked at once more");
        checks
    }

    #[test]
    fn nothing_is_asked_while_nothing_can_have_changed() {
        for state in [
            AlertServiceState::Enabled,
            AlertServiceState::Disabled,
            AlertServiceState::NotFound,
            AlertServiceState::Failed,
            AlertServiceState::Unavailable,
        ] {
            let mut checks = StatusChecks::new(T0);
            let asked = run(&mut checks, T0, T0 + HOUR_MS, IN_FRONT, state);
            assert_eq!(asked, [2_000], "{state:?}");
        }
        let mut checks = settled();
        let asked = run(
            &mut checks,
            T0,
            T0 + HOUR_MS,
            AWAY,
            AlertServiceState::Enabled,
        );
        assert!(asked.is_empty(), "in the background: {asked:?}");
    }

    #[test]
    fn coming_back_to_the_app_asks_once() {
        let mut checks = settled();
        let enabled = AlertServiceState::Enabled;
        run(&mut checks, T0, T0 + 20_000, AWAY, enabled);
        let asked = run(
            &mut checks,
            T0 + 20_000,
            T0 + HOUR_MS,
            IN_FRONT,
            AlertServiceState::RequiresApproval,
        );
        assert_eq!(asked, [0], "and an item switched off starts no wait");
    }

    #[test]
    fn going_from_one_window_to_another_is_not_coming_back() {
        let mut checks = settled();
        let enabled = AlertServiceState::Enabled;
        let mut now = T0;
        for _ in 0..20 {
            assert!(run(&mut checks, now, now + 500, AWAY, enabled).is_empty());
            assert!(run(&mut checks, now + 500, now + 5_000, IN_FRONT, enabled).is_empty());
            now += 5_000;
        }
    }

    #[test]
    fn time_in_which_no_frame_ran_counts_as_away() {
        let mut checks = settled();
        checks.look(T0 + 60_000, IN_FRONT);
        assert!(checks.due(T0 + 60_000));
    }

    #[test]
    fn a_return_right_after_a_question_is_asked_about_as_soon_as_it_may() {
        let mut checks = settled();
        let enabled = AlertServiceState::Enabled;
        run(&mut checks, T0, T0 + 5_000, AWAY, enabled);
        let back = T0 + 5_000;
        assert_eq!(run(&mut checks, back, back + 250, IN_FRONT, enabled), [0]);
        run(&mut checks, back + 250, back + 1_250, AWAY, enabled);
        let asked = run(&mut checks, back + 1_250, back + 60_000, IN_FRONT, enabled);
        assert_eq!(asked, [750], "two seconds after the last, not dropped");
    }

    #[test]
    fn opening_a_window_that_shows_the_status_asks_once() {
        let enabled = AlertServiceState::Enabled;
        for in_view in [
            InView {
                alerts_window: true,
                ..IN_FRONT
            },
            InView {
                settings_window: true,
                ..IN_FRONT
            },
        ] {
            let mut checks = settled();
            let asked = run(&mut checks, T0, T0 + HOUR_MS, in_view, enabled);
            assert_eq!(asked, [0], "{in_view:?}");
            // Opened again.
            run(
                &mut checks,
                T0 + HOUR_MS,
                T0 + HOUR_MS + 5_000,
                IN_FRONT,
                enabled,
            );
            let again = T0 + HOUR_MS + 5_000;
            assert_eq!(
                run(&mut checks, again, again + HOUR_MS, in_view, enabled),
                [0]
            );
        }
    }

    #[test]
    fn an_approval_is_noticed_while_the_user_is_still_in_system_settings() {
        let mut checks = settled();
        checks.registered(T0);
        let asked = run(
            &mut checks,
            T0,
            T0 + 20_000,
            AWAY,
            AlertServiceState::RequiresApproval,
        );
        assert_eq!(asked, [2_000, 6_000, 14_000]);
        let asked = run(
            &mut checks,
            T0 + 20_000,
            T0 + HOUR_MS,
            AWAY,
            AlertServiceState::Enabled,
        );
        assert_eq!(asked, [10_000], "the approval ends the wait");
    }

    #[test]
    fn an_approval_nobody_gives_is_not_waited_for_forever() {
        let pending = AlertServiceState::RequiresApproval;
        let mut checks = settled();
        checks.registered(T0);
        let asked = run(&mut checks, T0, T0 + HOUR_MS, AWAY, pending);
        assert_eq!(asked, [2_000, 6_000, 14_000, 30_000, 62_000, 126_000]);

        // Settings' Login Items button sends the user there again.
        checks.sent_to_settings();
        let asked = run(&mut checks, T0 + HOUR_MS, T0 + 2 * HOUR_MS, AWAY, pending);
        assert_eq!(asked, [0, 4_000, 12_000, 28_000, 60_000, 124_000]);
    }

    #[test]
    fn an_item_switched_after_the_login_items_button_is_noticed_beside_system_settings() {
        for state in [AlertServiceState::Enabled, AlertServiceState::Disabled] {
            let mut checks = settled();
            checks.sent_to_settings();
            // The first answer comes before the user has switched anything and ends nothing.
            let asked = run(&mut checks, T0, T0 + HOUR_MS, AWAY, state);
            assert_eq!(
                asked,
                [0, 4_000, 12_000, 28_000, 60_000, 124_000],
                "{state:?}"
            );
        }
    }

    #[test]
    fn a_question_that_got_no_answer_is_asked_again() {
        let mut checks = settled();
        checks.look(T0 + 60_000, IN_FRONT);
        checks.asked(T0 + 60_000);
        checks.unanswered();
        assert!(!checks.due(T0 + 61_000), "not at once");
        assert!(checks.due(T0 + 62_000));
    }

    #[test]
    fn a_clock_set_back_does_not_silence_the_questions() {
        let mut checks = settled();
        let back = T0 - HOUR_MS;
        checks.look(back, IN_FRONT);
        assert!(checks.due(back));
        checks.asked(back);
        checks.answered(AlertServiceState::Enabled);
        let asked = run(
            &mut checks,
            back + FRAME_MS,
            back + HOUR_MS,
            IN_FRONT,
            AlertServiceState::Enabled,
        );
        assert!(asked.is_empty(), "{asked:?}");
    }
}
