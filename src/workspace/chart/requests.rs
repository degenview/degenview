//! Where a workspace asks for the candles of its charts and of the markets compared on them.
//!
//! The app asks the providers. A test never does: it puts candles of its own on a chart, and a
//! provider's answer, whenever the network brings it, would replace them in the middle of the
//! test. There every request stays on its way, which a chart shows as loading, and a stream opens
//! no socket. A test that wants an answer hands the chart one.

use crate::service::live::LiveFeed;
use crate::service::notify::Notify;
use degenview_market::venue::streams::CandleStream;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};

/// Runs `job`, which asks for the newest candles of `symbol`, off the UI thread.
#[cfg(not(test))]
pub(in crate::workspace) fn newest(
    source: DataSource,
    symbol: &str,
    job: impl FnOnce() + Send + 'static,
) {
    crate::service::work_queue::submit_for_market(source, symbol, job);
}

/// [`newest`] for the candles before the ones held.
#[cfg(not(test))]
pub(in crate::workspace) fn older(
    source: DataSource,
    symbol: &str,
    job: impl FnOnce() + Send + 'static,
) {
    crate::service::work_queue::submit_for_older(source, symbol, job);
}

/// Opens the stream of `base` candles for `symbols` of `listing`; `None` when its venue has none
/// of that length.
pub(in crate::workspace) fn stream(
    listing: Listing,
    symbols: Vec<VenueSymbol>,
    base: Timeframe,
    notify: Notify,
) -> Option<LiveFeed> {
    let stream = crate::service::for_source(listing.source).candle_stream()?;
    let stream = opened(stream, listing, &symbols, base)?;
    LiveFeed::connect(stream, listing, symbols, base, notify)
}

#[cfg(not(test))]
fn opened(
    stream: &'static dyn CandleStream,
    _: Listing,
    _: &[VenueSymbol],
    _: Timeframe,
) -> Option<&'static dyn CandleStream> {
    Some(stream)
}

#[cfg(test)]
use unanswered::opened;
#[cfg(test)]
pub(in crate::workspace) use unanswered::{newest, older};

#[cfg(test)]
mod unanswered {
    use super::*;
    use std::cell::RefCell;

    type Job = Box<dyn FnOnce() + Send>;

    thread_local! {
        /// What this test asked for. Kept, since dropping a request is an answer too: the chart
        /// would take it for a worker that ended.
        static ASKED: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    }

    pub(in crate::workspace) fn newest(
        _: DataSource,
        _: &str,
        job: impl FnOnce() + Send + 'static,
    ) {
        ASKED.with_borrow_mut(|asked| asked.push(Box::new(job)));
    }

    pub(in crate::workspace) fn older(
        source: DataSource,
        symbol: &str,
        job: impl FnOnce() + Send + 'static,
    ) {
        newest(source, symbol, job);
    }

    /// A stand-in that opens no socket, for a stream the venue has.
    pub(super) fn opened(
        stream: &'static dyn CandleStream,
        listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<&'static dyn CandleStream> {
        stream.open(listing, symbols, base)?;
        Some(crate::service::live::idle_stream())
    }

    pub(super) fn count() -> usize {
        ASKED.with_borrow(Vec::len)
    }
}

#[cfg(test)]
mod tests {
    use super::unanswered::count;
    use crate::workspace::test_support::{candle, empty_workspace};
    use degenview_market_core::{DataSource, InstrumentId};
    use eframe::egui;

    /// Each of these reached the provider once, and its answer took the place of the candles a
    /// test had put on the chart.
    #[test]
    fn no_request_of_a_test_leaves_it() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        let asked = count();
        let chart = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        assert_eq!(count(), asked + 1, "the newest candles");

        workspace.charts[0].candles = (0..40).map(|day| candle(day * 86_400_000, 1.0)).collect();
        workspace.update_market_data(&ctx);
        assert_eq!(count(), asked + 2, "the older ones");

        workspace.add_overlay(
            chart,
            InstrumentId::new(DataSource::Binance, "ETHUSDT"),
            None,
        );
        workspace.update_market_data(&ctx);
        assert_eq!(count(), asked + 3, "a compared market's");
        assert!(workspace.charts[0].loading, "still on its way");
    }
}
