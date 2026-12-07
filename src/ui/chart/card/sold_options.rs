//! The options the IBKR account has sold, on the underlying's own chart: the band the shares have to
//! cover for the trade to break even — from the strike out to the strike plus the premium a call was
//! sold for, or in from a put's strike — from the bar it was sold on to the day it expires, with the
//! price the shares stood at when it was sold marked under it, and joined to the strike twice over: a
//! hairline dropping from the dot to the level at the bar it was sold on, and one that bends out to
//! the strike where the band ends. The dot and the level are the two ends of one trade, and the joins
//! between them are the trade's shape: they are drawn wherever they cross the plot, so a pan or a
//! zoom that carries the dot off the plot — or pushes the strike out of its height — still shows the
//! trade, and only the dot, the level it climbs to and their words go.
//!
//! A call's band is drawn in the green of an up candle and a put's in the red of a down one, which is
//! what tells the two apart where they cross. An option the account has closed is drawn the same way
//! and faint, its band stopping where it ended, so a chart of the shares holds the whole record of
//! what was written against them and what is still running; its label says what it was sold for,
//! what it was bought back at and what it made, and the day at the band's end is the option's expiry
//! while it runs and the day it was closed once it has. No hairline runs down the plot at that end: a
//! running trade's expiry is a date the shares still have to meet, and the day a trade was bought
//! back is only where it stopped.
//!
//! They answer what the cost-basis line cannot — what a fall to the strike gives up, and where the
//! premium stops paying — so they carry no pointer behaviour and no menu: the IBKR tab is where a
//! statement is read, and where a wrong one is refreshed.
//!
//! The options are the statement's, not a live feed: a band moves when a new statement is read, and
//! nowhere else. A premium is the statement's cost basis of the short (what was paid a share, fees
//! included) or, for an option the statement holds only fills of, the price it was sold at; the sale
//! is the fill that opened the short the statement ends on; the band stops at the close of the day
//! the option expires on — and where that day is past the newest bar, where it will stand — and a
//! statement that dates no sale draws it from the plot's edge.

use super::frame::FrameData;
use super::*;
use crate::i18n::{datetime, tr};
use crate::model::chart::events;
use degenview_broker_core::{OptionRight, SoldOption};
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
/// How faint a closed option is drawn, and how far its words fade with it: the words are what a
/// person reads, so they keep more of themselves than the band under them.
const CLOSED_FADE: f32 = 0.45;
const CLOSED_WORDS: f32 = 0.7;

/// The price the shares stood at when the option was sold: where the dot goes, and what it says. The
/// point is where the trade's sale lies on the plot this frame, which a pan or a zoom may carry off
/// it: the dot and its words are drawn only where the plot holds them, and the joins that start
/// here are drawn all the same.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sale {
    pub at: Pos2,
    pub text: String,
}

/// One sold option where it lies on the plot this frame, in points: the strike, the far edge of the
/// band at breakeven, the bars its trade ran between, the words on its strike, the day it ends, and
/// the sale.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Band {
    /// Whether the contracts are calls or puts: what the band's colour says.
    pub kind: OptionRight,
    /// The strike's own level this frame, which a zoom may carry above or below the plot: the curve
    /// is laid out to it and the plot clips what falls past its edges.
    pub strike: f32,
    /// Where the trade breaks even, a level of the trade's like the strike and never one bent to the
    /// plot: the fill and its hairline are cut by the plot's edge.
    pub breakeven: f32,
    /// Where the band begins: the bar it was sold on, held at the plot's own left edge when a pan
    /// carries that bar off it, so the label beside it still stands where it is read.
    pub left: f32,
    /// Where the trade ends — the day the option expires, or the day it was closed — which a pan or
    /// a zoom may put past the plot's right edge. The fill, the level and the curve are laid out to
    /// this point and the plot clips them, so a pan moves the picture and never the trade's shape.
    pub right: f32,
    /// Whether the day the option expires on is one the plot shows — its own bar, inside the plot,
    /// and not the plot's right edge, which says nothing about when the option ends — and so is
    /// marked with a hairline down the plot. A trade the account has closed marks none: its band ends
    /// on the day it was bought back, which is no level of the chart's.
    pub expires: bool,
    /// Whether the account has closed the option: its band is drawn faint.
    pub closed: bool,
    /// What the band says at its start: the contract, the premium and, once closed, what it made.
    pub title: String,
    /// The day the band ends — the option's expiry while it runs, the day it was closed once it has —
    /// read at the band's end.
    pub date: String,
    /// The dot at the price the shares stood at when the option was sold, which a hairline joins to
    /// the strike. Its point may lie outside the plot — a pan or a zoom — where the dot is not drawn
    /// and the joins from it still are.
    pub sale: Option<Sale>,
}

