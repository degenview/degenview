//! Comparison overlays on a chart card: resolving them against the bars in view, drawing them,
//! tagging their last values and answering the crosshair.
//!
//! The card is handed each overlay's configuration and candles (`set_overlays`, from the
//! workspace's hub) and never fetches. Everything here reads only the bars in view, so the work
//! follows the screen, not the history the chart holds, and one `OverlayFrame` per view feeds the
//! price range, the lines, the tags and the readout, so they cannot disagree.
//!
//! The chart's bars are the time axis: an overlay has a value on a bar or it has none (see
//! `model::overlay::align`), and a bar without one breaks the line. In a replay the bars the
//! card is given are already cut, but that is not enough: another market's candle on the same bar
//! may still be forming (a crypto day under a stock's, whose session closed hours earlier). So
//! every read of an overlay's candles goes through `shown_candles`, which keeps the ones that
//! were over when the replayed bar was, on that market's own grid.

use super::indicator_hit::Targets;
use super::source_order::{Source, Stack};
use super::{ChartCard, View};
use crate::model::PriceFormat;
use crate::model::chart;
use crate::model::chart::kind::{ChartType, PriceSource};
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::editor_theme::Rgba;
use crate::model::overlay::align::{Aligned, align, align_standing};
use crate::model::overlay::feed::{OverlayFeed, OverlayStatus};
use crate::model::overlay::scale::{Mapping, legend_value, mappings};
use crate::model::overlay::{ChartOverlay, OverlayId, OverlayList};
use crate::ui::{chart::series, theme};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline, Timeframe};
use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// What the card holds of its overlays.
#[derive(Default)]
pub(super) struct OverlayState {
    config: OverlayList,
    /// One per overlay, in the same order.
    feeds: Vec<OverlayFeed>,
    /// What the feeds were last built for: the hub's version and the chart's market.
    stamp: Option<(u64, DataSource, String)>,
    /// Each overlay's values on the bars of the last view, so the several views of a frame (and
    /// an idle chart's every frame) align once.
    memo: Mutex<HashMap<OverlayId, Memo>>,
}

struct Memo {
    key: MemoKey,
    values: Arc<Aligned>,
}

#[derive(PartialEq)]
struct MemoKey {
    revision: u64,
    start: usize,
    end: usize,
    len: usize,
    first: i64,
    last: i64,
    source: PriceSource,
    bar_ms: i64,
    /// How many of the market's candles a replay lets through.
    candles: usize,
}

/// Why an overlay is or is not on the chart right now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum LineState {
    Drawn,
    Hidden,
    /// No candles yet.
    Waiting,
    /// Candles, but none on the bars in view.
    NoOverlap,
    /// Rebasing needs a reference price the chart does not have.
    NoBaseline,
    /// The overlay cannot be drawn on this chart, and why.
    Blocked(Arc<str>),
    /// Price-based chart types have no shared time axis.
    Unsupported,
}

pub(super) struct OverlayLine<'a> {
    pub overlay: &'a ChartOverlay,
    /// The overlay's value on each bar in view (`None` where it has no candle).
    pub values: Arc<Aligned>,
    pub mapping: Mapping,
    pub state: LineState,
}

impl OverlayLine<'_> {
    pub(super) fn drawn(&self) -> bool {
        self.state == LineState::Drawn
    }

    /// Whether the market is meant to be on this chart, drawn or not for now (loading, nothing in
    /// view): hidden, blocked and unsupported ones are not.
    pub(super) fn listed(&self) -> bool {
        !matches!(
            self.state,
            LineState::Hidden | LineState::Blocked(_) | LineState::Unsupported
        )
    }

    pub(super) fn color(&self) -> Color32 {
        color32(self.overlay.color)
    }

    /// The newest value in view, and its index among the bars in view.
    pub(super) fn last(&self) -> Option<(usize, f64)> {
        self.values
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, value)| value.map(|value| (index, value)))
    }

    /// Where `value` is drawn: its height on the chart.
    pub(super) fn y(&self, value: f64, scale: &super::PriceScale) -> Option<f32> {
        let y = match self.mapping {
            Mapping::Main { .. } => scale.y(self.mapping.rebased(value)?),
            Mapping::Own(fit) => scale.top + scale.height * (1.0 - fit.fraction(value) as f32),
            Mapping::Unmapped => return None,
        };
        y.is_finite().then_some(y)
    }

    /// The value as the legend, the tag and the crosshair read it: the overlay's own change in
    /// the relative scale modes (a rebased line has no price of its own there), else its price.
    pub(super) fn text(&self, value: f64, mode: PriceScaleMode, format: PriceFormat) -> String {
        match (self.mapping, mode) {
            (
                Mapping::Main { baseline, .. },
                PriceScaleMode::Percent | PriceScaleMode::IndexedTo100,
            ) => chart::price_scale::format_relative(
                mode,
                legend_value(mode, Some(baseline), value),
                None,
            ),
            _ => format.format(value),
        }
    }
}

