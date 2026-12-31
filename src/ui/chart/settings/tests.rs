use super::appearance::{
    PRICE_SAMPLES, decimals_hint, price_axis, scale_hint, small_prices_hint, time_axis,
    time_format_hint,
};
use super::scripts::{RowEvent, action_for};
use super::*;
use crate::model::chart::price_format::MAX_DECIMALS;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::pine::command::{NewScript, ScriptCommand};
use crate::model::pine::script::{LocalScript, ScriptType};
use crate::model::{
    DateFormat, IndicatorConfig, MomentFormat, PriceFormat, SmallPrices, TimeFormat,
};
use crate::store::SharedStore;
use crate::store::Store;
use crate::ui::chart::card::ChartCard;
use crate::ui::pine::script_catalog;
use degenview_market_core::{DataSource, Timeframe};
use eframe::egui;
use std::sync::Arc;
use std::sync::Mutex;

fn test_store() -> SharedStore {
    Arc::new(Mutex::new(Store::open_in_memory().expect("open")))
}

fn draw(state: &mut ChartSettingsState, card: &mut ChartCard, indicators: &mut IndicatorConfig) {
    draw_in(&egui::Context::default(), state, card, indicators);
}

fn draw_in(
    ctx: &egui::Context,
    state: &mut ChartSettingsState,
    card: &mut ChartCard,
    indicators: &mut IndicatorConfig,
) {
    let store = test_store();
    for _ in 0..2 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = show(
                ui.ctx(),
                state,
                ChartSettingsContext {
                    title: "BTC/USDT",
                    symbol: "BTCUSDT",
                    source: DataSource::Binance,
                    timeframe: Timeframe::DAY_1,
                    candles: &[],
                    indicators,
                    card,
                    scale_mode: PriceScaleMode::Regular,
                    scale_inverted: false,
                    store: &store,
                    events_errors: &[],
                    calendar_failed: false,
                },
            );
        });
        output.textures_delta.clear();
    }
}

#[test]
fn coinmarketcap_charts_offer_only_the_pages_that_apply_to_them() {
    assert_eq!(
        Tab::for_market(DataSource::CoinMarketCap, "AAPL"),
        [Tab::Appearance, Tab::Canvas]
    );
    // A prediction market draws a probability: it takes no indicators and no scripts.
    for source in [DataSource::Polymarket, DataSource::Kalshi] {
        let tabs = Tab::for_market(source, "AAPL");
        assert!(!tabs.contains(&Tab::Indicators), "{source:?}");
        assert!(!tabs.contains(&Tab::Scripts), "{source:?}");
    }
}

#[test]
fn the_events_page_is_offered_to_us_stocks_and_to_markets_of_currencies() {
    assert_eq!(Tab::for_market(DataSource::Alpaca, "AAPL"), &Tab::ALL);
    for (source, symbol, offered) in [
        (DataSource::Binance, "BTCUSDT", true),
        (DataSource::Oanda, "SPX500_USD", true),
        (DataSource::CryptoCap, "TOTAL", true),
        (DataSource::Yahoo, "^GSPC", true),
        (DataSource::Deriv, "R_75", false),
        (DataSource::Polymarket, "1", false),
    ] {
        let tabs = Tab::for_market(source, symbol);
        assert_eq!(tabs.contains(&Tab::Events), offered, "{source:?} {symbol}");
    }
}

#[test]
fn the_sheet_draws_each_page_empty_and_with_scripts() {
    let mut state = ChartSettingsState::default();
    let mut card = ChartCard::default();
    let mut indicators = IndicatorConfig::default();
    for tab in Tab::ALL {
        state.tab = tab;
        draw(&mut state, &mut card, &mut indicators);
    }
    card.add_pine_instance(
        None,
        "RSI",
        "//@version=6\nindicator(\"x\")\nlen = input.int(14)\nplot(close)\n",
    );
    card.add_pine_instance(
        None,
        "Strat",
        "//@version=6\nstrategy(\"s\")\nplot(close)\n",
    );
    card.set_pine_visible(2, false);
    state.tab = Tab::Scripts;
    draw(&mut state, &mut card, &mut indicators);
}

