//! When this process has alert work that must run on time, and so must not be put to sleep by the
//! system (macOS's App Nap stretches the timers and network of a background app whose windows are
//! hidden: a price alert is then judged a quarter of an hour late, and a script alert not at all).

use crate::service::system::activity::Hold;

/// Whether alert work waits on this process: a price alert it evaluates (an active one that is
/// not muted, on a Mac that does not leave it to the agent), or a script alert armed on a chart
/// that is open here. With neither the process is as idle as any other and may be napped.
pub fn needs_activity(price_alerts_evaluated: usize, pine_charts_watched: usize) -> bool {
    price_alerts_evaluated > 0 || pine_charts_watched > 0
}

/// The activity an alert process holds: begun when [`needs_activity`], ended when not.
#[derive(Default)]
pub struct AlertActivity {
    hold: Hold,
}

impl AlertActivity {
    pub fn sync(&mut self, price_alerts_evaluated: usize, pine_charts_watched: usize) {
        self.hold.set(
            needs_activity(price_alerts_evaluated, pine_charts_watched),
            "Watching prices for alerts",
        );
    }

    #[cfg(test)]
    pub fn is_held(&self) -> bool {
        self.hold.is_held()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::alert::AlertHost;
    use crate::model::alert::{
        AlertAsset, AlertCondition, AlertRuntimeCommand, AlertRuntimeCommandPayload, PriceAlert,
    };
    use crate::store::Store;
    use degenview_market_core::{DataSource, InstrumentId};

    const T0: i64 = 1_700_000_000_000;

    fn queue(store: &Store, payload: AlertRuntimeCommandPayload) {
        store
            .enqueue_alert_command(&AlertRuntimeCommand::new(payload, T0))
            .unwrap();
    }

    #[test]
    fn only_work_that_waits_on_this_process_needs_it() {
        assert!(!needs_activity(0, 0));
        assert!(needs_activity(1, 0));
        assert!(needs_activity(0, 1));
        assert!(needs_activity(3, 2));
    }

    #[test]
    fn the_hold_follows_the_work_and_lets_go_when_it_is_gone() {
        let mut activity = AlertActivity::default();
        activity.sync(0, 0);
        assert!(!activity.is_held());
        activity.sync(2, 0);
        assert!(activity.is_held());
        // The price alerts are gone but a script alert is armed on an open chart.
        activity.sync(0, 1);
        assert!(activity.is_held());
        activity.sync(0, 0);
        assert!(!activity.is_held());
    }

    #[test]
    fn a_price_alert_the_host_judges_is_work_until_it_is_deleted() {
        let store = Store::open_in_memory().unwrap();
        let mut host = AlertHost::load(&store, T0);
        // No alert: nothing to hold the process awake for.
        assert!(!needs_activity(host.active_instruments().len(), 0));
        let alert = PriceAlert::new(
            AlertAsset::new(
                InstrumentId::new(DataSource::Binance, "BTCUSDT"),
                "BTC",
                "Bitcoin",
            ),
            AlertCondition::CrossesAbove { target: 100_000.0 },
            T0,
        );
        let id = alert.id;
        queue(
            &store,
            AlertRuntimeCommandPayload::Save {
                alert: Box::new(alert),
                baseline: Some(90_000.0),
            },
        );
        host.drain_commands(&store, T0);
        assert!(needs_activity(host.active_instruments().len(), 0));
        // Deleting the only alert ends the work.
        queue(&store, AlertRuntimeCommandPayload::Delete(id));
        host.drain_commands(&store, T0 + 1);
        assert!(!needs_activity(host.active_instruments().len(), 0));
    }
}