pub(super) struct OverlayFrame<'a> {
    pub lines: Vec<OverlayLine<'a>>,
}

impl OverlayFrame<'_> {
    /// The prices the main axis has to reach for the main-scale lines to be seen. A logarithmic
    /// axis cannot reach zero or below, so with one those are left off the chart.
    pub(super) fn extent(&self, logarithmic: bool) -> Option<(f64, f64)> {
        let mut range: Option<(f64, f64)> = None;
        for line in self.lines.iter().filter(|line| line.drawn()) {
            if !matches!(line.mapping, Mapping::Main { .. }) {
                continue;
            }
            for price in line
                .values
                .iter()
                .flatten()
                .filter_map(|v| line.mapping.rebased(*v))
            {
                if price.is_finite() && (price > 0.0 || !logarithmic) {
                    range = Some(range.map_or((price, price), |(low, high)| {
                        (low.min(price), high.max(price))
                    }));
                }
            }
        }
        range
    }
}

fn color32(color: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a)
}

impl ChartCard {
    /// Whether `set_overlays` has something new: the hub changed, the overlays were edited, or the
    /// chart's own market changed (an overlay of that market can no longer be drawn).
    pub fn overlays_stale(
        &self,
        version: u64,
        source: DataSource,
        symbol: &str,
        config: &OverlayList,
    ) -> bool {
        let state = &self.overlay;
        state.config != *config
            || state
                .stamp
                .as_ref()
                .is_none_or(|(seen, s, y)| *seen != version || *s != source || y != symbol)
    }

    /// Hands the card its overlays and their candles (`feeds[n]` is `config`'s n-th overlay).
    pub fn set_overlays(
        &mut self,
        config: OverlayList,
        feeds: Vec<OverlayFeed>,
        version: u64,
        source: DataSource,
        symbol: &str,
    ) {
        debug_assert_eq!(config.len(), feeds.len());
        let state = &mut self.overlay;
        lock(&state.memo).retain(|id, _| config.get(*id).is_some());
        state.config = config;
        state.feeds = feeds;
        state.stamp = Some((version, source, symbol.to_owned()));
    }

    /// The chart's overlays, in visual order.
    pub fn overlay_list(&self) -> &OverlayList {
        &self.overlay.config
    }

    /// The data state of one overlay.
    pub fn overlay_feed(&self, id: OverlayId) -> Option<&OverlayFeed> {
        let at = self.overlay.config.position(id)?;
        self.overlay.feeds.get(at)
    }

    /// The newest value an overlay has among all the candles it holds, for the legend: its
    /// price, and `None` until it has any.
    pub fn overlay_last_price(&self, id: OverlayId) -> Option<f64> {
        let overlay = self.overlay.config.get(id)?;
        let feed = self.overlay_feed(id)?;
        self.shown_candles(overlay, feed)
            .iter()
            .rev()
            .find_map(|candle| {
                let value = overlay.source.value(candle);
                let below_zero = overlay.instrument.source.takes_values_below_zero();
                (value.is_finite() && (value > 0.0 || below_zero)).then_some(value)
            })
    }

    fn feed_timeframe(&self) -> Timeframe {
        self.timeframe.unwrap_or(Timeframe::HOUR_1)
    }

    fn bar_ms(&self) -> i64 {
        self.feed_timeframe().nominal_ms()
    }

