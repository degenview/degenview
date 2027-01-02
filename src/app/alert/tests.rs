use super::*;
use crate::model::alert::AlertServiceState;
use degenview_market_core::DataSource;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

#[derive(Default)]
struct CountingNotifier(std::sync::atomic::AtomicUsize);

impl Notifier for CountingNotifier {
    fn deliver(
        &self,
        _: &crate::model::alert::notification::NotificationContent,
    ) -> Result<(), String> {
        Ok(())
    }

    fn request_authorization(
        &self,
    ) -> Result<crate::model::alert::AlertNotificationPermission, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(crate::model::alert::AlertNotificationPermission::Unknown)
    }
}

#[test]
fn an_alert_whose_save_never_reached_the_queue_is_an_error_with_no_side_effects() {
    let store = crate::store::Store::open_in_memory().unwrap();
    store.break_alert_queue();
    let counting = Arc::new(CountingNotifier::default());
    let notifier: Arc<dyn Notifier> = counting.clone();
    let registration = AlertRegistration::new(
        notifier,
        BackgroundAlertService::default(),
        AlertRuntimeControl::new(AlertServiceState::Disabled, 0),
    );
    let alert = Box::new(crate::model::alert::PriceAlert::new(
        crate::model::alert::AlertAsset::new(
            degenview_market_core::InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            "BTC",
            "Bitcoin",
        ),
        crate::model::alert::AlertCondition::CrossesAbove { target: 1.0 },
        1,
    ));
    let result = registration.commit_checked(&store, alert, None, None, 1);
    assert!(result.is_err());
    // Give a wrongly spawned authorization thread the chance to show itself.
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(
        counting.0.load(Ordering::SeqCst),
        0,
        "no authorization is requested for an alert that does not exist"
    );
    assert_eq!(
        registration.service_state(),
        AlertServiceState::Disabled,
        "no service setup either"
    );
}

#[test]
fn service_status_answer_replaces_the_state_once_it_arrives() {
    let mut control = AlertRuntimeControl::new(AlertServiceState::Disabled, 0);
    let (sender, receiver) = mpsc::channel();
    control.status_probe = Some(receiver);

    control.poll_service_status();
    assert_eq!(control.service_state, AlertServiceState::Disabled);
    assert!(control.status_probe.is_some());

    sender.send(AlertServiceState::Enabled).unwrap();
    control.poll_service_status();
    assert_eq!(control.service_state, AlertServiceState::Enabled);
    assert!(control.status_probe.is_none());
}

#[test]
fn a_registration_drops_the_status_query_started_before_it() {
    let mut control = AlertRuntimeControl::new(AlertServiceState::Disabled, 0);
    let (sender, receiver) = mpsc::channel();
    control.status_probe = Some(receiver);

    control.retrying(AlertServiceState::Enabled, 10);
    let _ = sender.send(AlertServiceState::Disabled);
    control.poll_service_status();
    assert_eq!(control.service_state, AlertServiceState::Enabled);
}

/// Each query makes macOS verify the whole app's signatures, so an hour of frames must not ask.
#[test]
fn the_service_status_is_asked_for_when_it_can_have_changed_and_not_by_the_clock() {
    let registration = AlertRegistration::new(
        Arc::new(CountingNotifier::default()),
        BackgroundAlertService::default(),
        AlertRuntimeControl::new(AlertServiceState::Enabled, 0),
    );
    // Frames from `from` to `to`; returns when they asked. The system's answer is always Enabled,
    // and the agent of this build is running, so this app takes no lease.
    let frames = |from: i64, to: i64, app: bool| {
        let mut asked = Vec::new();
        for now in (from..to).step_by(250) {
            let in_view = InView {
                app,
                ..InView::default()
            };
            registration.look(now, in_view);
            let turn = registration.decide_for_build(&agent_health("abc", now), now, "abc");
            assert_eq!(turn.decision, GuiRuntimeDecision::Agent);
            let mut control = lock(&registration.runtime_control);
            if control.status_probe.is_some() {
                asked.push(now);
                let (sender, receiver) = mpsc::channel();
                sender.send(AlertServiceState::Enabled).unwrap();
                control.status_probe = Some(receiver);
            }
        }
        asked
    };
    const HOUR_MS: i64 = 3_600_000;
    assert_eq!(frames(0, HOUR_MS, true), [2_000], "the start, once more");
    assert_eq!(frames(HOUR_MS, 2 * HOUR_MS, false), [0; 0], "elsewhere");
    assert_eq!(
        frames(2 * HOUR_MS, 3 * HOUR_MS, true),
        [2 * HOUR_MS],
        "back from where it can have been switched"
    );
}

