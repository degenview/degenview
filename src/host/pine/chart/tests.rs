use super::*;
use crate::host::pine::security_cache::SeriesCache;
use crate::model::pine::script::{LocalScript, ScriptType};
use crate::service::work_queue::wait_until;
use std::time::Duration;

fn candle(open: f64, close: f64) -> Kline {
    Kline {
        open_time: 0,
        close_time: 59_999,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        volume: 1.0,
    }
}

fn hourly(count: usize) -> Vec<Kline> {
    (0..count)
        .map(|index| {
            let close = 100.0 + index as f64;
            Kline {
                open_time: index as i64 * 3_600_000,
                close_time: (index as i64 + 1) * 3_600_000 - 1,
                open: close - 1.0,
                high: close + 1.0,
                low: close - 2.0,
                close,
                volume: 10.0,
            }
        })
        .collect()
}

const PLAIN: &str = "//@version=6\nindicator(\"Plain\", overlay = true)\nplot(close)\n";

fn symbol() -> SymbolInfo {
    SymbolInfo {
        ticker: "TEST".into(),
        ticker_id: "BINANCE:TEST".into(),
        currency: "USD".into(),
        kind: "crypto".into(),
        ..SymbolInfo::default()
    }
}

fn frame<'a>(bars: &'a [Kline], symbol: &SymbolInfo) -> ChartFrame<'a> {
    ChartFrame {
        bars,
        market: None,
        series: Series {
            symbol: symbol.clone(),
            timeframe: None,
            construction: None,
            bar_seconds: None,
        },
        theme: ChartTheme::DARK,
        visible_range: None,
        replaying: false,
    }
}

fn frame_in<'a>(bars: &'a [Kline], symbol: &SymbolInfo, timeframe: Timeframe) -> ChartFrame<'a> {
    let mut chart = frame(bars, symbol);
    chart.series.timeframe = Some(timeframe);
    chart
}

/// Updates until the instance's output has drawn something, and returns it.
fn wait_for_plots(
    runs: &mut ChartRuns,
    chart: &ChartFrame<'_>,
    instances: &[PineInstance],
) -> Arc<VisualOutput> {
    let ctx = egui::Context::default();
    let mut drawn = None;
    wait_until("the script never drew", || {
        if let Some((output, ..)) = runs.update(&ctx, chart, instances).pop()
            && !output.plots.is_empty()
        {
            drawn = Some(output);
        }
        drawn.is_some()
    });
    drawn.expect("drawn")
}

/// Updates until the instance's run has a result.
fn wait(runs: &mut ChartRuns, chart: &ChartFrame<'_>, instances: &[PineInstance], id: u64) {
    let ctx = egui::Context::default();
    wait_until(&format!("instance {id} did not finish"), || {
        runs.update(&ctx, chart, instances);
        runs.status(id).is_some()
    });
}

#[test]
fn another_background_runs_again_only_a_script_that_reads_it() {
    let bars = hourly(5);
    let symbol = symbol();
    let reads = "//@version=6\nindicator(\"Reads\", overlay = true)\n\
                 plot(color.r(chart.bg_color))\n";
    let instances = [
        PineInstance::new(1, None, "Plain", PLAIN),
        PineInstance::new(2, None, "Reads", reads),
    ];
    let mut runs = ChartRuns::default();
    let mut chart = frame(&bars, &symbol);
    wait(&mut runs, &chart, &instances, 1);
    wait(&mut runs, &chart, &instances, 2);
    let epochs = |runs: &ChartRuns| [1, 2].map(|id| runs.runs[&id].epoch);
    let [plain, reading] = epochs(&runs);

    chart.theme.background = 0x2e34_40ff;
    let ctx = egui::Context::default();
    runs.update(&ctx, &chart, &instances);
    let [plain_now, reading_now] = epochs(&runs);
    assert_eq!(plain_now, plain, "a script that never asks is left alone");
    assert_ne!(reading_now, reading);
    wait_until("the new background never reached the script", || {
        runs.update(&ctx, &chart, &instances);
        runs.styled_for_tests(2)
            .and_then(|output| output.plots.first())
            .is_some_and(|plot| plot.values.contains(&Some(46.0)))
    });
}

#[test]
fn a_run_is_busy_only_once_it_is_slow() {
    let start = Instant::now();
    assert!(!is_slow(None, start + SHOWN_AFTER * 10));
    assert!(!is_slow(Some(start), start));
    assert!(!is_slow(
        Some(start),
        start + SHOWN_AFTER - Duration::from_millis(1)
    ));
    assert!(is_slow(Some(start), start + SHOWN_AFTER));
}

#[test]
fn pine_revision_changes_for_intrabar_values_viewports_and_close_transition() {
    let first = candle(10.0, 11.0);
    let mut updated = first.clone();
    updated.close = 12.0;
    let base = RunRevision::of(std::slice::from_ref(&first), Some((0, 0)), 0);
    assert_ne!(base, RunRevision::of(&[updated], Some((0, 0)), 0));
    assert_ne!(base, RunRevision::of(std::slice::from_ref(&first), None, 0));
    assert_ne!(base, RunRevision::of(&[first], Some((0, 0)), 60_000));
}

