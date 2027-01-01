//! What the painters of one frame are handed: the painter, what is drawn, where its parts go and
//! what is in view, with what follows from those. All of it is read only; what painting changes is
//! a [`FrameState`](super::frame::FrameState).

use super::frame::{FrameData, FrameLayout};
use super::scripts::{PaneInput, pane_plot, pane_price_format, pane_scale, shows_values};
use super::view::{Clocks, Timeline, View};
use super::*;
use crate::model::chart::viewport::zoom::Slots;
use crate::ui::pine::geometry::pane_has_scale;
use degenview_market_core::market::bucket::Calendar;

pub(super) struct Scene<'a> {
    /// Reaches the whole card.
    pub(super) painter: &'a egui::Painter,
    pub(super) data: &'a FrameData<'a>,
    pub(super) layout: &'a FrameLayout<'a>,
    pub(super) view: &'a View,
    /// The bars in view.
    pub(super) shown: &'a [Kline],
    /// How the chart's slots lie across the plot.
    pub(super) slots: Slots,
    format: PriceFormat,
    clocks: Clocks,
}

impl ChartCard {
    pub(super) fn scene<'a>(
        &self,
        painter: &'a egui::Painter,
        data: &'a FrameData<'a>,
        layout: &'a FrameLayout<'a>,
        view: &'a View,
    ) -> Scene<'a> {
        Scene {
            painter,
            data,
            layout,
            view,
            shown: &data.bars[view.start..view.end],
            slots: view.slots(layout.plot),
            format: self.price_format(),
            clocks: self.clocks(data.chart_type, (data.symbol, data.source)),
        }
    }
}

impl<'a> Scene<'a> {
    /// The market's symbol and provider.
    pub(super) fn market(&self) -> (&'a str, DataSource) {
        (self.data.symbol, self.data.source)
    }

    /// The calendar the bars drawn are counted by, where they follow one.
    pub(super) fn calendar(&self) -> Option<Calendar> {
        self.clocks.bars()
    }

    /// The middle of the slot `index` bars past the first one in view, before it or after the last
    /// one too.
    pub(super) fn x_at(&self, index: i64) -> f32 {
        self.slots.centre(self.view.start as f64 + index as f64)
    }

    /// The width of that slot.
    pub(super) fn width_at(&self, index: i64) -> f32 {
        self.slots.width_of(self.view.start as f64 + index as f64)
    }

    /// The middle of the bar at `index` among those in view.
    pub(super) fn x(&self, index: usize) -> f32 {
        self.x_at(index as i64)
    }

    pub(super) fn width(&self, index: usize) -> f32 {
        self.width_at(index as i64)
    }

    /// When the bar at `index` among all of them opened.
    pub(super) fn opened(&self, index: usize) -> i64 {
        let made = self.data.synthetic().and_then(|all| all.get(index));
        made.map_or(self.data.bars[index].open_time, |bar| bar.open_time)
    }

    /// How many bars lie after the last one in view: the scripts' series are indexed from the end.
    pub(super) fn tail(&self) -> usize {
        self.data.bars.len() - self.view.end
    }

    /// The close of the bar before the first one in view.
    pub(super) fn previous_close(&self) -> Option<f64> {
        let before = self.view.start.checked_sub(1)?;
        Some(self.data.bars[before].close)
    }

    /// What the bars in view were made from, on a chart that constructs its bars.
    pub(super) fn shown_synthetic(&self) -> Option<&'a [SyntheticBar]> {
        let all = self.data.synthetic()?;
        Some(&all[self.view.start..self.view.end])
    }

    /// Reaches the price chart and its axes, and nothing where the price chart has no room.
    pub(super) fn main_painter(&self) -> egui::Painter {
        if self.layout.main_visible {
            self.painter.clone()
        } else {
            self.painter.with_clip_rect(Rect::NOTHING)
        }
    }

    /// What is painted in the bars' colours alone has to be seen where it is painted.
    pub(super) fn backdrop(&self) -> canvas::Backdrop {
        canvas::Backdrop::new(
            self.layout.style.fill,
            theme::chart_surface(),
            self.layout.full_rect.y_range(),
        )
    }

    /// The plot and, under it, each script pane as wide as the plot.
    pub(super) fn areas(&self) -> impl Iterator<Item = Rect> + use<'a> {
        let layout = self.layout;
        layout
            .main_visible
            .then_some(layout.plot)
            .into_iter()
            .chain(
                layout
                    .pane_rects
                    .iter()
                    .map(move |pane| Rect::from_x_y_ranges(layout.plot.x_range(), pane.y_range())),
            )
    }

    /// The colour the first script that recolours the bar at `index` in view gives it, in the
    /// order the scripts were applied.
    pub(super) fn recolour(&self, index: usize) -> Option<Color32> {
        self.layout
            .bar_color_outputs
            .iter()
            .find_map(|pine| chart_render::bar_color_at(pine, self.shown.len(), self.tail(), index))
    }

    fn timeline(&self) -> Timeline<'a> {
        Timeline {
            bars: self.data.bars,
            market: self.data.candles,
            clocks: self.clocks,
        }
    }

    /// Where times and prices lie on the price plot.
    pub(super) fn projection(&self) -> Projection<'a> {
        let (plot, ctx) = (self.layout.plot, self.painter.ctx());
        self.view
            .projection(plot, self.format, self.timeline(), ctx)
    }

    /// Where times and values lie on a script pane.
    pub(super) fn pane_projection<'p>(&'p self, pane: &'p PaneInput) -> Projection<'p> {
        self.view
            .projection_on(pane, self.timeline(), self.painter.ctx())
    }

    /// Whether the script pane at `index` has values to scale.
    pub(super) fn pane_has_values(&self, index: usize) -> bool {
        pane_has_scale(
            self.layout.pane_outputs[index].1,
            self.view.visible,
            self.shown,
        )
    }

    /// Where the script pane at `index` draws its values, and the scale it fits them to.
    pub(super) fn pane_surface(&self, index: usize) -> (Rect, PriceScale) {
        let area = pane_plot(self.layout.plot, self.layout.pane_rects[index]);
        let scale = pane_scale(
            self.layout.pane_outputs[index].1,
            self.view.visible,
            self.shown,
            area,
            self.view.slot_width,
            self.layout.pane_specs[index].zoom,
        );
        (area, scale)
    }

    /// The script pane at `index` as its drawings see it: its values lie in `area`, on `scale`.
    pub(super) fn pane_on(&self, index: usize, area: Rect, scale: PriceScale) -> PaneInput {
        let (id, pine) = self.layout.pane_outputs[index];
        PaneInput {
            id,
            rect: self.layout.pane_rects[index],
            area,
            format: pane_price_format(pine, &scale),
            scale,
        }
    }

    /// The script pane at `index`, where values can be read in it: not in a folded one, or one
    /// with nothing to scale (a script still waiting for its inputs).
    pub(super) fn readable_pane(&self, index: usize) -> Option<PaneInput> {
        (shows_values(self.layout.pane_rects[index]) && self.pane_has_values(index)).then(|| {
            let (area, scale) = self.pane_surface(index);
            self.pane_on(index, area, scale)
        })
    }

    /// The panes that show values and can have drawings: not the preview of a script being
    /// written.
    pub(super) fn panes(&self) -> Vec<PaneInput> {
        (0..self.layout.pane_outputs.len())
            .filter(|index| self.layout.pane_outputs[*index].0 != PREVIEW_INSTANCE)
            .filter_map(|index| self.readable_pane(index))
            .collect()
    }
}
