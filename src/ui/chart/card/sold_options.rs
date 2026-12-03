//! The options the IBKR account has sold, on the underlying's own chart: the band the shares have to
//! cover for the trade to break even — from the strike out to the strike plus the premium a call was
//! sold for, or in from a put's strike — from the bar it was sold on to the day it expires, with the
//! price the shares stood at when it was sold marked under it.
//!
//! They answer what the cost-basis line cannot — what a fall to the strike gives up, and where the
//! premium stops paying — so they carry no pointer behaviour and no menu: the IBKR tab is where a
//! statement is read, and where a wrong one is refreshed.
//!
//! The options are the statement's, not a live feed: a band moves when a new statement is read, and
//! nowhere else. A premium is the statement's cost basis of the short (what was paid a share, fees
//! included), and the sale is the earliest opening fill of that contract the statement holds; the
//! band stops at the close of the day the option expires on — and where that day is past the newest
//! bar, where it will stand — and a statement that dates no sale draws it from the plot's edge.

use super::frame::FrameData;
use super::*;
use crate::i18n::{datetime, tr};
use crate::model::chart::events;
use degenview_broker_core::SoldOption;
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::session;
use eframe::egui::{pos2, vec2};

/// The gap between a level and its label, and between a dot and the words beside it.
const MARGIN: f32 = 6.0;
const DOT_GAP: f32 = 5.0;
/// The label's padding either side of its words, and its height.
const PAD_X: f32 = 6.0;
const LABEL_HEIGHT: f32 = 17.0;
const FONT: f32 = 10.5;
/// The dot at the price the shares stood at when the option was sold.
const DOT_RADIUS: f32 = 3.0;
/// A dash, then a gap: the strike and the expiry are levels, read as such beside the chart's ink.
const DASH: f32 = 4.0;
const GAP: f32 = 4.0;

/// The price the shares stood at when the option was sold: where the dot goes, and what it says.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sale {
    pub at: Pos2,
    pub text: String,
}

/// One sold option where it lies on the plot this frame, in points: the strike, the far edge of the
/// band at breakeven, the bars it runs between, the words on its strike, and the sale.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Band {
    pub strike: f32,
    pub breakeven: f32,
    pub left: f32,
    pub right: f32,
    /// Whether `right` is the expiry's own bar, and not the plot's right edge: only then is the edge
    /// drawn, since the plot's own edge says nothing about when the option ends.
    pub expires: bool,
    pub text: String,
    pub sale: Option<Sale>,
}