#[test]
fn the_same_bars_are_what_equal_fingerprints_say() {
    let bars = hourly(50);
    assert!(same_bars(&bars, &bars.clone()));
    let mut inner = bars.clone();
    inner[10].volume = 11.0;
    assert!(!same_bars(&bars, &inner));
    assert_ne!(candles_fingerprint(&bars), candles_fingerprint(&inner));
    assert!(!same_bars(&bars, &bars[1..]));
    // Bits, not numbers: a negative zero is another bar, as it is another fingerprint.
    let mut zero = bars.clone();
    zero[0].volume = 0.0;
    let mut negative = bars.clone();
    negative[0].volume = -0.0;
    assert!(!same_bars(&zero, &negative));
    let mut nan = bars.clone();
    nan[0].close = f64::NAN;
    assert!(same_bars(&nan, &nan.clone()));
}

#[test]
fn the_bars_are_copied_and_hashed_again_only_when_they_change() {
    let mut runs = ChartRuns::default();
    let bars = hourly(20);
    let first = Arc::clone(&runs.handed_bars(&bars).bars);
    let again = Arc::clone(&runs.handed_bars(&bars.clone()).bars);
    assert!(
        Arc::ptr_eq(&first, &again),
        "the same bars are handed again"
    );
    let mut inner = bars.clone();
    inner[3].high += 1.0;
    let handed = runs.handed_bars(&inner);
    assert!(!Arc::ptr_eq(&first, &handed.bars));
    assert_eq!(handed.fingerprint, candles_fingerprint(&inner));
}

#[test]
fn a_run_restarts_when_any_bar_changes_and_never_for_the_same_bars() {
    let ctx = egui::Context::default();
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let bars = hourly(30);
    wait(&mut runs, &frame(&bars, &symbol), &instances, 1);
    let requested = runs.generation_for_tests(1).unwrap();
    runs.update(&ctx, &frame(&bars.clone(), &symbol), &instances);
    assert_eq!(runs.generation_for_tests(1), Some(requested));
    // A change behind the newest bar is a change of data too, as it was with every bar hashed.
    let mut inner = bars.clone();
    inner[5].close += 0.5;
    runs.update(&ctx, &frame(&inner, &symbol), &instances);
    assert_eq!(runs.generation_for_tests(1), Some(requested + 1));
}

#[test]
fn a_chart_with_no_visible_script_keeps_no_runs_and_no_bars() {
    let ctx = egui::Context::default();
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let mut instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let bars = hourly(10);
    runs.update(&ctx, &frame(&bars, &symbol), &instances);
    assert!(runs.handed.is_some() && runs.generation_for_tests(1).is_some());
    instances[0].visible = false;
    assert!(
        runs.update(&ctx, &frame(&bars, &symbol), &instances)
            .is_empty()
    );
    assert!(runs.handed.is_none() && runs.generation_for_tests(1).is_none());
    assert!(!runs.busy(1, Instant::now()));
}

#[test]
fn a_restart_is_a_new_epoch_and_keeps_the_last_valid_output_up() {
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let bars = hourly(30);
    let mut instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    wait(&mut runs, &frame(&bars, &symbol), &instances, 1);
    let epoch = runs.logs(1).unwrap().epoch;
    assert!(runs.has_valid_output(1));
    instances[0].source =
        "//@version=6\nindicator(\"Broken\", overlay = true)\nplot(close / na_function())\n".into();
    let ctx = egui::Context::default();
    let shown = runs.update(&ctx, &frame(&bars, &symbol), &instances);
    assert_eq!(
        shown.len(),
        1,
        "the old output stays while the new run goes"
    );
    assert!(runs.logs(1).unwrap().epoch > epoch);
}

