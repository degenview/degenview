//! Corporate event markers on the drawn chart: where they appear, what hides them, and that they
//! never reach the price scale or differ in a picture.

use super::canvas_tests::{Drawn, Harness, gather};
use super::snapshot_tests::{dumped, settled};
use super::*;
use crate::model::ChartCanvas;
use crate::model::chart::canvas::ButtonVisibility;
use crate::model::chart::events::{EventKind, EventRef, Marker};
use degenview_calendar::{EconomicEvent, Importance};
use degenview_fundamentals::{CorporateActions, Day, Dividend, Payment, Split};
use degenview_market_core::calendar::days_from_civil;

const DAY_MS: i64 = 86_400_000;

/// Weekday bars from Monday 1 January 2024, stamped at New York midnight (05:00 UTC).
fn weekdays(count: usize) -> Vec<Kline> {
    (days_from_civil(2024, 1, 1)..)
        .filter(|day| (day + 3).rem_euclid(7) < 5)
        .take(count)
        .enumerate()
        .map(|(index, day)| {
            let close = 100.0 + (index % 7) as f64;
            Kline {
                open_time: day * DAY_MS + 5 * 3_600_000,
                close_time: (day + 1) * DAY_MS,
                open: close - 1.0,
                high: close + 2.0,
                low: close - 2.0,
                close,
                volume: 10.0,
            }
        })
        .collect()
}

fn on(candle: &Kline, days_later: i32) -> Day {
    Day::from_unix_ms(candle.open_time).plus(days_later)
}

fn dividend(day: Day) -> Dividend {
    Dividend {
        id: format!("d{day}"),
        ex_date: day,
        record_date: None,
        payable_date: None,
        payment: Payment::Cash {
            amount: 0.25,
            currency: Some("USD".into()),
            special: false,
            character: Default::default(),
        },
    }
}

fn split(day: Day) -> Split {
    Split {
        id: format!("s{day}"),
        ex_date: day,
        record_date: None,
        payable_date: None,
        old_shares: 1.0,
        new_shares: 4.0,
    }
}

/// A daily stock chart with a dividend on a bar in view, a split on another, and a dividend
/// announced three days past the newest bar.
fn stock(canvas: ChartCanvas) -> (Harness, CorporateActions) {
    let mut harness = Harness::new(canvas);
    harness.source = DataSource::Alpaca;
    harness.card.set_timeframe(Timeframe::DAY_1);
    harness.candles = weekdays(300);
    let bars = &harness.candles;
    let actions = CorporateActions {
        dividends: vec![dividend(on(&bars[270], 0)), dividend(on(&bars[299], 3))],
        splits: vec![split(on(&bars[285], 0))],
    };
    (harness, actions)
}

/// Two releases at the open of `candle`, so their marker writes a number.
fn two_releases(candle: &Kline) -> Vec<EconomicEvent> {
    let release = EconomicEvent {
        at_ms: candle.open_time,
        country: "us".into(),
        name: "CPI".into(),
        actual: Some(1.0),
        forecast: None,
        prior: None,
        unit: Default::default(),
        digits: 1,
        exact_time: true,
        importance: Importance::High,
        sector: None,
    };
    vec![release.clone(), release]
}

fn shapes_of(harness: &mut Harness) -> (Drawn, Rect) {
    let (shapes, rect) = settled(harness);
    (gather(&shapes), rect)
}

fn letters(drawn: &Drawn, letter: &str) -> Vec<Pos2> {
    drawn
        .texts
        .iter()
        .filter(|(_, text, _)| text == letter)
        .map(|(at, _, _)| *at)
        .collect()
}

/// The labels of the price axis.
fn prices(drawn: &Drawn) -> Vec<String> {
    drawn
        .texts
        .iter()
        .map(|(_, text, _)| text.clone())
        .filter(|text| text.contains('.'))
        .collect()
}