#[test]
fn a_registration_that_needs_approval_is_followed_until_it_is_given() {
    let mut control = AlertRuntimeControl::new(AlertServiceState::Disabled, 0);
    let answer = |control: &mut AlertRuntimeControl, now: i64, state: AlertServiceState| {
        assert!(control.status_checks.due(now), "at {now}");
        control.status_checks.asked(now);
        let (sender, receiver) = mpsc::channel();
        sender.send(state).unwrap();
        control.status_probe = Some(receiver);
        control.poll_service_status();
        assert_eq!(control.service_state, state);
    };
    control.retrying(AlertServiceState::RequiresApproval, 10_000);
    assert!(!control.status_checks.due(11_000));
    answer(&mut control, 12_000, AlertServiceState::RequiresApproval);
    answer(&mut control, 16_000, AlertServiceState::Enabled);
    assert!(!control.status_checks.due(3_600_000), "nothing to wait for");
}

#[test]
fn the_app_is_in_front_while_any_of_its_windows_has_the_focus() {
    let in_front = |focused: [Option<bool>; 2]| {
        let ids = [
            egui::ViewportId::ROOT,
            egui::ViewportId::from_hash_of("a tab window"),
        ];
        let viewports = ids.into_iter().zip(focused).map(|(id, focused)| {
            let info = egui::ViewportInfo {
                focused,
                ..Default::default()
            };
            (id, info)
        });
        let input = egui::RawInput {
            viewports: viewports.collect(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut found = false;
        let _ = ctx.run_logic(&input, |ctx| found = a_window_has_focus(ctx));
        found
    };
    assert!(in_front([Some(false), Some(true)]), "the root is hidden");
    assert!(!in_front([Some(false), Some(false)]));
    assert!(!in_front([None, None]));
}

/// The script worker reports to a mirror the window reads, and the app's tick wakes only the root
/// window: with the pointer still, a new alert would read "Loading market data…" for good.
#[test]
fn the_open_alerts_window_draws_again_with_no_input() {
    use crate::ui::render_tests::Screen;
    use std::time::Duration;

    let store = crate::store::Store::open_in_memory().unwrap();
    let alert_host = AlertHost::load(&store, now_ms());
    let pine_host = crate::host::pine::subscription::PineSubscriptionHost::load(&store);
    let quote_book = WatchlistQuoteBook::default();
    let env = AlertsWindowEnv {
        window: AlertsWindow::default(),
        alert_host: Arc::new(Mutex::new(alert_host)),
        registration: AlertRegistration::new(
            Arc::new(CountingNotifier::default()),
            BackgroundAlertService::default(),
            AlertRuntimeControl::new(AlertServiceState::Disabled, 0),
        ),
        fx: SharedFxRates::default(),
        store: Arc::new(Mutex::new(store)),
        quote_coordinator: WatchlistQuoteCoordinator::new(quote_book.clone(), Arc::new(|| {})),
        quote_book,
        settings_host: Arc::default(),
        pine_host: Arc::new(Mutex::new(pine_host)),
        app_actions: Arc::default(),
        market: None,
    };
    let mut screen = Screen::new(egui::vec2(880.0, 600.0));
    let mut next_frame = || {
        let output = screen.run(Vec::new(), |ui| window::show(ui, &env));
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    // A context repaints its first frames at once whatever is asked, and so does an animation.
    for _ in 0..10 {
        next_frame();
    }
    let mut delay = Duration::ZERO;
    crate::service::work_queue::wait_until("the window never rests", || {
        delay = next_frame();
        !delay.is_zero()
    });
    assert!(delay <= Duration::from_secs(1), "{delay:?}");
}

fn agent_health(build: &str, heartbeat_ms: i64) -> crate::model::alert::AlertRuntimeHealth {
    crate::model::alert::AlertRuntimeHealth {
        owner: crate::model::alert::AlertRuntimeOwner::Agent,
        heartbeat_ms: Some(heartbeat_ms),
        build: build.to_owned(),
        ..Default::default()
    }
}

#[test]
fn an_agent_from_another_build_is_restarted_once_per_run() {
    let mut control = AlertRuntimeControl::new(AlertServiceState::Enabled, 0);
    let now = 20_000;
    assert!(
        !control.takes_restart_of_stale_agent(&agent_health("abc", now), now, "abc"),
        "the agent of this build stays"
    );
    assert!(control.takes_restart_of_stale_agent(&agent_health("old", now), now, "abc"));
    assert!(
        !control.takes_restart_of_stale_agent(&agent_health("old", now), now, "abc"),
        "an agent that stayed up through the restart is left to Settings' Retry"
    );
}

#[test]
fn an_agent_that_reports_no_build_is_from_before_the_field_and_restarted() {
    let mut control = AlertRuntimeControl::new(AlertServiceState::Enabled, 0);
    assert!(control.takes_restart_of_stale_agent(&agent_health("", 1_000), 1_000, "abc"));
}

#[test]
fn the_login_item_is_left_alone_unless_it_is_enabled_and_running() {
    let now = 20_000;
    // The user turned it off, or the system has not approved it: nothing to restart or override.
    for state in [
        AlertServiceState::Disabled,
        AlertServiceState::RequiresApproval,
        AlertServiceState::Failed,
    ] {
        let mut control = AlertRuntimeControl::new(state, 0);
        assert!(!control.takes_restart_of_stale_agent(&agent_health("old", now), now, "abc"));
    }
    // An agent that stopped beating is not running to be replaced.
    let mut control = AlertRuntimeControl::new(AlertServiceState::Enabled, 0);
    let silent = agent_health(
        "old",
        now - crate::host::alert::runtime::HEARTBEAT_FRESH_MS - 1,
    );
    assert!(!control.takes_restart_of_stale_agent(&silent, now, "abc"));
    // This app's own health (it runs the alerts itself) names no agent.
    let mut app = agent_health("old", now);
    app.owner = crate::model::alert::AlertRuntimeOwner::App;
    assert!(!control.takes_restart_of_stale_agent(&app, now, "abc"));
}

#[test]
fn a_finished_restart_is_a_registration_that_gives_the_new_agent_time() {
    let registration = AlertRegistration::new(
        Arc::new(CountingNotifier::default()),
        BackgroundAlertService::default(),
        AlertRuntimeControl::new(AlertServiceState::Enabled, 0),
    );
    let now = 20_000;
    let health = agent_health("old", now);
    let turn = registration.decide_for_build(&health, now, "abc");
    assert_eq!(turn.decision, GuiRuntimeDecision::Agent);
    // This platform has no login item, so the restart answers Unavailable; what matters is that
    // the outcome is taken as a registration and does not start another restart.
    for _ in 0..200 {
        registration.decide_for_build(&health, now, "abc");
        if lock(&registration.runtime_control).restart.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let control = lock(&registration.runtime_control);
    assert!(control.restart.is_none());
    assert!(control.agent_restarted);
}