#[test]
fn the_compare_page_lists_every_market_however_many_and_says_what_is_wrong_with_one() {
    use crate::model::overlay::OverlayList;
    use crate::model::overlay::feed::{OverlayFeed, OverlayStatus};
    let main = degenview_market_core::InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let mut list = OverlayList::new();
    let mut feeds = Vec::new();
    for n in 0..40 {
        list.add(
            &main,
            degenview_market_core::InstrumentId::new(DataSource::Binance, format!("S{n}USDT")),
            None,
        );
        feeds.push(OverlayFeed::empty(match n {
            3 => OverlayStatus::Error("no such market".into()),
            4 => OverlayStatus::Blocked("Same market as the chart".into()),
            _ => OverlayStatus::Ready,
        }));
    }
    let mut card = ChartCard::default();
    card.set_overlays(list, feeds, 1, DataSource::Binance, "BTCUSDT");
    let mut state = ChartSettingsState {
        tab: Tab::Overlays,
        ..ChartSettingsState::default()
    };
    let mut indicators = IndicatorConfig::default();
    let ctx = egui::Context::default();
    let store = test_store();
    let mut texts = Vec::new();
    for _ in 0..2 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = show(
                ui.ctx(),
                &mut state,
                ChartSettingsContext {
                    title: "BTC/USDT",
                    symbol: "BTCUSDT",
                    source: DataSource::Binance,
                    timeframe: Timeframe::DAY_1,
                    candles: &[],
                    indicators: &mut indicators,
                    card: &mut card,
                    scale_mode: PriceScaleMode::Percent,
                    scale_inverted: false,
                    store: &store,
                    events_errors: &[],
                    calendar_failed: false,
                },
            );
        });
        texts.clear();
        fn walk(shape: &egui::Shape, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, texts)),
                _ => {}
            }
        }
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut texts);
        }
        output.textures_delta.clear();
    }
    let has = |needle: &str| texts.iter().any(|text| text.contains(needle));
    assert!(has("40 markets"), "{texts:?}");
    assert!(has("Add symbol"));
    assert!(has("S0USDT"));
    assert!(has("Couldn't load: no such market"));
    assert!(has("Same market as the chart"));
}

fn library() -> Vec<LocalScript> {
    use crate::ui::pine::script_catalog::sample;
    (0..9)
        .map(|i| {
            sample(
                &i.to_string(),
                &format!("Script {i}"),
                if i % 3 == 0 {
                    ScriptType::Strategy
                } else {
                    ScriptType::Indicator
                },
            )
        })
        .collect()
}

#[test]
fn the_scripts_page_lists_saved_scripts_with_and_without_a_search_field() {
    let ctx = egui::Context::default();
    let mut state = ChartSettingsState {
        tab: Tab::Scripts,
        ..ChartSettingsState::default()
    };
    let mut card = ChartCard::default();
    let mut indicators = IndicatorConfig::default();
    script_catalog::publish(&ctx, library());
    draw_in(&ctx, &mut state, &mut card, &mut indicators);
    // One script on the chart moves out of "Available"; a search narrows both lists.
    let saved = script_catalog::scripts(&ctx);
    card.add_pine_instance(Some(saved[0].id.clone()), &saved[0].name, &saved[0].source);
    state.script_query = "script 4".to_owned();
    draw_in(&ctx, &mut state, &mut card, &mut indicators);
    state.script_query = "nothing like it".to_owned();
    draw_in(&ctx, &mut state, &mut card, &mut indicators);
    // A short library has no search field, and a stale query must not hide its rows.
    script_catalog::publish(&ctx, library().into_iter().take(2).collect());
    draw_in(&ctx, &mut state, &mut card, &mut indicators);
    assert!(state.script_query.is_empty());
}