#[test]
fn markers_sit_at_the_foot_of_the_plot_without_moving_the_prices() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    let (plain, rect) = shapes_of(&mut harness);
    assert!(letters(&plain, "D").is_empty());

    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let (marked, _) = shapes_of(&mut harness);
    let (dividends, splits) = (letters(&marked, "D"), letters(&marked, "S"));
    assert_eq!((dividends.len(), splits.len()), (2, 1));
    assert!(dividends[0].x < splits[0].x && splits[0].x < dividends[1].x);
    for at in dividends.iter().chain(&splits) {
        assert!(
            at.y > rect.bottom() - 90.0 && at.y < rect.bottom(),
            "{at:?}"
        );
    }
    assert_eq!(prices(&marked), prices(&plain));
}

/// Where the DegenView mark and the navigation group stand.
fn mark_and_navigation(harness: &mut Harness) -> (Pos2, Rect) {
    let (drawn, _) = harness.draw();
    let mark = drawn
        .texts
        .iter()
        .find(|(_, text, _)| text == "DegenView")
        .map(|(at, ..)| *at)
        .expect("the mark");
    let group = drawn
        .rects
        .iter()
        .map(|(rect, _)| *rect)
        .find(|rect| {
            rect.width() > 100.0
                && rect.width() < 140.0
                && rect.height() > 20.0
                && rect.height() < 30.0
        })
        .expect("the navigation group");
    (mark, group)
}

#[test]
fn the_mark_and_the_navigation_group_stay_put_when_events_are_marked() {
    let mut canvas = ChartCanvas::default();
    canvas.buttons.navigation = ButtonVisibility::Always;
    let (mut harness, actions) = stock(canvas);
    let plain = mark_and_navigation(&mut harness);

    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    harness.card.set_releases(
        Some(Arc::new(two_releases(&harness.candles[299]))),
        vec!["us"],
    );
    let (drawn, _) = harness.draw();
    assert!(!letters(&drawn, "D").is_empty(), "markers are drawn");
    assert_eq!(mark_and_navigation(&mut harness), plain);
}

#[test]
fn a_press_on_the_navigation_group_is_not_taken_by_a_marker_under_it() {
    let mut canvas = ChartCanvas::default();
    canvas.buttons.navigation = ButtonVisibility::Always;
    canvas.events.economic_only_future = false;
    let (mut harness, _) = stock(canvas);
    harness.source = DataSource::Oanda;
    let releases: Vec<EconomicEvent> = harness.candles[200..300]
        .iter()
        .flat_map(two_releases)
        .collect();
    harness
        .card
        .set_releases(Some(Arc::new(releases)), vec!["us"]);
    let (_, pill) = mark_and_navigation(&mut harness);
    let (drawn, _) = harness.draw();
    // A marker (a number, as the releases of a crowded bar are) that reaches up under the pill's
    // bottom edge.
    let marker = drawn
        .texts
        .iter()
        .filter(|(at, text, _)| {
            text.len() == 1 && text.chars().all(|c| c.is_ascii_digit()) && at.y > pill.top()
        })
        .map(|(at, ..)| *at)
        .find(|at| at.x > pill.left() + 6.0 && at.x < pill.right() - 6.0)
        .expect("a marker under the group");
    let press_at = Pos2::new(marker.x, pill.bottom() - 1.0);
    assert!(
        (marker.y - press_at.y).abs() < 7.0,
        "{marker:?} does not reach {press_at:?}"
    );
    harness.pointer = Some(press_at);
    frames(&mut harness, 2);
    press(&mut harness);
    let after = frames(&mut harness, 4);
    assert!(
        !says(&after, "See all economic events"),
        "the marker took the press"
    );
}

#[test]
fn a_replay_shows_nothing_it_has_not_reached() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    harness.candles.truncate(280);
    harness
        .card
        .set_series_cutoff(Some(harness.candles[279].open_time));
    let (drawn, _) = shapes_of(&mut harness);
    assert_eq!(letters(&drawn, "D").len(), 1);
    assert!(letters(&drawn, "S").is_empty());
}

