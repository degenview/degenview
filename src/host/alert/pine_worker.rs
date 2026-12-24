//! One independent candle consumer per installation. The app has first refusal so scripts can
//! borrow charts' live series. The login item yields before releasing its lease. Neither Pine
//! computation nor blocking request.security calls hold the store, UI or price engine lock.
use super::activity::AlertActivity;
use super::pine_delivery::PineDelivery;
use super::runtime::AlertRuntimeLease;
use crate::clock::now_ms;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::model::alert::pine::PineAlertState;
use crate::service::alert::macos_notifications::Notifier;
use crate::service::custom::away;
use crate::store::SharedStore;
use degenview_market_core::lock::lock;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

type StatusView = Arc<Mutex<PineSubscriptionHost>>;

/// The wait after a pass panicked outside any script, so a lasting fault does not spin.
const PANIC_PAUSE: Duration = Duration::from_secs(5);

/// Dropping the sender stops the loop. Never join on the UI thread during shutdown.
pub(crate) struct PineWorker {
    _lifetime: mpsc::Sender<()>,
}

impl PineWorker {
    pub(crate) fn start(
        store: SharedStore,
        notifier: Arc<dyn Notifier>,
        view: Option<StatusView>,
    ) -> Self {
        let (sender, stop) = mpsc::channel();
        std::thread::Builder::new()
            .name("pine-alerts".into())
            .spawn(move || {
                let Some(directory) = crate::paths::data_dir() else {
                    eprintln!("Pine alerts: no data directory, so no script alert will run");
                    return;
                };
                let delivery = PineDelivery::default();
                let mut runner = PineSubscriptionHost::load(&lock(&store));
                let mut lease = None;
                // Held only while this process owns the scripts and has one to run.
                let mut activity = AlertActivity::default();
                let mut delay = Duration::ZERO;
                // The store's cached list is replaced only after a write, so pointer identity says
                // whether anything changed. An unreadable row is retried after the next write only.
                let mut seen = None;
                while let Err(mpsc::RecvTimeoutError::Timeout) = stop.recv_timeout(delay) {
                    delay = Duration::from_millis(250);
                    if view.is_none() && away::app_is_open(&directory) {
                        if lease.is_some() {
                            runner.suspend();
                            activity.sync(0);
                            lease = None;
                        }
                        continue;
                    }
                    if lease.is_none() {
                        let Ok(Some(acquired)) =
                            AlertRuntimeLease::try_acquire_named(&directory, "pine_runtime.lock")
                        else {
                            continue;
                        };
                        lease = Some(acquired);
                        // An owner finishes its notifications before it lets go, so anything
                        // still pending was left by one that quit or crashed.
                        delivery.recover_interrupted(&store, notifier.as_ref(), now_ms());
                    }
                    // A script's own panic is contained by the runner and stops only its alerts.
                    // Anything else drops all interpreter state and pauses before trying again,
                    // rather than ending every script alert with this thread.
                    let pass = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        evaluate_once(
                            &store,
                            &mut runner,
                            &mut seen,
                            view.as_ref(),
                            &delivery,
                            notifier.as_ref(),
                        )
                    }));
                    if pass.is_err() {
                        eprintln!("Pine alerts: evaluation stopped unexpectedly; restarting");
                        runner.suspend();
                        seen = None;
                        delay = PANIC_PAUSE;
                        // A trigger the pass recorded but did not get to send.
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            delivery.recover_interrupted(&store, notifier.as_ref(), now_ms());
                        }));
                    }
                    // Whatever the pass did, the hold follows what the runner still runs: a pass
                    // that panicked suspended it, so nothing is run and nothing is held.
                    activity.sync(runner.running_scripts());
                }
                runner.suspend();
                drop(lease);
            })
            .expect("start Pine alert evaluation thread");
        Self { _lifetime: sender }
    }
}

/// One pass: expire due alerts, pick up edits, advance every running script and deliver what
/// fired.
fn evaluate_once(
    store: &SharedStore,
    runner: &mut PineSubscriptionHost,
    seen: &mut Option<Arc<Vec<crate::model::alert::pine::PineAlertSubscription>>>,
    view: Option<&StatusView>,
    delivery: &PineDelivery,
    notifier: &dyn Notifier,
) {
    let now = now_ms();
    {
        let db = lock(store);
        let rows = db.pine_subscriptions_cached();
        if rows.iter().any(|a| {
            matches!(a.state, PineAlertState::Active | PineAlertState::Paused)
                && a.snapshot
                    .as_ref()
                    .and_then(|s| s.expires_at_ms)
                    .is_some_and(|t| t <= now)
        }) {
            let _ = db.expire_pine_alerts(now);
        }
        let rows = db.pine_subscriptions_cached();
        if !seen.as_ref().is_some_and(|seen| Arc::ptr_eq(seen, &rows)) {
            runner.reload(&db);
            *seen = Some(rows);
        }
    }
    let fired = runner.run_active(now);
    if let Some(view) = view {
        runner.publish_status(&mut lock(view));
    }
    if !fired.is_empty() {
        delivery.dispatch_pine(&fired, store, notifier, now_ms());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pine_ownership_can_move_without_disrupting_price_alerts() {
        let path =
            std::env::temp_dir().join(format!("pine-owner-{}", crate::model::watchlist::new_id()));
        let acquire = || AlertRuntimeLease::try_acquire_named(&path, "pine_runtime.lock").unwrap();
        let price = AlertRuntimeLease::try_acquire(&path).unwrap().unwrap();
        let agent = acquire().unwrap();
        assert!(acquire().is_none());
        drop(agent);
        let gui = acquire().unwrap();
        assert!(AlertRuntimeLease::try_acquire(&path).unwrap().is_none());
        drop((gui, price));
        std::fs::remove_dir_all(path).unwrap();
    }
}
