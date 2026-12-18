//! When this process has alert work that must run on time, and so must not be put to sleep by the
//! system (macOS's App Nap stretches the timers and network of a background app whose windows are
//! hidden: a price alert is then judged a quarter of an hour late, and a script alert as well).

use crate::service::system::activity::Hold;

/// The activity an alert engine holds while alerts wait on this process: the price alerts it
/// evaluates (active, not muted, and not left to the agent), or the scripts its worker runs.
/// With none the process is as idle as any other and may be napped.
#[derive(Default)]
pub struct AlertActivity {
    hold: Hold,
}

impl AlertActivity {
    /// Holds the activity while `alerts` is not zero, and lets it go when it is.
    pub fn sync(&mut self, alerts: usize) {
        self.hold.set(alerts > 0, "Watching prices for alerts");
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
    fn the_hold_follows_the_work_and_lets_go_when_it_is_gone() {
        let mut activity = AlertActivity::default();
        activity.sync(0);
        assert!(!activity.is_held());
        activity.sync(2);
        assert!(activity.is_held());
        activity.sync(0);
        assert!(!activity.is_held());
    }

    #[test]
    fn a_price_alert_the_host_judges_is_work_until_it_is_deleted() {
        let store = Store::open_in_memory().unwrap();
        let mut host = AlertHost::load(&store, T0);
        // No alert: nothing to hold the process awake for.
        assert!(host.active_instruments().is_empty());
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
        assert_eq!(host.active_instruments().len(), 1);
        // Deleting the only alert ends the work.
        queue(&store, AlertRuntimeCommandPayload::Delete(id));
        host.drain_commands(&store, T0 + 1);
        assert!(host.active_instruments().is_empty());
    }
}