#[test]
fn a_market_that_shuts_at_weekends_marks_releases() {
    let (mut harness, _) = stock(ChartCanvas::default());
    harness.source = DataSource::Oanda;
    harness.candles.truncate(280);
    harness.card.set_releases(
        Some(Arc::new(two_releases(&harness.candles[279]))),
        vec!["us"],
    );
    let mut canvas = harness.card.appearance().canvas;
    canvas.events.economic_only_future = false;
    harness.card.appearance_mut().canvas = canvas;
    let (drawn, _) = shapes_of(&mut harness);
    assert_eq!(letters(&drawn, "2").len(), 1);
}

#[test]
fn a_replay_marks_a_release_that_is_still_to_come() {
    let (mut harness, _) = stock(ChartCanvas::default());
    harness.source = DataSource::Binance;
    let releases = two_releases(&harness.candles[281]);
    harness
        .card
        .set_releases(Some(Arc::new(releases)), vec!["us"]);
    harness.candles.truncate(280);
    harness
        .card
        .set_series_cutoff(Some(harness.candles[279].open_time));
    let (drawn, _) = shapes_of(&mut harness);
    assert_eq!(letters(&drawn, "2").len(), 1);
}

/// Right-clicks the marker at `marker`, then picks `label` from its menu.
fn pick_from_marker_menu(harness: &mut Harness, marker: Pos2, label: &str) {
    harness.pointer = Some(marker);
    frames(harness, 2);
    harness.held_button = eframe::egui::PointerButton::Secondary;
    press(harness);
    harness.held_button = eframe::egui::PointerButton::Primary;
    let open = frames(harness, 4);
    let row = open
        .texts
        .iter()
        .find(|(_, text, _)| text == label)
        .map(|(at, _, _)| *at)
        .unwrap_or_else(|| panic!("no menu row {label}"));
    harness.pointer = Some(row + eframe::egui::vec2(4.0, 4.0));
    frames(harness, 2);
    press(harness);
}

#[test]
fn a_release_menu_opens_the_settings_or_hides_releases() {
    let (mut harness, _) = stock(ChartCanvas::default());
    harness.source = DataSource::Binance;
    let releases = two_releases(&harness.candles[281]);
    harness
        .card
        .set_releases(Some(Arc::new(releases)), vec!["us"]);
    let mut canvas = harness.card.appearance().canvas;
    canvas.events.economic_only_future = false;
    harness.card.appearance_mut().canvas = canvas;

    let marker = marker_at(&mut harness, "2");
    pick_from_marker_menu(&mut harness, marker, "Settings…");
    assert!(harness.card.take_events_settings_request());

    let marker = marker_at(&mut harness, "2");
    pick_from_marker_menu(&mut harness, marker, "Hide events on chart");
    assert!(!harness.card.appearance().canvas.events.economic);
    let (drawn, _) = shapes_of(&mut harness);
    assert!(letters(&drawn, "2").is_empty());
}

#[test]
fn a_stock_marks_releases_only_when_switched_on() {
    let mut canvas = ChartCanvas::default();
    canvas.events.economic_only_future = false;
    let (mut harness, _) = stock(canvas);
    let releases = two_releases(&harness.candles[281]);
    harness
        .card
        .set_releases(Some(Arc::new(releases)), vec!["us"]);
    let (drawn, _) = shapes_of(&mut harness);
    assert!(letters(&drawn, "2").is_empty());

    harness
        .card
        .appearance_mut()
        .canvas
        .events
        .economic_on_stocks = true;
    let marker = marker_at(&mut harness, "2");
    pick_from_marker_menu(&mut harness, marker, "Hide events on chart");
    let events = harness.card.appearance().canvas.events;
    // The stock's own switch, not the one crypto and forex charts read.
    assert!(!events.economic_on_stocks && events.economic);
}