#[test]
fn cleared_messages_stay_cleared_on_other_bars_until_the_script_changes() {
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let logging =
        "//@version=6\nindicator(\"Logs\", overlay = true)\nlog.info(\"bar\")\nplot(close)\n";
    let mut instances = vec![PineInstance::new(1, None, "Logs", logging)];
    let bars = hourly(30);
    wait(
        &mut runs,
        &frame_in(&bars, &symbol, Timeframe::HOUR_1),
        &instances,
        1,
    );
    assert_eq!(runs.logs(1).unwrap().history.len(), 30);
    runs.clear_logs(1);

    // Another timeframe runs the script again over the same stretch: nothing comes back, and a
    // bar after the cleared stretch is written.
    let bars = hourly(31);
    wait(
        &mut runs,
        &frame_in(&bars, &symbol, Timeframe::DAY_1),
        &instances,
        1,
    );
    let logs = runs.logs(1).unwrap().history;
    assert_eq!(logs.len(), 1);
    assert!(logs.cleared);
    assert!(
        logs.buffer()
            .iter()
            .all(|event| event.bar_time_ms == bars[30].open_time)
    );

    // A replay writes the bars it shows again, cleared live or not.
    let mut replay = frame_in(&bars[..10], &symbol, Timeframe::DAY_1);
    replay.replaying = true;
    wait_for_logs(&mut runs, &replay, &instances, 10);
    // Cleared there, they stay cleared there, and the next bar replayed is written.
    runs.clear_logs(1);
    let mut replay = frame_in(&bars[..11], &symbol, Timeframe::DAY_1);
    replay.replaying = true;
    wait_for_logs(&mut runs, &replay, &instances, 1);
    // Back on the live chart, what was cleared there is still cleared.
    let live = frame_in(&bars, &symbol, Timeframe::DAY_1);
    wait_for_logs(&mut runs, &live, &instances, 1);

    // What is cleared only during a replay ends with it.
    let mut instances_replayed = vec![PineInstance::new(2, None, "Logs", logging)];
    let mut replay = frame_in(&bars[..10], &symbol, Timeframe::DAY_1);
    replay.replaying = true;
    wait(&mut runs, &replay, &instances_replayed, 2);
    runs.clear_logs(2);
    runs.update(&egui::Context::default(), &live, &instances_replayed);
    assert!(!runs.logs(2).unwrap().history.cleared);
    instances_replayed.clear();

    // An edited script writes all of its messages.
    instances[0].source = logging.replace("\"bar\"", "\"edited\"").into();
    wait_for_logs(&mut runs, &live, &instances, 31);
}

/// Updates until the first instance's run holds `count` messages.
fn wait_for_logs(
    runs: &mut ChartRuns,
    chart: &ChartFrame<'_>,
    instances: &[PineInstance],
    count: usize,
) {
    let ctx = egui::Context::default();
    wait_until(&format!("the script never held {count} messages"), || {
        runs.update(&ctx, chart, instances);
        runs.logs(1).unwrap().history.len() == count
    });
}

#[test]
fn output_of_another_timeframe_is_never_shown_over_the_new_bars() {
    let ctx = egui::Context::default();
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let hours = hourly(30);
    let drawn = wait_for_plots(
        &mut runs,
        &frame_in(&hours, &symbol, Timeframe::HOUR_1),
        &instances,
    );
    assert_eq!(drawn.bar_count, 30);
    assert!(runs.has_valid_output(1));

    // The next frame is the new timeframe's first: what the hourly run drew is not of these bars.
    let days = hourly(8);
    let in_days = frame_in(&days, &symbol, Timeframe::DAY_1);
    let shown = runs.update(&ctx, &in_days, &instances);
    assert_eq!(shown.len(), 1, "the script keeps its place on the chart");
    assert!(shown[0].0.plots.is_empty() && shown[0].0.bar_count == 0);
    assert!(shown[0].0.overlay, "and where it draws");
    assert!(!runs.has_valid_output(1));
    assert!(
        runs.status(1).is_none() && runs.output(1).is_none(),
        "what stands in for the output is not a result"
    );
    assert_eq!(
        runs.style_rows(1).map(|rows| rows.len()),
        Some(1),
        "what the script lets one restyle does not depend on the bars"
    );

    let redrawn = wait_for_plots(&mut runs, &in_days, &instances);
    assert_eq!(redrawn.bar_count, 8);
    assert_eq!(
        runs.status(1).map(|status| status.output.bar_count),
        Some(8)
    );
}

#[test]
fn a_status_is_only_given_for_the_script_inputs_and_bars_it_was_computed_from() {
    let symbol = symbol();
    let bars = hourly(30);
    let mut runs = ChartRuns::default();
    let instance = PineInstance::new(1, None, "Plain", PLAIN);
    let hours = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    wait_for_plots(&mut runs, &hours, std::slice::from_ref(&instance));
    assert!(runs.status_of(&instance, &hours.series).is_some());

    // The chart or the instance changed and no frame has drawn it since.
    let days = frame_in(&bars, &symbol, Timeframe::DAY_1);
    assert!(runs.status_of(&instance, &days.series).is_none());
    let edited = PineInstance::new(1, None, "Plain", &format!("{PLAIN}\n"));
    assert!(runs.status_of(&edited, &hours.series).is_none());
    let mut reconfigured = instance.clone();
    reconfigured
        .inputs
        .insert("len".into(), StoredInput::Int(2));
    assert!(runs.status_of(&reconfigured, &hours.series).is_none());

    // The first frame of the new inputs: the chart keeps what the old run drew, which answers
    // nothing about them.
    let ctx = egui::Context::default();
    runs.update(&ctx, &hours, std::slice::from_ref(&reconfigured));
    assert!(runs.status(1).is_some(), "still drawn");
    assert!(runs.status_of(&reconfigured, &hours.series).is_none());
    let now = std::time::Instant::now();
    assert!(
        runs.outgoing(1, &hours.series, now).is_some(),
        "may stay up, as old"
    );
    assert!(
        runs.outgoing(1, &days.series, now).is_none(),
        "never another timeframe's"
    );
    wait_for_plots(&mut runs, &hours, std::slice::from_ref(&reconfigured));
    crate::service::work_queue::wait_until("the new inputs never ran", || {
        runs.update(&ctx, &hours, std::slice::from_ref(&reconfigured));
        runs.status_of(&reconfigured, &hours.series).is_some()
    });
}

