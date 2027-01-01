//! A portfolio card in the grid.

use super::watchlists::Lists;
use crate::model::portfolio::card::PortfolioCard;
use crate::ui::ChartCardAction;
use crate::ui::portfolio::cards;
use crate::ui::workspace::grid::card;
use crate::workspace::ChartWorkspace;
use eframe::egui;

impl ChartWorkspace {
    /// Draws `shown`, the card of chart `index`, which keeps what the user changed on it.
    pub(super) fn draw_portfolio_card(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        mut shown: PortfolioCard,
        lists: &Lists,
    ) -> ChartCardAction {
        let chart = &mut self.charts[index];
        let instrument = shown.instrument_id();
        card::padded(ui, |ui| {
            let mut action = ChartCardAction::default();
            let data = self.card_env.as_ref().map(|env| {
                let runtime = chart.card_runtime.get_or_insert_with(|| env.runtime());
                env.view(runtime, &shown, ui.ctx())
            });
            let scope = data
                .as_ref()
                .map_or_else(|| shown.scope_name(&[]), |data| data.scope_name.clone());
            cards::header(
                ui,
                &shown,
                &scope,
                chart.id,
                lists.is_favorite(&instrument),
                &lists.memberships(&instrument),
                &mut action,
            );
            if cards::body(ui, &mut shown, data.as_ref(), chart.id) {
                action.focus_requested = true;
            }
            chart.card = Some(shown);
            action
        })
    }
}
