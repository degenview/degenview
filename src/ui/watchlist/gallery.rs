//! The watchlist sidebar as pictures, in both themes: the default columns with the month's chart,
//! a wider list with every price column, the chart off, compact rows and loading charts. Run by
//! hand: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib watchlist::gallery -- --ignored`.

use crate::model::watchlist::layout::Flags;
use crate::model::watchlist::quote::{Freshness, WatchlistQuote};
use crate::model::watchlist::{
    Watchlist, WatchlistChartRange, WatchlistColumn, WatchlistFlag, WatchlistInstrument,
    WatchlistSymbolDisplay,
};
use crate::ui::render_tests::Screen;
use crate::ui::theme;
use crate::ui::watchlist::sidebar::{self, WatchlistSidebarInput, WatchlistSidebarState};
use crate::ui::watchlist::style;
use degenview_market_core::DataSource;
use degenview_market_core::InstrumentId;
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
use degenview_market_core::market::trend::Trend;
use eframe::egui::{self, Vec2};
use std::collections::HashMap;

/// Symbol, name as a search hit gives it, price, day's change, volume, and the month's drift.
const MARKETS: [(DataSource, &str, &str, f64, f64, f64, f32); 8] = [
    (
        DataSource::Binance,
        "BTCUSDT",
        "BTCUSDT",
        67_099.99,
        -1_214.01,
        9_012.0,
        -0.08,
    ),
    (
        DataSource::Binance,
        "ETHUSDT",
        "ETHUSDT",
        1_898.22,
        -31.66,
        119_900.0,
        -0.12,
    ),
    (
        DataSource::Binance,
        "SOLUSDT",
        "SOLUSDT",
        75.26,
        -2.93,
        1_600_000.0,
        -0.2,
    ),
    (
        DataSource::Binance,
        "DOGEUSDT",
        "DOGEUSDT",
        0.06261,
        -0.00193,
        230_110_000.0,
        -0.1,
    ),
    (
        DataSource::Alpaca,
        "NVDA — NVIDIA Corporation",
        "NVDA",
        161.03,
        -7.0,
        17_240_000.0,
        -0.06,
    ),
    (
        DataSource::Alpaca,
        "AAPL — Apple Inc.",
        "AAPL",
        355.33,
        0.06,
        1_310_000.0,
        0.05,
    ),
    (
        DataSource::Alpaca,
        "TSLA — Tesla, Inc.",
        "TSLA",
        387.16,
        -12.34,
        1_710_000.0,
        0.04,
    ),
    (
        DataSource::Binance,
        "BNBUSDT",
        "BNBUSDT",
        614.74,
        -15.57,
        63_800.0,
        -0.05,
    ),
];

const DEFAULT_COLUMNS: [WatchlistColumn; 2] =
    [WatchlistColumn::Last, WatchlistColumn::ChangePercent];
const PRICE_COLUMNS: [WatchlistColumn; 3] = [
    WatchlistColumn::Last,
    WatchlistColumn::ChangePercent,
    WatchlistColumn::Volume,
];

/// A month of closes that wanders around a drift, the same for a market every run.
fn month(seed: usize, drift: f32) -> Vec<f32> {
    let mut level = 100.0_f32;
    (0..30)
        .map(|day| {
            let wobble = (((day * 7 + seed * 13) % 11) as f32 - 5.0) * 0.6;
            level += drift * 100.0 / 30.0 + wobble;
            level
        })
        .collect()
}

fn quote(last: f64, change: f64, volume: f64) -> WatchlistQuote {
    WatchlistQuote {
        last: Some(last),
        change: Some(change),
        change_percent: Some(change / (last - change) * 100.0),
        volume: Some(volume),
        freshness: Freshness::Live,
        ..Default::default()
    }
}

/// The stocks trading outside regular hours, one in each session, so each mark is pictured.
fn extended(symbol: &str, last: f64, change: f64) -> Option<ExtendedQuote> {
    let session = match symbol {
        "NVDA" => ExtendedSession::Pre,
        "AAPL" => ExtendedSession::Post,
        "TSLA" => ExtendedSession::Overnight,
        _ => return None,
    };
    Some(ExtendedQuote {
        session,
        price: last * 1.004,
        timestamp_ms: 0,
        regular_close: last,
        previous_close: Some(last - change),
        regular_close_ms: 0,
    })
}

struct Case {
    name: &'static str,
    columns: &'static [WatchlistColumn],
    shows_chart: bool,
    shows_description: bool,
    symbol_display: WatchlistSymbolDisplay,
    /// Extra width over the list's minimum.
    extra: f32,
    /// Trends known: false shows every chart still loading.
    loaded: bool,
    heatmap: bool,
}

