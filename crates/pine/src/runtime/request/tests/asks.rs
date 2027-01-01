//! When the provider is asked, and for which span.

use super::*;

/// Answers only when told how far the chart reaches, as a provider that fetches intrabars does.
struct SpanOnlyProvider {
    seen: std::sync::Arc<std::sync::Mutex<Vec<ChartSpan>>>,
}

impl SecurityDataProvider for SpanOnlyProvider {
    fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
        None
    }

    fn candles_over(&self, _key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
        self.seen.lock().unwrap().push(chart);
        Some(vec![bar(60_000, 1.0), bar(75_000, 2.0)])
    }
}

#[test]
fn the_provider_is_told_the_span_of_the_chart() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nplot(array.sum(request.security_lower_tf(syminfo.tickerid, \"15S\", close)))",
        Limits::default(),
        &NoLibraries,
    );
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(SpanOnlyProvider { seen: seen.clone() })),
        None,
    );
    // Minute bars that close when a minute ends: a bar's intrabars are the ones inside it.
    let minute = |open_time: i64, close: f64| Kline {
        close_time: open_time + 59_999,
        ..bar(open_time, close)
    };
    let chart = [minute(0, 10.0), minute(60_000, 11.0)];
    assert!(session.load_history(&chart, None, None).is_ok());
    let output = session.output();
    assert_eq!(output.plots[0].values, [Some(0.0), Some(3.0)]);
    // From the first bar's open to the end of the last (60 s spacing), asked once per run.
    assert_eq!(
        *seen.lock().unwrap(),
        [ChartSpan {
            start_ms: 0,
            end_ms: 120_000,
            spacing_ms: 60_000
        }]
    );
}

/// Serves the candles that open in `[start, end)` of the chart's span, as a provider with a time
/// range endpoint does (`service::fetch_candles` with `Span::Between`).
struct RangeProvider {
    candles: Vec<Kline>,
}

impl SecurityDataProvider for RangeProvider {
    fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
        None
    }

    fn candles_over(&self, _key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
        Some(
            self.candles
                .iter()
                .filter(|candle| {
                    candle.open_time >= chart.start_ms && candle.open_time < chart.end_ms
                })
                .cloned()
                .collect(),
        )
    }
}

/// One daily candle per day from `first_day` for `days` days.
fn daily_range(first_day: i64, days: i64) -> RangeProvider {
    RangeProvider {
        candles: (0..days)
            .map(|day| bar(first_day + day * 86_400_000, day as f64))
            .collect(),
    }
}

/// Counts how often it is asked, and serves whatever candles it holds now.
struct CountingProvider {
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    candles: std::sync::Arc<std::sync::Mutex<Vec<Kline>>>,
}

impl SecurityDataProvider for CountingProvider {
    fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
        None
    }

    fn candles_over(&self, _key: &SecurityKey, _chart: ChartSpan) -> Option<Vec<Kline>> {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(self.candles.lock().unwrap().clone())
    }
}

#[test]
fn a_reloaded_history_asks_the_provider_again() {
    // One session lives as long as the script sits on the chart: a live bar's finer candles are
    // not the ones the first load saw.
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let candles = std::sync::Arc::new(std::sync::Mutex::new(vec![
        bar(60_000, 1.0),
        bar(75_000, 2.0),
    ]));
    let provider = CountingProvider {
        asked: asked.clone(),
        candles: candles.clone(),
    };
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nplot(array.sum(request.security_lower_tf(syminfo.tickerid, \"15S\", close)))",
        Limits::default(),
        &NoLibraries,
    );
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(provider)),
        None,
    );
    let chart = [bar(0, 10.0), bar(60_000, 11.0)];
    session.load_history(&chart, None, None).expect("runs");
    assert_eq!(session.output().plots[0].values.last(), Some(&Some(3.0)));
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
    candles.lock().unwrap().push(bar(90_000, 4.0));
    session.load_history(&chart, None, None).expect("runs");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(session.output().plots[0].values.last(), Some(&Some(7.0)));
}

#[test]
fn a_monthly_chart_asks_the_provider_for_its_last_months_last_day() {
    // September and October 2026 on a monthly chart whose length is Pine's 30 days: "October 1 +
    // 30 days" ends the range on October 31 at 00:00, exclusive, and the provider never sends the
    // 31st. The bar closes on November 1 (TradingView probe R5).
    let days_per_bar =
        "plot(array.size(request.security_lower_tf(syminfo.tickerid, \"D\", close)))";
    let sep = month_start(2026, 9);
    let plots = loaded(
        days_per_bar,
        daily_range(sep, 92),
        &monthly_chart(2026, 9, 2),
        2_592_000.0,
        None,
    );
    assert_eq!(plots[0], [Some(30.0), Some(31.0)]);
}

#[test]
fn a_live_monthly_bar_asks_the_provider_for_the_whole_month() {
    // The live bar's range ends where its month does (November 1 + 30 days is November 30, a day
    // short): a provider that already holds the month's days sends all of them.
    let days_per_bar =
        "plot(array.size(request.security_lower_tf(syminfo.tickerid, \"D\", close)))";
    let live = Kline {
        open_time: month_start(2026, 11),
        close_time: month_start(2026, 12),
        ..bar(0, 10.0)
    };
    let plots = loaded(
        days_per_bar,
        daily_range(month_start(2026, 9), 92 + 30),
        &monthly_chart(2026, 9, 2),
        2_592_000.0,
        Some((live, month_start(2026, 11) + 10 * 86_400_000)),
    );
    assert_eq!(plots[0], [Some(30.0), Some(31.0), Some(30.0)]);
}