#[test]
fn a_company_marker_menu_ticks_what_is_marked() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let marker = marker_at(&mut harness, "D");
    pick_from_marker_menu(&mut harness, marker, "Show dividends");
    let (drawn, _) = shapes_of(&mut harness);
    assert!(letters(&drawn, "D").is_empty());
    assert_eq!(letters(&drawn, "S").len(), 1);
}

#[test]
fn a_release_popover_asks_for_the_calendar_at_its_day() {
    let (mut harness, _) = stock(ChartCanvas::default());
    harness.source = DataSource::Binance;
    let releases = two_releases(&harness.candles[281]);
    let day = degenview_calendar::week::day_of(
        &releases[0],
        crate::model::timezone::effective_offset_secs,
    );
    harness
        .card
        .set_releases(Some(Arc::new(releases)), vec!["us"]);
    let mut canvas = harness.card.appearance().canvas;
    canvas.events.economic_only_future = false;
    harness.card.appearance_mut().canvas = canvas;
    let marker = marker_at(&mut harness, "2");
    press_popover_button(&mut harness, marker, "See all economic events");
    assert_eq!(harness.card.take_calendar_request(), Some(day));
    assert_eq!(harness.card.take_calendar_request(), None);
}

#[test]
fn a_kind_switched_off_is_not_marked() {
    let mut canvas = ChartCanvas::default();
    canvas.events.dividends = false;
    let (mut harness, actions) = stock(canvas);
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let (drawn, _) = shapes_of(&mut harness);
    assert!(letters(&drawn, "D").is_empty());
    assert_eq!(letters(&drawn, "S").len(), 1);
}

#[test]
fn a_picture_of_the_chart_has_the_markers() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let (live, rect) = settled(&mut harness);
    let picture = dumped(&super::snapshot_tests::snapshot_shapes(
        &harness, rect, false,
    ));
    for marker in ["Text \"D\"", "Text \"S\""] {
        let count = |dump: &[String]| dump.iter().filter(|line| line.contains(marker)).count();
        assert_eq!(count(&picture), count(&dumped(&live)), "{marker}");
        assert!(count(&picture) > 0, "{marker}");
    }
}

/// Where the marker lettered `letter` was drawn.
fn marker_at(harness: &mut Harness, letter: &str) -> Pos2 {
    let (drawn, _) = shapes_of(harness);
    letters(&drawn, letter)[0]
}

/// Frames with time passing between them, as it must for a popover to fade in.
fn frames(harness: &mut Harness, count: usize) -> Drawn {
    let mut next = || {
        harness.clock += 0.1;
        harness.frame()
    };
    let mut last = next();
    for _ in 1..count {
        last = next();
    }
    gather(&last.0)
}

fn says(drawn: &Drawn, words: &str) -> bool {
    drawn.texts.iter().any(|(_, text, _)| text.contains(words))
}

fn press(harness: &mut Harness) {
    harness.button = Some(true);
    harness.frame();
    harness.button = Some(false);
    harness.frame();
}

#[test]
fn pointing_at_a_marker_shows_it_and_moving_away_puts_it_away() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let split = marker_at(&mut harness, "S");
    harness.pointer = Some(split);
    // Up from the second frame on, never blinking while it opens.
    frames(&mut harness, 1);
    for n in 0..8 {
        let drawn = frames(&mut harness, 1);
        assert!(says(&drawn, "Forward split"), "frame {n}");
    }
    let shown = frames(&mut harness, 3);
    for words in [
        "Split",
        "4:1",
        "Forward split",
        "Announcement date",
        "Not provided",
    ] {
        assert!(says(&shown, words), "{words}");
    }
    harness.pointer = Some(split - eframe::egui::vec2(0.0, 150.0));
    assert!(!says(&frames(&mut harness, 3), "Forward split"));
}

