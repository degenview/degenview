//! Result rows and the grouped result well the portfolio pickers list markets in.

use super::artwork::result_icon;
use crate::model::watchlist::quote::market_price_text;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{SEMIBOLD, galley_words, size, text};
use crate::ui::{kit::source_logo, theme};
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use eframe::egui::{self, Color32, FontId, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

const RESULT_ROW_HEIGHT: f32 = 38.0;

const RESULT_COUNT_HEIGHT: f32 = 18.0;

const RESULT_COUNT_MIN_WIDTH: f32 = 30.0;

/// A result's price as the list and the banner write it: as the market's chart, watchlist row and
/// tab do (`1.736T` for a market cap, `55.48` for a dominance, a pair at its places, a tiny coin
/// with its zeros counted), in the currency the market is priced in.
pub(crate) fn price_text(result: &SearchResult, price: f64) -> String {
    let text = market_price_text(result.source, &result.full_symbol, price);
    if result.source.is_prediction_market() {
        return text;
    }
    crate::format::in_currency(
        &text,
        result
            .source
            .written_currency(&result.full_symbol)
            .as_deref(),
    )
}

pub(crate) fn same_market(a: &SearchResult, b: &SearchResult) -> bool {
    a.source == b.source && a.full_symbol == b.full_symbol
}

/// One search hit: logo (with the data source badged on its corner when `shows_source`), symbol
/// and price, and a check when selected.
pub(crate) fn result_row(
    ui: &mut Ui,
    result: &SearchResult,
    selected: bool,
    shows_source: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, RESULT_ROW_HEIGHT), Sense::click());
    let response = crate::ui::accessibility::label(response, &result.symbol);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    let fill = if selected {
        theme::selected_tint(false)
    } else if response.hovered() {
        theme::ink(15)
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, 8.0, fill);
    if selected {
        painter.rect_stroke(rect, 8.0, theme::selected_stroke(), StrokeKind::Inside);
    }
    let content = rect.shrink2(vec2(10.0, 5.0));
    let icon = Rect::from_min_size(
        pos2(content.left(), rect.center().y - 14.0),
        Vec2::splat(28.0),
    );
    result_icon(ui, icon, result);
    if shows_source {
        crate::ui::kit::source_badge(ui, icon, result.source);
    }

    let mut right = content.right();
    let check = Rect::from_center_size(pos2(right - 7.0, rect.center().y), Vec2::splat(14.0));
    if selected {
        icons::paint(painter, check, Icon::CheckCircleFill, theme::text_primary());
    }
    right = check.left() - 10.0;
    if let Some(price) = result.price {
        let label = painter.layout_no_wrap(
            price_text(result, price),
            FontId::monospace(size::CALLOUT - 0.5),
            theme::text_secondary(),
        );
        right -= label.size().x;
        painter.galley(
            pos2(right, rect.center().y - label.size().y / 2.0),
            label,
            theme::text_secondary(),
        );
        right -= 10.0;
    }
    let left = icon.right() + 10.0;
    let symbol = galley_words(
        ui,
        &result.symbol,
        size::BODY,
        SEMIBOLD,
        theme::text_primary(),
        right - left,
    );
    painter.galley(
        pos2(left, rect.center().y - symbol.size().y / 2.0),
        symbol,
        theme::text_primary(),
    );
    let response = if shows_source {
        response.on_hover_text(result.source.display_name())
    } else {
        response
    };
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The grouped result well over any `(source, hits)` sections.
pub(crate) fn source_groups(
    ui: &mut Ui,
    results: &[(DataSource, Vec<SearchResult>)],
    selected: &mut Option<SearchResult>,
) -> Option<SearchResult> {
    let mut commit = None;
    let height = ui.available_height();
    egui::Frame::new()
        .fill(theme::quaternary(0.25))
        .corner_radius(10.0)
        .stroke(Stroke::new(1.0, theme::ink(18)))
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(height - 10.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let width = ui.available_width();
                    let sections = results.len();
                    for (index, (source, list)) in results.iter().enumerate() {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.add_space(4.0);
                            ui.spacing_mut().item_spacing.x = 6.0;
                            source_logo::show(ui, *source, 14.0);
                            ui.label(text(
                                source.display_name(),
                                size::CAPTION + 0.5,
                                SEMIBOLD,
                                theme::text_secondary(),
                            ));
                            result_count_badge(ui, list.len());
                        });
                        ui.add_space(4.0);
                        for result in list {
                            let is_selected = selected
                                .as_ref()
                                .is_some_and(|picked| same_market(picked, result));
                            let response = result_row(ui, result, is_selected, false, width);
                            ui.add_space(2.0);
                            if response.double_clicked() {
                                commit = Some(result.clone());
                            } else if response.clicked() {
                                *selected = Some(result.clone());
                            }
                        }
                        if index + 1 < sections {
                            ui.add_space(4.0);
                            let (line, _) =
                                ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
                            ui.painter().hline(
                                line.shrink2(vec2(4.0, 0.0)).x_range(),
                                line.center().y,
                                Stroke::new(1.0, theme::separator()),
                            );
                        }
                    }
                    ui.add_space(6.0);
                });
        });
    commit
}

