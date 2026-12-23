//! The preview chart's header, the one a workspace's chart has: the market's logo and name (the
//! company's, for a stock), timeframe, exchange and the bar's change. Its name opens the market
//! picker.

use super::PreviewState;
use crate::ui::ChartCardAction;
use degenview_market_core::Kline;
use eframe::egui::{self, Rect, Ui, vec2};

/// The room between the header and the chart area's edges.
pub(super) const HEADER_PADDING: f32 = 4.0;

impl PreviewState {
    /// Where the header stands over a chart filling `area`.
    pub(super) fn header_rect(&self, area: Rect) -> Rect {
        Rect::from_min_size(
            area.min + vec2(HEADER_PADDING, HEADER_PADDING),
            vec2(
                area.width() - 2.0 * HEADER_PADDING,
                self.card.header_height(),
            ),
        )
    }

    /// Draws the header over the chart, after it, so its name sits above the plot's own pointer
    /// area.
    pub(super) fn header(&mut self, ui: &mut Ui, rect: Rect, candles: &[Kline]) {
        let listing = self
            .listings
            .of_market(self.market.source, &self.market.ticker, ui.ctx());
        self.card.set_listing(listing);
        let mut action = ChartCardAction::default();
        let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        self.card.header(
            &mut header_ui,
            &self.market.ticker,
            self.market.source,
            candles,
            false,
            false,
            &[],
            &mut action,
            super::chart::CHART_ID,
        );
        if action.settings_requested {
            self.open_market_picker();
        }
    }
}