#[test]
fn output_of_another_market_or_chart_type_is_never_shown_either() {
    let ctx = egui::Context::default();
    let bars = hourly(30);
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let first = symbol();
    wait_for_plots(
        &mut runs,
        &frame_in(&bars, &first, Timeframe::HOUR_1),
        &instances,
    );
    let other_market = SymbolInfo {
        ticker_id: "OKX:TEST".into(),
        ..symbol()
    };
    let shown = runs.update(
        &ctx,
        &frame_in(&bars, &other_market, Timeframe::HOUR_1),
        &instances,
    );
    assert!(shown[0].0.plots.is_empty());

    wait_for_plots(
        &mut runs,
        &frame_in(&bars, &other_market, Timeframe::HOUR_1),
        &instances,
    );
    let heikin_ashi = SymbolInfo {
        chart: crate::model::ChartKind::HeikinAshi,
        ..other_market
    };
    let shown = runs.update(
        &ctx,
        &frame_in(&bars, &heikin_ashi, Timeframe::HOUR_1),
        &instances,
    );
    assert!(shown[0].0.plots.is_empty());
}

#[test]
fn the_same_series_keeps_its_output_through_new_bars() {
    let ctx = egui::Context::default();
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let bars = hourly(30);
    wait_for_plots(
        &mut runs,
        &frame_in(&bars, &symbol, Timeframe::HOUR_1),
        &instances,
    );
    // A live tick or an older page changes the bars, not what they are: no flash.
    let more = hourly(31);
    let shown = runs.update(
        &ctx,
        &frame_in(&more, &symbol, Timeframe::HOUR_1),
        &instances,
    );
    assert_eq!(shown[0].0.bar_count, 31);
    assert_eq!(
        plotted(&shown[0].0),
        (0..30).collect::<Vec<_>>(),
        "the new bar has nothing on it until the script runs"
    );
    assert!(runs.has_valid_output(1));
}

#[test]
fn the_pane_stays_through_switches_no_run_has_answered_yet() {
    let ctx = egui::Context::default();
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let bars = hourly(30);
    wait_for_plots(
        &mut runs,
        &frame_in(&bars, &symbol, Timeframe::HOUR_1),
        &instances,
    );
    // Both switches land before the worker of the first could have been polled again.
    for timeframe in [Timeframe::HOUR_4, Timeframe::DAY_1] {
        let shown = runs.update(&ctx, &frame_in(&bars, &symbol, timeframe), &instances);
        assert_eq!(shown.len(), 1, "the script keeps its place on the chart");
        assert!(shown[0].0.plots.is_empty() && shown[0].0.overlay);
    }
}

#[test]
fn output_of_another_construction_is_never_shown_either() {
    let ctx = egui::Context::default();
    let symbol = symbol();
    let bars = hourly(30);
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let broken_into = |lines| {
        let mut chart = frame_in(&bars, &symbol, Timeframe::HOUR_1);
        chart.series.construction = Some(Construction::LineBreak { lines });
        chart
    };
    wait_for_plots(&mut runs, &broken_into(3), &instances);
    let shown = runs.update(&ctx, &broken_into(5), &instances);
    assert!(shown[0].0.plots.is_empty());
}

#[test]
fn stored_output_is_only_handed_out_for_the_series_it_was_drawn_on() {
    let symbol = symbol();
    let bars = hourly(30);
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let hours = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    wait_for_plots(&mut runs, &hours, &instances);
    assert!(
        !runs.last_outputs(&instances, &hours.series, &bars)[0]
            .0
            .plots
            .is_empty()
    );

    // A snapshot of a chart that changed timeframe and was not drawn since.
    let days = frame_in(&bars, &symbol, Timeframe::DAY_1);
    let stored = runs.last_outputs(&instances, &days.series, &bars);
    assert_eq!(stored.len(), 1);
    assert!(stored[0].0.plots.is_empty() && stored[0].0.overlay);
}

/// Fails on the sixth bar, after drawing a label on the third.
const HALTS: &str = "//@version=6\nindicator(\"Halts\", overlay = true)\n\
    if bar_index == 2\n    label.new(bar_index, high, \"here\")\n\
    if bar_index == 5\n    runtime.error(\"stop\")\n\
    plot(close)\n";

/// What the chart draws of the instance, once its run has answered.
fn drawn_after_run(
    runs: &mut ChartRuns,
    chart: &ChartFrame<'_>,
    instances: &[PineInstance],
) -> Arc<VisualOutput> {
    wait(runs, chart, instances, 1);
    runs.update(&egui::Context::default(), chart, instances)
        .pop()
        .expect("the script keeps its place on the chart")
        .0
}

/// The chart bars a plot has a value on.
fn plotted(output: &VisualOutput) -> Vec<usize> {
    output.plots[0]
        .values
        .iter()
        .enumerate()
        .filter_map(|(bar, value)| value.map(|_| bar))
        .collect()
}

