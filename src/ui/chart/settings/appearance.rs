//! The Appearance page: the price axis (scale, decimals, small prices) with its example prices,
//! the date axis with its example date and time, and the line colours with their preview.

use super::{ChartSettingsAction, ChartSettingsContext, templates};
use crate::i18n::{tr, tr_n};
use crate::model::chart::price_format::MAX_DECIMALS;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::{ChartAppearance, DateFormat, PriceFormat, SmallPrices, TimeFormat};
use crate::store::SharedStore;
use crate::ui::chart::card::ChartCard;
use crate::ui::chart::settings::templates::TemplateState;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::card;
use crate::ui::theme;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Id, Layout, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2,
};

pub(super) fn appearance_page(
    ui: &mut Ui,
    c: &mut ChartSettingsContext,
    templates: &mut TemplateState,
) -> Option<ChartSettingsAction> {
    ui.spacing_mut().item_spacing.y = 8.0;
    if c.source.is_line_chart() {
        // A market drawn as a line has no chart types: its two colours are all there is to set.
        line_colors(ui, c, templates);
    } else {
        let store = c.store;
        super::style::show(
            ui,
            c.card,
            c.source,
            Id::unique(("chart-style", c.symbol)),
            |ui, card| templates::menu(ui, templates, store, card),
        );
    }

    ui.add_space(16.0);
    let scale = price_axis(ui, c.card, c.scale_mode, c.scale_inverted);
    ui.add_space(16.0);
    date_axis(ui, c.card);
    scale
}

/// What the price scale reads, for the line under the Scale picker.
pub(super) fn scale_hint(mode: PriceScaleMode) -> &'static str {
    match mode {
        PriceScaleMode::Regular => {
            tr!("The axis reads prices; equal price differences are equally tall.")
        }
        PriceScaleMode::Percent => {
            tr!("The change from the first bar shown, so 0% is that bar's close.")
        }
        PriceScaleMode::IndexedTo100 => {
            tr!("The first bar shown reads 100; the rest are 100 plus their change.")
        }
        PriceScaleMode::Logarithmic => {
            tr!("The axis reads prices; equal price ratios are equally tall.")
        }
    }
}

/// The words that name a sample price, read in the language in use.
type Caption = fn() -> &'static str;

/// The prices the example writes, each with what it stands for (the caption is a function so it
/// is read in the language in use).
pub(super) const PRICE_SAMPLES: [(Caption, f64); 3] = [
    (|| tr!("Large"), 67_432.19),
    (|| tr!("Small"), 0.123_456),
    (|| tr!("Tiny"), 0.000_002_78),
];

/// How the chart writes a price (axis, crosshair, readouts, rulers): how many decimal places, and
/// how a price under 0.001 reads, with a preview of the choice.
///
/// The scale mode is the chart's, not the look's: it is not in the appearance or its templates, so
/// a pick is handed back for the workspace to set, the way the corner menu and the shortcuts do.
pub(super) fn price_axis(
    ui: &mut Ui,
    card: &mut ChartCard,
    mode: PriceScaleMode,
    inverted: bool,
) -> Option<ChartSettingsAction> {
    let appearance = card.appearance();
    let (decimals, small) = (appearance.axis_decimals, appearance.axis_small_prices);
    card::section_title(
        ui,
        tr!("Price axis"),
        Some(tr!(
            "How prices are written on the axis, the crosshair and the readouts."
        )),
    );
    // The section title tightens the spacing for its own subtitle; the cards keep the page's.
    ui.spacing_mut().item_spacing.y = 8.0;
    let mut picked = None;
    card::card(
        ui,
        Icon::PriceScale,
        tr!("Scale"),
        Some(scale_hint(mode)),
        |ui| {
            let labels: Vec<String> = PriceScaleMode::ALL
                .iter()
                .map(|mode| mode.label().to_owned())
                .collect();
            let selected = PriceScaleMode::ALL
                .iter()
                .position(|candidate| *candidate == mode)
                .unwrap_or_default();
            if let Some(index) = kit::menu_picker_fitted(ui, 150.0, &labels, selected, true) {
                picked = Some(ChartSettingsAction::SetScaleMode(
                    PriceScaleMode::ALL[index],
                ));
            }
        },
    );
    card::card(
        ui,
        Icon::PriceScale,
        tr!("Invert scale"),
        Some(tr!("Prices grow downward instead of upward.")),
        |ui| {
            let mut on = inverted;
            if card::switch(ui, &mut on) {
                picked = Some(ChartSettingsAction::SetScaleInverted(on));
            }
        },
    );
    card::card(
        ui,
        Icon::Hash,
        tr!("Decimal places"),
        Some(&decimals_hint(decimals)),
        |ui| {
            let labels: Vec<String> = std::iter::once(tr!("Auto").to_owned())
                .chain((0..=MAX_DECIMALS).map(|places| places.to_string()))
                .collect();
            let selected = decimals.map_or(0, |places| usize::from(places) + 1);
            if let Some(index) = kit::menu_picker_fitted(ui, 90.0, &labels, selected, true) {
                card.appearance_mut().axis_decimals = index
                    .checked_sub(1)
                    .and_then(|places| u8::try_from(places).ok());
            }
        },
    );
    card::card_reserving(
        ui,
        Icon::Sliders,
        tr!("Small prices"),
        Some(&small_prices_hint(small)),
        200.0,
        |ui| {
            let labels: Vec<String> = SmallPrices::ALL
                .iter()
                .map(|style| format!("{}  {}", style.example(), style.label()))
                .collect();
            let selected = SmallPrices::ALL
                .iter()
                .position(|style| *style == small)
                .unwrap_or_default();
            if let Some(index) = kit::menu_picker_fitted(ui, 200.0, &labels, selected, true) {
                card.appearance_mut().axis_small_prices = SmallPrices::ALL[index];
            }
        },
    );
    price_preview(ui, card.price_format());
    picked
}

