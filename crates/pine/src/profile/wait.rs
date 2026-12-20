//! Time spent waiting for data is not time the script spent.
//!
//! `request.security()` asks a [`SecurityDataProvider`] for another symbol's candles, and the
//! provider may fetch them over the network, blocking. That happens inside whichever statement made
//! the request, so a profile that only watched the clock would charge the network to that line. A
//! [`WaitMeter`] stands between the script and its provider, measures each call and adds it to a
//! counter the recorder takes out of the clock it reads. What the script *does* with the data is
//! still timed.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::clock::Clock;
use crate::runtime::support::{ChartSpan, SecurityDataProvider, SecurityKey};
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

pub struct WaitMeter {
    inner: Box<dyn SecurityDataProvider>,
    waited: Arc<AtomicU64>,
    clock: RefCell<Box<dyn Clock>>,
}

impl WaitMeter {
    pub fn new(
        inner: Box<dyn SecurityDataProvider>,
        waited: Arc<AtomicU64>,
        clock: Box<dyn Clock>,
    ) -> Self {
        Self {
            inner,
            waited,
            clock: RefCell::new(clock),
        }
    }

    fn timed<T>(&self, ask: impl FnOnce(&dyn SecurityDataProvider) -> T) -> T {
        let started = self.clock.borrow_mut().now_ns();
        let answer = ask(self.inner.as_ref());
        let ended = self.clock.borrow_mut().now_ns();
        self.waited
            .fetch_add(ended.saturating_sub(started), Ordering::Relaxed);
        answer
    }
}

// A method left to the trait's default would answer for the provider this one stands in front of.
#[deny(clippy::missing_trait_methods)]
impl SecurityDataProvider for WaitMeter {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        self.timed(|inner| inner.candles(key))
    }

    fn candles_over(&self, key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
        self.timed(|inner| inner.candles_over(key, chart))
    }

    fn replay_started(&self) {
        self.inner.replay_started();
    }

    fn replay_finished(&self) {
        self.inner.replay_finished();
    }

    /// Not a fetch, so not a wait.
    fn grid(&self, symbol: &str) -> Grid {
        self.inner.grid(symbol)
    }

    fn data_delay_ms(&self, symbol: &str) -> i64 {
        self.inner.data_delay_ms(symbol)
    }

    fn point_in_time(&self, symbol: &str) -> bool {
        self.inner.point_in_time(symbol)
    }

    fn unserved_reason(&self, key: &SecurityKey) -> Option<String> {
        self.inner.unserved_reason(key)
    }
}