#[test]
fn what_a_stopped_run_drew_stays_on_the_bars_it_ran_over() {
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Halts", HALTS)];
    let bars = hourly(30);
    let chart = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    let drawn = drawn_after_run(&mut runs, &chart, &instances);

    assert_eq!(runs.status(1).unwrap().output.bar_count, 5, "five bars ran");
    assert_eq!(drawn.bar_count, 30, "laid on all the chart's bars");
    assert_eq!(plotted(&drawn), [0, 1, 2, 3, 4]);
    assert_eq!(drawn.labels[0].x, 2);
    assert_eq!(
        runs.last_outputs(&instances, &chart.series, &bars)[0].0,
        drawn,
        "and so in a snapshot"
    );
}

#[test]
fn output_follows_its_bars_while_the_next_run_is_pending() {
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let bars = hourly(40);
    let recent = &bars[10..39];
    wait_for_plots(
        &mut runs,
        &frame_in(recent, &symbol, Timeframe::HOUR_1),
        &instances,
    );
    // Older history is paged in and a new bar opens before the script has run again. The run's
    // output is still the 29 bars it saw, now in the middle of the chart's.
    let stored = runs.last_outputs(
        &instances,
        &frame_in(&bars, &symbol, Timeframe::HOUR_1).series,
        &bars,
    );
    assert_eq!(stored[0].0.bar_count, 40);
    assert_eq!(plotted(&stored[0].0), (10..39).collect::<Vec<_>>());

    // The oldest bars leave the chart: what was drawn on them goes with them.
    let trimmed = runs.last_outputs(
        &instances,
        &frame_in(&bars[20..], &symbol, Timeframe::HOUR_1).series,
        &bars[20..],
    );
    assert_eq!(plotted(&trimmed[0].0), (0..19).collect::<Vec<_>>());
}

#[test]
fn output_stays_on_its_candles_when_others_appear_among_them() {
    let symbol = symbol();
    let mut runs = ChartRuns::default();
    let instances = vec![PineInstance::new(1, None, "Plain", PLAIN)];
    let bars = hourly(20);
    let gapped: Vec<Kline> = bars[..8].iter().chain(&bars[12..]).cloned().collect();
    let chart = frame_in(&gapped, &symbol, Timeframe::HOUR_1);
    wait_for_plots(&mut runs, &chart, &instances);

    // The gap is filled before the script has run again.
    let filled = runs.last_outputs(&instances, &chart.series, &bars);
    let expected: Vec<usize> = (0..8).chain(12..20).collect();
    assert_eq!(plotted(&filled[0].0), expected);

    // Every candle replaced by others: nothing of the output is of these.
    let other: Vec<Kline> = bars
        .iter()
        .map(|bar| Kline {
            open_time: bar.open_time + 1,
            ..bar.clone()
        })
        .collect();
    let replaced = runs.last_outputs(&instances, &chart.series, &other);
    assert!(replaced[0].0.plots.is_empty());
}

#[test]
fn a_run_releases_its_series_when_its_script_or_chart_goes() {
    let cache = SeriesCache::default();
    let ctx = egui::Context::default();
    let bars = hourly(20);
    let chart = frame(&bars, &symbol());
    let instances = [PineInstance::new(1, None, "Plain", PLAIN)];
    let mut runs = ChartRuns::default();
    let seed = |runs: &ChartRuns| {
        let held = runs.held_series_for_tests(1).expect("a run");
        cache.seed(&held, "OKX:ETH-USDT");
    };

    runs.update(&ctx, &chart, &instances);
    seed(&runs);
    assert_eq!(cache.live(), 1);
    runs.remove(1);
    // A worker still busy keeps the series until it is done.
    wait_until("the removed script kept its series", || cache.live() == 0);

    runs.update(&ctx, &chart, &instances);
    seed(&runs);
    drop(runs);
    wait_until("the removed chart kept its series", || cache.live() == 0);
}

#[test]
fn a_restarted_run_keeps_the_series_until_it_has_run() {
    let cache = SeriesCache::default();
    let ctx = egui::Context::default();
    let bars = hourly(20);
    let instances = [PineInstance::new(1, None, "Plain", PLAIN)];
    let mut runs = ChartRuns::default();
    runs.update(&ctx, &frame(&bars, &symbol()), &instances);
    cache.seed(
        &runs.held_series_for_tests(1).expect("a run"),
        "OKX:ETH-USDT",
    );

    // Another timeframe: a new run, which this script asks nothing for. Started without bars
    // to run over, since its worker releases the series as soon as it has run.
    let chart = frame_in(&bars, &symbol(), Timeframe::HOUR_1);
    runs.start(&ctx, &chart, &instances[0]);
    assert_eq!(cache.live(), 1, "not released before the new run has run");
    wait_until("the replaced run's series was never released", || {
        runs.update(&ctx, &chart, &instances);
        cache.live() == 0
    });
}

