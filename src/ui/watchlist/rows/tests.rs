use super::*;
use crate::model::watchlist::WatchlistColumn;
use crate::model::watchlist::quote::WatchlistQuote;
use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui::Pos2;

fn item(source: DataSource, symbol: &str, name: &str, label: &str) -> WatchlistInstrument {
    WatchlistInstrument::new(InstrumentId::new(source, symbol), name, label)
}

/// One row as drawn: its height and every piece of text on it.
fn drawn(display: &WatchlistDisplaySettings, quote: &WatchlistQuote) -> (f32, Vec<(String, f32)>) {
    let (height, shapes) = painted(display, quote);
    let texts = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                text.pos.x + text.galley.size().x,
            )),
            _ => None,
        })
        .collect();
    (height, texts)
}

/// One row as drawn: its height and every shape on it.
fn painted(display: &WatchlistDisplaySettings, quote: &WatchlistQuote) -> (f32, Vec<egui::Shape>) {
    let stock = item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL");
    let flags = Flags::default();
    let lookup = |_: &InstrumentId| Some(quote.clone());
    let mut height = 0.0;
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 200.0))),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let style = RowStyle {
            display,
            flags: &flags,
            quote: &lookup,
            trend: None,
            selected: false,
            dragged: false,
            divider: false,
        };
        height = instrument_row(ui, &stock, &style).rect.height();
    });
    output.textures_delta.clear();
    let shapes = output.shapes.into_iter().map(|clipped| clipped.shape);
    (height, shapes.collect())
}

fn pre_market() -> WatchlistQuote {
    WatchlistQuote {
        last: Some(348.5),
        extended: Some(ExtendedQuote {
            session: ExtendedSession::Pre,
            price: 348.5,
            timestamp_ms: 0,
            regular_close: 352.27,
            previous_close: Some(354.05),
            regular_close_ms: 0,
        }),
        ..WatchlistQuote::default()
    }
}

fn ends(texts: &[(String, f32)], wanted: &str) -> Vec<f32> {
    texts
        .iter()
        .filter(|(text, _)| text == wanted)
        .map(|(_, end)| *end)
        .collect()
}

#[test]
fn an_extended_price_goes_under_last_and_its_move_under_the_change_columns() {
    let mut display = WatchlistDisplaySettings::default();
    let (height, texts) = drawn(&display, &pre_market());
    assert_eq!(height, ROW_HEIGHT_WITH_SUBTITLE + EXTENDED_LINE_HEIGHT);
    // The price ends where the close above it does, the percent at the column's edge.
    assert!((ends(&texts, "348.50")[0] - ends(&texts, "352.27")[0]).abs() < 0.5);
    assert!(ends(&texts, "-1.07%")[0] > ends(&texts, "352.27")[0] + 40.0);
    // The amount has no place until its column is shown.
    assert!(ends(&texts, "-3.77").is_empty(), "{texts:?}");
    display.set_column(WatchlistColumn::Change, true);
    assert_eq!(ends(&drawn(&display, &pre_market()).1, "-3.77").len(), 1);
}

#[test]
fn an_icon_not_a_word_leads_the_extended_price() {
    let (_, shapes) = painted(&WatchlistDisplaySettings::default(), &pre_market());
    let words = shapes.iter().any(
        |shape| matches!(shape, egui::Shape::Text(text) if text.galley.text().contains("Pre")),
    );
    assert!(!words);
    // The dot by the name, and the sun's disc below it in the same colour.
    let discs: Vec<&egui::epaint::CircleShape> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Circle(circle) => Some(circle),
            _ => None,
        })
        .collect();
    let dot = discs.iter().find(|disc| disc.radius == 2.5).expect("dot");
    let sun = discs
        .iter()
        .any(|disc| disc.fill == dot.fill && disc.center.y > dot.center.y + 8.0);
    assert!(sun, "{discs:?}");
}

/// Where a pre-market row draws the sun's disc.
fn sun_centre() -> Pos2 {
    let (_, shapes) = painted(&WatchlistDisplaySettings::default(), &pre_market());
    shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Circle(circle) if circle.center.y > 30.0 && circle.radius < 2.0 => {
                Some(circle.center)
            }
            _ => None,
        })
        .expect("the sun's disc")
}