pub(super) fn decimals_hint(decimals: Option<u8>) -> String {
    match decimals {
        None => {
            tr!("Picks the precision from the price: 67,432, 12.35, 0.5864, 0.05864.").to_owned()
        }
        Some(places) => tr_n!(
            places,
            "Shows {count} decimal place on the price axis.",
            "Shows {count} decimal places on the price axis."
        ),
    }
}

pub(super) fn small_prices_hint(style: SmallPrices) -> String {
    match style {
        SmallPrices::ZeroCount => tr!(
            "Below 0.001 the small number counts the zeros after the point: 0.0₅278 is 0.00000278, whatever the decimal places."
        )
        .to_owned(),
        SmallPrices::Decimals => tr!(
            "Below 0.001 every zero is written out. Automatic places keep three digits after them."
        )
        .to_owned(),
    }
}

/// A card showing the sample prices as the chart will write them now: one tile each, the price
/// in the font of the chart's price axis under what it stands for.
fn price_preview(ui: &mut Ui, format: PriceFormat) {
    const TILE_HEIGHT: f32 = 58.0;
    const TILE_GAP: f32 = 10.0;
    let width = ui.available_width();
    kit::card_frame(false).show(ui, |ui| {
        ui.set_width(width - 28.0 - 2.0);
        // The header is a card's own: a tile, a title and a hint.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let (badge, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            kit::paint_card_badge(ui, badge, Icon::Eye);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(kit::text(
                    tr!("Example"),
                    12.0,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                ui.label(kit::text(
                    tr!("The same prices, written the way this chart will show them."),
                    10.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
        });
        ui.add_space(12.0);
        let count = PRICE_SAMPLES.len() as f32;
        let tile_width = (ui.available_width() - TILE_GAP * (count - 1.0)) / count;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = TILE_GAP;
            for (caption, sample) in PRICE_SAMPLES {
                let caption = caption();
                let (tile, _) =
                    ui.allocate_exact_size(vec2(tile_width, TILE_HEIGHT), Sense::hover());
                kit::paint_well(ui, tile, 10.0);
                let caption = kit::galley(
                    ui,
                    &caption.to_uppercase(),
                    kit::size::CAPTION - 1.0,
                    kit::SEMIBOLD,
                    theme::text_tertiary(),
                    tile_width - 28.0,
                );
                ui.painter()
                    .galley(tile.left_top() + vec2(14.0, 11.0), caption, Color32::WHITE);
                ui.painter().text(
                    tile.left_bottom() + vec2(14.0, -11.0),
                    Align2::LEFT_BOTTOM,
                    format.format(sample),
                    FontId::proportional(15.0),
                    theme::text_primary(),
                );
            }
        });
    });
}

