//! Exclusive ownership and the shared price-alert runtime loop used by both the GUI fallback and
//! the embedded login item. Pine uses a separate lease so it can share the GUI market data.

use crate::clock::now_ms;
use crate::host::alert::AlertHost;
use crate::host::alert::activity::AlertActivity;
use crate::model::alert::{
    AlertCurrency, AlertRuntimeCommandPayload, AlertRuntimeHealth, AlertRuntimeOwner,
    AlertServiceState, AlertTriggerEvent,
};
use crate::service::alert::macos_notifications::{Notifier, default_notifier};
use crate::service::custom::{self, away};
use crate::service::fx::FxRateService;
use crate::service::sound::Sounder;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::{self, SharedStore};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::InstrumentId;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const HEARTBEAT_FRESH_MS: i64 = 5_000;
pub const AGENT_STARTUP_GRACE_MS: i64 = 3_000;
const ALERT_QUOTE_CONSUMER: u64 = u64::MAX - 1;

pub struct AlertRuntimeLease {
    file: File,
}

impl AlertRuntimeLease {
    pub fn try_acquire(directory: &Path) -> io::Result<Option<Self>> {
        Self::try_acquire_named(directory, "alert_runtime.lock")
    }

    pub(super) fn try_acquire_named(directory: &Path, name: &str) -> io::Result<Option<Self>> {
        std::fs::create_dir_all(directory)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join(name))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { file })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error),
        }
    }
}

impl Drop for AlertRuntimeLease {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuiRuntimeDecision {
    Agent,
    StartupGrace,
    Foreground,
}

pub fn agent_heartbeat_is_fresh(health: &AlertRuntimeHealth, now_ms: i64) -> bool {
    health.owner == AlertRuntimeOwner::Agent
        && health
            .heartbeat_ms
            .is_some_and(|heartbeat| now_ms.saturating_sub(heartbeat) <= HEARTBEAT_FRESH_MS)
}

/// The login item is running, and from another build than this app: it is what an update (or a
/// bundle dragged over the old one) left behind. It still reads its old bundle, which has moved
/// or is gone, so it cannot reach the shared Keychain access group or post notifications. Health
/// from before the agent reported its build (empty) counts as another build.
pub fn agent_is_stale(
    service_state: AlertServiceState,
    health: &AlertRuntimeHealth,
    now_ms: i64,
    own_build: &str,
) -> bool {
    service_state == AlertServiceState::Enabled
        && agent_heartbeat_is_fresh(health, now_ms)
        && health.build != own_build
}

pub fn gui_runtime_decision(
    service_state: AlertServiceState,
    health: &AlertRuntimeHealth,
    now_ms: i64,
    registration_attempted_at_ms: i64,
) -> GuiRuntimeDecision {
    if service_state == AlertServiceState::Enabled && agent_heartbeat_is_fresh(health, now_ms) {
        GuiRuntimeDecision::Agent
    } else if service_state == AlertServiceState::Enabled
        && now_ms.saturating_sub(registration_attempted_at_ms) < AGENT_STARTUP_GRACE_MS
    {
        GuiRuntimeDecision::StartupGrace
    } else {
        GuiRuntimeDecision::Foreground
    }
}

pub struct AlertRuntimeRunner {
    owner: AlertRuntimeOwner,
    last_quote_revision: u64,
    last_tick_ms: i64,
}

impl AlertRuntimeRunner {
    pub fn new(owner: AlertRuntimeOwner) -> Self {
        Self {
            owner,
            last_quote_revision: u64::MAX,
            last_tick_ms: i64::MIN / 2,
        }
    }

    pub fn suspend_quotes(&self, quote_coordinator: &WatchlistQuoteCoordinator) {
        quote_coordinator.set_demand(ALERT_QUOTE_CONSUMER, Vec::new(), false);
    }

