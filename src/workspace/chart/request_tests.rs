//! What a chart does with the answers to its requests: late, lost, or for something it no longer
//! shows. The helpers put a request out that the test answers, so nothing reaches a provider.

use super::*;
use crate::workspace::test_support::candle;
use std::sync::mpsc;

const HOUR_1: Timeframe = Timeframe::HOUR_1;

type Answers<T> = mpsc::Sender<Result<T, ProviderError>>;

impl Chart {
    /// Puts a request for the newest candles out. The test sends its answer; dropping the sender
    /// is a worker that ended without one.
    pub(in crate::workspace) fn put_request_out(&mut self) -> Answers<Fetched> {
        let (sender, receiver) = mpsc::channel();
        self.inbox = Some(receiver);
        self.loading = true;
        sender
    }

    /// Takes the request back: the candles a test puts on the chart are not replaced.
    pub(in crate::workspace) fn drop_request(&mut self) {
        self.inbox = None;
        self.loading = false;
    }

    /// The same for the page before the oldest candle, asked for what the chart shows now.
    pub(in crate::workspace) fn put_page_out(
        &mut self,
        timeframe: Timeframe,
    ) -> Answers<Vec<Kline>> {
        let (sender, receiver) = mpsc::channel();
        self.older.started();
        self.older_inbox = Some(OlderRequest {
            receiver,
            source: self.source,
            symbol: self.symbol.clone(),
            session: self.shown_session,
            timeframe,
            feed: self.source.feed_revision(&self.symbol),
        });
        sender
    }

    pub(in crate::workspace) fn awaits_page(&self) -> bool {
        self.older_inbox.is_some()
    }

    /// The page out was asked on a feed that is no longer the one served.
    pub(in crate::workspace) fn page_is_of_another_feed(&mut self) {
        self.older_inbox.as_mut().expect("asked").feed = u64::MAX;
    }

    pub(in crate::workspace) fn set_asked_at(&mut self, at: Instant) {
        self.last_fetch = at;
    }

    pub(in crate::workspace) fn set_asked_ms(&mut self, at_ms: i64) {
        self.fetch_began_ms = at_ms;
    }
}

fn answer(times: &[i64]) -> Fetched {
    Fetched {
        candles: times.iter().map(|time| candle(*time, 1.0)).collect(),
        bars: Vec::new(),
        series: Vec::new(),
        opening: None,
        borrowed: false,
        provided_ms: crate::clock::now_ms(),
    }
}

fn holding(times: &[i64]) -> Chart {
    let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
    chart.put_request_out().send(Ok(answer(times))).unwrap();
    chart.receive_fetch(HOUR_1);
    chart
}

fn times(chart: &Chart) -> Vec<i64> {
    chart.candles.iter().map(|bar| bar.open_time).collect()
}

#[test]
fn a_request_still_out_changes_nothing() {
    let mut chart = holding(&[10, 11]);
    let (_newest, _page) = (chart.put_request_out(), chart.put_page_out(HOUR_1));
    chart.receive_fetch(HOUR_1);
    chart.receive_older(HOUR_1);
    assert!(chart.is_loading() && chart.awaits_page());
    assert_eq!(times(&chart), [10, 11]);
}

#[test]
fn a_worker_that_ends_without_an_answer_is_an_interrupted_request() {
    let mut chart = holding(&[10, 11]);
    drop(chart.put_request_out());
    chart.receive_fetch(HOUR_1);
    assert!(!chart.is_loading());
    let interrupted = ProviderError::interrupted(DataSource::Binance);
    assert_eq!(chart.error, Some(interrupted));
    assert_eq!(times(&chart), [10, 11], "what was drawn stays");

    // The next answer clears it.
    chart.put_request_out().send(Ok(answer(&[11, 12]))).unwrap();
    chart.receive_fetch(HOUR_1);
    assert_eq!(chart.error, None);
    assert_eq!(times(&chart), [10, 11, 12]);
}

#[test]
fn a_page_whose_worker_ended_is_asked_again_later() {
    let mut chart = holding(&[10, 11]);
    drop(chart.put_page_out(HOUR_1));
    chart.receive_older(HOUR_1);
    assert!(!chart.awaits_page());
    assert!(chart.older.has_failed() && !chart.older.is_exhausted());
    assert_eq!(chart.error, None, "the candles held are not in doubt");
}

#[test]
fn an_answer_to_a_request_the_chart_has_left_reaches_nobody() {
    // Another market, timeframe or session forgets what the old one was asked.
    let mut chart = holding(&[10, 11]);
    let (newest, page) = (chart.put_request_out(), chart.put_page_out(HOUR_1));
    chart.forget_candles();
    assert!(newest.send(Ok(answer(&[12]))).is_err());
    assert!(page.send(Ok(vec![candle(9, 1.0)])).is_err());
    chart.receive_fetch(HOUR_1);
    chart.receive_older(HOUR_1);
    assert!(chart.candles.is_empty() && chart.error.is_none() && !chart.is_loading());

    // So does a newer request of the same market.
    let first = chart.put_request_out();
    let second = chart.put_request_out();
    assert!(first.send(Ok(answer(&[1]))).is_err());
    second.send(Ok(answer(&[2]))).unwrap();
    chart.receive_fetch(HOUR_1);
    assert_eq!(times(&chart), [2]);
}

#[test]
fn a_page_for_a_market_or_session_the_chart_no_longer_shows_is_dropped() {
    let changes: [fn(&mut Chart); 3] = [
        |chart| chart.symbol = "ETHUSDT".into(),
        |chart| chart.source = DataSource::Bybit,
        |chart| {
            chart.source = DataSource::Alpaca;
            chart.symbol = "AAPL".into();
        },
    ];
    for change in changes {
        let mut chart = holding(&[10, 11]);
        let page = chart.put_page_out(HOUR_1);
        change(&mut chart);
        page.send(Ok(vec![candle(9, 1.0)])).unwrap();
        chart.receive_older(HOUR_1);
        assert_eq!(times(&chart), [10, 11]);
        assert!(!chart.awaits_page());
        assert!(!chart.older.has_failed() && !chart.older.is_exhausted());
    }
    let mut chart = Chart::blank(1, "AAPL", DataSource::Alpaca);
    chart.candles = vec![candle(10, 1.0)];
    let page = chart.put_page_out(HOUR_1);
    chart.shown_session = SessionMode::Extended;
    page.send(Ok(vec![candle(9, 1.0)])).unwrap();
    chart.receive_older(HOUR_1);
    assert_eq!(times(&chart), [10]);
}

#[test]
fn a_provider_with_nothing_older_ends_the_paging() {
    for kind in [ErrorKind::NoData, ErrorKind::NoOlderData] {
        let mut chart = holding(&[10, 11]);
        let nothing = ProviderError::new(DataSource::Binance, kind);
        chart.put_page_out(HOUR_1).send(Err(nothing)).unwrap();
        chart.receive_older(HOUR_1);
        assert!(chart.older.is_exhausted() && !chart.older.has_failed());
    }
}
