use super::*;
use crate::model::ChartType;
use crate::pine_studio::workspace::PreviewInput;
use crate::store::Store;
use crate::ui::render_tests::Screen;
use degenview_pine::syntax::token::DiagnosticSeverity;
use degenview_pine::syntax::token::{Diagnostic, DiagnosticCategory, SourcePosition, SourceRange};
use eframe::egui;
use std::cell::RefCell;
use std::sync::{Arc, Mutex};

fn state() -> PreviewState {
    let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    PreviewState::load(&shared)
}

fn input(source: &str, errors: bool) -> PreviewInput {
    PreviewInput {
        name: "Demo".into(),
        script_type: ScriptType::Indicator,
        source: source.into(),
        problems: Vec::new(),
        diagnostics: if errors {
            vec![Diagnostic {
                code: "PINE1".into(),
                severity: DiagnosticSeverity::Error,
                category: DiagnosticCategory::Syntax,
                message: "bad".into(),
                range: SourceRange::new(SourcePosition::new(1, 1, 0), SourcePosition::new(1, 2, 1)),
            }]
        } else {
            Vec::new()
        },
        compile_pending: false,
    }
}

#[test]
fn an_edit_waits_for_its_compile_before_it_applies() {
    let mut preview = state();
    preview.script_changed("s1");
    let good = input("//@version=6\nindicator(\"x\")\nplot(close)\n", false);
    preview.source_changed(&good);
    preview.maybe_apply(&good);

    let mut edited = input("//@version=6\nindicator(\"x\")\nplot(open)\n", false);
    edited.compile_pending = true;
    preview.source_changed(&edited);
    preview.changed_at = Some(Instant::now() - APPLY_DELAY - Duration::from_millis(5));
    preview.maybe_apply(&edited);
    assert_eq!(
        preview.applied_source.as_deref(),
        Some(good.source.as_str()),
        "the diagnostics still describe the old text"
    );
    assert!(preview.changed_at.is_some(), "the apply is kept for later");

    edited.compile_pending = false;
    preview.maybe_apply(&edited);
    assert_eq!(
        preview.applied_source.as_deref(),
        Some(edited.source.as_str())
    );
}

#[test]
fn a_new_market_or_timeframe_starts_on_autoscale_and_keeps_the_saved_zoom() {
    let mut preview = state();
    preview.card.set_visible_candles(80);
    preview.card.set_y_zoom(2.0);
    let stock = PreviewMarket {
        ticker: "AAPL".into(),
        source: DataSource::Alpaca,
    };

    // A range placed by dragging the old market's chart is in the old market's prices.
    preview.card.place_prices_for_test(90_000.0, 100_000.0);
    preview.select_market(stock.clone());
    assert!(preview.card.prices_are_autoscaled());
    assert_eq!(preview.card.visible_candles(), 80);
    assert_eq!(preview.card.y_zoom(), 2.0);

    preview.card.place_prices_for_test(240.0, 260.0);
    preview.select_timeframe(Timeframe::WEEK_1);
    assert!(preview.card.prices_are_autoscaled());

    // Choosing what is already shown leaves a placed range alone.
    preview.card.place_prices_for_test(240.0, 260.0);
    preview.select_market(stock);
    preview.select_timeframe(Timeframe::WEEK_1);
    assert!(!preview.card.prices_are_autoscaled());
}

#[test]
fn defaults_and_support() {
    let preview = state();
    assert_eq!(preview.market, PreviewMarket::default_market());
    assert_eq!(preview.timeframe, Timeframe::DAY_1);
}

/// A spread is a market like any other: the preview takes it, and has it again next time.
#[test]
fn a_formula_of_markets_is_kept_as_the_preview_market() {
    let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    for source in [DataSource::Formula, DataSource::Vci, DataSource::Oanda] {
        let market = PreviewMarket {
            ticker: "BINANCE:BTCUSDT-COINBASE:BTC-USD".into(),
            source,
        };
        PreviewState::load(&shared).select_market(market.clone());
        assert_eq!(PreviewState::load(&shared).market, market, "{source:?}");
    }
}

