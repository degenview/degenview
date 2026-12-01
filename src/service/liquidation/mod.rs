//! The exchanges' public liquidation streams, kept in one [`Tape`] while somebody is looking.
//!
//! One thread per exchange (`service::stream`) reconnects with backoff, on a lease the viewer
//! renews each frame it draws.

use crate::clock::now_ms;
use crate::service::notify::Notify;
pub use crate::service::stream::Lease;
use crate::service::stream::{Stream, Worker};
use crate::service::venues;
use degenview_market::venue::Venue;
use degenview_market::venue::exchange::ExchangeVenue;
use degenview_market::venue::flows::LiquidationParser;
use degenview_market::venue::socket::Session;
use degenview_market_core::liquidation::{Liquidation, Tape};
use degenview_market_core::lock::lock;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a socket that could not be set up (a list of markets that did not come) waits before
/// the next try.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// The running sockets; dropping it closes them.
pub struct LiquidationFeed {
    stream: Stream,
}

impl LiquidationFeed {
    /// Starts every exchange's stream, adding what they announce to `tape`.
    pub fn start(tape: Arc<Mutex<Tape>>, lease: Lease, repaint: Notify) -> Self {
        let stream = Stream::new(lease, repaint);
        for liquidations in venues()
            .filter_map(Venue::exchange)
            .filter_map(ExchangeVenue::liquidations)
        {
            let tape = Arc::clone(&tape);
            stream.spawn(move |worker| {
                let Some((session, parse)) = worker.retry(RETRY_AFTER, || liquidations.open())
                else {
                    return;
                };
                follow(worker, &tape, &session, parse);
            });
        }
        Self { stream }
    }

    /// Whether any stream still runs. They all end once the lease lapses, and then a new feed is
    /// needed.
    pub fn is_running(&self) -> bool {
        self.stream.is_running()
    }
}

fn follow(worker: &Worker, tape: &Mutex<Tape>, session: &Session, parse: LiquidationParser) {
    worker.run(session, |text| {
        if add(tape, parse(text)) {
            worker.wake();
        }
        true
    });
}

/// Puts a message's liquidations on the tape; whether there were any.
fn add(tape: &Mutex<Tape>, liquidations: Vec<Liquidation>) -> bool {
    if liquidations.is_empty() {
        return false;
    }
    let now = now_ms();
    let mut tape = lock(tape);
    for liquidation in liquidations {
        tape.push(liquidation, now);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::exchange::Exchange;
    use degenview_market_core::liquidation::{MinSize, Side};
    use std::time::Duration;

    fn liquidation() -> Liquidation {
        Liquidation {
            exchange: Exchange::Binance,
            symbol: "BTCUSDT".to_owned(),
            side: Side::Long,
            price: 100.0,
            quantity: 1.0,
            time_ms: now_ms(),
        }
    }

    #[test]
    fn a_message_with_liquidations_fills_the_tape_and_one_without_changes_nothing() {
        let tape = Mutex::new(Tape::default());
        assert!(!add(&tape, Vec::new()));
        assert_eq!(lock(&tape).revision(), 0);
        assert!(add(&tape, vec![liquidation(), liquidation()]));
        let snapshot = lock(&tape).snapshot(now_ms(), MinSize::Any);
        assert_eq!(snapshot.latest.len(), 2);
    }

    /// Listens to the real sockets until each exchange has announced one liquidation, and prints
    /// them. Run with
    /// `cargo test --lib liquidation::tests::live_exchanges -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_exchanges_announce_liquidations() {
        let tape = Arc::new(Mutex::new(Tape::default()));
        let lease = Lease::default();
        lease.renew(Duration::from_secs(300));
        let feed = LiquidationFeed::start(Arc::clone(&tape), lease, Notify::new(|| {}));
        let deadline = std::time::Instant::now() + Duration::from_secs(240);
        let mut seen = std::collections::HashSet::new();
        while std::time::Instant::now() < deadline && seen.len() < 2 {
            std::thread::sleep(Duration::from_secs(2));
            let snapshot = lock(&tape).snapshot(now_ms(), MinSize::Any);
            for row in &snapshot.latest {
                if seen.insert(row.exchange) {
                    println!("{row:?} worth {:.2}", row.notional());
                }
            }
        }
        assert!(feed.is_running());
        println!("heard from {} exchanges", seen.len());
        assert!(!seen.is_empty(), "no exchange announced a liquidation");
    }
}