/// How the chart writes a date and a time on the crosshair and the time tags, and the clock on
/// the time axis, with a preview. The date marks along the axis stay short. The card stores the
/// choice.
pub(super) fn date_axis(ui: &mut Ui, card: &mut ChartCard) {
    let appearance = card.appearance();
    let (date_format, time_format) = (appearance.date_format, appearance.time_format);
    card::section_title(
        ui,
        tr!("Date axis"),
        Some(tr!(
            "How dates and times are written on the crosshair and the time tags, and the clock on the time axis."
        )),
    );
    // The section title tightens the spacing for its own subtitle; the cards keep the page's.
    ui.spacing_mut().item_spacing.y = 8.0;
    card::card_reserving(
        ui,
        Icon::Calendar,
        tr!("Date format"),
        Some(date_format_hint(date_format)),
        200.0,
        |ui| {
            let labels: Vec<String> = DateFormat::ALL
                .iter()
                .map(|choice| format!("{}  {}", choice.example(), choice.label()))
                .collect();
            let selected = DateFormat::ALL
                .iter()
                .position(|candidate| *candidate == date_format)
                .unwrap_or_default();
            if let Some(index) = kit::menu_picker_fitted(ui, 200.0, &labels, selected, true) {
                card.appearance_mut().date_format = DateFormat::ALL[index];
            }
        },
    );
    card::card_reserving(
        ui,
        Icon::Clock,
        tr!("Time format"),
        Some(time_format_hint(time_format)),
        200.0,
        |ui| {
            let labels: Vec<String> = TimeFormat::ALL
                .iter()
                .map(|choice| format!("{}  {}", choice.example(), choice.label()))
                .collect();
            let selected = TimeFormat::ALL
                .iter()
                .position(|candidate| *candidate == time_format)
                .unwrap_or_default();
            if let Some(index) = kit::menu_picker_fitted(ui, 200.0, &labels, selected, true) {
                card.appearance_mut().time_format = TimeFormat::ALL[index];
            }
        },
    );
    date_preview(
        ui,
        card.appearance().date_format,
        card.appearance().time_format,
    );
}

pub(super) fn date_format_hint(format: DateFormat) -> &'static str {
    match format {
        DateFormat::Weekday => {
            tr!("The day of the week, then the day, a short month and a two-digit year.")
        }
        DateFormat::YearMonthDay => tr!("Year, month and day."),
        DateFormat::DayMonthYear => tr!("Day, month and year."),
        DateFormat::MonthDayYear => tr!("Month, day and year."),
        DateFormat::MonthDayYearWords => tr!("A short month, then the day and the year."),
    }
}

pub(super) fn time_format_hint(format: TimeFormat) -> &'static str {
    match format {
        TimeFormat::Hour24 => tr!("Hours from 00 to 23."),
        TimeFormat::Hour12 => tr!("Hours from 1 to 12, with AM or PM."),
    }
}

/// A card showing the sample date and time as the chart will write them now: one tile each.
fn date_preview(ui: &mut Ui, date_format: DateFormat, time_format: TimeFormat) {
    const TILE_HEIGHT: f32 = 58.0;
    const TILE_GAP: f32 = 10.0;
    let date = date_format.example();
    let time = time_format.example();
    let tiles = [(tr!("Date"), date.as_str()), (tr!("Time"), time.as_str())];
    let width = ui.available_width();
    kit::card_frame(false).show(ui, |ui| {
        ui.set_width(width - 28.0 - 2.0);
        // The header is a card's own: a tile, a title and a hint.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let (badge, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            kit::paint_card_badge(ui, badge, Icon::Eye);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(kit::text(
                    tr!("Example"),
                    12.0,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                ui.label(kit::text(
                    tr!("The same date and time, written the way this chart will show them."),
                    10.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
        });
        ui.add_space(12.0);
        let count = tiles.len() as f32;
        let tile_width = (ui.available_width() - TILE_GAP * (count - 1.0)) / count;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = TILE_GAP;
            for (caption, sample) in tiles {
                let (tile, _) =
                    ui.allocate_exact_size(vec2(tile_width, TILE_HEIGHT), Sense::hover());
                kit::paint_well(ui, tile, 10.0);
                let caption = kit::galley(
                    ui,
                    &caption.to_uppercase(),
                    kit::size::CAPTION - 1.0,
                    kit::SEMIBOLD,
                    theme::text_tertiary(),
                    tile_width - 28.0,
                );
                ui.painter()
                    .galley(tile.left_top() + vec2(14.0, 11.0), caption, Color32::WHITE);
                ui.painter().text(
                    tile.left_bottom() + vec2(14.0, -11.0),
                    Align2::LEFT_BOTTOM,
                    sample,
                    FontId::proportional(15.0),
                    theme::text_primary(),
                );
            }
        });
    });
}