#[test]
fn the_first_source_applies_at_once_then_edits_wait_for_a_pause() {
    let mut preview = state();
    preview.script_changed("s1");
    let good = input("//@version=6\nindicator(\"x\")\nplot(close)\n", false);
    preview.source_changed(&good);
    preview.maybe_apply(&good);
    assert_eq!(
        preview.applied_source.as_deref(),
        Some(good.source.as_str())
    );

    let edited = input("//@version=6\nindicator(\"x\")\nplot(open)\n", false);
    preview.source_changed(&edited);
    preview.maybe_apply(&edited);
    assert_eq!(
        preview.applied_source.as_deref(),
        Some(good.source.as_str()),
        "a keystroke ago: still the old source"
    );
    preview.changed_at = Some(Instant::now() - APPLY_DELAY - Duration::from_millis(5));
    preview.maybe_apply(&edited);
    assert_eq!(
        preview.applied_source.as_deref(),
        Some(edited.source.as_str())
    );
}

#[test]
fn the_status_bar_is_busy_exactly_while_it_reads_evaluating() {
    let mut preview = state();
    assert!(!preview.is_busy(), "nothing applied is not busy");
    preview.script_changed("s1");
    let good = input("plot(close)", false);
    preview.source_changed(&good);
    preview.maybe_apply(&good);
    preview.loading = true;
    preview.candles.clear();
    assert_eq!(preview.status_text(), "Evaluating…");
    assert!(preview.is_busy());
    preview.loading = false;
    assert!(!preview.is_busy());
    assert_ne!(preview.status_text(), "Evaluating…");
    // A failure takes the place of the indicator, as on the chart's chip.
    preview.loading = true;
    preview.compile_failed = true;
    assert!(!preview.is_busy());
}

#[test]
fn broken_source_keeps_the_last_output_and_goes_stale() {
    let mut preview = state();
    preview.script_changed("s1");
    let good = input("plot(close)", false);
    preview.source_changed(&good);
    preview.maybe_apply(&good);
    let broken = input("plot(", true);
    preview.source_changed(&broken);
    preview.changed_at = Some(Instant::now() - APPLY_DELAY - Duration::from_millis(5));
    preview.maybe_apply(&broken);
    assert!(preview.stale && preview.compile_failed);
    assert_eq!(preview.applied_source.as_deref(), Some("plot(close)"));
    assert_eq!(
        preview.status_text(),
        "Compile failed — last valid output remains active"
    );
    // Back to working text clears the banner.
    let fixed = input("plot(open)", false);
    preview.source_changed(&fixed);
    preview.changed_at = Some(Instant::now() - APPLY_DELAY - Duration::from_millis(5));
    preview.maybe_apply(&fixed);
    assert!(!preview.stale && !preview.compile_failed);
}

#[test]
fn a_fetch_on_its_way_is_dropped_with_the_market_or_timeframe_it_was_for() {
    let mut preview = state();
    let in_flight = || Some(crate::service::work_queue::start(None, || Ok(Vec::new())));
    preview.inbox = in_flight();
    preview.loading = true;
    preview.select_timeframe(Timeframe::WEEK_1);
    assert!(preview.inbox.is_none() && !preview.loading);
    assert!(
        preview.want_fetch(),
        "the new timeframe is asked for at once"
    );

    preview.inbox = in_flight();
    preview.select_market(PreviewMarket {
        ticker: "AAPL".into(),
        source: DataSource::Alpaca,
    });
    assert!(preview.inbox.is_none());
    assert!(preview.want_fetch());
}