/// What hovering the row at `pointer` shows once the tooltip is up: every text and where it
/// starts.
fn hint_at(pointer: Pos2) -> Vec<(String, Pos2)> {
    let display = WatchlistDisplaySettings::default();
    let stock = item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL");
    let flags = Flags::default();
    let lookup = |_: &InstrumentId| Some(pre_market());
    let ctx = egui::Context::default();
    ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let mut texts = Vec::new();
    for frame in 0..4 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 200.0))),
            time: Some(f64::from(frame)),
            events: vec![egui::Event::PointerMoved(pointer)],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let style = RowStyle {
                display: &display,
                flags: &flags,
                quote: &lookup,
                trend: None,
                selected: false,
                dragged: false,
                divider: false,
            };
            instrument_row(ui, &stock, &style);
        });
        output.textures_delta.clear();
        texts = output
            .shapes
            .into_iter()
            .filter_map(|clipped| match clipped.shape {
                egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos)),
                _ => None,
            })
            .collect();
    }
    texts
}

#[test]
fn pointing_at_the_session_icon_names_the_session() {
    let sun = sun_centre();
    let on_icon = hint_at(sun);
    let (_, at) = on_icon
        .iter()
        .find(|(text, _)| text == "Pre-market")
        .unwrap_or_else(|| panic!("{on_icon:?}"));
    // It hangs from the icon, and the row's own hint stays away.
    assert!((at.x - sun.x).abs() < 60.0, "{at:?} {sun:?}");
    assert!(!on_icon.iter().any(|(text, _)| text.contains("ALPACA:AAPL")));
    // Anywhere else the row's own hint stays.
    let elsewhere = hint_at(Pos2::new(60.0, 20.0));
    assert!(
        elsewhere
            .iter()
            .any(|(text, _)| text.contains("ALPACA:AAPL")),
        "{elsewhere:?}"
    );
}

#[test]
fn a_click_on_the_session_icon_is_the_rows() {
    let display = WatchlistDisplaySettings::default();
    let stock = item(DataSource::Alpaca, "AAPL", "Apple Inc.", "AAPL");
    let flags = Flags::default();
    let lookup = |_: &InstrumentId| Some(pre_market());
    let ctx = egui::Context::default();
    let sun = sun_centre();
    let button = |pressed| egui::Event::PointerButton {
        pos: sun,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut clicked = false;
    let frames = [
        vec![egui::Event::PointerMoved(sun)],
        vec![button(true)],
        vec![button(false)],
    ];
    for events in frames {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(420.0, 200.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let style = RowStyle {
                display: &display,
                flags: &flags,
                quote: &lookup,
                trend: None,
                selected: false,
                dragged: false,
                divider: false,
            };
            clicked |= instrument_row(ui, &stock, &style).clicked();
        });
        output.textures_delta.clear();
    }
    assert!(clicked);
}

#[test]
fn the_percent_follows_the_price_when_there_is_no_change_column() {
    let mut display = WatchlistDisplaySettings::default();
    display.set_column(WatchlistColumn::ChangePercent, false);
    let (_, texts) = drawn(&display, &pre_market());
    assert!((ends(&texts, "-1.07%")[0] - ends(&texts, "352.27")[0]).abs() < 0.5);
}

#[test]
fn the_line_leaves_the_percent_to_its_column() {
    let mut display = WatchlistDisplaySettings::default();
    display.set_column(WatchlistColumn::ExtendedHours, true);
    let (_, texts) = drawn(&display, &pre_market());
    assert_eq!(ends(&texts, "348.50").len(), 1, "{texts:?}");
    assert_eq!(ends(&texts, "-1.07%").len(), 1, "{texts:?}");
}

#[test]
fn rows_without_a_place_or_a_price_for_the_line_are_as_before() {
    let default = WatchlistDisplaySettings::default();
    let regular = WatchlistQuote {
        extended: None,
        ..pre_market()
    };
    let (height, texts) = drawn(&default, &regular);
    assert_eq!(height, ROW_HEIGHT_WITH_SUBTITLE);
    assert!(ends(&texts, "Pre").is_empty(), "{texts:?}");

    let mut compact = default.clone();
    compact.shows_description = false;
    assert_eq!(drawn(&compact, &pre_market()).0, ROW_HEIGHT_COMPACT);

    let mut no_last = default;
    no_last.set_column(WatchlistColumn::Last, false);
    assert_eq!(drawn(&no_last, &pre_market()).0, ROW_HEIGHT_WITH_SUBTITLE);
}