#[test]
fn a_saved_library_runs_its_importers_again() {
    let bars = hourly(5);
    let symbol = symbol();
    let publish = |value: u32| {
        LibraryRegistry::publish(&[LocalScript {
            id: "chart-run-lib".into(),
            name: "ChartRunLib".into(),
            script_type: ScriptType::Library,
            source: format!(
                "//@version=6\nlibrary(\"ChartRunLib\")\nexport value() =>\n    {value}\n"
            ),
            latest_revision_id: None,
            created_at_ms: 0,
            modified_at_ms: 0,
            is_favorite: false,
            compile_record: None,
        }]);
    };
    publish(1);
    let importer = "//@version=6\nindicator(\"Imports\")\n\
                    import me/ChartRunLib/1 as lib\nplot(lib.value())\n";
    let instances = [PineInstance::new(1, None, "Imports", importer)];
    let mut runs = ChartRuns::default();
    let chart = frame(&bars, &symbol);
    wait(&mut runs, &chart, &instances, 1);
    let epoch = runs.runs[&1].epoch;

    publish(2);
    runs.update(&egui::Context::default(), &chart, &instances);
    assert!(runs.runs[&1].epoch > epoch);
}

const STRATEGY: &str = "//@version=6\nstrategy(\"S\", overlay = true)\nif bar_index % 5 == 0\n    strategy.entry(\"L\", strategy.long)\nif bar_index % 5 == 3\n    strategy.close(\"L\")\nplot(close)\n";

#[test]
fn a_status_is_given_neither_for_other_properties_nor_before_its_run_answers() {
    use crate::model::pine::strategy_properties::SettingOverrides;
    let symbol = symbol();
    let bars = hourly(30);
    let mut runs = ChartRuns::default();
    let instance = PineInstance::new(1, None, "S", STRATEGY);
    let hours = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    wait(&mut runs, &hours, std::slice::from_ref(&instance), 1);
    assert!(runs.status_of(&instance, &hours.series).is_some());

    let mut richer = instance.clone();
    richer.properties.overrides = SettingOverrides {
        initial_capital: Some(1_000_000.0),
        ..SettingOverrides::default()
    };
    assert!(runs.status_of(&richer, &hours.series).is_none());
    // The run of the new properties starts with the old one's output to draw, which is no
    // report of it.
    runs.update(
        &egui::Context::default(),
        &hours,
        std::slice::from_ref(&richer),
    );
    assert!(runs.status_of(&richer, &hours.series).is_none());
    wait_until("the new properties never ran", || {
        runs.update(
            &egui::Context::default(),
            &hours,
            std::slice::from_ref(&richer),
        );
        runs.status_of(&richer, &hours.series).is_some()
    });
    let capital = |runs: &ChartRuns, instance: &PineInstance| {
        let output = runs
            .status_of(instance, &hours.series)
            .expect("computed")
            .output;
        output
            .strategy
            .as_ref()
            .expect("a strategy")
            .settings
            .initial_capital
    };
    assert_eq!(capital(&runs, &richer), 1_000_000.0);
}

#[test]
fn a_magnifier_is_fetched_once_before_the_run_and_named_in_its_report() {
    use crate::model::pine::strategy_properties::BarMagnifier;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let symbol = symbol();
    let bars = hourly(30);
    let fetched = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&fetched);
    // Each shorter candle trades its whole hour, so it can stand for the hour's path.
    let hours_held = bars.clone();
    let fetch: RangeFetch = Arc::new(move |_, _, lower: Timeframe, from, to, _| {
        counter.fetch_add(1, Ordering::SeqCst);
        let step = lower.nominal_ms();
        Ok(hours_held
            .iter()
            .flat_map(|hour| {
                (hour.open_time..=hour.close_time)
                    .step_by(step as usize)
                    .map(move |open_time| Kline {
                        open_time,
                        close_time: open_time + step - 1,
                        ..hour.clone()
                    })
            })
            .filter(|candle| candle.open_time >= from && candle.open_time < to)
            .collect())
    });
    let mut runs = ChartRuns::default();
    runs.set_magnifier_fetch(fetch);
    let mut instance = PineInstance::new(1, None, "S", STRATEGY);
    instance.properties.magnifier = BarMagnifier {
        enabled: true,
        timeframe: Some(Timeframe::MINUTE_15),
    };
    let mut hours = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    hours.market = Some((DataSource::Binance, "BTCUSDT"));
    wait(&mut runs, &hours, std::slice::from_ref(&instance), 1);
    assert_eq!(
        magnified(&runs, &instance, &hours.series),
        Some(MagnifierNote::Used {
            timeframe: Timeframe::MINUTE_15,
            bars: 30,
            capped: false,
            partial: false,
        })
    );
    assert_eq!(fetched.load(Ordering::SeqCst), 1);

    // A second strategy on the chart fills along the same candles, fetched once.
    let mut second = instance.clone();
    second.id = 2;
    let both = [instance.clone(), second.clone()];
    wait(&mut runs, &hours, &both, 2);
    wait_until("the second strategy never ran", || {
        runs.update(&egui::Context::default(), &hours, &both);
        magnified(&runs, &second, &hours.series).is_some()
    });
    assert_eq!(
        magnified(&runs, &second, &hours.series),
        magnified(&runs, &instance, &hours.series)
    );
    assert_eq!(fetched.load(Ordering::SeqCst), 1);

    // Other inputs run again along the candles already in.
    let mut edited = instance.clone();
    edited.inputs.insert("unused".into(), StoredInput::Int(2));
    wait_until("the edited instance never ran", || {
        runs.update(
            &egui::Context::default(),
            &hours,
            std::slice::from_ref(&edited),
        );
        runs.status_of(&edited, &hours.series).is_some()
    });
    assert!(magnified(&runs, &edited, &hours.series).is_some());
    assert_eq!(fetched.load(Ordering::SeqCst), 1);

    // A chart with no market to ask runs without, and says so.
    let mut off_market = edited.clone();
    off_market.properties.magnifier.timeframe = None;
    let plain = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    wait_until("the run without a market never ran", || {
        runs.update(
            &egui::Context::default(),
            &plain,
            std::slice::from_ref(&off_market),
        );
        runs.status_of(&off_market, &plain.series).is_some()
    });
    assert_eq!(
        magnified(&runs, &off_market, &plain.series),
        Some(MagnifierNote::Unavailable(Unavailable::Source))
    );

    // On a chart the chosen timeframe does not refine, it runs without, never on another.
    let mut quarters = frame_in(&bars, &symbol, Timeframe::MINUTE_15);
    quarters.market = Some((DataSource::Binance, "BTCUSDT"));
    wait_until("the run on 15m never ran", || {
        runs.update(
            &egui::Context::default(),
            &quarters,
            std::slice::from_ref(&edited),
        );
        runs.status_of(&edited, &quarters.series).is_some()
    });
    assert_eq!(
        magnified(&runs, &edited, &quarters.series),
        Some(MagnifierNote::Mismatch {
            timeframe: Timeframe::MINUTE_15
        })
    );
    assert_eq!(fetched.load(Ordering::SeqCst), 1);
}