#[test]
fn a_click_pins_the_popover_until_escape_or_a_change_of_market() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let split = marker_at(&mut harness, "S");
    let away = split - eframe::egui::vec2(0.0, 150.0);
    harness.pointer = Some(split);
    frames(&mut harness, 2);
    press(&mut harness);
    harness.pointer = Some(away);
    assert!(says(&frames(&mut harness, 3), "Forward split"));

    harness.card.abort_drawing();
    assert!(!says(&frames(&mut harness, 3), "Forward split"));
}

#[test]
fn a_drag_that_starts_on_a_marker_does_not_pan_the_chart() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let split = marker_at(&mut harness, "S");
    harness.pointer = Some(split);
    frames(&mut harness, 2);
    harness.button = Some(true);
    harness.frame();
    harness.pointer = Some(split + eframe::egui::vec2(120.0, -40.0));
    frames(&mut harness, 3);
    harness.button = Some(false);
    harness.frame();
    harness.pointer = None;
    frames(&mut harness, 2);
    assert_eq!(marker_at(&mut harness, "S"), split);
}

/// Pictures of the markers and their popovers, to look at. Run by hand with
/// `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes pictures"]
fn gallery_of_event_markers() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    use crate::ui::theme::{AppTheme, apply};
    for (theme, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for letter in ["D", "S"] {
            let (mut harness, actions) = stock(ChartCanvas::default());
            harness
                .card
                .set_corporate_events(Some(Arc::new(actions)), None);
            let mut screen = Screen::new(eframe::egui::vec2(760.0, 520.0));
            apply(&screen.ctx, app_theme);
            let mut draw = |screen: &mut Screen, events: Vec<egui::Event>| {
                let (card, candles) = (&mut harness.card, &harness.candles);
                let (indicators, source) = (&harness.indicators, harness.source);
                screen.run(events, |ui| {
                    let frame = eframe::egui::Frame::new().fill(crate::ui::theme::background());
                    frame.show(ui, |ui| {
                        let mut drawing =
                            DrawingFrame::new(&[], crate::model::Tool::Cursor, None, 1)
                                .with_view(Timeframe::DAY_1, false);
                        let mut replay = crate::ui::replay::overlay::ReplayChartFrame {
                            selecting: false,
                            active: false,
                            picked_ms: None,
                            picked_range: None,
                        };
                        card.body(
                            ui,
                            "AAPL",
                            candles,
                            None,
                            None,
                            PriceScaleMode::Regular,
                            source,
                            indicators,
                            None,
                            1,
                            &mut drawing,
                            &mut replay,
                        );
                    });
                })
            };
            let mut output = draw(&mut screen, Vec::new());
            for _ in 0..3 {
                output = draw(&mut screen, Vec::new());
            }
            let at = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    Shape::Text(text) if text.galley.text() == letter => {
                        Some(text.pos + text.galley.size() / 2.0)
                    }
                    _ => None,
                })
                .expect("a marker");
            output = draw(&mut screen, vec![egui::Event::PointerMoved(at)]);
            for _ in 0..4 {
                output = draw(&mut screen, Vec::new());
            }
            screen.save(&format!("events-{theme}-{letter}"), output);
            // And pinned by a click, which adds its buttons.
            let click = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(&mut screen, vec![click(true)]);
            let mut output = draw(&mut screen, vec![click(false)]);
            for _ in 0..4 {
                output = draw(&mut screen, Vec::new());
            }
            screen.save(&format!("events-{theme}-{letter}-pinned"), output);
            apply(&screen.ctx, AppTheme::Dark);
        }
    }
}

