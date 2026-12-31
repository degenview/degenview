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

/// The login item fires an alert while this window follows it. The turn the window takes the
/// runtime over must start from what the agent saved, not save its own older copy over it.
#[test]
fn taking_the_runtime_over_keeps_what_the_agent_fired() {
    use crate::model::alert::{AlertAsset, AlertCondition, AlertState, PriceAlert};
    use crate::model::watchlist::quote::WatchlistQuote;

    let now = now_ms();
    let store: SharedStore = Arc::new(Mutex::new(crate::store::Store::open_in_memory().unwrap()));
    // Built over an empty host: a host with alerts would register the login item.
    let mut window = AlertCoordinator::new(
        AlertHost::load(&lock(&store), now),
        Arc::new(CountingNotifier::default()),
        Arc::new(FxRateService::live(None)),
        false,
    );
    let book = WatchlistQuoteBook::default();
    let quotes = WatchlistQuoteCoordinator::new(book.clone(), Arc::new(|| {}));
    let turn = |owns: bool| RuntimeTurn {
        decision: if owns {
            GuiRuntimeDecision::Foreground
        } else {
            GuiRuntimeDecision::Agent
        },
        owns_lease: owns,
        service_state: AlertServiceState::Disabled,
    };

    let instrument = degenview_market_core::InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let key = instrument.key();
    let alert = PriceAlert::new(
        AlertAsset::new(instrument, "BTC", "Bitcoin"),
        AlertCondition::CrossesAbove { target: 20.0 },
        now,
    );
    let mut agent = {
        let db = lock(&store);
        db.enqueue_alert_command(&crate::model::alert::AlertRuntimeCommand::new(
            crate::model::alert::AlertRuntimeCommandPayload::Save {
                alert: Box::new(alert),
                baseline: Some(18.0),
            },
            now,
        ))
        .unwrap();
        let mut agent = AlertHost::load(&db, now);
        agent.drain_commands(&db, now);
        agent.save_if_dirty(&db);
        agent
    };
    window.take_turn(turn(false), &store, &book, &quotes, now);

    // Only the agent sees the price: the window must not be able to fire the alert itself.
    let agents_book = WatchlistQuoteBook::default();
    agents_book.apply(HashMap::from([(
        key,
        WatchlistQuote {
            last: Some(21.0),
            timestamp_ms: Some(now),
            ..WatchlistQuote::default()
        },
    )]));
    let fired = agent.evaluate_from_book_with_rates(&agents_book, &Default::default(), now);
    assert_eq!(fired.len(), 1);
    agent.save_if_dirty(&lock(&store));

    // What the agent saved cannot be read at first: nothing runs from the older copy.
    lock(&store)
        .raw_connection()
        .execute(
            "INSERT INTO alert_event (alert_id, timestamp, payload) VALUES ('7', 1, 'bad')",
            [],
        )
        .unwrap();
    assert!(
        window
            .take_turn(turn(true), &store, &book, &quotes, now)
            .is_empty()
    );
    lock(&store)
        .raw_connection()
        .execute("DELETE FROM alert_event WHERE payload = 'bad'", [])
        .unwrap();

    let taken = window.take_turn(turn(true), &store, &book, &quotes, now);
    assert_eq!(taken.len(), 1, "what the agent fired shows here");
    let kept = lock(&store).load_alert_snapshot().unwrap().unwrap();
    assert_eq!(kept.history.len(), 1);
    assert_eq!(kept.alerts[0].state, AlertState::Triggered);
}