#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_sidebar() {
    let _restore = theme::RestoreDefaultTheme;
    let cases = [
        Case {
            name: "default",
            columns: &DEFAULT_COLUMNS,
            shows_chart: true,
            shows_description: true,
            symbol_display: WatchlistSymbolDisplay::CompanyName,
            extra: 0.0,
            loaded: true,
            heatmap: false,
        },
        Case {
            name: "ticker-only",
            columns: &DEFAULT_COLUMNS,
            shows_chart: true,
            shows_description: true,
            symbol_display: WatchlistSymbolDisplay::Ticker,
            extra: 0.0,
            loaded: true,
            heatmap: false,
        },
        Case {
            name: "volume-wide",
            columns: &PRICE_COLUMNS,
            shows_chart: true,
            shows_description: true,
            symbol_display: WatchlistSymbolDisplay::CompanyName,
            extra: 60.0,
            loaded: true,
            heatmap: false,
        },
        Case {
            name: "chart-off",
            columns: &DEFAULT_COLUMNS,
            shows_chart: false,
            shows_description: true,
            symbol_display: WatchlistSymbolDisplay::CompanyName,
            extra: 0.0,
            loaded: true,
            heatmap: false,
        },
        Case {
            name: "compact",
            columns: &DEFAULT_COLUMNS,
            shows_chart: true,
            shows_description: false,
            symbol_display: WatchlistSymbolDisplay::CompanyName,
            extra: 0.0,
            loaded: true,
            heatmap: false,
        },
        Case {
            name: "loading",
            columns: &DEFAULT_COLUMNS,
            shows_chart: true,
            shows_description: true,
            symbol_display: WatchlistSymbolDisplay::CompanyName,
            extra: 0.0,
            loaded: false,
            heatmap: false,
        },
        Case {
            name: "heatmap",
            columns: &DEFAULT_COLUMNS,
            shows_chart: true,
            shows_description: true,
            symbol_display: WatchlistSymbolDisplay::CompanyName,
            extra: 0.0,
            loaded: true,
            heatmap: true,
        },
    ];

    let mut list = Watchlist::new("Favorites");
    let mut quotes = HashMap::new();
    let mut trends = HashMap::new();
    for (index, (source, symbol, id, last, change, volume, drift)) in MARKETS.iter().enumerate() {
        let item = WatchlistInstrument::from_market(*source, symbol, id);
        let extended = extended(id, *last, *change);
        let quote = WatchlistQuote {
            extended,
            ..quote(*last, *change, *volume)
        };
        quotes.insert(item.instrument.key(), quote);
        trends.insert(item.instrument.key(), Trend::Ready(month(index, *drift)));
        list.add(item, None).expect("added");
    }
    let second = list.instruments().nth(1).map(|item| item.id);
    let section = list.add_section("Waiting", None).expect("section").id;
    for symbol in ["CL=F", "^GDAXI"] {
        let item = WatchlistInstrument::from_market(DataSource::Yahoo, symbol, symbol);
        if symbol == "CL=F" {
            quotes.insert(item.instrument.key(), quote(71.2, 0.4, 1_000.0));
        }
        list.add(item, Some(section)).expect("added");
    }
    let lookup = |id: &InstrumentId| quotes.get(&id.key()).cloned();
    // One flagged market, for the bookmark on a row and on a tile.
    let third = list.instruments().nth(2).expect("a third").instrument.key();
    let flags = Flags::from([(third, WatchlistFlag::Yellow)]);
    let focused = list
        .instruments()
        .nth(1)
        .map(|item| item.instrument.clone());
    let no_trends = HashMap::new();

    for case in cases {
        let mut list = list.clone();
        list.display.columns = case.columns.to_vec();
        list.display.shows_chart = case.shows_chart;
        list.display.shows_description = case.shows_description;
        list.display.symbol_display = case.symbol_display;
        let width = style::minimum_panel_width(&list.display) + case.extra;
        let lists = vec![list];
        for light in [false, true] {
            let mut screen = Screen::new(Vec2::new(width, 520.0));
            screen.ctx.set_theme(if light {
                egui::ThemePreference::Light
            } else {
                egui::ThemePreference::Dark
            });
            let mut state = WatchlistSidebarState::default();
            state.selected_entry = second;
            state.set_shows_heatmap(case.heatmap);
            let input = WatchlistSidebarInput {
                volume: &|_| None,
                fundamentals: &|_| None,
                today: crate::model::chart::events::new_york(0).0,
                lists: &lists,
                flags: &flags,
                quote: &lookup,
                trends: if case.loaded { &trends } else { &no_trends },
                focused_market: focused.as_ref(),
                load_failed: false,
                error: None,
                import_report: None,
            };
            let mut last = None;
            // Hover the fifth row, so the pictures show a lit row beside the hairlines.
            let hover = if case.heatmap {
                egui::pos2(60.0, 75.0)
            } else {
                egui::pos2(width * 0.5, 280.0)
            };
            // Enough frames for a tooltip to have come up.
            for _ in 0..90 {
                last = Some(screen.run(vec![egui::Event::PointerMoved(hover)], |ui| {
                    theme::sync(ui.ctx());
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::chrome()))
                        .show(ui, |ui| {
                            sidebar::show(ui, &mut state, &input);
                        });
                }));
            }
            let theme_name = if light { "light" } else { "dark" };
            screen.save(
                &format!("watchlist-{}-{theme_name}", case.name),
                last.expect("a frame"),
            );
        }
    }
}