/// A company whose results were announced after the close on the day of `candle`, with the
/// quarterly report the next morning.
fn company(candle: &Kline) -> degenview_fundamentals::CompanyFilings {
    let day = Day::from_unix_ms(candle.open_time);
    let filing = |form: &str, accepted_ms: i64, items: &[&str]| degenview_fundamentals::Filing {
        accession: format!("{form}-1"),
        form: form.into(),
        filed: Day::from_unix_ms(accepted_ms),
        period: Some(day.plus(-30)),
        accepted_ms,
        document: "doc.htm".into(),
        description: form.into(),
        items: items.iter().map(|item| (*item).to_owned()).collect(),
    };
    // 21:30 UTC is after the close in New York, summer or winter.
    let announced = day.midnight_utc_ms() + 21 * 3_600_000 + 1_800_000;
    let mut release = filing("8-K", announced, &["2.02"]);
    release.period = Some(day);
    degenview_fundamentals::CompanyFilings {
        cik: degenview_fundamentals::Cik::new(320_193),
        name: "Apple Inc.".into(),
        industry: None,
        filings: vec![filing("10-Q", announced + 14 * 3_600_000, &[]), release],
    }
}

#[test]
fn results_are_marked_and_their_popover_names_the_report() {
    let (mut harness, _) = stock(ChartCanvas::default());
    let company = company(&harness.candles[280]);
    harness
        .card
        .set_corporate_events(None, Some(Arc::new(company)));
    let marker = marker_at(&mut harness, "E");
    harness.pointer = Some(marker);
    let shown = frames(&mut harness, 3);
    for words in [
        "Earnings",
        "Report date",
        "After market close",
        "Interim report",
    ] {
        assert!(says(&shown, words), "{words}");
    }
    assert!(!says(&shown, "Open SEC filing"), "a preview takes no click");
    press(&mut harness);
    assert!(says(&frames(&mut harness, 3), "Open SEC filing (10-Q)"));
}

#[test]
fn a_replay_does_not_know_a_release_made_after_its_newest_bar_closed() {
    let (mut harness, _) = stock(ChartCanvas::default());
    let mut candles = harness.candles.clone();
    // As Alpaca gives a daily bar: from New York midnight to the next, past the 16:30 release
    // of its day.
    for candle in &mut candles {
        candle.close_time = candle.open_time + DAY_MS - 1;
    }
    let company = Arc::new(company(&candles[280]));
    harness.candles = candles.clone();
    harness.card.set_corporate_events(None, Some(company));
    for (shown, bars) in [(0, 281), (1, 282)] {
        harness.candles = candles[..bars].to_vec();
        harness
            .card
            .set_series_cutoff(Some(harness.candles[bars - 1].open_time));
        let (drawn, _) = shapes_of(&mut harness);
        assert_eq!(letters(&drawn, "E").len(), shown, "{bars} bars");
    }
}

/// Pins the popover of the marker at `marker`, then clicks its button reading `label`.
fn press_popover_button(harness: &mut Harness, marker: Pos2, label: &str) {
    harness.pointer = Some(marker);
    frames(harness, 2);
    press(harness);
    let shown = frames(harness, 4);
    let button = shown
        .texts
        .iter()
        .find(|(_, text, _)| text == label)
        .map(|(at, _, _)| *at)
        .unwrap_or_else(|| panic!("no button {label}"));
    harness.pointer = Some(button + eframe::egui::vec2(4.0, 4.0));
    frames(harness, 2);
    press(harness);
}

#[test]
fn a_pinned_popover_leads_to_its_page_of_the_financials() {
    use crate::ui::fundamentals::financials::{Page, Place};
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let marker = marker_at(&mut harness, "D");
    harness.pointer = Some(marker);
    let preview = frames(&mut harness, 3);
    assert!(!says(&preview, "dividends"), "a preview takes no click");
    // The harness draws every chart under one ticker.
    press_popover_button(&mut harness, marker, "More BTCUSDT dividends");
    assert_eq!(
        harness.card.take_financials_request(),
        Some(Place::page(Page::Dividends))
    );

    let (mut harness, _) = stock(ChartCanvas::default());
    let company = company(&harness.candles[280]);
    harness
        .card
        .set_corporate_events(None, Some(Arc::new(company)));
    let marker = marker_at(&mut harness, "E");
    press_popover_button(&mut harness, marker, "See all BTCUSDT earnings");
    assert_eq!(
        harness.card.take_financials_request(),
        Some(Place::page(Page::Earnings))
    );
}