/// What the report of `instance`'s current run says of its bar magnifier.
fn magnified(runs: &ChartRuns, instance: &PineInstance, series: &Series) -> Option<MagnifierNote> {
    runs.status_of(instance, series)?.magnifier
}

/// The `lower` candles of `hours` that open in `from..to`, each trading its whole hour so it
/// can stand for the hour's path.
fn inside(hours: &[Kline], lower: Timeframe, from: i64, to: i64) -> Vec<Kline> {
    let step = lower.nominal_ms();
    hours
        .iter()
        .flat_map(|hour| {
            (hour.open_time..=hour.close_time)
                .step_by(step as usize)
                .map(move |open_time| Kline {
                    open_time,
                    close_time: open_time + step - 1,
                    ..hour.clone()
                })
        })
        .filter(|candle| candle.open_time >= from && candle.open_time < to)
        .collect()
}

#[test]
fn a_magnifier_fetched_again_for_one_run_neither_holds_up_nor_relabels_another() {
    use crate::model::pine::strategy_properties::BarMagnifier;
    use std::sync::atomic::{AtomicBool, Ordering};
    let symbol = symbol();
    let bars = hourly(30);
    let failing = Arc::new(AtomicBool::new(true));
    let held = Arc::new(AtomicBool::new(false));
    let (fail, hold) = (Arc::clone(&failing), Arc::clone(&held));
    let hours_held = bars.clone();
    let fetch: RangeFetch = Arc::new(move |source, _, lower: Timeframe, from, to, _| {
        while hold.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if fail.load(Ordering::SeqCst) {
            return Err(degenview_market::error::ProviderError::new(
                source,
                degenview_market::error::ErrorKind::Refused(None),
            ));
        }
        Ok(inside(&hours_held, lower, from, to))
    });
    let mut runs = ChartRuns::default();
    runs.set_magnifier_fetch(fetch);
    let mut first = PineInstance::new(1, None, "S", STRATEGY);
    first.properties.magnifier = BarMagnifier {
        enabled: true,
        timeframe: Some(Timeframe::MINUTE_15),
    };
    let mut second = first.clone();
    second.id = 2;
    let mut hours = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    hours.market = Some((DataSource::Binance, "ETHUSDT"));
    let ctx = egui::Context::default();
    let not_loaded = Some(MagnifierNote::NotLoaded {
        timeframe: Timeframe::MINUTE_15,
    });
    let both = [first.clone(), second.clone()];
    wait_until("the strategies never ran without the candles", || {
        runs.update(&ctx, &hours, &both);
        magnified(&runs, &first, &hours.series).is_some()
            && magnified(&runs, &second, &hours.series).is_some()
    });
    assert_eq!(magnified(&runs, &first, &hours.series), not_loaded);

    // Long enough later, the second strategy's inputs change: its new run asks again, and the
    // fetch is held while it is on its way.
    for (_, slot) in &mut runs.magnifiers {
        if let Slot::Done(_, at) = slot {
            *at = Instant::now() - MAGNIFIER_RETRY - Duration::from_secs(1);
        }
    }
    failing.store(false, Ordering::SeqCst);
    held.store(true, Ordering::SeqCst);
    let mut edited = second.clone();
    edited.inputs.insert("unused".into(), StoredInput::Int(2));
    let both = [first.clone(), edited.clone()];
    for _ in 0..20 {
        runs.update(&ctx, &hours, &both);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        runs.magnifiers
            .iter()
            .any(|(_, slot)| matches!(slot, Slot::Loading(_))),
        "the edited run asks again"
    );
    assert!(
        runs.runs[&1].busy_since.is_none(),
        "the run that started already does not wait for it"
    );
    assert!(runs.status_of(&edited, &hours.series).is_none());

    held.store(false, Ordering::SeqCst);
    wait_until("the edited strategy never ran along the candles", || {
        runs.update(&ctx, &hours, &both);
        runs.status_of(&edited, &hours.series).is_some()
    });
    assert!(matches!(
        magnified(&runs, &edited, &hours.series),
        Some(MagnifierNote::Used { .. })
    ));
    assert_eq!(
        magnified(&runs, &first, &hours.series),
        not_loaded,
        "the first strategy's run started without them, and says so"
    );
}

