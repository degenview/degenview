//! The visible-range and session volume profile indicators on the price plot: which bars each
//! histogram covers, computed once until something it reads changes, and painted behind the series.

use super::*;
use crate::host::volume_profile::{Intrabars, Wanted};
use crate::model::BuiltIn;
use crate::model::forecast::style::{ProfileOptions, ProfileVolume};
use crate::model::forecast::volume_profile::{Profile, Row};
use crate::model::indicators::profile::{
    ProfileSettings, intrabar_timeframe, sessions, source_candles,
};
use crate::service::notify::Notify;
use degenview_market_core::market::bucket::Grid;
use std::sync::Arc;

/// The share of its opacity a row outside the value area keeps.
const OUTSIDE_VALUE_AREA: f32 = 0.55;
/// A row shorter than this (px) is still drawn this tall.
const MIN_ROW_HEIGHT: f32 = 1.0;

/// One histogram: the chart bars it stands over (indexes into the bars drawn) and its rows.
pub(super) struct Segment {
    pub first: usize,
    pub last: usize,
    pub profile: Profile,
}

/// Everything a computed set of histograms was made from. A forming candle changes its volume and
/// range in place, so the newest one is read, not just counted.
#[derive(Clone, Copy, PartialEq)]
struct Signature {
    settings: ProfileSettings,
    range: (usize, usize),
    bars: (usize, i64),
    newest: Option<(i64, u64, u64, u64)>,
    intrabars: (usize, usize, u64),
}

#[derive(Default)]
struct Computed {
    signature: Option<Signature>,
    segments: Arc<Vec<Segment>>,
}

#[derive(Default)]
pub(super) struct VolumeProfiles {
    intrabars: Intrabars,
    visible: Computed,
    session: Computed,
}

/// What the frame knows that a profile is made from.
pub(super) struct ProfileInput<'a> {
    pub symbol: &'a str,
    pub source: DataSource,
    pub session: SessionMode,
    pub timeframe: Option<Timeframe>,
    pub grid: Grid,
    pub candles: &'a [Kline],
    pub bars: &'a [Kline],
    /// The bars in view, `[start, end)`.
    pub view: (usize, usize),
}

impl VolumeProfiles {
    /// The histograms of `kind` for this frame, asking for finer candles where they help.
    pub(super) fn segments(
        &mut self,
        kind: BuiltIn,
        settings: ProfileSettings,
        input: &ProfileInput,
        notify: Notify,
    ) -> Arc<Vec<Segment>> {
        let (start, end) = (input.view.0, input.view.1.min(input.bars.len()));
        let Some(newest_shown) = end.checked_sub(1).filter(|last| *last >= start) else {
            return Arc::default();
        };
        let chart_ms = input.timeframe.map_or_else(
            || {
                let bar = &input.bars[newest_shown];
                bar.close_time - bar.open_time + 1
            },
            Timeframe::nominal_ms,
        );
        let ranges = match kind {
            BuiltIn::VisibleProfile => vec![(start, newest_shown)],
            // A day or longer has no sessions inside it to profile.
            BuiltIn::SessionProfile if chart_ms < 86_400_000 => {
                sessions(input.bars, start, newest_shown, |bar| {
                    input.grid.trading_day(bar.open_time)
                })
            }
            _ => Vec::new(),
        };
        let (Some(&(first, _)), Some(&(_, last))) = (ranges.first(), ranges.last()) else {
            return Arc::default();
        };

        let (from, to) = (input.bars[first].open_time, input.bars[last].close_time);
        let intrabars = match intrabar_timeframe(chart_ms, to - from) {
            Some(timeframe) => {
                let newest = input.candles.last();
                let wanted = Wanted {
                    source: input.source,
                    symbol: input.symbol,
                    session: input.session,
                    timeframe,
                    from_ms: from,
                    to_ms: to,
                    newest: newest.map_or((0, 0), |bar| (bar.open_time, bar.volume.to_bits())),
                };
                self.intrabars.candles(&wanted, notify)
            }
            None => Arc::default(),
        };

        let computed = match kind {
            BuiltIn::VisibleProfile => &mut self.visible,
            _ => &mut self.session,
        };
        let signature = Signature {
            settings,
            range: (first, last),
            bars: (input.bars.len(), from),
            newest: input.candles.last().map(|bar| {
                (
                    bar.open_time,
                    bar.volume.to_bits(),
                    bar.high.to_bits(),
                    bar.low.to_bits(),
                )
            }),
            intrabars: (
                Arc::as_ptr(&intrabars) as usize,
                intrabars.len(),
                intrabars.last().map_or(0, |bar| bar.volume.to_bits()),
            ),
        };
        if computed.signature != Some(signature) {
            computed.signature = Some(signature);
            computed.segments = Arc::new(
                ranges
                    .into_iter()
                    .filter_map(|(first, last)| {
                        let range = &input.bars[first..=last];
                        let candles = source_candles(range, input.candles, &intrabars);
                        settings.profile(candles).map(|profile| Segment {
                            first,
                            last,
                            profile,
                        })
                    })
                    .collect(),
            );
        }
        Arc::clone(&computed.segments)
    }
}