#[test]
fn a_series_of_values_is_previewed_as_a_line_without_a_volume() {
    use degenview_data_core::{DataKind, SymbolCode, SymbolDefinition};
    let code = SymbolCode::parse("PREVIEW_VALUES").unwrap();
    crate::service::custom::add_for_test(SymbolDefinition::new(code, "test", DataKind::Ticks));
    let mut preview = state();
    let ctx = egui::Context::default();
    preview.select_market(PreviewMarket {
        ticker: "PREVIEW_VALUES".to_owned(),
        source: DataSource::Custom,
    });
    preview.fetch(&ctx);
    assert!(!preview.card.has_volume(DataSource::Custom));
    assert_eq!(
        preview.card.effective_chart_type(DataSource::Custom),
        ChartType::Line
    );

    // The next market is drawn as it was before.
    preview.select_market(PreviewMarket::default_market());
    preview.fetch(&ctx);
    assert!(preview.card.has_volume(DataSource::Binance));
    assert_eq!(
        preview.card.effective_chart_type(DataSource::Binance),
        ChartType::Candles
    );
}

/// `count` daily candles, the last one opening at day `last`.
fn days(last: i64, count: i64) -> Vec<Kline> {
    (last - count + 1..=last)
        .map(|day| Kline {
            open_time: day * 86_400_000,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
            close_time: (day + 1) * 86_400_000,
        })
        .collect()
}

/// A preview set to a range that pages in history.
fn long_state() -> PreviewState {
    let mut preview = state();
    preview.select_range(BacktestRange::Medium);
    preview
}

#[test]
fn the_default_range_is_the_newest_500_as_fetched() {
    let mut preview = state();
    assert_eq!(preview.range(), BacktestRange::Recent);
    preview.take_newest(days(10_000, 500));
    assert_eq!(
        preview.next_page(Instant::now()),
        None,
        "nothing is paged in"
    );

    preview.take_newest(days(10_001, 500));
    assert_eq!(
        preview.candles.len(),
        500,
        "the window moves with the market"
    );
    assert_eq!(preview.candles[0].open_time, 9_502 * 86_400_000);
}

/// Answers the next page with up to `most` candles of a source that has them back to day
/// `oldest`, and says how many were asked for.
fn answer_page(preview: &mut PreviewState, oldest: i64, most: usize) -> Option<usize> {
    let (end, count) = preview.next_page(Instant::now())?;
    let before = end / 86_400_000;
    let held = (before - oldest).max(0).min(count.min(most) as i64);
    preview.take_page(Ok(days(before - 1, held)));
    Some(count)
}

/// Answers pages until none is wanted, and says how many there were.
fn load_history(preview: &mut PreviewState, oldest: i64, most: usize) -> usize {
    std::iter::from_fn(|| answer_page(preview, oldest, most)).count()
}

fn interrupted() -> ProviderError {
    ProviderError::interrupted(DataSource::Binance)
}

#[test]
fn a_refresh_keeps_the_older_candles_paged_in() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    load_history(&mut preview, 8_000, 1_000);
    assert_eq!(preview.candles.len(), 2_001);

    preview.take_newest(days(10_001, 500));
    assert_eq!(preview.candles.len(), 2_002, "one new bar, none lost");
}

#[test]
fn a_stretch_is_asked_a_page_at_a_time_and_lands_whole() {
    let mut preview = long_state();
    assert_eq!(
        preview.next_page(Instant::now()),
        None,
        "nothing to go behind"
    );
    preview.take_newest(days(10_000, 500));

    for count in [1_000, 1_000, 1_000, 1_000] {
        assert_eq!(answer_page(&mut preview, 0, 1_000), Some(count));
        assert_eq!(
            preview.candles.len(),
            500,
            "the script is not run for each page"
        );
    }
    assert_eq!(answer_page(&mut preview, 0, 1_000), Some(500));
    assert_eq!(preview.candles.len(), 5_000);
    assert_eq!(preview.next_page(Instant::now()), None, "5,000 are held");

    preview.select_range(BacktestRange::Long);
    let pages = load_history(&mut preview, -20_000, 1_000);
    assert_eq!(pages, 15, "the rest, in stretches");
    assert_eq!(preview.candles.len(), 20_000);
}

#[test]
fn a_source_with_few_bars_a_request_shows_them_every_ten() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    for _ in 0..9 {
        answer_page(&mut preview, 0, 32);
    }
    assert_eq!(preview.candles.len(), 500);
    answer_page(&mut preview, 0, 32);
    assert_eq!(preview.candles.len(), 820);
}