impl ChartCard {
    /// The bands of this statement's short options on this chart's market, where each lies this
    /// frame: a strike above or below the plot keeps its band, since the joins laid out to it still
    /// cross what the plot shows. Empty for a chart that is not a market, and a statement with no
    /// short options of it.
    pub(super) fn sold_bands(&self, data: &FrameData, view: &View, plot: Rect) -> Vec<Band> {
        if self.sold_options.is_empty() || !self.broker_marks.sold_options {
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
            // The strike is a level of the trade, not a point of the screen: a zoom that carries it
            // above or below the plot leaves the band here all the same, since the curve laid out to
            // it still crosses what the plot shows. The painter cuts what falls past the edges.
            let strike = view.scale.y(option.strike);
            if !strike.is_finite() {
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
            // From the bar it was sold on — the plot's left edge when the statement dates no sale, and
            // held at that edge when a pan carries the bar off it — to the bar the trade ends on: the
            // day it expires, or the moment it was closed, whichever came first. The end is the
            // trade's own, past the plot's right edge if a pan puts it there: clipping it at the edge
            // would redraw the trade's curve shorter with every pan.
            let left = sold.map_or(plot.left(), |(x, _)| x.clamp(plot.left(), plot.right()));
            let ends_at = option.ends_at();
            let (right, expires) = match by_price {
                // A chart of price movement keeps no time axis to count a day out along: its band
                // ends at the last bar it drew.
                Some(built) => bar_of(ends_at).map_or_else(
                    || {
                        (
                            moment::x_of(plot, view, built.series.bars.len() as f32),
                            false,
                        )
                    },
                    |(bar, _)| (moment::x_of(plot, view, bar as f32 + 1.0), true),
                ),
                None => {
                    let Some((bar, drawn)) = calendar
                        .and_then(|calendar| moment::close_of_day(ends_at, data.candles, calendar))
                    else {
                        continue;
                    };
                    (moment::x_of(plot, view, bar), drawn)
                }
            };
            // A trade whose life lies past either edge of the plot has nothing here to show.
            if right <= left || left >= plot.right() {
                continue;
            }
            // The sale is a bar of the shares and the price they stood at, not a point on the screen:
            // a pan or a zoom puts the dot outside the plot while the hairline it drops to the strike
            // and the curve out to the band's end still cross what the plot shows. The painter draws
            // the dot where the plot holds it.
            let sale = sold.and_then(|(x, bar)| {
                let price = data.bars.get(bar)?.close;
                Some(Sale {
                    at: pos2(x, view.scale.y(price)),
                    text: tr!("Sold at {price}", price = format.format(price)),
                })
            });
            bands.push(Band {
                kind: option.right,
                // The trade's own levels, wherever a zoom puts them: a band above or below the plot
                // is the painter's to cut, not the trade's to lose.
                strike,
                breakeven,
                left,
                right,
                // The plot's own edge is not the day the option ends: only a drawn edge inside the
                // plot is marked, and only while the trade runs — a closed trade's band ends on the
                // day it was bought back, so there is no day of its own to mark.
                expires: expires && right <= plot.right() && !option.is_closed(),
                closed: option.is_closed(),
                title: title_of(option, format),
                date: date_of(option),
                sale,
            });
        }
        bands
    }
}

/// What a band's label says at its start. A trade the account still holds short names how many
/// contracts, the strike and whether they are calls or puts, and the premium a share was sold for —
/// `4 × 450 Call · 15.99`. One the account has closed says the same and what the contracts were
/// bought back at, and what the trade made — `4 × 450 Call · 15.99 → 2.50 · +$5,396.00`. Each right
/// is a message of its own, so a language puts the words where it puts them. The day it ends is read
/// at the band's end instead ([`date_of`]).
pub(super) fn title_of(option: &SoldOption, format: PriceFormat) -> String {
    let (count, strike) = (count(option.contracts), strike_text(option.strike));
    let premium = format.format(option.premium);
    if let (Some(bought_back), Some(profit)) = (option.bought_back, option.profit()) {
        let (paid, made) = (
            format.format(bought_back),
            profit_text(profit, &option.currency),
        );
        return match option.right {
            OptionRight::Call => tr!(
                "{count} × {strike} Call · {premium} → {paid} · {made}",
                count = count,
                strike = strike,
                premium = premium,
                paid = paid,
                made = made
            ),
            OptionRight::Put => tr!(
                "{count} × {strike} Put · {premium} → {paid} · {made}",
                count = count,
                strike = strike,
                premium = premium,
                paid = paid,
                made = made
            ),
        };
    }
    match option.right {
        OptionRight::Call => tr!(
            "{count} × {strike} Call · {premium}",
            count = count,
            strike = strike,
            premium = premium
        ),
        OptionRight::Put => tr!(
            "{count} × {strike} Put · {premium}",
            count = count,
            strike = strike,
            premium = premium
        ),
    }
}

/// The day a band ends, in the language in use: the option's expiry while it runs, or the day it was
/// closed once it has — carried to its expiry, that is the expiry too. It is read at the band's end.
fn date_of(option: &SoldOption) -> String {
    let (year, month, day) = civil_from_days(session::local_day(option.ends_at()));
    datetime::date(year, month, day)
}

/// What a closed trade made, in the option's own currency and with the sign it made: `+$5,396.00`
/// won, `-$38.00` lost. A trade that ended where it began carries no sign.
fn profit_text(profit: f64, currency: &str) -> String {
    let amount = crate::format::amount(profit, currency);
    if profit > 0.0 {
        format!("+{amount}")
    } else {
        amount
    }
}

/// The colour a contract's band is drawn in: the green of an up candle for a call, which the shares
/// have to keep below, and the red of a down one for a put, which they have to stay above.
fn colour_of(kind: OptionRight) -> Color32 {
    match kind {
        OptionRight::Call => theme::UP,
        OptionRight::Put => theme::DOWN,
    }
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

/// Draws the bands over `plot`: the premium from the strike to breakeven, the strike as a hairline
/// and, while the trade runs, the day it expires down the plot, the label on the strike, the day the
/// band ends beside its end, and the dot at the price the shares stood at when it was sold, joined to
/// its strike by a line that drops at the sale's own bar and by a curve that reaches the level where
/// the band ends. The joins are laid out wherever they cross the plot, out to a strike above or below
/// it too; the dot, the strike's hairline, the band's fill and the words go only where the plot holds
/// them. A call's band is green and a put's red; one the account has closed is drawn faint and marks
/// no day. A label with no room left stays out; the level it names is cut by the plot's edge, never
/// bent to it.
pub(in crate::ui) fn paint(painter: &egui::Painter, plot: Rect, bands: &[Band]) {
    let painter = painter.with_clip_rect(plot);
    let font = FontId::proportional(FONT);
    // Measured by the painter itself, so a pill is as wide as the words drawn in it.
    let places = placed(bands, plot, |text| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), theme::text_primary())
            .size()
            .x
    });
    for (band, (label, date, sale)) in bands.iter().zip(places) {
        let colour = colour_of(band.kind);
        // A closed trade is the same trade, over: the band, its lines and its dot drawn faint, and
        // its words faded less, since the words are what a person reads.
        let (faint, faded) = if band.closed {
            (CLOSED_FADE, CLOSED_WORDS)
        } else {
            (1.0, 1.0)
        };
        let top = band.strike.min(band.breakeven);
        let bottom = band.strike.max(band.breakeven);
        painter.rect_filled(
            Rect::from_x_y_ranges(band.left..=band.right, top..=bottom),
            0.0,
            theme::with_alpha(colour, 0.10 * faint),
        );
        painter.line_segment(
            [
                pos2(band.left, band.breakeven),
                pos2(band.right, band.breakeven),
            ],
            Stroke::new(1.0, theme::with_alpha(colour, 0.35 * faint)),
        );
        painter.extend(Shape::dashed_line(
            &[pos2(band.left, band.strike), pos2(band.right, band.strike)],
            Stroke::new(1.0, theme::with_alpha(colour, 0.7 * faint)),
            DASH,
            GAP,
        ));
        let curve = sale_curve(band);
        if !curve.is_empty() {
            // The dot and the strike name one trade: a curve at the band's end joins them, dashed as
            // the levels beside it are.
            painter.extend(Shape::dashed_line(
                &curve,
                Stroke::new(1.0, theme::with_alpha(colour, 0.7 * faint)),
                DASH,
                GAP,
            ));
        }
        if let Some(post) = sale_post(band) {
            // And the same pair, at the bar it was sold on: what the level stood away from the
            // shares that day, read off the chart's own price axis.
            painter.extend(Shape::dashed_line(
                &post,
                Stroke::new(1.0, theme::with_alpha(colour, 0.7 * faint)),
                DASH,
                GAP,
            ));
        }
        if band.expires {
            // The day it expires, run down the plot as a level the shares have to meet. A trade the
            // account has closed has none: it ended, and its band's own end says where.
            painter.extend(Shape::dashed_line(
                &[
                    pos2(band.right, plot.top()),
                    pos2(band.right, plot.bottom()),
                ],
                Stroke::new(1.0, theme::with_alpha(colour, 0.45 * faint)),
                DASH,
                GAP,
            ));
        }
        let labels = [
            (label, Some(band.title.as_str())),
            (date, Some(band.date.as_str())),
            (sale, band.sale.as_ref().map(|sale| sale.text.as_str())),
        ];
        for (pill, text) in labels {
            let (Some(pill), Some(text)) = (pill, text) else {
                continue;
            };
            // The plot's own backdrop under the tint, so the words read over a candle.
            painter.rect_filled(pill, 3.0, theme::with_alpha(theme::surface(), 0.75));
            painter.rect_filled(pill, 3.0, theme::with_alpha(colour, 0.14 * faint));
            painter.text(
                pos2(pill.left() + PAD_X, pill.center().y),
                Align2::LEFT_CENTER,
                text,
                font.clone(),
                theme::with_alpha(colour, faded),
            );
        }
        if let Some(sale) = &band.sale {
            // The dot is drawn where the plot holds it: panned or zoomed away, the trade's joins run
            // on across the plot and the dot, off it, has nothing to mark here.
            if plot.contains(sale.at) {
                painter.circle_filled(sale.at, DOT_RADIUS, theme::with_alpha(colour, faint));
            }
        }
    }
}