#[test]
fn each_row_asks_for_the_change_it_names() {
    let script = Arc::new(crate::ui::pine::script_catalog::sample(
        "abc",
        "Squeeze",
        ScriptType::Indicator,
    ));
    let mut card = ChartCard::default();
    let id = card.add_pine_instance(Some("abc".into()), "Squeeze", "plot(close)");
    let instances = card.pine_instances().to_vec();
    assert_eq!(
        action_for(&instances, RowEvent::Enable(script.clone())),
        Some(ChartSettingsAction::AddScript(NewScript::new(
            Some(script.id.clone()),
            &script.name,
            &script.source,
        )))
    );
    assert_eq!(
        action_for(&instances, RowEvent::ToggleVisible(id)),
        Some(ChartSettingsAction::Script(ScriptCommand::show(id, false)))
    );
    assert_eq!(
        action_for(&instances, RowEvent::Duplicate(id)),
        Some(ChartSettingsAction::AddScript(NewScript::another(
            &instances[0]
        )))
    );
    assert_eq!(
        action_for(&instances, RowEvent::Remove(id)),
        Some(ChartSettingsAction::Script(ScriptCommand::Remove(id)))
    );
    assert_eq!(action_for(&instances, RowEvent::ToggleVisible(99)), None);
}

#[test]
fn the_price_axis_hints_say_what_each_choice_does() {
    assert!(decimals_hint(None).contains("Picks the precision"));
    assert_eq!(
        decimals_hint(Some(1)),
        "Shows 1 decimal place on the price axis."
    );
    assert_eq!(
        decimals_hint(Some(0)),
        "Shows 0 decimal places on the price axis."
    );
    assert_eq!(
        decimals_hint(Some(MAX_DECIMALS)),
        "Shows 12 decimal places on the price axis."
    );
    for style in SmallPrices::ALL {
        let hint = small_prices_hint(style);
        assert!(hint.contains("0.001") && !hint.contains("  "), "{hint}");
    }
    assert!(small_prices_hint(SmallPrices::ZeroCount).contains(SmallPrices::ZeroCount.example()));
}

#[test]
fn the_example_prices_follow_the_chosen_format() {
    let write = |format: PriceFormat| PRICE_SAMPLES.map(|(_, price)| format.format(price));
    assert_eq!(write(PriceFormat::AUTO), ["67,432", "0.1235", "0.0₅278"]);
    let pinned = PriceFormat {
        decimals: Some(2),
        small: SmallPrices::Decimals,
        in_units: false,
    };
    assert_eq!(write(pinned), ["67,432.19", "0.12", "0.00"]);
}

fn shape_text(shape: &egui::Shape, out: &mut String) {
    match shape {
        egui::Shape::Text(text) => {
            out.push_str(text.galley.text());
            out.push('\n');
        }
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| shape_text(shape, out)),
        _ => {}
    }
}

/// Every piece of text the Appearance page draws for a chart from `source`.
fn appearance_text(source: DataSource) -> String {
    let ctx = egui::Context::default();
    let store = test_store();
    let mut state = ChartSettingsState {
        tab: Tab::Appearance,
        ..ChartSettingsState::default()
    };
    let mut card = ChartCard::default();
    let mut indicators = IndicatorConfig::default();
    let mut text = String::new();
    for _ in 0..2 {
        text.clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let _ = show(
                ui.ctx(),
                &mut state,
                ChartSettingsContext {
                    title: "Chart",
                    symbol: "SYM",
                    source,
                    timeframe: Timeframe::DAY_1,
                    candles: &[],
                    indicators: &mut indicators,
                    card: &mut card,
                    scale_mode: PriceScaleMode::Regular,
                    scale_inverted: false,
                    store: &store,
                    events_errors: &[],
                    calendar_failed: false,
                },
            );
        });
        for clipped in &output.shapes {
            shape_text(&clipped.shape, &mut text);
        }
        output.textures_delta.clear();
    }
    text
}

#[test]
fn the_time_format_hints_say_what_each_choice_does() {
    let time_hints: Vec<&str> = TimeFormat::ALL.into_iter().map(time_format_hint).collect();
    for (index, hint) in time_hints.iter().enumerate() {
        assert!(!hint.is_empty());
        assert!(time_hints.iter().skip(index + 1).all(|other| other != hint));
    }
}