/// Where a histogram stands: its bars grow from `origin` in `direction` (`1.0` rightwards), the
/// longest `length` pixels; the point of control and value area run from `lines.0` to `lines.1`.
pub(in crate::ui) struct Placement {
    pub origin: f32,
    pub direction: f32,
    pub length: f32,
    pub lines: (f32, f32),
}

/// Paints one histogram with its lines, `y_of` putting a price on the plot.
pub(in crate::ui) fn paint_profile(
    painter: &egui::Painter,
    profile: &Profile,
    settings: ProfileSettings,
    place: &Placement,
    y_of: &dyn Fn(f64) -> f32,
) {
    let colors = ProfileOptions::default();
    let color = |[r, g, b, a]: [u8; 4], inside: bool| {
        let alpha = f32::from(a) * if inside { 1.0 } else { OUTSIDE_VALUE_AREA };
        Color32::from_rgba_unmultiplied(r, g, b, alpha.round() as u8)
    };
    let delta = |row: &Row| row.up - row.down;
    let scale = match settings.volume {
        ProfileVolume::Delta => profile
            .rows
            .iter()
            .map(|row| delta(row).abs())
            .fold(0.0, f64::max),
        _ => profile.peak(),
    };
    if scale > 0.0 {
        for (index, row) in profile.rows.iter().enumerate() {
            let (a, b) = (y_of(row.high), y_of(row.low));
            let (top, bottom) = (a.min(b), a.max(b));
            // A hairline of the plot between rows, where they are tall enough to spare it.
            let gap = if bottom - top > 3.0 { 1.0 } else { 0.0 };
            let bottom = (bottom - gap).max(top + MIN_ROW_HEIGHT);
            let inside = index >= profile.value_area.0 && index <= profile.value_area.1;
            let x = |volume: f64| {
                place.origin + place.direction * (volume / scale) as f32 * place.length
            };
            let bar = |from: f64, to: f64, rgba: [u8; 4]| {
                let (from, to) = (x(from), x(to));
                if from != to {
                    painter.rect_filled(
                        Rect::from_two_pos(Pos2::new(from, top), Pos2::new(to, bottom)),
                        0.0,
                        color(rgba, inside),
                    );
                }
            };
            match settings.volume {
                ProfileVolume::Total => bar(0.0, row.total(), colors.up),
                ProfileVolume::UpDown => {
                    bar(0.0, row.up, colors.up);
                    bar(row.up, row.total(), colors.down);
                }
                ProfileVolume::Delta => {
                    let side = if delta(row) >= 0.0 {
                        colors.up
                    } else {
                        colors.down
                    };
                    bar(0.0, delta(row).abs(), side);
                }
            }
        }
    }
    let line = |price: f64, rgba: [u8; 4], width: f32, dashed: bool| {
        let y = y_of(price);
        let points = [Pos2::new(place.lines.0, y), Pos2::new(place.lines.1, y)];
        let stroke = Stroke::new(width, color(rgba, true));
        if dashed {
            painter.extend(Shape::dashed_line(&points, stroke, 5.0, 4.0));
        } else {
            painter.line_segment(points, stroke);
        }
    };
    if settings.value_area_lines {
        for price in [profile.value_area_high(), profile.value_area_low()] {
            line(price, colors.value_area_color, 1.0, true);
        }
    }
    if settings.poc {
        line(profile.poc_price(), colors.poc_color, 1.5, false);
    }
}