#[test]
fn the_source_ending_or_failing_keeps_what_was_collected() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    load_history(&mut preview, 8_300, 1_000);
    assert_eq!(preview.candles.len(), 1_701);
    assert_eq!(preview.next_page(Instant::now()), None, "no more history");

    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    answer_page(&mut preview, 0, 1_000);
    preview.next_page(Instant::now());
    preview.take_page(Err(interrupted()));
    assert_eq!(preview.candles.len(), 1_500);

    preview.next_page(Instant::now());
    preview.take_page(Err(interrupted()));
    assert_eq!(
        preview.next_page(Instant::now()),
        None,
        "a failure is waited out"
    );
}

#[test]
fn a_new_candle_adds_to_a_full_range_until_it_is_a_page_over() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    load_history(&mut preview, 0, 1_000);

    preview.take_newest(days(10_001, 500));
    assert_eq!(preview.candles.len(), 5_001, "the run goes on");
    preview.take_newest(days(11_000, 1_000));
    assert_eq!(preview.candles.len(), 6_000);
    preview.take_newest(days(11_001, 500));
    assert_eq!(preview.candles.len(), 5_000, "cut back to the range");
}

#[test]
fn a_shorter_range_drops_the_pages_on_their_way() {
    let mut preview = state();
    preview.select_range(BacktestRange::Long);
    preview.take_newest(days(10_000, 4_900));
    answer_page(&mut preview, 0, 1_000);
    preview.next_page(Instant::now());

    preview.select_range(BacktestRange::Medium);
    preview.take_page(Ok(days(5_100, 5_000)));
    assert_eq!(preview.candles.len(), 4_900, "an answer nobody waits for");
    assert_eq!(answer_page(&mut preview, 0, 1_000), Some(100));
    assert_eq!(preview.candles.len(), 5_000);
}

#[test]
fn older_candles_never_take_the_series_past_the_range() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 4_900));
    preview.next_page(Instant::now());
    preview.take_newest(days(10_050, 500));
    preview.take_page(Ok(days(5_100, 100)));
    assert_eq!(preview.candles.len(), 5_000);
}

#[test]
fn a_shorter_range_keeps_the_newest_bars_and_is_remembered() {
    let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let mut preview = PreviewState::load(&shared);
    preview.select_range(BacktestRange::Long);
    preview.take_newest(days(10_000, 7_000));

    preview.select_range(BacktestRange::Medium);
    assert_eq!(preview.candles.len(), 5_000);
    assert_eq!(preview.candles[4_999].open_time, 10_000 * 86_400_000);

    preview.select_range(BacktestRange::Maximum);
    assert_eq!(PreviewState::load(&shared).range(), BacktestRange::Maximum);
}

#[test]
fn another_timeframe_forgets_the_end_of_the_old_ones_history() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    load_history(&mut preview, 9_501, 1_000);
    assert_eq!(preview.next_page(Instant::now()), None);
    preview.select_timeframe(Timeframe::WEEK_1);
    preview.take_newest(days(10_000, 500));
    assert!(preview.next_page(Instant::now()).is_some());
}

/// Draws the preview until its script has run over the candles held.
fn run_script(preview: &mut PreviewState, screen: &mut Screen, input: &PreviewInput) {
    let cmds = RefCell::new(Vec::new());
    let wanted = preview.candles.len();
    crate::service::work_queue::wait_until("the strategy did not run", || {
        screen.run(Vec::new(), |ui| chart::chart(ui, preview, input, &cmds));
        preview
            .visual()
            .and_then(|output| output.strategy.as_ref())
            .is_some()
            && preview
                .card
                .pine_computed()
                .is_some_and(|(_, bars)| bars.len() == wanted)
    });
}