/// The line the dot at the price the shares stood at when the option was sold drops straight down —
/// or up — to the strike, at the bar it was sold on: how far the trade's level lay from the shares
/// that day.
///
/// Empty for an option the statement dates no sale, and for a sale that stood at the strike itself,
/// where the dot already lies on the level.
fn sale_post(band: &Band) -> Option<[Pos2; 2]> {
    let sale = band.sale.as_ref()?;
    (sale.at.y != band.strike).then(|| [sale.at, pos2(sale.at.x, band.strike)])
}

/// The path the dot at the price the shares stood at when the option was sold takes to the strike,
/// out at the end of the band: one trade's two ends. It bends rather than runs straight, since the
/// premium is given back slowly at first and quickly as the day comes.
///
/// Empty for an option the statement dates no sale, and for a sale that stood at the strike itself,
/// where the dot already lies on the level.
fn sale_curve(band: &Band) -> Vec<Pos2> {
    /// How far towards the strike the curve has fallen by the time it is halfway across: the bend
    /// itself, small enough to read as the trade's shape and not as a mistake.
    const BEND: f32 = 0.18;
    /// Points along it: enough for the bend to read, few enough that the dashes stay dashes.
    const STEPS: usize = 12;
    let Some(sale) = band.sale.as_ref() else {
        return Vec::new();
    };
    let to = pos2(band.right, band.strike);
    if sale.at.y == to.y {
        return Vec::new();
    }
    // A quadratic curve with its handle near the sale: the fall starts late and steepens.
    let handle = pos2(
        sale.at.x + (to.x - sale.at.x) * 0.6,
        sale.at.y + (to.y - sale.at.y) * BEND,
    );
    (0..=STEPS)
        .map(|step| {
            let along = step as f32 / STEPS as f32;
            let rest = 1.0 - along;
            pos2(
                rest * rest * sale.at.x + 2.0 * rest * along * handle.x + along * along * to.x,
                rest * rest * sale.at.y + 2.0 * rest * along * handle.y + along * along * to.y,
            )
        })
        .collect()
}