/// The colours of a market drawn as a line (prediction markets, CoinMarketCap): where it rises
/// and where it falls, with a preview and "Reset Colors".
fn line_colors(ui: &mut Ui, c: &mut ChartSettingsContext, templates: &mut TemplateState) {
    card::section_title(
        ui,
        tr!("Colors"),
        Some(tr!("Used for rising and falling prices.")),
    );
    ui.spacing_mut().item_spacing.y = 8.0;
    card::card(
        ui,
        Icon::ArrowUpRight,
        tr!("Line up"),
        Some(tr!("Stretches where the price rises.")),
        |ui| color_well(ui, tr!("bullish"), &mut c.card.appearance_mut().bullish),
    );
    card::card(
        ui,
        Icon::ArrowDownRight,
        tr!("Line down"),
        Some(tr!("Stretches where the price falls.")),
        |ui| color_well(ui, tr!("bearish"), &mut c.card.appearance_mut().bearish),
    );
    preview_row(ui, c.card, c.store, templates);
}

/// The line colour preview, "Reset Colors" and the Templates menu: a rising and a falling run on
/// the window colour.
fn preview_row(
    ui: &mut Ui,
    card: &mut ChartCard,
    store: &SharedStore,
    templates: &mut TemplateState,
) {
    let appearance = card.appearance();
    let width = ui.available_width();
    kit::card_frame(false).show(ui, |ui| {
        ui.set_width(width - 28.0 - 2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let (well, _) = ui.allocate_exact_size(vec2(96.0 + 20.0, 56.0 + 20.0), Sense::hover());
            kit::paint_well(ui, well, 10.0);
            paint_preview(
                ui,
                well.shrink(10.0),
                rgb(appearance.bullish),
                rgb(appearance.bearish),
            );
            let text_width = (ui.available_width() - 120.0).max(120.0);
            let (title_size, detail_size) =
                (kit::size::SUBHEADLINE + 1.0, kit::size::CAPTION + 0.5);
            let line_height = |ui: &Ui, size: f32| {
                kit::galley(ui, "Ag", size, kit::REGULAR, Color32::WHITE, f32::INFINITY)
                    .size()
                    .y
            };
            let block = line_height(ui, title_size) + 3.0 + line_height(ui, detail_size);
            ui.allocate_ui(vec2(text_width, well.height()), |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                // Centre the two lines against the well.
                ui.add_space(((well.height() - block) / 2.0).max(0.0));
                ui.label(kit::text(
                    tr!("Preview"),
                    title_size,
                    kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                ui.label(kit::text(
                    tr!("The chart behind this window updates as you pick."),
                    detail_size,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Right to left: Templates first puts it after Reset Colors.
                templates::menu(ui, templates, store, card);
                if kit::push_button(ui, None, tr!("Reset Colors"), true).clicked() {
                    let defaults = ChartAppearance::default();
                    let appearance = card.appearance_mut();
                    appearance.bullish = defaults.bullish;
                    appearance.bearish = defaults.bearish;
                }
            });
        });
    });
}

/// `ColorPicker` as the macOS well, for a colour with no opacity. Edits the colour in place.
fn color_well(ui: &mut Ui, name: &str, color: &mut [u8; 3]) {
    if let Some(picked) = kit::color_well(
        ui,
        vec2(44.0, 24.0),
        name,
        rgb(*color),
        egui::color_picker::Alpha::Opaque,
    ) {
        *color = [picked.r(), picked.g(), picked.b()];
    }
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Two joined line runs, rising in `up` and falling in `down`, with every point a fraction of
/// `rect`.
fn paint_preview(ui: &Ui, rect: Rect, up: Color32, down: Color32) {
    let painter = ui.painter();
    let point = |x: f32, y: f32| {
        pos2(
            rect.left() + x * rect.width(),
            rect.top() + y * rect.height(),
        )
    };
    let stroke = |color| Stroke::new(2.25, color);
    let runs = [
        (
            up,
            [(0.04, 0.8), (0.2, 0.6), (0.34, 0.68), (0.5, 0.28)].as_slice(),
        ),
        (
            down,
            [(0.5, 0.28), (0.66, 0.42), (0.8, 0.3), (0.96, 0.82)].as_slice(),
        ),
    ];
    for (color, points) in runs {
        let points: Vec<_> = points.iter().map(|&(x, y)| point(x, y)).collect();
        painter.add(egui::Shape::line(points.clone(), stroke(color)));
        // Round joins and caps.
        for p in points {
            painter.circle_filled(p, 1.125, color);
        }
    }
}