/// Everything the Time axis section writes for `format`, and what it asked to change.
fn time_axis_text(format: MomentFormat) -> (String, Option<MomentFormat>) {
    let ctx = egui::Context::default();
    let mut text = String::new();
    let mut picked = None;
    for _ in 0..2 {
        text.clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            picked = time_axis(ui, format);
        });
        for clipped in &output.shapes {
            shape_text(&clipped.shape, &mut text);
        }
        output.textures_delta.clear();
    }
    (text, picked)
}

#[test]
fn the_time_axis_section_names_its_choices_and_shows_the_example() {
    let (text, picked) = time_axis_text(MomentFormat::DEFAULT);
    for words in [
        "Time axis",
        "Day of week on labels",
        "Date format",
        "Time format",
        time_format_hint(TimeFormat::Hour24),
        TimeFormat::Hour24.label(),
        "22:13",
        "Fri 04 Dec '26",
    ] {
        assert!(text.contains(words), "{words}: {text}");
    }
    assert_eq!(picked, None, "drawing the section picks nothing");
}

#[test]
fn the_time_axis_example_follows_the_date_and_the_weekday() {
    let slashes = MomentFormat {
        date: Some(DateFormat::YearMonthDaySlash),
        ..MomentFormat::DEFAULT
    };
    let (with_weekday, _) = time_axis_text(slashes);
    assert!(with_weekday.contains("Fri 2026/12/04"), "{with_weekday}");
    let (without, _) = time_axis_text(MomentFormat {
        weekday: false,
        ..slashes
    });
    assert!(without.contains("2026/12/04"), "{without}");
    assert!(!without.contains("Fri 2026/12/04"), "{without}");
}

#[test]
fn the_price_axis_section_names_the_scale_and_says_what_each_mode_reads() {
    let hints: Vec<&str> = PriceScaleMode::ALL.into_iter().map(scale_hint).collect();
    for (index, hint) in hints.iter().enumerate() {
        assert!(!hint.is_empty());
        assert!(hints.iter().skip(index + 1).all(|other| other != hint));
    }
    for mode in PriceScaleMode::ALL {
        let ctx = egui::Context::default();
        let mut card = ChartCard::default();
        let mut text = String::new();
        let mut picked = Some(ChartSettingsAction::SetScaleMode(PriceScaleMode::Regular));
        for _ in 0..2 {
            text.clear();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                picked = price_axis(ui, &mut card, mode, false);
            });
            for clipped in &output.shapes {
                shape_text(&clipped.shape, &mut text);
            }
            output.textures_delta.clear();
        }
        assert!(text.contains("Scale"), "{mode:?}: {text}");
        assert!(text.contains(scale_hint(mode)), "{mode:?}: {text}");
        assert_eq!(picked, None, "drawing the section picks nothing");
    }
}

#[test]
fn a_candle_chart_has_one_set_of_colours_and_a_line_chart_keeps_its_own() {
    let candles = appearance_text(DataSource::Binance);
    assert!(candles.contains("Chart type") && candles.contains("Preview"));
    // Rows below the fold are culled in a small test window, so look at the first one.
    assert!(
        candles.contains("Show candle bodies."),
        "the type's own settings: {candles}"
    );
    assert!(!candles.contains("Bullish candle") && !candles.contains("Bearish candle"));
    assert!(!candles.contains("Reset Colors"));
    let line = appearance_text(DataSource::CoinMarketCap);
    assert!(line.contains("Line up") && line.contains("Reset Colors"));
    assert!(!line.contains("Chart type"));
}

