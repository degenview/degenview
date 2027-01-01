//! A chart's plot as it was last drawn, as a map between anchors and places on the plot: what
//! carries a copied drawing to the same spot on screen of another chart.

use super::{ChartCard, ViewGeometry};
use crate::model::drawings::Anchor;
use crate::ui::drawing::render::TimeIndex;
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::{DataSource, Kline};
use eframe::egui::Rect;

/// Where a chart's bars and prices lay when it was last drawn.
pub struct PlotMap {
    view: ViewGeometry,
    /// The bars the chart draws.
    bars: Vec<Kline>,
    calendar: Option<Calendar>,
}

impl PlotMap {
    /// Where `anchor` lies, as fractions of the plot's width and height. Outside 0 to 1 when it
    /// is off the plot. `on_bar` says whether it is a point on a bar.
    pub fn fraction(&self, anchor: Anchor, on_bar: bool) -> [f32; 2] {
        let plot = self.view.plot;
        let times = TimeIndex::new(&self.bars, self.calendar);
        let index = if on_bar {
            times.index_of(anchor.time_ms)
        } else {
            times.place_of(anchor.time_ms)
        };
        let slots = (index - self.view.start as f64) as f32 + 0.5 + self.view.lead;
        let y = self.view.scale().y(anchor.price);
        [
            slots * self.view.slot_width / plot.width(),
            (y - plot.top()) / plot.height(),
        ]
    }

    /// `time_ms` carried to `x`, a fraction of the plot's width: a point on a bar goes to the bar
    /// there, and keeps its time if that is its own.
    pub fn time_at(&self, x: f32, time_ms: i64, on_bar: bool) -> i64 {
        let slots = x * self.view.plot.width() / self.view.slot_width - 0.5 - self.view.lead;
        let index = f64::from(slots) + self.view.start as f64;
        let times = TimeIndex::new(&self.bars, self.calendar);
        if on_bar {
            times.kept(time_ms, times.time_at(index.round()))
        } else {
            times.time_at(index)
        }
    }

    /// The price `lift` points above `y`, a fraction of the plot's height.
    pub fn price_at(&self, y: f32, lift: f32) -> f64 {
        let plot: Rect = self.view.plot;
        self.view
            .scale()
            .price(plot.top() + y * plot.height() - lift)
    }

    /// The price drawn `lift` points above `price`.
    pub fn lifted(&self, price: f64, lift: f32) -> f64 {
        let scale = self.view.scale();
        scale.price(scale.y(price) - lift)
    }
}

impl ChartCard {
    /// The map of the plot last drawn; `None` before the chart has been drawn with bars.
    /// `candles` are those the chart shows (cut at a replay cursor).
    pub fn plot_map(&self, candles: &[Kline], market: (&str, DataSource)) -> Option<PlotMap> {
        let view = self.last.view.clone()?;
        let bars = self
            .constructed_bars(candles, market)
            .unwrap_or_else(|| candles.to_vec());
        let chart_type = self.effective_chart_type(market.1);
        (!bars.is_empty() && view.plot.width() > 0.0 && view.plot.height() > 0.0).then(|| PlotMap {
            view,
            calendar: self.bar_calendar(chart_type, market),
            bars,
        })
    }

    /// A plot as if drawn: `plot` showing `bars` slots from the first candle, between the prices.
    #[cfg(test)]
    pub(crate) fn pretend_drawn(&mut self, plot: Rect, bars: usize, prices: (f64, f64)) {
        self.last.view = Some(ViewGeometry {
            start: 0,
            end: bars,
            lead: 0.0,
            slot_width: plot.width() / bars as f32,
            widths: None,
            minimum: prices.0,
            maximum: prices.1,
            logarithmic: false,
            inverted: false,
            plot,
            top_inset: 0.0,
            total: bars,
            reserved: 0,
        });
    }
}