impl ChartCard {
    /// The bands of this statement's short options on this chart's market, where each lies this
    /// frame. Empty for a chart that is not a market, a statement with no short options of it, and an
    /// option whose strike the plot does not show.
    pub(super) fn sold_bands(&self, data: &FrameData, view: &View, plot: Rect) -> Vec<Band> {
        if self.sold_options.is_empty() {
            return Vec::new();
        }
        let calendar = self.calendar(data);
        // A type that closes its bars by price movement has bars of its own: a moment names a
        // candle, which went into one of them.
        let by_price = data
            .constructed
            .filter(|built| !built.series.chart_type.is_time_based());
        let format = self.appearance.price_format();
        // The bar a moment of the statement stands in, as the bars this chart draws count them, and
        // how far along it.
        let bar_of = |at: i64| -> Option<(usize, f32)> {
            let (source, inside) = moment::bar_of_moment(at, data.candles, calendar?)?;
            match by_price {
                Some(built) => {
                    events::constructed_bar_of(source, &built.series.bars).map(|bar| (bar, 0.5))
                }
                None => Some((source, inside)),
            }
        };
        let mut bands: Vec<Band> = Vec::with_capacity(self.sold_options.len());
        for option in self.sold_options.iter() {
            let strike = view.scale.y(option.strike);
            if !strike.is_finite() || !plot.y_range().contains(strike) {
                continue;
            }
            let breakeven = view.scale.y(option.breakeven());
            if !breakeven.is_finite() {
                continue;
            }
            // The bar the shares stood in when the option was sold, and how far along it: the band
            // begins there, and the dot marks the same point.
            let sold = option
                .sold_at_ms
                .and_then(bar_of)
                .map(|(bar, inside)| (moment::x_of(plot, view, bar as f32 + inside), bar));
            // From the bar it was sold on — the plot's left edge when the statement dates no sale —
            // to the close of the day it expires on.
            let left = sold.map_or(plot.left(), |(x, _)| x.clamp(plot.left(), plot.right()));
            let (right, expires) = match by_price {
                // A chart of price movement keeps no time axis to count a day out along: its band
                // ends at the last bar it drew.
                Some(built) => bar_of(option.expiry_ms).map_or_else(
                    || {
                        (
                            moment::x_of(plot, view, built.series.bars.len() as f32),
                            false,
                        )
                    },
                    |(bar, _)| (moment::x_of(plot, view, bar as f32 + 1.0), true),
                ),
                None => {
                    let Some((bar, drawn)) = calendar.and_then(|calendar| {
                        moment::close_of_day(option.expiry_ms, data.candles, calendar)
                    }) else {
                        continue;
                    };
                    (moment::x_of(plot, view, bar), drawn)
                }
            };
            // An option the plot ends before, or one sold past the right edge: nothing of its life
            // is drawn.
            if right <= left {
                continue;
            }
            let sale = sold.and_then(|(x, bar)| {
                let price = data.bars.get(bar)?.close;
                let dot = pos2(x, view.scale.y(price));
                plot.contains(dot).then(|| Sale {
                    at: dot,
                    text: tr!("Sold at {price}", price = format.format(price)),
                })
            });
            bands.push(Band {
                strike,
                breakeven: breakeven.clamp(plot.top(), plot.bottom()),
                left,
                right: right.min(plot.right()),
                // The plot's own edge is not the day the option ends: only a drawn edge is marked.
                expires: expires && right <= plot.right(),
                text: text_of(option, format),
                sale,
            });
        }
        bands
    }
}

/// What a band's label says: how many contracts, the strike with the right they are, the premium a
/// share was sold for, and the day the option expires — `4 × 450C · 15.99 · Feb 19, 2027`.
pub(super) fn text_of(option: &SoldOption, format: PriceFormat) -> String {
    let (year, month, day) = civil_from_days(session::local_day(option.expiry_ms));
    format!(
        "{count} × {strike}{right} · {premium} · {expiry}",
        count = count(option.contracts),
        strike = strike_text(option.strike),
        right = option.right.letter(),
        premium = format.format(option.premium),
        expiry = datetime::date(year, month, day),
    )
}

/// A strike as a contract writes it: `450`, `202.5`, `0.5` — never `450.00`, which reads like a
/// price — and grouped where it runs to thousands.
fn strike_text(strike: f64) -> String {
    let text = format!("{strike:.3}");
    crate::format::group_thousands(text.trim_end_matches('0').trim_end_matches('.'))
}