#[test]
fn bars_that_come_later_are_magnified_for_the_next_run_and_only_they_are_fetched() {
    use crate::model::pine::strategy_properties::BarMagnifier;
    let symbol = symbol();
    let grown = hourly(32);
    let bars = grown[..30].to_vec();
    let starts = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&starts);
    let hours_held = grown.clone();
    let fetch: RangeFetch = Arc::new(move |_, _, lower: Timeframe, from, to, _| {
        seen.lock().expect("starts").push(from);
        Ok(inside(&hours_held, lower, from, to))
    });
    let mut runs = ChartRuns::default();
    runs.set_magnifier_fetch(fetch);
    let mut instance = PineInstance::new(1, None, "S", STRATEGY);
    instance.properties.magnifier = BarMagnifier {
        enabled: true,
        timeframe: Some(Timeframe::MINUTE_15),
    };
    let mut hours = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    hours.market = Some((DataSource::Binance, "SOLUSDT"));
    wait(&mut runs, &hours, std::slice::from_ref(&instance), 1);
    let covered = |runs: &ChartRuns, instance: &PineInstance, series: &Series| match magnified(
        runs, instance, series,
    ) {
        Some(MagnifierNote::Used { bars, .. }) => bars,
        other => panic!("not magnified: {other:?}"),
    };
    assert_eq!(covered(&runs, &instance, &hours.series), 30);
    assert_eq!(starts.lock().expect("starts").len(), 1);

    // Two more bars come in: the run going on keeps the candles it started along.
    let mut later = frame_in(&grown, &symbol, Timeframe::HOUR_1);
    later.market = hours.market;
    for _ in 0..5 {
        runs.update(
            &egui::Context::default(),
            &later,
            std::slice::from_ref(&instance),
        );
    }
    assert_eq!(starts.lock().expect("starts").len(), 1);

    // The next run (other inputs) is magnified over them, fetched alone.
    let mut edited = instance.clone();
    edited.inputs.insert("unused".into(), StoredInput::Int(2));
    wait_until("the edited instance never ran", || {
        runs.update(
            &egui::Context::default(),
            &later,
            std::slice::from_ref(&edited),
        );
        runs.status_of(&edited, &later.series).is_some()
    });
    assert_eq!(covered(&runs, &edited, &later.series), 32);
    let starts = starts.lock().expect("starts");
    assert_eq!(starts.len(), 2, "one request for the newer bars");
    assert!(
        starts[1] >= 29 * 3_600_000,
        "from the bar the candles reached into"
    );
}

#[test]
fn slippage_set_as_a_property_moves_the_chart_runs_fills_against_the_strategy() {
    use crate::model::pine::strategy_properties::SettingOverrides;
    let symbol = symbol();
    let bars = hourly(30);
    let hours = frame_in(&bars, &symbol, Timeframe::HOUR_1);
    let entries = |instance: &PineInstance| {
        let mut runs = ChartRuns::default();
        wait(
            &mut runs,
            &hours,
            std::slice::from_ref(instance),
            instance.id,
        );
        let output = runs
            .status_of(instance, &hours.series)
            .expect("computed")
            .output;
        let report = output.strategy.as_ref().expect("a strategy");
        assert!(!report.trades.is_empty(), "the strategy trades");
        report
            .trades
            .iter()
            .map(|trade| trade.entry_price)
            .collect::<Vec<f64>>()
    };
    let plain = PineInstance::new(1, None, "S", STRATEGY);
    let mut slipped = plain.clone();
    slipped.properties.overrides = SettingOverrides {
        slippage_ticks: Some(50),
        ..SettingOverrides::default()
    };
    let (before, after) = (entries(&plain), entries(&slipped));
    assert_eq!(before.len(), after.len());
    for (clean, worse) in before.iter().zip(&after) {
        assert!(
            worse > clean,
            "a long entry fills higher: {clean} then {worse}"
        );
    }
}