    pub fn invalidate_quotes(&mut self) {
        self.last_quote_revision = u64::MAX;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        host: &mut AlertHost,
        store_handle: &SharedStore,
        quote_book: &WatchlistQuoteBook,
        quote_coordinator: &WatchlistQuoteCoordinator,
        notifier: &dyn Notifier,
        sounder: &dyn Sounder,
        rates: &HashMap<AlertCurrency, f64>,
        service_state: AlertServiceState,
        now_ms: i64,
    ) -> Vec<AlertTriggerEvent> {
        if now_ms.saturating_sub(self.last_tick_ms) < 1_000 {
            return Vec::new();
        }
        self.last_tick_ms = now_ms;

        let requests_authorization = {
            let store = lock(store_handle);
            let requests_authorization = store.pending_alert_commands().iter().any(|command| {
                matches!(
                    &command.payload,
                    AlertRuntimeCommandPayload::RequestNotificationAuthorization
                )
            });
            host.drain_commands(&store, now_ms);
            requests_authorization
        };
        if requests_authorization {
            let _ = notifier.request_authorization();
        }
        quote_coordinator.set_demand(ALERT_QUOTE_CONSUMER, host.active_instruments(), true);

        let revision = quote_book.revision();
        let events = if revision != self.last_quote_revision {
            self.last_quote_revision = revision;
            host.evaluate_from_book_with_rates(quote_book, rates, now_ms)
        } else {
            Vec::new()
        };
        if !events.is_empty() {
            let store = lock(store_handle);
            host.dispatch_webhooks(&events, &store, store_handle, now_ms);
            host.receive_events(&events, &store, now_ms);
        }
        // Sound belongs to whoever owns the runtime, so an alert is heard with the app closed too.
        super::play_alert_sounds(&events, sounder);
        host.dispatch_notifications(notifier, now_ms);
        host.update_health(AlertRuntimeHealth {
            owner: self.owner,
            service_state,
            heartbeat_ms: Some(now_ms),
            notification_permission: notifier.permission(),
            providers: quote_coordinator.provider_health(),
            unreconciled_gaps: Vec::new(),
            build: crate::build_info::BUILD_ID.to_owned(),
        });
        let store = lock(store_handle);
        host.save_if_dirty(&store);
        events
    }
}

/// How often the alert service looks at what the user's own data needs of it.
const DATA_LOOK_MS: i64 = 1_000;

/// The user's own data in the alert service: the series the app saved, so that their quotes can be
/// read, and the reading of their files while the app is closed ([`away`]).
#[derive(Default)]
struct OwnData {
    reader: away::AwayReader,
    looked_at: Option<i64>,
}

impl OwnData {
    fn follow(
        &mut self,
        directory: &Path,
        store: &SharedStore,
        alerts_on: &[InstrumentId],
        now_ms: i64,
    ) {
        if self
            .looked_at
            .is_some_and(|at| now_ms.saturating_sub(at) < DATA_LOOK_MS)
        {
            return;
        }
        self.looked_at = Some(now_ms);
        let (series, sources) = {
            let store = lock(store);
            (store.data_series(), store.data_sources())
        };
        if *custom::library().definitions() != *series {
            custom::set_definitions(series.clone());
        }
        let symbols: Vec<String> = alerts_on
            .iter()
            .flat_map(|instrument| instrument.source.own_series(&instrument.symbol))
            .collect();
        let open = away::app_is_open(directory);
        let mut symbols = symbols;
        if !open {
            for alert in lock(store)
                .pine_subscriptions_cached()
                .iter()
                .filter(|a| a.is_active() && a.snapshot.is_some())
            {
                let key = crate::model::chart::session_choice::split(&alert.symbol_key).0;
                if let Some((source, symbol)) = degenview_market_core::market::venue::resolve(
                    key,
                    degenview_market_core::DataSource::Alpaca,
                ) {
                    symbols.extend(source.own_series(&symbol));
                }
            }
        }
        self.reader.follow(open, sources, &series, &symbols);
    }
}

pub fn run_alert_agent() -> Result<(), Box<dyn std::error::Error>> {
    let directory =
        crate::paths::data_dir().ok_or("cannot locate the application data directory")?;
    let _lease = loop {
        if let Some(lease) = AlertRuntimeLease::try_acquire(&directory)? {
            break lease;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let startup = loop {
        match store::backup::agent_lease(&directory) {
            Ok(lease) => break lease,
            Err(crate::store::backup::Error::Busy | crate::store::backup::Error::Recovery(_)) => {
                wait_for_callbacks();
            }
            Err(error) => return Err(error.into()),
        }
    };
    let store = store::open_default()?;
    // This process is separate from the app: it reads the proxy setting when it starts and
    // follows what the app saves after (`net::follow`, in the loop).
    crate::service::net::init(&lock(&store));
    let mut data = OwnData::default();
    data.follow(&directory, &store, &[], now_ms());
    // Notifications are worded here, in this process, so it reads the language the app saved and
    // follows a change made in Settings (`language.follow`, in the loop).
    let mut language = crate::host::language::Follower::start(&lock(&store));
    let quote_book = WatchlistQuoteBook::default();
    let quote_coordinator = WatchlistQuoteCoordinator::new(quote_book.clone(), Arc::new(|| {}));
    let notifier = default_notifier();
    // The agent plays an alert's own sound too, which is the case that matters when DegenView is
    // quit: the app is not there to play it.
    let sounder = crate::service::sound::SystemSounder;
    let _pine = super::pine_worker::PineWorker::start(store.clone(), notifier.clone(), None);
    let fx = FxRateService::live(
        crate::service::cache::disk::global().directory(crate::service::cache::disk::Kind::Fx),
    );
    let mut rates = HashMap::new();
    let mut rates_refreshed_at = i64::MIN / 2;
    let mut host = {
        let store = lock(&store);
        AlertHost::load(&store, now_ms())
    };
    let mut runner = AlertRuntimeRunner::new(AlertRuntimeOwner::Agent);
    let mut committed = store::backup::commit_marker(&lock(&store))?;
    drop(startup);
    // The agent runs with no window at all, which the system treats as a reason to nap it: it
    // holds an activity for as long as it has a price alert to judge (`PineWorker` holds its own).
    let mut activity = AlertActivity::default();

    loop {
        let now = now_ms();
        if now.saturating_sub(rates_refreshed_at) >= 3_600_000 {
            rates = refresh_rates(&fx);
            rates_refreshed_at = now;
        }
        let lease = match store::backup::agent_lease(&directory) {
            Ok(lease) => lease,
            Err(crate::store::backup::Error::Busy | crate::store::backup::Error::Recovery(_)) => {
                wait_for_callbacks();
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        {
            let store = lock(&store);
            let restored = store::backup::commit_marker(&store)?;
            if restored != committed {
                host = AlertHost::load(&store, now);
                runner.invalidate_quotes();
                committed = restored;
            }
            crate::service::net::follow(&store);
            language.follow(&store);
        }
        data.follow(&directory, &store, &host.active_instruments(), now);
        runner.tick(
            &mut host,
            &store,
            &quote_book,
            &quote_coordinator,
            notifier.as_ref(),
            &sounder,
            &rates,
            AlertServiceState::Enabled,
            now,
        );
        activity.sync(host.active_instruments().len());
        drop(lease);
        wait_for_callbacks();
    }
}

#[cfg(target_os = "macos")]
fn wait_for_callbacks() {
    let limit = objc2_foundation::NSDate::dateWithTimeIntervalSinceNow(0.2);
    objc2_foundation::NSRunLoop::currentRunLoop().runUntilDate(&limit);
}

#[cfg(not(target_os = "macos"))]
fn wait_for_callbacks() {
    std::thread::sleep(Duration::from_millis(200));
}

fn refresh_rates(fx: &FxRateService) -> HashMap<AlertCurrency, f64> {
    [
        AlertCurrency::Eur,
        AlertCurrency::Gbp,
        AlertCurrency::Jpy,
        AlertCurrency::Chf,
    ]
    .into_iter()
    .filter_map(|currency| {
        fx.rate(
            crate::model::portfolio::PortfolioCurrency::Usd,
            match currency {
                AlertCurrency::Eur => crate::model::portfolio::PortfolioCurrency::Eur,
                AlertCurrency::Gbp => crate::model::portfolio::PortfolioCurrency::Gbp,
                AlertCurrency::Jpy => crate::model::portfolio::PortfolioCurrency::Jpy,
                AlertCurrency::Chf => crate::model::portfolio::PortfolioCurrency::Chf,
                AlertCurrency::Usd => crate::model::portfolio::PortfolioCurrency::Usd,
            },
        )
        .map(|rate| (currency, rate))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::{
        AlertAsset, AlertCondition, AlertNotificationPermission, AlertNotificationSettings,
        AlertRuntimeCommand, AlertRuntimeCommandPayload, AlertRuntimeOwner, AlertSound,
        AlertSoundChoice, AlertSoundRepeat, PriceAlert,
    };
    use crate::model::watchlist::new_id;
    use crate::model::watchlist::quote::{Freshness, WatchlistQuote};
    use crate::service::alert::macos_notifications::Notifier;
    use crate::service::watchlist_quotes::{Config, QuoteProvider, Supply};
    use crate::store::Store;
    use degenview_market::venue::quotes::{Outcome, QuoteRequest};
    use degenview_market_core::{DataSource, InstrumentId, Listing};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    struct NoNetwork;

    impl QuoteProvider for NoNetwork {
        fn supply(&self, _: degenview_market_core::Listing) -> Supply {
            Supply::Polled
        }

        fn quotes(
            &self,
            _: Listing,
            _: &[QuoteRequest],
        ) -> Result<Outcome, degenview_market::error::ProviderError> {
            Ok(Outcome::default())
        }

        fn batch_size(&self, _: Listing) -> usize {
            usize::MAX
        }

        fn resolve_chain(&self, _: DataSource, _: &str) -> Option<String> {
            None
        }
    }

    #[derive(Default)]
    struct RecordingNotifier(AtomicUsize);

    impl Notifier for RecordingNotifier {
        fn deliver(
            &self,
            _: &crate::model::alert::notification::NotificationContent,
        ) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn permission(&self) -> AlertNotificationPermission {
            AlertNotificationPermission::Authorized
        }
    }

    /// What the agent asked a player to play, in order.
    #[derive(Default)]
    struct RecordingSounder(Mutex<Vec<AlertSoundChoice>>);

    impl RecordingSounder {
        fn played(&self) -> Vec<AlertSoundChoice> {
            self.0.lock().unwrap().clone()
        }
    }

    impl Sounder for RecordingSounder {
        fn play(&self, _: crate::service::sound::Sound) {
            panic!("a price alert never plays a paper-fill sound");
        }

        fn play_alert(&self, choice: AlertSoundChoice) {
            self.0.lock().unwrap().push(choice);
        }
    }

    const BELL_THREE_TIMES: AlertSoundChoice = AlertSoundChoice {
        sound: AlertSound::Bell,
        repeat: AlertSoundRepeat::ThreeTimes,
    };

    /// The agent's state over one alert at 100 crossed by a quote of 110: its alert and notification
    /// settings queued for the owner, the shared store, and the quote book that fires it.
    fn agent_setup(
        settings: AlertNotificationSettings,
    ) -> (SharedStore, WatchlistQuoteBook, WatchlistQuoteCoordinator) {
        const T0: i64 = 1_700_000_000_000;
        let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let instrument = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let mut alert = PriceAlert::new(
            AlertAsset::new(instrument.clone(), "BTC", "Bitcoin"),
            AlertCondition::CrossesAbove { target: 100.0 },
            T0,
        );
        alert.sound_choice = Some(BELL_THREE_TIMES);
        {
            let store = store.lock().unwrap();
            store
                .enqueue_alert_command(&AlertRuntimeCommand::new(
                    AlertRuntimeCommandPayload::Save {
                        alert: Box::new(alert),
                        baseline: Some(90.0),
                    },
                    T0,
                ))
                .unwrap();
            store
                .enqueue_alert_command(&AlertRuntimeCommand::new(
                    AlertRuntimeCommandPayload::UpdateSettings(settings),
                    T0,
                ))
                .unwrap();
        }
        let book = WatchlistQuoteBook::default();
        book.apply(HashMap::from([(
            instrument.key(),
            WatchlistQuote {
                last: Some(110.0),
                timestamp_ms: Some(T0),
                freshness: Freshness::Live,
                ..Default::default()
            },
        )]));
        let coordinator = WatchlistQuoteCoordinator::with_provider(
            book.clone(),
            Arc::new(|| {}),
            Arc::new(NoNetwork),
            Config::default(),
        );
        (store, book, coordinator)
    }

    #[test]
    fn a_lease_is_exclusive_and_released_on_drop() {
        let directory = std::env::temp_dir().join(format!("degenview-lease-{}", new_id()));
        let first = AlertRuntimeLease::try_acquire(&directory)
            .unwrap()
            .expect("first owner");
        assert!(
            AlertRuntimeLease::try_acquire(&directory)
                .unwrap()
                .is_none()
        );
        drop(first);
        assert!(
            AlertRuntimeLease::try_acquire(&directory)
                .unwrap()
                .is_some()
        );
        let _ = std::fs::remove_file(directory.join("alert_runtime.lock"));
        let _ = std::fs::remove_dir(directory);
    }

    #[test]
    fn health_saved_before_the_build_field_reads_as_an_unknown_build() {
        let health: AlertRuntimeHealth =
            serde_json::from_str(r#"{"owner":"Agent","heartbeat_ms":5}"#).unwrap();
        assert_eq!(health.build, "");
        assert!(agent_is_stale(
            AlertServiceState::Enabled,
            &health,
            6,
            "abc"
        ));
    }

    #[test]
    fn a_fresh_agent_wins_then_stale_or_unavailable_falls_back() {
        let now = 20_000;
        let mut health = AlertRuntimeHealth {
            owner: AlertRuntimeOwner::Agent,
            heartbeat_ms: Some(now - 1_000),
            ..Default::default()
        };
        assert_eq!(
            gui_runtime_decision(AlertServiceState::Enabled, &health, now, now - 10_000),
            GuiRuntimeDecision::Agent
        );
        health.heartbeat_ms = Some(now - HEARTBEAT_FRESH_MS - 1);
        assert_eq!(
            gui_runtime_decision(AlertServiceState::Enabled, &health, now, now - 1_000),
            GuiRuntimeDecision::StartupGrace
        );
        assert_eq!(
            gui_runtime_decision(AlertServiceState::Enabled, &health, now, now - 10_000),
            GuiRuntimeDecision::Foreground
        );
        for state in [
            AlertServiceState::RequiresApproval,
            AlertServiceState::NotFound,
            AlertServiceState::Failed,
            AlertServiceState::Disabled,
            AlertServiceState::Unavailable,
        ] {
            assert_eq!(
                gui_runtime_decision(state, &health, now, now),
                GuiRuntimeDecision::Foreground
            );
        }
    }

    #[test]
    fn agent_only_crossing_persists_and_delivers_once() {
        const T0: i64 = 1_700_000_000_000;
        let (store, book, coordinator) = agent_setup(AlertNotificationSettings::default());
        let mut host = AlertHost::load(&store.lock().unwrap(), T0);
        let notifier = RecordingNotifier::default();
        let sounder = RecordingSounder::default();
        let mut runner = AlertRuntimeRunner::new(AlertRuntimeOwner::Agent);
        let first = runner.tick(
            &mut host,
            &store,
            &book,
            &coordinator,
            &notifier,
            &sounder,
            &HashMap::new(),
            AlertServiceState::Enabled,
            T0,
        );
        assert_eq!(first.len(), 1);
        assert_eq!(
            sounder.played(),
            vec![BELL_THREE_TIMES],
            "the agent plays the alert's own sound with the app closed"
        );
        runner.tick(
            &mut host,
            &store,
            &book,
            &coordinator,
            &notifier,
            &sounder,
            &HashMap::new(),
            AlertServiceState::Enabled,
            T0 + 1_000,
        );
        assert_eq!(notifier.0.load(Ordering::SeqCst), 1);
        assert_eq!(sounder.played().len(), 1, "one trigger sounds once");
        let stored = store
            .lock()
            .unwrap()
            .load_alert_snapshot()
            .unwrap()
            .unwrap();
        assert_eq!(stored.history.len(), 1);
        assert_eq!(stored.health.owner, AlertRuntimeOwner::Agent);
        assert!(store.lock().unwrap().pending_alert_commands().is_empty());
    }

    #[test]
    fn the_agent_stays_silent_when_the_master_sound_switch_is_off() {
        const T0: i64 = 1_700_000_000_000;
        let (store, book, coordinator) = agent_setup(AlertNotificationSettings {
            sound_enabled: false,
            ..Default::default()
        });
        let mut host = AlertHost::load(&store.lock().unwrap(), T0);
        let notifier = RecordingNotifier::default();
        let sounder = RecordingSounder::default();
        let mut runner = AlertRuntimeRunner::new(AlertRuntimeOwner::Agent);
        let fired = runner.tick(
            &mut host,
            &store,
            &book,
            &coordinator,
            &notifier,
            &sounder,
            &HashMap::new(),
            AlertServiceState::Enabled,
            T0,
        );
        assert_eq!(fired.len(), 1, "the alert still fires");
        assert_eq!(notifier.0.load(Ordering::SeqCst), 1, "and still shows");
        assert!(
            sounder.played().is_empty(),
            "the global switch silences the alert's own sound too"
        );
    }
}