    /// The candles of `overlay`'s market that may be seen: all of them live, in a replay those
    /// that were over by its moment.
    fn shown_candles<'f>(&self, overlay: &ChartOverlay, feed: &'f OverlayFeed) -> &'f [Kline] {
        let Some(end) = self.replay_end else {
            return &feed.candles;
        };
        let timeframe = self.feed_timeframe();
        let instrument = &overlay.instrument;
        let grid = self.grid(&instrument.symbol, instrument.source);
        let over = feed
            .candles
            .partition_point(|candle| grid.session_end_ms(timeframe, candle.open_time) <= end);
        &feed.candles[..over]
    }

    /// Resolves the overlays against `bars[start..end]`. `reference` is the main series'
    /// reference price (the close of the first bar in view).
    pub(super) fn overlay_frame<'a>(
        &'a self,
        bars: &[Kline],
        start: usize,
        end: usize,
        chart_type: ChartType,
        reference: Option<f64>,
    ) -> OverlayFrame<'a> {
        let state = &self.overlay;
        if state.config.is_empty() || end <= start || end > bars.len() {
            return OverlayFrame { lines: Vec::new() };
        }
        let bar_ms = self.bar_ms();
        let supported = !chart_type.is_synthetic();
        let (first, last) = (bars[start].open_time, bars[end - 1].open_time);
        let mut memo = lock(&state.memo);
        let mut resolved: Vec<(&ChartOverlay, &OverlayFeed, Arc<Aligned>)> = Vec::new();
        for (overlay, feed) in state.config.iter().zip(&state.feeds) {
            let candles = self.shown_candles(overlay, feed);
            let wanted = supported
                && overlay.visible
                && !matches!(feed.status, OverlayStatus::Blocked(_))
                && !candles.is_empty();
            let values = if wanted {
                let key = MemoKey {
                    revision: feed.revision,
                    start,
                    end,
                    len: bars.len(),
                    first,
                    last,
                    source: overlay.source,
                    bar_ms,
                    candles: candles.len(),
                };
                match memo.get(&overlay.id) {
                    Some(held) if held.key == key => held.values.clone(),
                    _ => {
                        let instrument = &overlay.instrument;
                        let align = if instrument.source.holds_last_value(&instrument.symbol) {
                            align_standing
                        } else {
                            align
                        };
                        let values = Arc::new(align(
                            bars,
                            start..end,
                            bar_ms,
                            candles,
                            bar_ms,
                            overlay.source,
                            overlay.instrument.source.takes_values_below_zero(),
                        ));
                        memo.insert(
                            overlay.id,
                            Memo {
                                key,
                                values: values.clone(),
                            },
                        );
                        values
                    }
                }
            } else {
                Arc::new(Vec::new())
            };
            resolved.push((overlay, feed, values));
        }
        drop(memo);
        let items: Vec<_> = resolved
            .iter()
            .map(|(overlay, _, values)| (overlay.scale, values.as_slice()))
            .collect();
        let maps = mappings(&items, reference);
        let lines = resolved
            .into_iter()
            .zip(maps)
            .map(|((overlay, feed, values), mapping)| {
                let state = if !supported {
                    LineState::Unsupported
                } else if let OverlayStatus::Blocked(reason) = &feed.status {
                    LineState::Blocked(Arc::clone(reason))
                } else if !overlay.visible {
                    LineState::Hidden
                } else if feed.candles.is_empty() {
                    LineState::Waiting
                } else if values.iter().all(Option::is_none) {
                    LineState::NoOverlap
                } else if mapping == Mapping::Unmapped {
                    LineState::NoBaseline
                } else {
                    LineState::Drawn
                };
                OverlayLine {
                    overlay,
                    values,
                    mapping,
                    state,
                }
            })
            .collect();
        OverlayFrame { lines }
    }

    /// What the axis column has to hold for the main-scale lines' last-value tags: their texts, so
    /// the axis is as wide as the widest. Every labelled line counts, in the plot or not, so the
    /// axis does not change width as one leaves it.
    pub(super) fn overlay_tag_texts(
        &self,
        bars: &[Kline],
        view: &View,
        chart_type: ChartType,
    ) -> Vec<String> {
        let frame =
            self.overlay_frame(bars, view.start, view.end, chart_type, view.scale.reference);
        let format = self.appearance.price_format();
        frame
            .lines
            .iter()
            .filter(|line| {
                line.drawn()
                    && line.overlay.show_label
                    && matches!(line.mapping, Mapping::Main { .. })
            })
            .filter_map(|line| {
                let (_, value) = line.last()?;
                Some(line.text(value, view.scale.mode, format))
            })
            .collect()
    }

    /// The overlays' lines, each a layer of its own, in the order they are drawn.
    pub(super) fn overlay_layers<'a>(
        &'a self,
        stack: &mut Stack<'a>,
        frame: &'a OverlayFrame,
        view: &'a View,
        x_for: &'a dyn Fn(usize) -> f32,
    ) {
        for line in frame.lines.iter().filter(|line| line.drawn()) {
            stack.push(
                Source::Compared(line.overlay.id),
                Targets::LINES,
                move |painter| Self::paint_overlay_line(painter, line, view, x_for),
            );
        }
    }

    fn paint_overlay_line(
        painter: &Painter,
        line: &OverlayLine,
        view: &View,
        x_for: &dyn Fn(usize) -> f32,
    ) {
        // `x_for` takes an index among the bars in view, as the values here are.
        let points: Vec<Option<Pos2>> = line
            .values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let y = line.y((*value)?, &view.scale)?;
                Some(Pos2::new(x_for(index), y))
            })
            .collect();
        let stroke = Stroke::new(line.overlay.width, line.color());
        for run in series::runs(&points) {
            match run.as_slice() {
                [only] => {
                    painter.circle_filled(*only, line.overlay.width.max(1.0) * 1.2, stroke.color);
                }
                _ => series::stroke_line(painter, &run, stroke, line.overlay.dash),
            }
        }
    }

    /// A ring on each listed line at the bar under the crosshair. The card of values is the
    /// overlay card's (`overlay_card.rs`).
    pub(super) fn paint_overlay_rings(
        &self,
        painter: &Painter,
        plot: Rect,
        frame: &OverlayFrame,
        view: &View,
        index: usize,
        x: f32,
    ) {
        for line in frame.lines.iter().filter(|line| line.listed()) {
            if let Some(value) = line.values.get(index).copied().flatten()
                && let Some(y) = line.y(value, &view.scale)
                && plot.contains(Pos2::new(x, y))
            {
                painter.circle(
                    Pos2::new(x, y),
                    3.5,
                    theme::surface(),
                    Stroke::new(2.0, line.color()),
                );
            }
        }
    }
}