/// A compact, deliberately wide capsule for a provider's result count.
fn result_count_badge(ui: &mut Ui, count: usize) {
    let label = galley_words(
        ui,
        &count.to_string(),
        size::CAPTION,
        SEMIBOLD,
        theme::text_secondary(),
        f32::INFINITY,
    );
    let width = result_count_width(label.size().x);
    let (rect, _) = ui.allocate_exact_size(vec2(width, RESULT_COUNT_HEIGHT), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, RESULT_COUNT_HEIGHT / 2.0, theme::quaternary(0.9));
    painter.rect_stroke(
        rect,
        RESULT_COUNT_HEIGHT / 2.0,
        Stroke::new(1.0, theme::ink(20)),
        StrokeKind::Inside,
    );
    painter.galley(
        rect.center() - label.size() / 2.0,
        label,
        theme::text_secondary(),
    );
}

fn result_count_width(label_width: f32) -> f32 {
    (label_width + 16.0).max(RESULT_COUNT_MIN_WIDTH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::chart::picker_kit::widgets::selected_banner;

    fn market(source: DataSource, symbol: &str, price: f64) -> SearchResult {
        SearchResult {
            etf: false,
            price: Some(price),
            ..SearchResult::new(source, symbol, symbol)
        }
    }

    /// Every text one frame of `show` paints.
    fn painted(show: impl FnMut(&mut Ui)) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0))),
            ..Default::default()
        };
        let mut out = Vec::new();
        let mut show = show;
        for _ in 0..2 {
            out.clear();
            let mut output = ctx.run_ui(raw.clone(), |ui| show(ui));
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .for_each(|clipped| walk(&clipped.shape, &mut out));
        }
        out
    }

    fn row(result: &SearchResult) -> Vec<String> {
        painted(|ui| {
            result_row(ui, result, false, false, 400.0);
        })
    }

    fn banner(result: &SearchResult) -> Vec<String> {
        painted(|ui| selected_banner(ui, result, 500.0))
    }

    /// One market of each way a price is written, with the price text a row and the banner both
    /// show: as the market's chart, watchlist row and tab write it.
    fn kinds() -> [(SearchResult, &'static str); 6] {
        [
            // A dominance is a percent to two places (it read `55.4812`).
            (market(DataSource::CryptoCap, "BTC.D", 55.481_2), "55.48"),
            // A dollar market cap in units (it read `$1,736,116,730,239.00`).
            (
                market(DataSource::CryptoCap, "TOTAL", 1_736_116_730_239.0),
                "$1.736T",
            ),
            // A market quoted in places (it read `$1.0830`).
            (market(DataSource::Yahoo, "EURUSD=X", 1.082_95), "$1.08295"),
            // An ordinary coin (it read `$67,432.19`, and `0.500000` under a dollar).
            (market(DataSource::Binance, "BTCUSDT", 67_432.19), "$67,432"),
            (market(DataSource::Binance, "XRPUSDT", 0.5), "$0.5000"),
            // A tiny coin counts its zeros (it read `$0.00000278`).
            (
                market(DataSource::Binance, "PEPEUSDT", 0.000_002_78),
                "$0.0\u{2085}278",
            ),
        ]
    }

    #[test]
    fn a_result_price_is_written_as_its_market_writes_it() {
        for (result, text) in kinds() {
            assert_eq!(
                price_text(&result, result.price.unwrap()),
                text,
                "{}",
                result.symbol
            );
        }
    }

    #[test]
    fn a_result_row_shows_that_price() {
        for (result, text) in kinds() {
            let painted = row(&result);
            assert!(
                painted.iter().any(|painted| painted == text),
                "{}: {painted:?} lacks {text}",
                result.symbol
            );
        }
    }

    #[test]
    fn the_selected_banner_shows_that_price() {
        for (result, text) in kinds() {
            let painted = banner(&result);
            assert!(
                painted.iter().any(|painted| painted == text),
                "{}: {painted:?} lacks {text}",
                result.symbol
            );
        }
    }

    #[test]
    fn a_prediction_result_is_a_probability() {
        let chance = market(DataSource::Polymarket, "Will it?", 0.665);
        assert_eq!(price_text(&chance, 0.665), "66.5%");
        assert!(row(&chance).iter().any(|painted| painted == "66.5%"));
        assert!(banner(&chance).iter().any(|painted| painted == "66.5%"));
    }
}