#[test]
fn the_pointer_on_the_chart_leaves_a_crosshair_for_the_next_frame() {
    let mut preview = state();
    let mut screen = Screen::new(egui::vec2(800.0, 600.0));
    let indicator = input("//@version=6\nindicator(\"x\")\nplot(close)\n", false);
    preview.take_newest(days(10_000, 200));
    let cmds = RefCell::new(Vec::new());
    let draw = |preview: &mut PreviewState, screen: &mut Screen, events: Vec<egui::Event>| {
        screen.run(events, |ui| chart::chart(ui, preview, &indicator, &cmds));
    };
    for _ in 0..3 {
        let over = egui::Event::PointerMoved(egui::pos2(400.0, 300.0));
        draw(&mut preview, &mut screen, vec![over]);
    }
    let crosshair = preview.crosshair.expect("a crosshair under the pointer");
    assert!(!crosshair.frozen);
    assert!(
        crosshair.time.is_some(),
        "the bar under it, for the time tag"
    );
    draw(&mut preview, &mut screen, vec![egui::Event::PointerGone]);
    draw(&mut preview, &mut screen, Vec::new());
    assert!(preview.crosshair.is_none());
}

const STRATEGY: &str = "//@version=6\nstrategy(\"s\")\nplot(close)\n";

#[test]
fn the_report_covers_the_bars_of_the_run_it_shows() {
    let mut preview = state();
    let mut screen = Screen::new(egui::vec2(800.0, 600.0));
    let strategy = input(STRATEGY, false);
    preview.script_changed("s1");
    preview.take_newest(days(10_000, 300));
    run_script(&mut preview, &mut screen, &strategy);
    assert_eq!(preview.coverage().map(|c| c.bars), Some(300));

    preview.take_newest(days(10_000, 600));
    let coverage = preview.coverage().expect("the old run is still shown");
    assert_eq!(coverage.bars, 300, "the figures are of 300 bars");
    assert_eq!(coverage.from_ms, 9_701 * 86_400_000);

    run_script(&mut preview, &mut screen, &strategy);
    assert_eq!(preview.coverage().map(|c| c.bars), Some(600));
}

#[test]
fn an_indicator_has_no_coverage_and_its_bars_are_still_days() {
    let mut preview = state();
    let mut screen = Screen::new(egui::vec2(800.0, 600.0));
    preview.script_changed("s1");
    preview.take_newest(days(10_000, 300));
    let indicator = input("//@version=6\nindicator(\"i\")\nplot(close)\n", false);
    let cmds = RefCell::new(Vec::new());
    crate::service::work_queue::wait_until("the indicator did not run", || {
        screen.run(Vec::new(), |ui| {
            chart::chart(ui, &mut preview, &indicator, &cmds)
        });
        preview.visual().is_some()
    });
    assert!(preview.coverage().is_none());
    assert!(preview.daily_grid().is_some());
}

#[test]
fn a_script_that_stopped_covers_only_the_bars_it_got_through() {
    let mut preview = state();
    let mut screen = Screen::new(egui::vec2(800.0, 600.0));
    let failing = input(
        "//@version=6\nstrategy(\"s\")\nif bar_index == 100\n    runtime.error(\"no\")\n",
        false,
    );
    preview.script_changed("s1");
    preview.take_newest(days(10_000, 300));
    run_script(&mut preview, &mut screen, &failing);
    let coverage = preview.coverage().expect("what ran is shown");
    assert_eq!(coverage.bars, 100);
    assert_eq!(coverage.to_ms, 9_800 * 86_400_000);
}

#[test]
fn a_rewritten_series_of_your_own_replaces_the_history_a_long_range_kept() {
    use crate::service::custom::changes;
    use degenview_data_core::SymbolCode;
    let code = SymbolCode::parse("PREVIEW_REWRITTEN").unwrap();
    let mut preview = long_state();
    preview.select_market(PreviewMarket {
        ticker: code.as_str().to_owned(),
        source: DataSource::Custom,
    });
    preview.note_restated();
    preview.take_newest(days(10_000, 500));

    // One that only grew keeps the older bars.
    changes::note_for_test(&code, false);
    preview.note_restated();
    preview.take_newest(days(10_001, 500));
    assert_eq!(preview.candles.len(), 501);

    // A history rewritten without them does not.
    changes::note_for_test(&code, true);
    preview.note_restated();
    preview.take_newest(days(10_001, 300));
    assert_eq!(preview.candles.len(), 300);
}