/// Contracts as the statement holds them: `1`, `12`, `2.5`, never `1.0000`.
fn count(contracts: f64) -> String {
    let text = format!("{contracts:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Draws the bands over `plot`: the premium from the strike to breakeven, the strike and the day the
/// option expires as hairlines, the label on the strike, and the dot at the price the shares stood
/// at when it was sold. A label with no room left stays out; the level it names does not.
pub(in crate::ui) fn paint(painter: &egui::Painter, plot: Rect, bands: &[Band]) {
    let painter = painter.with_clip_rect(plot);
    let font = FontId::proportional(FONT);
    // Measured by the painter itself, so a pill is as wide as the words drawn in it.
    let places = placed(bands, plot, |text| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), theme::DOWN)
            .size()
            .x
    });
    let colour = theme::DOWN;
    for (band, (label, sale)) in bands.iter().zip(places) {
        let top = band.strike.min(band.breakeven);
        let bottom = band.strike.max(band.breakeven);
        painter.rect_filled(
            Rect::from_x_y_ranges(band.left..=band.right, top..=bottom),
            0.0,
            theme::with_alpha(colour, 0.10),
        );
        painter.line_segment(
            [
                pos2(band.left, band.breakeven),
                pos2(band.right, band.breakeven),
            ],
            Stroke::new(1.0, theme::with_alpha(colour, 0.35)),
        );
        painter.extend(Shape::dashed_line(
            &[pos2(band.left, band.strike), pos2(band.right, band.strike)],
            Stroke::new(1.0, theme::with_alpha(colour, 0.7)),
            DASH,
            GAP,
        ));
        if band.expires {
            painter.extend(Shape::dashed_line(
                &[
                    pos2(band.right, plot.top()),
                    pos2(band.right, plot.bottom()),
                ],
                Stroke::new(1.0, theme::with_alpha(colour, 0.45)),
                DASH,
                GAP,
            ));
        }
        let words = [
            (label, Some(band.text.as_str())),
            (sale, band.sale.as_ref().map(|sale| sale.text.as_str())),
        ];
        for (pill, text) in words {
            let (Some(pill), Some(text)) = (pill, text) else {
                continue;
            };
            // The plot's own backdrop under the tint, so the words read over a candle.
            painter.rect_filled(pill, 3.0, theme::with_alpha(theme::surface(), 0.75));
            painter.rect_filled(pill, 3.0, theme::with_alpha(colour, 0.14));
            painter.text(
                pos2(pill.left() + PAD_X, pill.center().y),
                Align2::LEFT_CENTER,
                text,
                font.clone(),
                colour,
            );
        }
        if let Some(sale) = &band.sale {
            painter.circle_filled(sale.at, DOT_RADIUS, colour);
        }
    }
}