/// Where each band's labels go: the day it ends beside the band's end, the one on its strike, and the
/// one beside the dot at the price the shares stood at when it was sold. `measure` is handed each
/// label's text, so a caller that lays the text out and a test that counts it both place them the
/// same way.
fn placed(
    bands: &[Band],
    plot: Rect,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<(Option<Rect>, Option<Rect>, Option<Rect>)> {
    let mut taken: Vec<Rect> = Vec::with_capacity(bands.len() * 3);
    bands
        .iter()
        .map(|band| {
            // The day marks where the band ends: just past that end, or inside the plot's own edge
            // when a pan or an expiry still to come carries the trade's end past it. The date is
            // placed first, so the end of the band keeps its day even where a long closed label is
            // all the room there is.
            let date = place(
                &band.date,
                band.right.min(plot.right()) + MARGIN,
                band.strike,
                plot,
                &mut taken,
                &mut measure,
            );
            // The strike's label starts at the band's own left edge, where the option began.
            let label = place(
                &band.title,
                band.left + MARGIN,
                band.strike,
                plot,
                &mut taken,
                &mut measure,
            );
            // The words sit beside the dot, so they go only where the dot is: a sale panned out of the
            // plot keeps its joins and loses no words to a pill pinned to an edge.
            let sale = band
                .sale
                .as_ref()
                .filter(|sale| plot.contains(sale.at))
                .and_then(|sale| {
                    place(
                        &sale.text,
                        sale.at.x + DOT_GAP,
                        sale.at.y,
                        plot,
                        &mut taken,
                        &mut measure,
                    )
                });
            (label, date, sale)
        })
        .collect()
}

/// A label pill at `x` beside the level at `y`, above the level first and below it where there is no
/// room, inside the plot and clear of what is drawn already: slid right past a pill already on that
/// row, so a longer text — a closed trade's — still says its piece rather than going unsaid. `None`
/// only where the row has no room at all.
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
    let anchor = x.min(plot.right() - width);
    for top in [y - MARGIN - LABEL_HEIGHT, y + MARGIN] {
        // Every place this row could start: where the label wants to be, and against either side of
        // each pill already drawn on it — the nearest of those to its own level is where it reads.
        let mut starts = vec![anchor];
        for used in taken.iter() {
            starts.push(used.right() + 1.0);
            starts.push(used.left() - width - 1.0);
        }
        starts.sort_by(|a, b| (a - anchor).abs().total_cmp(&(b - anchor).abs()));
        let found = starts
            .into_iter()
            .map(|left| Rect::from_min_size(pos2(left, top), vec2(width, LABEL_HEIGHT)))
            .find(|pill| {
                plot.contains_rect(*pill) && taken.iter().all(|used| !used.intersects(*pill))
            });
        if let Some(pill) = found {
            taken.push(pill);
            return Some(pill);
        }
    }
    None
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
            kind: OptionRight::Call,
            strike,
            breakeven,
            left: 200.0,
            right: 460.0,
            expires: true,
            closed: false,
            title: "4 × 450 Call · 15.99".to_owned(),
            date: "Feb 19, 2027".to_owned(),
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
            closed_at_ms: None,
            bought_back: None,
        }
    }

    #[test]
    fn the_strike_label_sits_above_its_level() {
        let places = placed(&[band(200.0, 180.0)], plot(), measure);
        let (label, date, sale) = places[0];
        let label = label.expect("room above the strike");
        assert!(label.bottom() <= 200.0 - MARGIN, "{label:?}");
        assert_eq!(label.left(), 200.0 + MARGIN, "at the band's own start");
        assert!(date.is_some(), "the band's end keeps its day");
        assert_eq!(sale, None, "an option the statement does not date");
    }

    #[test]
    fn a_strike_at_the_plot_s_top_keeps_its_label_below() {
        let top = plot().top();
        let (label, _, _) = placed(&[band(top, top + 20.0)], plot(), measure)[0];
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

    /// A label longer than the room left on its own row slides beside the pill already drawn there
    /// rather than going unsaid — what a closed trade's does once it ends on the day it expires.
    #[test]
    fn a_longer_label_slides_beside_a_pill_on_its_row() {
        let plot = Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 492.0));
        let row = 110.0 - MARGIN - LABEL_HEIGHT;
        let mut taken = vec![Rect::from_min_size(
            pos2(520.0, row),
            vec2(90.0, LABEL_HEIGHT),
        )];
        let text = "a label longer than the room its own level leaves";
        let pill = place(text, 331.0, 110.0, plot, &mut taken, &mut measure)
            .expect("the row has room beside the pill already there");
        assert!(!pill.intersects(taken[0]), "{pill:?} {:?}", taken[0]);
        assert!(plot.contains_rect(pill), "{pill:?}");
        assert!(pill.bottom() <= 110.0, "above the level it names: {pill:?}");
        assert_eq!(
            pill.right(),
            520.0 - 1.0,
            "against the pill it makes way for"
        );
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
            scripts: None,
            frozen_declared: None,
            countdown: None,
            extended: None,
            delay: None,
        }
    }

    #[test]
    fn a_sale_names_the_price_beside_its_dot() {
        let mut sold = band(200.0, 180.0);
        sold.sale = Some(Sale {
            at: pos2(300.0, 150.0),
            text: "Sold at 187.40".to_owned(),
        });
        let (label, _, sale) = placed(&[sold], plot(), measure)[0];
        let label = label.expect("the strike's");
        let sale = sale.expect("the sale's");
        assert!(!label.intersects(sale), "{label:?} {sale:?}");
        assert_eq!(sale.left(), 300.0 + DOT_GAP);
        assert!(sale.bottom() <= 150.0, "above the dot it names: {sale:?}");
    }

    /// The dot and the strike are the two ends of one trade: the line between them runs from the
    /// dot, out at the band's end, to the strike, and bends: the premium is given back slowly at
    /// first and quickly as the day comes. An option with no dot has nothing to join.
    #[test]
    fn a_sale_is_joined_to_its_strike_by_a_bending_line() {
        let mut sold = band(200.0, 180.0);
        assert!(sale_curve(&sold).is_empty(), "no dot, nothing to join");
        sold.sale = Some(Sale {
            at: pos2(300.0, 150.0),
            text: "Sold at 187.40".to_owned(),
        });
        let curve = sale_curve(&sold);
        assert_eq!(
            curve.first().copied(),
            Some(pos2(300.0, 150.0)),
            "at the dot"
        );
        assert_eq!(
            curve.last().copied(),
            Some(pos2(460.0, 200.0)),
            "at the strike, where the band ends"
        );
        // Halfway across it has fallen less than halfway: the bend is towards the strike's own day.
        let middle = curve[curve.len() / 2];
        let across = (middle.x - 300.0) / (460.0 - 300.0);
        let down = (middle.y - 150.0) / (200.0 - 150.0);
        assert!(
            down < across,
            "{across} across, but {down} down: {middle:?}"
        );
        // A sale that stood at the strike itself lies on the level: nothing left to join.
        sold.sale = Some(Sale {
            at: pos2(300.0, 200.0),
            text: "Sold at 200.00".to_owned(),
        });
        assert!(sale_curve(&sold).is_empty());
    }

    /// Every straight line the frame painted, as the two points it runs between.
    fn lines(output: &egui::FullOutput) -> Vec<[Pos2; 2]> {
        fn walk(shape: &Shape, out: &mut Vec<[Pos2; 2]>) {
            match shape {
                Shape::LineSegment { points, .. } => out.push(*points),
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    /// Every dot the frame painted, as the point at its centre.
    fn dots(output: &egui::FullOutput) -> Vec<Pos2> {
        fn walk(shape: &Shape, out: &mut Vec<Pos2>) {
            match shape {
                Shape::Circle(circle) => out.push(circle.center),
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut out);
        }
        out
    }

    /// The dot drops to the strike at the bar the option was sold on: how far the level lay from the
    /// shares that day. An option with no dot has nothing to drop, and neither has one sold at its
    /// strike, where the dot already lies on the level.
    #[test]
    fn a_sale_drops_a_line_from_its_dot_to_its_strike() {
        let mut sold = band(200.0, 180.0);
        assert!(sale_post(&sold).is_none(), "no dot, nothing to drop");
        sold.sale = Some(Sale {
            at: pos2(300.0, 150.0),
            text: "Sold at 187.40".to_owned(),
        });
        assert_eq!(
            sale_post(&sold),
            Some([pos2(300.0, 150.0), pos2(300.0, 200.0)]),
            "from the dot, at its own bar, to the strike"
        );
        sold.sale = Some(Sale {
            at: pos2(300.0, 200.0),
            text: "Sold at 200.00".to_owned(),
        });
        assert!(sale_post(&sold).is_none(), "the dot is on the level");
    }

    /// The join is painted, not only laid out: a dashed line from the dot to the strike where the
    /// band ends, one dropping from the dot to the level at its own bar, and neither for an option
    /// the statement dates no sale.
    #[test]
    fn a_sale_is_painted_joined_to_its_strike() {
        let ctx = egui::Context::default();
        let mut sold = band(200.0, 180.0);
        sold.sale = Some(Sale {
            at: pos2(300.0, 150.0),
            text: "Sold at 187.40".to_owned(),
        });
        let dated = [sold.clone()];
        let undated = [band(200.0, 180.0)];
        let run = |bands: &[Band]| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint(ui.painter(), plot(), bands);
            });
            output.textures_delta.clear();
            output
        };
        // What was painted between the dot and the strike at the band's end, other than the levels
        // it runs beside: the strike's own line, breakeven's and the day it ends on.
        let join = |painted: &[[Pos2; 2]]| -> Vec<[Pos2; 2]> {
            let inside = |point: &Pos2| {
                point.x >= 300.0 && point.x <= 460.0 && point.y >= 150.0 && point.y <= 200.0
            };
            painted
                .iter()
                .copied()
                .filter(|[from, to]| {
                    inside(from)
                        && inside(to)
                        && !(from.y == to.y && (from.y == 200.0 || from.y == 180.0))
                        && !(from.x == to.x && from.x == 460.0)
                })
                .collect()
        };
        let painted = lines(&run(&dated));
        let joined = join(&painted);
        assert!(!joined.is_empty(), "the join is painted: {}", painted.len());
        let points: Vec<Pos2> = joined.iter().flatten().copied().collect();
        let start = points
            .iter()
            .copied()
            .fold(pos2(f32::INFINITY, 0.0), |start, point| {
                if point.x < start.x { point } else { start }
            });
        assert_eq!(start, pos2(300.0, 150.0), "it starts at the dot");
        let end = points
            .iter()
            .copied()
            .fold(pos2(f32::NEG_INFINITY, 0.0), |end, point| {
                if point.x > end.x { point } else { end }
            });
        assert!(
            (end.x - 460.0).abs() <= DASH + GAP && (end.y - 200.0).abs() <= DASH + GAP,
            "it reaches the strike at the band's end: {end:?}"
        );
        // And the dot drops to the level at its own bar, on the way.
        let post: Vec<[Pos2; 2]> = joined
            .iter()
            .copied()
            .filter(|[from, to]| from.x == 300.0 && to.x == 300.0)
            .collect();
        assert!(
            !post.is_empty(),
            "a hairline drops from the dot to the strike: {painted:#?}"
        );
        let lowest = post
            .iter()
            .flatten()
            .fold(f32::NEG_INFINITY, |low, point| low.max(point.y));
        assert!(
            (lowest - 200.0).abs() <= DASH + GAP,
            "it reaches the strike: {lowest}"
        );
        // An option the statement dates no sale has no dot, so nothing is joined, and nothing
        // dropped from it either.
        let undated = lines(&run(&undated));
        assert!(join(&undated).is_empty(), "{undated:#?}");
    }

    /// A dot outside the plot loses the dot and its words, not the joins that start at it: a pan
    /// carries the bar a trade was sold on off the plot, while the hairline dropping from the dot to
    /// the strike and the curve out to the band's end still cross what the plot shows.
    #[test]
    fn a_dot_outside_the_plot_keeps_the_joins_that_start_at_it() {
        let ctx = egui::Context::default();
        let mut sold = band(200.0, 180.0);
        sold.sale = Some(Sale {
            at: pos2(60.0, 150.0),
            text: "Sold at 187.40".to_owned(),
        });
        let (label, _, sale) = placed(&[sold.clone()], plot(), measure)[0];
        assert!(label.is_some(), "the strike's words are still placed");
        assert_eq!(sale, None, "no words for a dot the plot does not hold");
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), plot(), &[sold.clone()]);
        });
        output.textures_delta.clear();
        let painted = lines(&output);
        assert!(
            painted
                .iter()
                .any(|[from, to]| from.x == 60.0 && to.x == 60.0),
            "the hairline still drops from the dot: {painted:#?}"
        );
        let reaches = painted.iter().any(|[from, to]| {
            from.y != to.y
                && (to.x - 460.0).abs() <= DASH + GAP
                && (to.y - 200.0).abs() <= DASH + GAP
        });
        assert!(
            reaches,
            "the curve still reaches the band's end: {painted:#?}"
        );
        assert!(
            !dots(&output).contains(&pos2(60.0, 150.0)),
            "the dot itself is off the plot, and left undrawn"
        );
    }

    /// A strike above the plot is still the trade's own: zoom in under it and the band stays, the
    /// curve climbs out of the top of the plot on its way to the level, and only what the plot cannot
    /// hold — the strike's hairline, its words, and the fill past the edge — is cut.
    #[test]
    fn a_strike_above_the_plot_keeps_the_curve_that_reaches_it() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, view) = framed(&candles);
        // The shares stand near a hundred: a call struck at five hundred is off the plot's top.
        let mut sold = option(500.0, 5.0, 1.0);
        sold.sold_at_ms = Some(candles[1].open_time + 20 * 60_000);
        sold.expiry_ms = session::at_local(first + 2, session::OPEN_MS);
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));

        let bands = card.sold_bands(&data, &view, plot());
        assert_eq!(bands.len(), 1, "{bands:#?}");
        let band = &bands[0];
        assert!(band.strike < plot().top(), "above the plot: {band:#?}");
        let sale = band.sale.as_ref().expect("a statement dated sale");
        assert!(plot().contains(sale.at), "the dot, on the plot: {sale:?}");
        // The curve runs to the strike where it stands rather than being dropped or bent to the edge.
        let curve = sale_curve(band);
        assert_eq!(
            curve.first().copied(),
            Some(sale.at),
            "it starts at the dot"
        );
        assert_eq!(
            curve.last().copied(),
            Some(pos2(band.right, band.strike)),
            "it ends on the level, wherever the plot puts it: {band:#?}"
        );
        assert!(
            sale_post(band).is_some(),
            "and the hairline still drops to it: {band:#?}"
        );
        // The strike's words have no row to stand on, so they stay out; the level is what the curve
        // reaches, and the plot is what cuts it.
        assert_eq!(
            placed(std::slice::from_ref(band), plot(), measure)[0].0,
            None,
            "no room for the strike's words: {band:#?}"
        );
        // Painted, the curve leaves the plot through its top: dashes that run above the plot, inside
        // its own columns, are the trade's shape carried out to the level.
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), plot(), std::slice::from_ref(band));
        });
        output.textures_delta.clear();
        let painted = lines(&output);
        assert!(
            painted.iter().any(|[from, to]| {
                from.y != to.y
                    && from.y < plot().top()
                    && to.y < plot().top()
                    && from.x >= plot().left()
                    && to.x <= plot().right()
            }),
            "the curve runs on above the plot: {painted:#?}"
        );
    }

    #[test]
    fn a_hidden_option_mark_draws_no_band() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, view) = framed(&candles);
        let mut sold = option(104.0, 1.0, 1.0);
        sold.sold_at_ms = Some(candles[0].open_time + 20 * 60_000);
        sold.expiry_ms = session::at_local(first + 2, session::OPEN_MS);
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));
        assert_eq!(card.sold_bands(&data, &view, plot()).len(), 1);
        card.toggle_broker_mark(crate::model::BrokerMark::SoldOptions);
        assert!(
            card.sold_bands(&data, &view, plot()).is_empty(),
            "hidden, the statement's options are not laid out at all"
        );
        // The data stays, so showing the mark again needs no new statement.
        assert_eq!(card.sold_options().len(), 1);
    }

    /// And a level under the plot, likewise: a put struck far below the shares keeps its curve, which
    /// falls out of the bottom of the plot on its way to the strike.
    #[test]
    fn a_strike_below_the_plot_keeps_the_curve_that_reaches_it() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, view) = framed(&candles);
        // A put struck at one for half a share: its strike and its breakeven are both under the plot.
        let mut sold = option(1.0, 0.5, 1.0);
        sold.right = OptionRight::Put;
        sold.sold_at_ms = Some(candles[1].open_time + 20 * 60_000);
        sold.expiry_ms = session::at_local(first + 2, session::OPEN_MS);
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));

        let bands = card.sold_bands(&data, &view, plot());
        assert_eq!(bands.len(), 1, "{bands:#?}");
        let band = &bands[0];
        assert!(band.strike > plot().bottom(), "below the plot: {band:#?}");
        assert!(
            band.breakeven > plot().bottom(),
            "and its band's far edge too: {band:#?}"
        );
        assert_eq!(
            sale_curve(band).last().copied(),
            Some(pos2(band.right, band.strike)),
            "the curve still reaches the level: {band:#?}"
        );
        assert_eq!(
            placed(std::slice::from_ref(band), plot(), measure)[0].0,
            None,
            "no room for the strike's words: {band:#?}"
        );
    }

    /// The day a running option expires is marked by a hairline down the plot, a level the shares
    /// still have to meet. A trade the account has closed gets none: its band ends on the day it was
    /// bought back, which is no level of the chart's.
    #[test]
    fn a_running_trade_marks_the_day_it_expires_and_a_closed_one_does_not() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, view) = framed(&candles);
        let mut sold = option(104.0, 1.0, 1.0);
        // Sold on the first session and expiring on the last day the plot draws.
        sold.sold_at_ms = Some(candles[0].open_time + 20 * 60_000);
        sold.expiry_ms = session::at_local(first + 2, session::OPEN_MS);
        card.set_sold_options(Arc::from(vec![sold.clone()].into_boxed_slice()));
        let running = card.sold_bands(&data, &view, plot());
        assert_eq!(running.len(), 1, "{running:#?}");
        assert!(running[0].expires, "a running trade's expiry is a level");
        // The same option bought back on the second session: its band ends there, and on no day of
        // the chart's.
        sold.closed_at_ms = Some(candles[7].open_time + 20 * 60_000);
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));
        let closed = card.sold_bands(&data, &view, plot());
        assert_eq!(closed.len(), 1, "{closed:#?}");
        assert!(!closed[0].expires, "{closed:#?}");
        // And what each paints: a hairline runs down the plot where the running trade's band ends,
        // and nothing does where the closed one's does.
        let ctx = egui::Context::default();
        let marks = |bands: &[Band], at: f32| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                paint(ui.painter(), plot(), bands);
            });
            output.textures_delta.clear();
            lines(&output)
                .into_iter()
                .filter(|[from, to]| {
                    // Down the plot at the band's own end: a dash of the day's hairline.
                    from.x == to.x
                        && from.x == at
                        && from.y >= plot().top()
                        && to.y <= plot().bottom()
                })
                .count()
        };
        assert!(
            marks(&running, running[0].right) > 0,
            "the expiry is drawn down the plot: {running:#?}"
        );
        assert_eq!(
            marks(&closed, closed[0].right),
            0,
            "a closed trade marks no day: {closed:#?}"
        );
    }

    /// What a band says at its start: the contracts, the strike and what they are, and the premium a
    /// share was sold for. The day it ends is read at the band's end instead.
    #[test]
    fn a_label_names_the_contract_and_what_it_was_sold_for() {
        let text = title_of(&option(450.0, 15.99, 4.0), PriceFormat::AUTO);
        assert!(text.starts_with("4 × 450 Call · "), "{text}");
        assert!(text.contains("15.99"), "{text}");
        assert!(
            !text.contains("2027"),
            "the day is read at the band's end: {text}"
        );
        // A quarter of a contract is written as such, and one contract is not `1.0000`.
        assert!(
            title_of(&option(450.0, 15.99, 1.0), PriceFormat::AUTO).starts_with("1 × 450 Call")
        );
        assert!(title_of(&option(450.0, 15.99, 0.25), PriceFormat::AUTO).starts_with("0.25 × 450"));
    }

    /// A put is named as one, in a message of its own, and a strike past a thousand is grouped.
    #[test]
    fn a_put_s_label_names_it_a_put() {
        let mut put = option(1235.5, 4.0, 1.0);
        put.right = OptionRight::Put;
        let text = title_of(&put, PriceFormat::AUTO);
        assert!(text.starts_with("1 × 1,235.5 Put · "), "{text}");
    }

    /// A trade the account has closed says what it was sold for, what it was bought back at and
    /// what it made, in the option's own currency: the sign is what tells a win from a loss.
    #[test]
    fn a_closed_label_says_what_the_trade_made() {
        let mut sold = option(450.0, 15.99, 4.0);
        assert!(
            !title_of(&sold, PriceFormat::AUTO).contains('→'),
            "a trade still running has made nothing to say"
        );
        sold.closed_at_ms = Some(1_800_000_000_000);
        sold.bought_back = Some(2.5);
        assert_eq!(
            title_of(&sold, PriceFormat::AUTO),
            "4 × 450 Call · 15.99 → 2.50 · +$5,396.00",
            "sold for, bought back at, and what the hundred shares a contract made"
        );
        // Bought back for more than it was sold for, the trade lost money, and says so.
        sold.bought_back = Some(18.0);
        assert!(
            title_of(&sold, PriceFormat::AUTO)
                .starts_with("4 × 450 Call · 15.99 → 18.00 · -$804.00"),
            "{}",
            title_of(&sold, PriceFormat::AUTO)
        );
    }

    /// The day read at the band's end: the option's expiry while it runs, and the day it closed once
    /// it has. Carried to its expiry, the two are the same day.
    #[test]
    fn the_day_at_the_band_s_end_is_its_expiry_or_the_day_it_closed() {
        let open = option(450.0, 15.99, 4.0);
        assert_eq!(date_of(&open), datetime::date(2027, 2, 19));
        let mut closed = open.clone();
        closed.closed_at_ms = Some(1_800_000_000_000);
        closed.bought_back = Some(2.5);
        assert_eq!(
            date_of(&closed),
            datetime::date(2027, 1, 15),
            "the day it was bought back"
        );
        let mut expired = open.clone();
        expired.closed_at_ms = Some(expired.expiry_ms);
        assert_eq!(
            date_of(&expired),
            datetime::date(2027, 2, 19),
            "carried into its expiry: the day it expires"
        );
    }

    /// The day stands just past the band's end, on the strike's row, and clear of the label.
    #[test]
    fn the_day_stands_just_past_the_band_s_end() {
        let mut sold = band(200.0, 180.0);
        sold.right = 300.0;
        let (label, date, _) = placed(&[sold], plot(), measure)[0];
        let label = label.expect("the strike's words");
        let date = date.expect("the band's end keeps its day");
        assert_eq!(date.left(), 300.0 + MARGIN);
        assert!(date.bottom() <= 200.0, "above the strike: {date:?}");
        assert!(!date.intersects(label), "{date:?} {label:?}");
    }

    /// A band whose end lies past the plot still names its day, read back inside the plot's edge.
    #[test]
    fn a_band_end_past_the_plot_keeps_its_day_at_the_edge() {
        let mut sold = band(200.0, 180.0);
        sold.right = plot().right() + 120.0;
        let (_, date, _) = placed(&[sold], plot(), measure)[0];
        let date = date.expect("the day is kept");
        assert!(plot().contains_rect(date), "{date:?}");
        assert_eq!(date.right(), plot().right(), "read at the plot's edge");
    }

    /// A call's band is the green of an up candle and a put's the red of a down one: the colour is
    /// what tells them apart where the two cross.
    #[test]
    fn a_call_is_green_and_a_put_is_red() {
        assert_eq!(colour_of(OptionRight::Call), theme::UP);
        assert_eq!(colour_of(OptionRight::Put), theme::DOWN);
        assert_ne!(theme::UP, theme::DOWN);
    }

    /// The band is painted, not only laid out: what the frame wrote carries its words and the day at
    /// its end.
    #[test]
    fn a_band_paints_its_label_and_its_day() {
        let ctx = egui::Context::default();
        let bands = [band(200.0, 180.0)];
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), plot(), &bands);
        });
        output.textures_delta.clear();
        let texts = crate::ui::chart::painted_text::of(&output);
        assert!(
            texts.iter().any(|text| *text == bands[0].title),
            "{texts:#?}"
        );
        assert!(
            texts.iter().any(|text| *text == bands[0].date),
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

    /// A pan carries the bar a trade was sold on off the plot, and the trade does not go with it: the
    /// band holds the plot's own edge, and the sale stays a sale — a dot to draw where the plot holds
    /// it, and joins that go on crossing the plot from the bar it was made on.
    #[test]
    fn a_panned_away_sale_keeps_the_trade_it_started() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, mut view) = framed(&candles);
        let mut sold = option(104.0, 1.0, 1.0);
        // Sold on the first session's open, expiring ten weeks on: after the bar it was sold on has
        // been panned off the plot, the band still runs across it.
        sold.sold_at_ms = Some(candles[0].open_time + 20 * 60_000);
        sold.expiry_ms = session::at_local(first + 60, session::OPEN_MS);
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));
        let sale_of = |view: &View| {
            card.sold_bands(&data, view, plot())
                .into_iter()
                .next()
                .expect("a band this statement and this chart share")
        };
        let before = sale_of(&view);
        let dot = before.sale.as_ref().expect("a statement dated sale");
        assert!(plot().contains(dot.at), "the dot, on the plot: {dot:?}");
        // Panned on past the free slots and the bar itself: the bar it was sold on stands left of
        // the plot, and the band still reaches across it to the day the option ends.
        view.start = (view.lead + 1.0).ceil() as usize;
        let band = sale_of(&view);
        let sale = band.sale.as_ref().expect("the sale, off the plot");
        assert!(sale.at.x < plot().left(), "{sale:?}");
        assert_eq!(band.left, plot().left(), "the band holds the edge");
        // The end stays the trade's own, out where its day stands, not the plot's right edge: laid
        // out to the edge, the band would lose a little of its length on every pan and the curve
        // would be redrawn to a new shape each time.
        assert!(band.right > plot().right(), "past the edge: {band:#?}");
        let span = |band: &Band| {
            let sale = band.sale.as_ref().expect("a statement dated sale");
            band.right - sale.at.x
        };
        assert!(
            (span(&band) - span(&before)).abs() < 0.01,
            "the same trade, the same width: {:#?} against {before:#?}",
            span(&band)
        );
        let curve = sale_curve(&band);
        assert_eq!(
            curve.last().copied(),
            Some(pos2(band.right, band.strike)),
            "the curve still ends on the level where the trade does: {band:#?}"
        );
        assert!(
            sale_post(&band).is_some(),
            "and the hairline still drops to it: {band:#?}"
        );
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

    /// An option the account closed runs from where it was sold to where it was closed: the shares
    /// after that owe the contract nothing, so its band has nothing to say about them.
    #[test]
    fn a_closed_band_stops_where_the_trade_did() {
        let first = days_from_civil(2024, 8, 8);
        let candles = sessions(&[first, first + 1, first + 2]);
        let indicators = IndicatorConfig::default();
        let data = frame(&candles, &indicators);
        let (mut card, view) = framed(&candles);
        let mut sold = option(104.0, 1.0, 1.0);
        sold.sold_at_ms = Some(candles[0].open_time + 20 * 60_000);
        // Expiring a week out, and bought back on the second session: the band ends there.
        sold.expiry_ms = session::at_local(first + 5, session::OPEN_MS);
        sold.closed_at_ms = Some(candles[7].open_time + 20 * 60_000);
        card.set_sold_options(Arc::from(vec![sold.clone()].into_boxed_slice()));

        let bands = card.sold_bands(&data, &view, plot());
        assert_eq!(bands.len(), 1, "{bands:#?}");
        let band = &bands[0];
        assert!(band.closed, "the account closed it: {band:#?}");
        assert!(
            !band.expires,
            "no hairline marks the day it was bought back on: {band:#?}"
        );
        assert_eq!(band.right, moment::x_of(plot(), &view, 14.0), "{band:#?}");
        // The same option held on runs to the day it expires, past the plot's newest bar.
        sold.closed_at_ms = None;
        card.set_sold_options(Arc::from(vec![sold].into_boxed_slice()));
        let open = &card.sold_bands(&data, &view, plot())[0];
        assert!(!open.closed, "{open:#?}");
        assert!(
            open.right > band.right,
            "the contract it would have run to: {open:#?}"
        );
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
            // Three options sold in the window: an out-of-the-money call above the market, a put
            // under it, both expiring on the chart's last bar, and a call the account has already
            // bought back, whose band stops where the trade did, is drawn faint, and says what it
            // made. Each band stops at the close of its own day rather than at the plot's edge. A
            // fourth call is struck well above the market, off the top of the plot, so its curve is
            // seen climbing out of the plot on its way to the level instead of going with it.
            let contract = |strike: f64,
                            right: OptionRight,
                            premium: f64,
                            contracts: f64,
                            index: usize,
                            closed: Option<(usize, f64)>| {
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
                    closed_at_ms: closed.map(|(closed, _)| bars[closed].open_time + 20 * 60_000),
                    bought_back: closed.map(|(_, paid)| paid),
                }
            };
            let options = vec![
                contract(265.0, OptionRight::Call, 6.5, 3.0, 270, None),
                contract(235.0, OptionRight::Put, 4.0, 1.0, 280, None),
                contract(255.0, OptionRight::Call, 3.25, 2.0, 240, Some((286, 1.1))),
                contract(400.0, OptionRight::Call, 8.0, 1.0, 275, None),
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