#[test]
fn the_preview_chart_follows_the_look_new_charts_get() {
    use crate::model::chart::template::BUILT_INS;
    let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let mut preview = PreviewState::load(&shared);
    let canvas = |preview: &PreviewState| preview.card.appearance().canvas;

    // The app's look until a template is chosen.
    preview.follow_default_look();
    assert_eq!(
        canvas(&preview),
        crate::model::ChartAppearance::default().canvas
    );
    let own_type = preview.card.appearance().style.chart_type;

    // A change of the choice restyles it, and keeps the preview's own chart type.
    shared
        .lock()
        .unwrap()
        .set_default_chart_template(Some(BUILT_INS[3].id))
        .unwrap();
    preview.follow_default_look();
    assert_eq!(canvas(&preview), BUILT_INS[3].appearance().canvas);
    assert_eq!(preview.card.appearance().style.chart_type, own_type);

    // And back to it when the choice is taken away.
    shared
        .lock()
        .unwrap()
        .set_default_chart_template(None)
        .unwrap();
    preview.follow_default_look();
    assert_eq!(
        canvas(&preview),
        crate::model::ChartAppearance::default().canvas
    );
}

#[test]
fn the_scripts_legend_row_hides_it_and_sets_its_inputs() {
    use crate::ui::chart::indicator_action::Action;
    let mut preview = state();
    let mut screen = Screen::new(egui::vec2(800.0, 600.0));
    let source = "//@version=6\nindicator(\"Offset\", overlay = true)\nn = input.int(1, \"n\")\nplot(close + n)\n";
    let script = input(source, false);
    preview.script_changed("s1");
    preview.take_newest(days(10_000, 200));
    let cmds = RefCell::new(Vec::new());
    let shown = |preview: &PreviewState| preview.card.pine_instances()[0].visible;
    for _ in 0..3 {
        screen.run(Vec::new(), |ui| {
            chart::chart(ui, &mut preview, &script, &cmds)
        });
    }
    assert!(!preview.card.legend_rects().is_empty(), "the script's row");

    preview.legend_action(Action::ToggleVisible(crate::model::IndicatorKey::Script(0)));
    assert!(!shown(&preview));
    preview.legend_action(Action::ToggleVisible(crate::model::IndicatorKey::Script(0)));
    assert!(shown(&preview));

    // The row's name opens the settings on a double click, the header's the market picker on one.
    let mut click = |preview: &mut PreviewState, word: &str, times: usize| {
        let mut draw = |preview: &mut PreviewState, events| {
            screen.run(events, |ui| chart::chart(ui, preview, &script, &cmds))
        };
        let output = draw(preview, Vec::new());
        let at = Screen::rect_of(&output, word).expect(word).center();
        draw(preview, vec![egui::Event::PointerMoved(at)]);
        for _ in 0..times {
            for pressed in [true, false] {
                let event = egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                draw(preview, vec![event]);
            }
        }
    };
    click(&mut preview, "Offset", 2);
    assert!(preview.settings.is_some());
    preview.settings = None;
    click(&mut preview, "BTCUSDT", 1);
    assert!(preview.picking_market());
    let edited = InputValues::from([("n".to_owned(), InputValue::Int(5))]);
    preview.apply_settings(Some(edited.clone()), None);
    assert_eq!(preview.input_values, edited, "what the Inputs tab shows");
    assert_eq!(preview.card.pine_instances()[0].input_values(), edited);
    preview.script_changed("s2");
    assert!(preview.settings.is_none());
}