/// The Scripts page as a picture. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_scripts_page() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    for (name, typed, applied) in [
        ("scripts-page", "", 2),
        ("scripts-page-search", "sq", 2),
        ("scripts-page-none", "", 0),
    ] {
        let mut screen = Screen::new(egui::vec2(820.0, 780.0));
        script_catalog::publish(&screen.ctx, library());
        let mut state = ChartSettingsState {
            tab: Tab::Scripts,
            script_query: typed.to_owned(),
            ..ChartSettingsState::default()
        };
        let mut card = ChartCard::default();
        let saved = script_catalog::scripts(&screen.ctx);
        for script in saved.iter().take(applied) {
            card.add_pine_instance(Some(script.id.clone()), &script.name, &script.source);
        }
        if applied > 1 {
            card.set_pine_visible(2, false);
        }
        let mut indicators = IndicatorConfig::default();
        let store = test_store();
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(Vec::new(), |ui| {
                let _ = show(
                    ui.ctx(),
                    &mut state,
                    ChartSettingsContext {
                        title: "BTC/USDT",
                        symbol: "BTCUSDT",
                        source: DataSource::Binance,
                        timeframe: Timeframe::DAY_1,
                        candles: &[],
                        indicators: &mut indicators,
                        card: &mut card,
                        scale_mode: PriceScaleMode::Regular,
                        scale_inverted: false,
                        store: &store,
                        events_errors: &[],
                        calendar_failed: false,
                    },
                );
            }));
        }
        screen.save(name, last.expect("a frame"));
    }
}

/// A card comparing `count` markets, a few of them in trouble, for the Compare page's pictures.
fn card_with_overlays(count: usize) -> ChartCard {
    use crate::model::overlay::feed::{OverlayFeed, OverlayStatus};
    use crate::model::overlay::{OverlayCommand, OverlayList, ScaleChoice};
    let main = degenview_market_core::InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let names = [
        "ETHUSDT",
        "SOLUSDT",
        "BNBUSDT",
        "DOGEUSDT",
        "XRPUSDT",
        "ADAUSDT",
        "AVAXUSDT",
        "LINKUSDT",
        "DOTUSDT",
        "MATICUSDT",
        "LTCUSDT",
        "ATOMUSDT",
    ];
    let mut list = OverlayList::new();
    for n in 0..count {
        let name = names
            .get(n)
            .map_or_else(|| format!("COIN{n}USDT"), |name| (*name).to_owned());
        list.add(
            &main,
            degenview_market_core::InstrumentId::new(DataSource::Binance, name),
            None,
        );
    }
    let ids: Vec<_> = list.iter().map(|overlay| overlay.id).collect();
    if let Some(id) = ids.get(3) {
        list.apply(OverlayCommand::SetScale(*id, ScaleChoice::Own));
    }
    if let Some(id) = ids.get(4) {
        list.apply(OverlayCommand::SetScale(
            *id,
            ScaleChoice::SharedWith(ids[3]),
        ));
    }
    if let Some(id) = ids.get(1) {
        list.apply(OverlayCommand::SetVisible(*id, false));
    }
    let feeds = list
        .iter()
        .enumerate()
        .map(|(n, _)| {
            let mut feed = OverlayFeed::empty(match n {
                2 => OverlayStatus::Error("HTTP 429: rate limited".into()),
                5 => OverlayStatus::Loading,
                6 => OverlayStatus::Queued,
                7 => OverlayStatus::Blocked("Same market as the chart".into()),
                _ => OverlayStatus::Ready,
            });
            feed.candles = std::sync::Arc::new(vec![degenview_market_core::Kline {
                open_time: 0,
                close_time: 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 100.0 / (n as f64 + 1.0),
                volume: 1.0,
            }]);
            feed
        })
        .collect();
    let mut card = ChartCard::default();
    card.set_overlays(list, feeds, 1, DataSource::Binance, "BTCUSDT");
    card
}