/// The bars of this chart end long before today, as a weekly or longer chart's newest bar opens
/// before the events of its own period: a date past the newest bar is not thereby still to come.
#[test]
fn an_event_after_the_newest_bar_but_before_today_is_not_upcoming() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let (drawn, _) = shapes_of(&mut harness);
    harness.pointer = Some(letters(&drawn, "D")[1]);
    let shown = frames(&mut harness, 3);
    assert!(says(&shown, "Dividend"));
    assert!(!says(&shown, "Upcoming"));
}

/// Heikin Ashi builds its bars, but one per candle, so a date past the newest keeps its slot.
#[test]
fn an_announced_dividend_keeps_its_slot_on_heikin_ashi() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness.card.appearance_mut().style.chart_type = ChartType::HeikinAshi;
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let (drawn, _) = shapes_of(&mut harness);
    assert_eq!(letters(&drawn, "D").len(), 2);
}

/// An armed tool, and the cursors that use the press themselves, come before a marker.
#[test]
fn a_marker_leaves_the_pointer_to_an_armed_tool() {
    use crate::model::{CursorMode, Tool};
    for (tool, cursor) in [
        (Tool::TrendLine, CursorMode::Cross),
        (Tool::Cursor, CursorMode::Eraser),
        (Tool::Cursor, CursorMode::Demonstration),
    ] {
        let (mut harness, actions) = stock(ChartCanvas::default());
        harness
            .card
            .set_corporate_events(Some(Arc::new(actions)), None);
        let marker = marker_at(&mut harness, "D");
        harness.tool = tool;
        harness.card.set_cursor_mode(cursor);
        harness.pointer = Some(marker);
        let pointed = frames(&mut harness, 3);
        press(&mut harness);
        let pressed = frames(&mut harness, 3);
        assert!(!says(&pointed, "Dividend"), "{tool:?} {cursor:?}");
        assert!(!says(&pressed, "Dividend"), "{tool:?} {cursor:?}");
    }
}

/// The 8-K is out on the replay's day and the 10-Q only the next morning.
#[test]
fn a_replay_popover_does_not_show_a_report_not_yet_filed() {
    let (mut harness, _) = stock(ChartCanvas::default());
    let mut candles = harness.candles.clone();
    for candle in &mut candles {
        candle.close_time = candle.open_time + DAY_MS - 1;
    }
    let mut company = company(&candles[280]);
    // Announced before the open, so the announcement is known on its own day's bar.
    company.filings[1].accepted_ms -= 10 * 3_600_000;
    harness.candles = candles[..281].to_vec();
    harness
        .card
        .set_corporate_events(None, Some(Arc::new(company)));
    harness
        .card
        .set_series_cutoff(Some(harness.candles[280].open_time));
    let marker = marker_at(&mut harness, "E");
    harness.pointer = Some(marker);
    frames(&mut harness, 3);
    press(&mut harness);
    let shown = frames(&mut harness, 3);
    assert!(says(&shown, "Open SEC filing (8-K)"));
    assert!(says(&shown, "Not yet reported"));
    assert!(!says(&shown, "10-Q"));
    assert!(!says(&shown, "Interim report"));
}

/// A marker takes the presses made on it, not a drag that merely ends there: a drawing dropped
/// on an earnings or split date stays where it was put.
#[test]
fn a_drawing_dropped_on_a_marker_keeps_its_new_place() {
    use crate::model::drawings::DrawingCommand;
    use crate::model::{Anchor, Drawing, Tool};

    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let anchor = Anchor {
        time_ms: harness.candles[260].open_time,
        price: harness.candles[260].close,
    };
    let style = Tool::VerticalLine.default_style();
    harness.drawings =
        vec![Drawing::sample(Tool::VerticalLine, 1, &[anchor], style).expect("builds")];
    let split = marker_at(&mut harness, "S");
    let probe = harness.card.probe.expect("a plot");
    let slot = (260 - probe.start) as f32;
    let line = Pos2::new(
        probe.plot.left() + probe.slot_width * (slot + 0.5 + probe.lead),
        probe.plot.center().y,
    );
    harness.pointer = Some(line);
    frames(&mut harness, 2);
    harness.button = Some(true);
    harness.frame();
    for step in 1..=4 {
        harness.pointer = Some(line + (split - line) * (step as f32 / 4.0));
        harness.frame();
    }
    harness.button = Some(false);
    harness.frame();
    harness.frame();
    assert!(
        harness.commands.iter().any(
            |command| matches!(command, DrawingCommand::ReplaceUnchanged(moved)
                if moved.iter().any(|(_, to)| to.id() == 1))
        ),
        "the drag was dropped: {} commands",
        harness.commands.len()
    );
}