/// The sidebar in the pseudo-locale, with markets and with an empty list, in both themes: every
/// word put through `tr!` shows in brackets, so a text with words and none is a literal that
/// skipped it. Column titles, sort keys and flags come from the model, which is not converted yet.
#[test]
fn the_sidebar_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    let _restore = theme::RestoreDefaultTheme;
    let data = [
        "BTCUSDT",
        "ETHUSDT",
        "SOLUSDT",
        "DOGEUSDT",
        "BNBUSDT",
        "NVDA",
        "AAPL",
        "TSLA",
        "NVIDIA",
        "Apple",
        "Tesla",
        "Favorites",
        "Last",
        "Chg",
        "Live",
        "1M",
        "Binance",
        "Alpaca",
    ];
    let mut full = Watchlist::new("Favorites");
    let mut quotes = HashMap::new();
    let mut trends = HashMap::new();
    for (index, (source, symbol, id, last, change, volume, drift)) in MARKETS.iter().enumerate() {
        let item = WatchlistInstrument::from_market(*source, symbol, id);
        quotes.insert(item.instrument.key(), quote(*last, *change, *volume));
        trends.insert(item.instrument.key(), Trend::Ready(month(index, *drift)));
        full.add(item, None).expect("added");
    }
    let lookup = |id: &InstrumentId| quotes.get(&id.key()).cloned();
    let flags = Flags::default();
    with_locale(Locale::PSEUDO, || {
        for (name, list) in [
            ("filled", full.clone()),
            ("empty", Watchlist::new("Favorites")),
        ] {
            let width = style::minimum_panel_width(&list.display) + 60.0;
            let lists = vec![list];
            for light in [false, true] {
                let mut screen = Screen::new(Vec2::new(width, 520.0));
                screen.ctx.set_theme(if light {
                    egui::ThemePreference::Light
                } else {
                    egui::ThemePreference::Dark
                });
                let mut state = WatchlistSidebarState::default();
                let input = WatchlistSidebarInput {
                    volume: &|_| None,
                    fundamentals: &|_| None,
                    today: crate::model::chart::events::new_york(0).0,
                    lists: &lists,
                    flags: &flags,
                    quote: &lookup,
                    trends: &trends,
                    focused_market: None,
                    load_failed: false,
                    error: None,
                    import_report: None,
                };
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(vec![], |ui| {
                        theme::sync(ui.ctx());
                        egui::CentralPanel::default()
                            .frame(egui::Frame::new().fill(theme::chrome()))
                            .show(ui, |ui| {
                                sidebar::show(ui, &mut state, &input);
                            });
                    }));
                }
                let output = last.expect("a frame");
                let loose = crate::ui::trade::pseudo_text::untranslated(&output, &data);
                let tag = if light { "light" } else { "dark" };
                screen.save(&format!("watchlist-{name}-pseudo-{tag}"), output);
                assert!(
                    loose.is_empty(),
                    "{name} ({tag}): texts that skipped `tr!`: {loose:?}"
                );
            }
        }
    });
}

/// The title over the charts names the range the list draws, and goes with them.
#[test]
fn the_chart_column_is_titled_with_the_range_of_its_list() {
    let quote = |_: &InstrumentId| None;
    let flags = Flags::default();
    let titles = |shows_chart: bool, range: WatchlistChartRange| {
        let mut list = Watchlist::new("Favorites");
        let (source, symbol, id, ..) = MARKETS[0];
        list.add(WatchlistInstrument::from_market(source, symbol, id), None)
            .expect("added");
        list.display.shows_chart = shows_chart;
        list.display.chart_range = range;
        let width = style::minimum_panel_width(&list.display);
        let lists = [list];
        let input = WatchlistSidebarInput {
            volume: &|_| None,
            fundamentals: &|_| None,
            today: crate::model::chart::events::new_york(0).0,
            lists: &lists,
            flags: &flags,
            quote: &quote,
            trends: &HashMap::new(),
            focused_market: None,
            load_failed: false,
            error: None,
            import_report: None,
        };
        let mut state = WatchlistSidebarState::default();
        let mut screen = Screen::new(Vec2::new(width, 520.0));
        let mut last = None;
        for _ in 0..3 {
            last = Some(screen.run(vec![], |ui| {
                sidebar::show(ui, &mut state, &input);
            }));
        }
        let output = last.expect("a frame");
        WatchlistChartRange::ALL
            .map(WatchlistChartRange::title)
            .into_iter()
            .filter(|title| Screen::rect_of(&output, title).is_some())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(true, WatchlistChartRange::ThreeDays), ["3D"]);
    assert_eq!(titles(true, WatchlistChartRange::Week), ["7D"]);
    assert_eq!(titles(true, WatchlistChartRange::Month), ["1M"]);
    assert!(titles(false, WatchlistChartRange::Week).is_empty());
}