/// The Compare page as a picture. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_compare_page() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    for (name, count, mode) in [
        ("compare-empty", 0, PriceScaleMode::Percent),
        ("compare-few", 3, PriceScaleMode::Percent),
        ("compare-regular", 2, PriceScaleMode::Regular),
        ("compare-many", 12, PriceScaleMode::Percent),
    ] {
        let mut screen = Screen::new(egui::vec2(820.0, 860.0));
        let mut state = ChartSettingsState {
            tab: Tab::Overlays,
            ..ChartSettingsState::default()
        };
        let mut card = card_with_overlays(count);
        let mut indicators = IndicatorConfig::default();
        let store = test_store();
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(Vec::new(), |ui| {
                let _ = show(
                    ui.ctx(),
                    &mut state,
                    ChartSettingsContext {
                        title: "BTC/USDT",
                        symbol: "BTCUSDT",
                        source: DataSource::Binance,
                        timeframe: Timeframe::DAY_1,
                        candles: &[],
                        indicators: &mut indicators,
                        card: &mut card,
                        scale_mode: mode,
                        scale_inverted: false,
                        store: &store,
                        events_errors: &[],
                        calendar_failed: false,
                    },
                );
            }));
        }
        screen.save(name, last.expect("a frame"));
    }
}

/// Every page of the chart settings in the pseudo-locale, in both appearances: the headings,
/// descriptions, hints and controls all go through `tr!`, and the longer text still fits.
/// `DEGENVIEW_GALLERY_DIR=<dir>` writes the pictures.
#[test]
fn every_page_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    use crate::ui::chart::painted_text;
    use crate::ui::render_tests::{Screen, gallery_dir};

    let _theme = crate::ui::theme::RestoreDefaultTheme;
    for (theme_name, app_theme) in [
        ("dark", crate::ui::theme::AppTheme::Dark),
        ("light", crate::ui::theme::AppTheme::Light),
    ] {
        for (name, tab) in [
            ("indicators", Tab::Indicators),
            ("scripts", Tab::Scripts),
            ("compare", Tab::Overlays),
            ("appearance", Tab::Appearance),
            ("canvas", Tab::Canvas),
        ] {
            let mut screen = Screen::new(egui::vec2(820.0, 900.0));
            crate::ui::theme::apply(&screen.ctx, app_theme);
            script_catalog::publish(&screen.ctx, library());
            let mut state = ChartSettingsState {
                tab,
                ..ChartSettingsState::default()
            };
            let mut card = card_with_overlays(if tab == Tab::Overlays { 3 } else { 0 });
            let mut indicators = IndicatorConfig::default();
            let store = test_store();
            let mut last = None;
            with_locale(Locale::PSEUDO, || {
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        let _ = show(
                            ui.ctx(),
                            &mut state,
                            ChartSettingsContext {
                                title: "BTC/USDT",
                                symbol: "BTCUSDT",
                                source: DataSource::Binance,
                                timeframe: Timeframe::DAY_1,
                                candles: &[],
                                indicators: &mut indicators,
                                card: &mut card,
                                scale_mode: PriceScaleMode::Regular,
                                scale_inverted: false,
                                store: &store,
                                events_errors: &[],
                                calendar_failed: false,
                            },
                        );
                    }));
                }
            });
            let last = last.take().expect("a frame");
            let texts = painted_text::of(&last);
            assert!(
                texts.iter().filter(|text| text.starts_with('[')).count() >= 5,
                "{name} wrote little through tr!: {texts:#?}"
            );
            if gallery_dir().is_some() {
                eprintln!("{name}: {:?}", painted_text::unbracketed(&texts));
                screen.save(&format!("pseudo-chart-settings-{name}-{theme_name}"), last);
            }
        }
    }
}