/// While a script asks for a point, the whole plot is the answer, the foot of it included: a marker
/// there must not take the press for itself.
#[test]
fn a_press_on_a_marker_while_a_point_is_asked_picks_the_point() {
    use super::points::{PickView, SetupEvent, SetupView};
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let split = marker_at(&mut harness, "S");
    harness.card.set_setup_view(SetupView {
        press_spent: false,
        pending: Vec::new(),
        pick: Some(PickView {
            script: 7,
            axes: degenview_pine::inputs::points::PointAxes::Price("p".into()),
            pane: None,
            picked: Vec::new(),
            prompt: None,
        }),
    });
    harness.pointer = Some(split);
    frames(&mut harness, 2);
    press(&mut harness);
    let picked = harness
        .card
        .take_setup_events()
        .iter()
        .any(|event| matches!(event, SetupEvent::Picked { .. }));
    assert!(picked);
    harness.pointer = Some(split - eframe::egui::vec2(0.0, 150.0));
    assert!(!says(&frames(&mut harness, 3), "Forward split"));
}

#[test]
fn a_half_placed_measurement_survives_a_marker_under_the_pointer() {
    let (mut harness, actions) = stock(ChartCanvas::default());
    harness
        .card
        .set_corporate_events(Some(Arc::new(actions)), None);
    let split = marker_at(&mut harness, "S");
    harness.modifiers = egui::Modifiers::SHIFT;
    harness.pointer = Some(split + eframe::egui::vec2(-160.0, -120.0));
    frames(&mut harness, 2);
    harness.tap = true;
    harness.frame();
    harness.modifiers = egui::Modifiers::NONE;
    assert!(harness.card.measure_drawing().is_some());

    // Its second point can be set on a marker, which says nothing meanwhile.
    harness.pointer = Some(split);
    let pointed = frames(&mut harness, 4);
    assert!(!says(&pointed, "Forward split"));
    assert!(harness.card.measure_drawing().is_some(), "still there");
    press(&mut harness);
    harness.pointer = Some(split + eframe::egui::vec2(-160.0, -120.0));
    let away = frames(&mut harness, 8);
    assert!(harness.card.measure_drawing().is_some(), "it stays");
    assert!(!says(&away, "Ratio"), "the click pinned nothing");
}

#[test]
fn a_marker_is_as_important_as_the_most_important_release_it_holds() {
    let mut harness = Harness::new(ChartCanvas::default());
    let mut held = two_releases(&weekdays(2)[0]);
    held[0].importance = Importance::Medium;
    harness.card.set_releases(Some(Arc::new(held)), vec!["us"]);
    let marker = |indices: &[usize]| Marker {
        kind: EventKind::Economic,
        x: 0.0,
        row: 0,
        events: indices
            .iter()
            .map(|&index| EventRef {
                kind: EventKind::Economic,
                day: Day::from_epoch_days(0),
                public_ms: Some(0),
                index,
            })
            .collect(),
    };
    assert_eq!(
        harness.card.marker_importance(&marker(&[0])),
        Importance::Medium
    );
    assert_eq!(
        harness.card.marker_importance(&marker(&[0, 1])),
        Importance::High
    );
}