/// The values line and the legend name the bar the crosshair was on while the pointer is on the
/// legend, as a workspace's chart does, instead of jumping to the last one.
#[test]
fn the_crosshair_is_held_while_the_pointer_is_on_the_legend() {
    let mut preview = state();
    let mut screen = Screen::new(egui::vec2(800.0, 600.0));
    let script = input(
        "//@version=6\nindicator(\"Avg\", overlay = true)\nplot(close)\n",
        false,
    );
    preview.script_changed("s1");
    preview.take_newest(days(10_000, 200));
    let cmds = RefCell::new(Vec::new());
    let mut to = |preview: &mut PreviewState, at| {
        let mut events = vec![egui::Event::PointerMoved(at)];
        for _ in 0..3 {
            screen.run(std::mem::take(&mut events), |ui| {
                chart::chart(ui, preview, &script, &cmds)
            });
        }
        preview.crosshair
    };
    to(&mut preview, egui::pos2(300.0, 300.0));
    let hovered = to(&mut preview, egui::pos2(300.0, 300.0)).expect("on the plot");
    let row = preview.card.legend_rects()[0].center();
    let held = to(&mut preview, row).expect("held on the legend");
    assert!(held.frozen);
    assert_eq!(held.x_fraction, hovered.x_fraction);
    // The market title in the header, which is drawn over the plot too.
    let icon = preview.card.header_control_rects()[0].center();
    to(&mut preview, egui::pos2(300.0, 300.0));
    let held = to(&mut preview, icon).expect("held on the header");
    assert!(held.frozen);
}

/// What the banners over the chart write, each text with the colour it is written in and the fill
/// it is written on.
fn banner_inks(
    screen: &mut Screen,
    banner: impl Fn(&mut egui::Ui, egui::Rect),
) -> Vec<(egui::Color32, egui::Color32)> {
    let output = screen.run(Vec::new(), |ui| {
        crate::ui::theme::sync(ui.ctx());
        banner(ui, ui.max_rect());
    });
    let mut fill = None;
    let mut inks = Vec::new();
    for clipped in &output.shapes {
        match &clipped.shape {
            egui::Shape::Rect(rect) if rect.fill != egui::Color32::TRANSPARENT => {
                fill = Some(rect.fill);
            }
            egui::Shape::Text(text) => {
                let own = text.galley.job.sections[0].format.color;
                inks.push((own, fill.expect("a banner has a fill")));
            }
            _ => {}
        }
    }
    inks
}

#[test]
fn the_banners_can_be_read_in_either_appearance() {
    use crate::model::editor_theme::{Rgba, contrast::contrast_ratio};
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let rgba = |color: egui::Color32| {
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        Rgba::new(r, g, b, a)
    };
    let stale = |ui: &mut egui::Ui, area: egui::Rect| {
        chart::stale_banner(ui, area, area.top());
    };
    let failed = |ui: &mut egui::Ui, area: egui::Rect| {
        chart::error_banner(ui, area, "Network error");
    };
    for appearance in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
        let mut screen = Screen::new(egui::vec2(800.0, 100.0));
        screen.ctx.set_theme(appearance);
        for (inks, texts) in [
            (banner_inks(&mut screen, stale), 1),
            (banner_inks(&mut screen, failed), 2),
        ] {
            assert_eq!(inks.len(), texts);
            for (ink, fill) in inks {
                let contrast = contrast_ratio(rgba(ink), rgba(fill));
                assert!(
                    contrast >= 3.0,
                    "{appearance:?}: {ink:?} on {fill:?}: {contrast}"
                );
            }
        }
    }
}

#[test]
fn candles_of_another_feed_start_the_previews_history_over() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    load_history(&mut preview, 0, 1_000);
    assert_eq!(preview.candles.len(), 5_000);
    preview.candles_feed = Some(u64::MAX);
    assert_eq!(
        preview.next_page(Instant::now()),
        None,
        "nothing older is asked before the candles are replaced"
    );
    preview.take_newest(days(10_000, 500));
    assert_eq!(preview.candles.len(), 500);
}

#[test]
fn a_page_of_another_feed_is_not_put_before_the_previews_candles() {
    let mut preview = long_state();
    preview.take_newest(days(10_000, 500));
    preview.next_page(Instant::now());
    preview.backfill.as_mut().expect("asked").feed = u64::MAX;
    preview.take_page(Ok(days(9_500, 5_000)));
    assert_eq!(preview.candles.len(), 500);
    assert!(preview.backfill.is_none());
}