/// The first Esc in a number field leaves the field and the sheet stays; the next one closes it.
#[test]
fn escape_in_a_number_field_leaves_the_field_before_the_sheet() {
    use crate::ui::kit::focus::testing::{key, type_into};
    let ctx = egui::Context::default();
    let store = test_store();
    let mut state = ChartSettingsState {
        tab: Tab::Canvas,
        ..Default::default()
    };
    let mut card = ChartCard::default();
    let mut indicators = IndicatorConfig::default();
    let before = card.appearance().canvas.margins.right;
    let mut actions = Vec::new();
    let mut frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            actions.extend(show(
                ui.ctx(),
                &mut state,
                ChartSettingsContext {
                    title: "BTC/USDT",
                    symbol: "BTCUSDT",
                    source: DataSource::Binance,
                    timeframe: Timeframe::DAY_1,
                    candles: &[],
                    indicators: &mut indicators,
                    card: &mut card,
                    scale_mode: PriceScaleMode::Regular,
                    scale_inverted: false,
                    store: &store,
                    events_errors: &[],
                    calendar_failed: false,
                },
            ));
        });
        output.textures_delta.clear();
        (actions.len(), card.appearance().canvas.margins.right)
    };
    let edit = egui::Id::unique(("chart-canvas", "BTCUSDT"))
        .with("margin-right")
        .with("edit");
    let escape = || vec![key(egui::Key::Escape, egui::Modifiers::NONE)];

    type_into(&ctx, edit, Some("33"), |events| {
        frame(events);
    });
    frame(escape());
    let after = frame(Vec::new());
    assert_eq!(
        after,
        (0, before),
        "the sheet stays and the margin is as it was"
    );
    assert_eq!(
        frame(escape()),
        (1, before),
        "the next Esc closes the sheet"
    );

    type_into(&ctx, edit, Some("33"), |events| {
        frame(events);
    });
    frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    assert_eq!(frame(Vec::new()).1, 33, "Return keeps it");
}

/// A switch that needs another sits inside that one's card, its words under the words above, not
/// in a narrower card of its own. `DEGENVIEW_GALLERY_DIR=<dir>` writes the picture.
#[test]
fn a_nested_status_line_switch_shares_its_parents_card_and_left_edge() {
    use crate::ui::render_tests::Screen;

    let mut screen = Screen::new(egui::vec2(620.0, 460.0));
    let mut card = ChartCard::default();
    let mut last = None;
    for _ in 0..4 {
        last = Some(screen.run(Vec::new(), |ui| super::status_line::page(ui, &mut card)));
    }
    let last = last.expect("a frame");
    let left = |words: &str| {
        last.shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == words => Some(text.pos.x),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{words} is not drawn"))
    };
    assert_eq!(left("Indicator inputs"), left("Indicator titles"));
    assert_eq!(left("Indicator values"), left("Indicator titles"));
    screen.save("status-line-page", last);
}

/// The switches of the Status line page work wherever they sit: the nested one toggles while
/// the one above it is on, and is dead while it is off.
#[test]
fn the_nested_status_line_switch_answers_only_while_titles_are_on() {
    use crate::model::chart::canvas::StatusItem;
    use crate::ui::render_tests::Screen;

    let mut screen = Screen::new(egui::vec2(620.0, 460.0));
    let mut card = ChartCard::default();
    let mut frame =
        |card: &mut ChartCard, events| screen.run(events, |ui| super::status_line::page(ui, card));
    frame(&mut card, Vec::new());
    let output = frame(&mut card, Vec::new());
    // The switches' tracks, top to bottom: each is painted as several rects in one place.
    let mut switches: Vec<egui::Pos2> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) if rect.rect.size() == egui::vec2(36.0, 20.0) => {
                Some(rect.rect.center())
            }
            _ => None,
        })
        .collect();
    switches.dedup();
    assert_eq!(switches.len(), 5);
    let mut click = |card: &mut ChartCard, pos| {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(card, vec![egui::Event::PointerMoved(pos)]);
        frame(card, vec![button(true)]);
        frame(card, vec![button(false)]);
    };
    let shows = |card: &ChartCard, item| card.appearance().canvas.shows(item);
    let (titles, inputs) = (switches[2], switches[3]);

    click(&mut card, inputs);
    assert!(!shows(&card, StatusItem::Inputs));
    assert!(shows(&card, StatusItem::Titles));
    click(&mut card, inputs);
    assert!(shows(&card, StatusItem::Inputs));

    click(&mut card, titles);
    assert!(!shows(&card, StatusItem::Titles));
    click(&mut card, inputs);
    assert!(shows(&card, StatusItem::Inputs));
}