/// Where each band's labels go: the one on its strike, and the one beside the dot at the price the
/// shares stood at when it was sold. `measure` is handed each label's text, so a caller that lays
/// the text out and a test that counts it both place them the same way.
fn placed(
    bands: &[Band],
    plot: Rect,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<(Option<Rect>, Option<Rect>)> {
    let mut taken: Vec<Rect> = Vec::with_capacity(bands.len() * 2);
    bands
        .iter()
        .map(|band| {
            // The strike's label starts at the band's own left edge, where the option began.
            let label = place(
                &band.text,
                band.left + MARGIN,
                band.strike,
                plot,
                &mut taken,
                &mut measure,
            );
            let sale = band.sale.as_ref().and_then(|sale| {
                place(
                    &sale.text,
                    sale.at.x + DOT_GAP,
                    sale.at.y,
                    plot,
                    &mut taken,
                    &mut measure,
                )
            });
            (label, sale)
        })
        .collect()
}

/// A label pill at `x` beside the level at `y`, above the level first and below it where there is no
/// room, inside the plot and clear of what is drawn already. `None` where neither side has room.
fn place(
    text: &str,
    x: f32,
    y: f32,
    plot: Rect,
    taken: &mut Vec<Rect>,
    measure: &mut impl FnMut(&str) -> f32,
) -> Option<Rect> {
    let width = measure(text) + 2.0 * PAD_X;
    // A label near the plot's right edge reads back over the band rather than past the plot.
    let left = x.min(plot.right() - width);
    let pill = [y - MARGIN - LABEL_HEIGHT, y + MARGIN]
        .into_iter()
        .map(|top| Rect::from_min_size(pos2(left, top), vec2(width, LABEL_HEIGHT)))
        .find(|pill| {
            plot.contains_rect(*pill) && taken.iter().all(|used| !used.intersects(*pill))
        })?;
    taken.push(pill);
    Some(pill)
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_broker_core::OptionRight;
    use degenview_market_core::calendar::days_from_civil;

    fn plot() -> Rect {
        Rect::from_min_size(pos2(100.0, 40.0), vec2(400.0, 300.0))
    }

    /// Six points a character, as the painter lays a label out.
    fn measure(text: &str) -> f32 {
        text.len() as f32 * 6.0
    }

    /// One band lying across the plot, its strike at `strike` and breakeven edge at `breakeven`.
    fn band(strike: f32, breakeven: f32) -> Band {
        Band {
            strike,
            breakeven,
            left: 200.0,
            right: 460.0,
            expires: true,
            text: "4 × 450C · 15.99 · Feb 19, 2027".to_owned(),
            sale: None,
        }
    }

    /// One short call of `strike`, sold for `premium` a share, expiring on 19 February 2027.
    fn option(strike: f64, premium: f64, contracts: f64) -> SoldOption {
        SoldOption {
            underlying: "AAPL".to_owned(),
            symbol: format!("AAPL  270219C{:08.0}", strike * 1000.0),
            conid: None,
            right: OptionRight::Call,
            strike,
            expiry_ms: session::at_local(days_from_civil(2027, 2, 19), session::OPEN_MS),
            contracts,
            premium,
            currency: "USD".to_owned(),
            sold_at_ms: None,
        }
    }

    #[test]
    fn the_strike_label_sits_above_its_level() {
        let places = placed(&[band(200.0, 180.0)], plot(), measure);
        let (label, sale) = places[0];
        let label = label.expect("room above the strike");
        assert!(label.bottom() <= 200.0 - MARGIN, "{label:?}");
        assert_eq!(label.left(), 200.0 + MARGIN, "at the band's own start");
        assert_eq!(sale, None, "an option the statement does not date");
    }

    #[test]
    fn a_strike_at_the_plot_s_top_keeps_its_label_below() {
        let top = plot().top();
        let (label, _) = placed(&[band(top, top + 20.0)], plot(), measure)[0];
        let label = label.expect("room below the strike");
        assert!(label.top() >= top, "{label:?}");
        assert!(label.top() <= top + MARGIN, "on the level it names");
    }

    /// Two strikes a few points apart would put one label over the other: the second steps below.
    #[test]
    fn a_label_steps_around_one_already_placed() {
        let places = placed(&[band(200.0, 220.0), band(206.0, 226.0)], plot(), measure);
        let first = places[0].0.expect("the first");
        let second = places[1].0.expect("the second");
        assert!(!first.intersects(second), "{first:?} {second:?}");
        assert!(second.top() > 206.0, "below its own strike: {second:?}");
    }

    /// Where both sides of a level are taken, the label stays out and the level is drawn alone.
    #[test]
    fn a_label_with_its_places_taken_is_left_out() {
        let places = placed(
            &[band(200.0, 210.0), band(202.0, 212.0), band(198.0, 208.0)],
            plot(),
            measure,
        );
        assert!(places[0].0.is_some(), "{places:#?}");
        assert!(places[1].0.is_some(), "{places:#?}");
        assert_eq!(places[2].0, None, "{places:#?}");
    }

    /// The candles of New York sessions `days`, an hour each from the open: seven bars a day.
    fn sessions(days: &[i64]) -> Vec<Kline> {
        days.iter()
            .flat_map(|&day| {
                (0..7).map(move |hour| {
                    let open_time = session::at_local(day, session::OPEN_MS + hour * 3_600_000);
                    let close = 100.0 + hour as f64;
                    Kline {
                        open_time,
                        close_time: open_time + 3_600_000 - 1,
                        open: close,
                        high: close + 2.0,
                        low: close - 2.0,
                        close,
                        volume: 1.0,
                    }
                })
            })
            .collect()
    }

    /// `candles` on a card of an hour's bars, drawn at the plot `plot()` and framed by a source
    /// whose bars follow the session: what `sold_bands` reads of a frame.
    fn framed(candles: &[Kline]) -> (ChartCard, View) {
        let mut card = ChartCard::default();
        card.set_timeframe(Timeframe::HOUR_1);
        let view = card
            .view(
                card.framing(),
                candles,
                (plot(), 0.0),
                PriceScaleMode::Regular,
                ChartType::Candles,
            )
            .expect("a view of the candles");
        (card, view)
    }

    /// A frame of `candles`, drawn as the chart draws them.
    fn frame<'a>(candles: &'a [Kline], indicators: &'a IndicatorConfig) -> FrameData<'a> {
        FrameData {
            symbol: "AAPL",
            source: DataSource::Yahoo,
            line: false,
            chart_type: ChartType::Candles,
            scale_mode: PriceScaleMode::Regular,
            candles,
            bars: candles,
            constructed: None,
            outputs: &[],
            indicators,
            countdown: None,
            extended: None,
        }
    }

    #[test]
    fn a_sale_names_the_price_beside_its_dot() {
        let mut sold = band(200.0, 180.0);
        sold.sale = Some(Sale {
            at: pos2(300.0, 150.0),
            text: "Sold at 187.40".to_owned(),
        });
        let (label, sale) = placed(&[sold], plot(), measure)[0];
        let label = label.expect("the strike's");
        let sale = sale.expect("the sale's");
        assert!(!label.intersects(sale), "{label:?} {sale:?}");
        assert_eq!(sale.left(), 300.0 + DOT_GAP);
        assert!(sale.bottom() <= 150.0, "above the dot it names: {sale:?}");
    }

    /// What a band says: the contracts, the strike with the right they are, the premium a share was
    /// sold for, and the day the option expires in the language in use.
    #[test]
    fn a_label_names_the_contract_and_what_it_was_sold_for() {
        let text = text_of(&option(450.0, 15.99, 4.0), PriceFormat::AUTO);
        assert!(text.starts_with("4 × "), "{text}");
        assert!(text.contains("450C"), "{text}");
        assert!(text.contains("15.99"), "{text}");
        assert!(
            text.ends_with(&datetime::date(2027, 2, 19)),
            "the expiry, in the language in use: {text}"
        );
        // A quarter of a contract is written as such, and one contract is not `1.0000`.
        assert!(text_of(&option(450.0, 15.99, 1.0), PriceFormat::AUTO).starts_with("1 × "));
        assert!(text_of(&option(450.0, 15.99, 0.25), PriceFormat::AUTO).starts_with("0.25 × "));
    }

    /// The band is painted, not only laid out: what the frame wrote carries its words.
    #[test]
    fn a_band_paints_its_label() {
        let ctx = egui::Context::default();
        let bands = [band(200.0, 180.0)];
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), plot(), &bands);
        });
        output.textures_delta.clear();
        let texts = crate::ui::chart::painted_text::of(&output);
        assert!(
            texts.iter().any(|text| *text == bands[0].text),
            "{texts:#?}"
        );
    }
    /// A band runs to the close of the day its option expires on, and stops there: the bars after
    /// that day are the shares', not the contract's.
    #[test]
    fn a_band_ends_at_the_close_of_the_day_its_option_expires_on() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, view) = framed(&candles);
        let mut sold = option(104.0, 1.0, 1.0);
        // Sold on the second session's open, expiring at that session's close.
        sold.sold_at_ms = Some(candles[7].open_time + 20 * 60_000);
        sold.expiry_ms = session::at_local(first + 1, session::OPEN_MS);
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));

        let bands = card.sold_bands(&data, &view, plot());
        assert_eq!(bands.len(), 1, "{bands:#?}");
        let band = &bands[0];
        // Seven bars a session: the third session's first bar is where the second ends.
        assert_eq!(band.right, moment::x_of(plot(), &view, 14.0), "{band:#?}");
        assert!(band.right < plot().right(), "short of the plot's edge");
        assert!(band.expires, "the day is drawn: {band:#?}");
        assert!(
            band.left < band.right,
            "it begins where it was sold: {band:#?}"
        );
        let sale = band.sale.as_ref().expect("a statement dated sale");
        assert_eq!(sale.at.x, band.left, "the dot is where the band begins");
    }

    /// An option that outlives the chart's newest bar ends where its day will stand, not at the
    /// plot's own edge, which says nothing about when it expires.
    #[test]
    fn a_band_of_an_option_expiring_later_ends_where_that_day_will_stand() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, view) = framed(&candles);
        let mut sold = option(104.0, 1.0, 1.0);
        sold.sold_at_ms = Some(candles[7].open_time + 20 * 60_000);
        sold.expiry_ms = session::at_local(first + 9, session::OPEN_MS);
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));

        let bands = card.sold_bands(&data, &view, plot());
        let band = &bands[0];
        assert!(
            band.right > moment::x_of(plot(), &view, candles.len() as f32),
            "past the newest bar: {band:#?}"
        );
        assert!(!band.expires, "the day is still to come: {band:#?}");
    }

    /// The bands as a person sees them, beside the cost-basis line and the fills of the same
    /// statement. Run by hand with `DEGENVIEW_GALLERY_DIR` set:
    /// `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib gallery_of_sold_options -- --ignored`
    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_sold_options() {
        use crate::ui::chart::card::canvas_tests::{Harness, SIZE};
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::AppTheme;
        use degenview_broker_core::{Trade, TradeSide};
        if gallery_dir().is_none() {
            return;
        }
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut harness = Harness::new(crate::model::ChartCanvas::default());
            let bars = harness.candles.clone();
            // Two options sold in the window: an out-of-the-money call above the market, and a put
            // under it, both expiring on the chart's last bar. Each band stops at the close of its
            // expiry day rather than at the plot's edge.
            let contract =
                |strike: f64, right: OptionRight, premium: f64, contracts: f64, index: usize| {
                    SoldOption {
                        underlying: "AAPL".to_owned(),
                        symbol: format!("AAPL  270219C{:08.0}", strike * 1000.0),
                        conid: None,
                        right,
                        strike,
                        expiry_ms: bars[296].open_time,
                        contracts,
                        premium,
                        currency: "USD".to_owned(),
                        sold_at_ms: Some(bars[index].open_time + 20 * 60_000),
                    }
                };
            let options = vec![
                contract(265.0, OptionRight::Call, 6.5, 3.0, 270),
                contract(235.0, OptionRight::Put, 4.0, 1.0, 280),
            ];
            harness
                .card
                .set_sold_options(Arc::from(options.into_boxed_slice()));
            harness.card.set_cost_basis(Some(bars[260].close));
            let fills: Vec<Trade> = [(284, TradeSide::Buy), (292, TradeSide::Sell)]
                .into_iter()
                .map(|(index, side)| Trade {
                    account: "U1234567".to_owned(),
                    conid: Some(26_576_808),
                    symbol: "AAPL".to_owned(),
                    category: degenview_broker_core::AssetCategory::Stock,
                    currency: "USD".to_owned(),
                    side,
                    quantity: 100.0,
                    price: bars[index].close,
                    at_ms: bars[index].open_time + 20 * 60_000,
                })
                .collect();
            harness
                .card
                .set_ibkr_trades(Arc::from(fills.into_boxed_slice()));
            let mut screen = Screen::new(SIZE);
            crate::ui::theme::apply(&screen.ctx, app_theme);
            let mut draw = |screen: &mut Screen| {
                let (card, candles) = (&mut harness.card, &harness.candles);
                let (indicators, source) = (&harness.indicators, harness.source);
                screen.run(Vec::new(), |ui| {
                    let mut drawing =
                        crate::ui::DrawingFrame::new(&[], crate::model::Tool::Cursor, None, 1)
                            .with_view(Timeframe::HOUR_1, false);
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
                        false,
                        None,
                        PriceScaleMode::Regular,
                        source,
                        indicators,
                        None,
                        1,
                        &mut drawing,
                        &mut replay,
                    );
                })
            };
            let mut output = draw(&mut screen);
            for _ in 0..3 {
                output = draw(&mut screen);
            }
            screen.save(&format!("ibkr-sold-options-{theme_name}"), output);
        }
    }
}
