//! The strategy report's figures by name, each with what it means: one label and one explanation,
//! whichever layout of the report shows it. The explanation is behind an info icon after the name:
//! hovering shows it, a click keeps it open.

use crate::i18n::tr;
use crate::ui::{
    accessibility,
    icons::{self, Icon},
    kit, theme,
};
use eframe::egui::{self, Rect, Role, Sense, Ui, Vec2, pos2, vec2};

/// The side of the icon, and the room it takes after a name: the gap before it and its margin.
const ICON: f32 = 12.0;
pub(crate) const INFO_WIDTH: f32 = 19.0;
/// The height a click on the icon lands in.
const INFO_HEIGHT: f32 = 18.0;
const HELP_WIDTH: f32 = 270.0;

#[derive(Clone, Copy)]
pub(crate) enum Metric {
    NetProfit,
    WinRate,
    ProfitFactor,
    MaxDrawdown,
    ClosedTrades,
    AverageTrade,
    OpenProfit,
    FinalEquity,
    BuyAndHold,
    Commission,
    Slippage,
    Sharpe,
    Sortino,
    Calmar,
    Omega,
    AnnualReturn,
    AnnualVolatility,
    RecoveryFactor,
    Payoff,
    ResultMedian,
    ResultLow,
    ResultHigh,
    LossChance,
    DrawdownMedian,
    DrawdownWorst,
}

impl Metric {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NetProfit => tr!("Net profit"),
            Self::WinRate => tr!("Win rate"),
            Self::ProfitFactor => tr!("Profit factor"),
            Self::MaxDrawdown => tr!("Max drawdown"),
            Self::ClosedTrades => tr!("Closed trades"),
            Self::AverageTrade => tr!("Avg trade"),
            Self::OpenProfit => tr!("Open P&L"),
            Self::FinalEquity => tr!("Final equity"),
            Self::BuyAndHold => tr!("Buy & hold"),
            Self::Commission => tr!("Commission"),
            Self::Slippage => tr!("Slippage"),
            Self::Sharpe => tr!("Sharpe"),
            Self::Sortino => tr!("Sortino"),
            Self::Calmar => tr!("Calmar"),
            Self::Omega => tr!("Omega"),
            Self::AnnualReturn => tr!("CAGR"),
            Self::AnnualVolatility => tr!("Annual volatility"),
            Self::RecoveryFactor => tr!("Recovery factor"),
            Self::Payoff => tr!("Avg win / avg loss"),
            Self::ResultMedian => tr!("Median result"),
            Self::ResultLow => tr!("5th percentile"),
            Self::ResultHigh => tr!("95th percentile"),
            Self::LossChance => tr!("Chance of a loss"),
            Self::DrawdownMedian => tr!("Median drawdown"),
            Self::DrawdownWorst => tr!("Drawdown, worst 5%"),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::NetProfit => tr!(
                "Profit of the closed trades after costs, and that profit as a percentage of the starting capital."
            ),
            Self::WinRate => tr!(
                "Share of the closed trades that made money. How large the wins and losses are matters as much."
            ),
            Self::ProfitFactor => tr!(
                "Total gains divided by total losses. Above 1 the trades made money, below 1 they lost it."
            ),
            Self::MaxDrawdown => tr!(
                "The largest fall from the highest equity of closed trades to the lowest the account reached, prices inside bars included, in percent of that peak and in money. Smaller is better."
            ),
            Self::ClosedTrades => tr!(
                "How many trades were closed. The fewer there are, the less the other figures prove. A partial exit counts as a trade of its own."
            ),
            Self::AverageTrade => {
                tr!("Net profit per closed trade. A small one can vanish with higher costs.")
            }
            Self::OpenProfit => tr!(
                "Gain or loss of the positions still open at the last bar. It is not final until they close."
            ),
            Self::FinalEquity => tr!("The account at the last bar, open positions included."),
            Self::BuyAndHold => tr!(
                "Return from buying at the first trade's entry price and holding to the last bar, without costs."
            ),
            Self::Commission => tr!(
                "What each order is charged, as the script sets it. With none, the result leaves out fees a real account pays."
            ),
            Self::Slippage => tr!(
                "How many ticks worse market and stop orders fill, as the script sets it. With none, the result assumes perfect fills."
            ),
            Self::Sharpe => tr!(
                "Average monthly return of the trades above the risk-free rate, divided by how much the returns vary. Runs under three months use daily returns. Needs at least two trades. Higher is better."
            ),
            Self::Sortino => tr!(
                "Like the Sharpe ratio, but only returns below the risk-free rate count as risk. Higher is better."
            ),
            Self::Calmar => tr!(
                "Yearly growth divided by the deepest fall from a peak in percent. Above 1 a year's growth exceeds that fall, below 0 the account shrank."
            ),
            Self::Omega => tr!(
                "Returns of the good days added up, divided by those of the bad days, open positions included. Above 1 the good days outweigh the bad. A bar longer than a day counts as one."
            ),
            Self::AnnualReturn => tr!(
                "Growth of the account per year, compounded, over all the bars of the run, those before the first trade included."
            ),
            Self::AnnualVolatility => tr!(
                "How much the daily returns vary, scaled to a year, open positions included. Lower means a steadier account. A bar longer than a day gives one return."
            ),
            Self::RecoveryFactor => tr!(
                "What the account made, divided by its largest drawdown in money. Above 1 it made more than that fall, below 0 it lost."
            ),
            Self::Payoff => tr!(
                "The average winning trade divided by the average losing one. Below 1 the strategy has to win more often than it loses."
            ),
            Self::ResultMedian => tr!(
                "The middle result of the simulation: half the runs ended above it, half below."
            ),
            Self::ResultLow => tr!("About 5% of the runs ended at this result or worse."),
            Self::ResultHigh => tr!("About 5% of the runs ended at this result or better."),
            Self::LossChance => tr!(
                "Share of the runs that ended with less than the starting capital. Zero does not rule out a loss in trading."
            ),
            Self::DrawdownMedian => {
                tr!("The middle of the runs' largest drawdowns: half of them fell deeper.")
            }
            Self::DrawdownWorst => tr!("About 5% of the runs fell deeper than this at some point."),
        }
    }

    /// The icon after a name of `label`'s size drawn at the top left of `cell`, within it. `id` is
    /// the figure's own.
    pub(crate) fn info(self, ui: &Ui, id: egui::Id, cell: Rect, label: Vec2) {
        let left = cell.left() + label.x.min((cell.width() - INFO_WIDTH).max(0.0));
        let area = Rect::from_center_size(
            pos2(left + INFO_WIDTH / 2.0, cell.top() + label.y / 2.0),
            vec2(INFO_WIDTH, INFO_HEIGHT),
        );
        let response = ui
            .interact(
                area,
                kit::child_button_id(id, "metric-help"),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
        let color = if response.hovered() || response.has_focus() || open {
            theme::text_primary()
        } else {
            theme::text_tertiary()
        };
        icons::paint(
            ui.painter(),
            Rect::from_center_size(area.center(), Vec2::splat(ICON)),
            Icon::InfoCircle,
            color,
        );
        if response.has_focus() {
            kit::focus::paint_ring(
                ui.painter(),
                Rect::from_center_size(area.center(), Vec2::splat(ICON)),
                ICON / 2.0,
            );
        }
        let response = accessibility::label_as(
            response,
            Role::Button,
            tr!(
                "{label}: {value}",
                label = self.label(),
                value = self.hint()
            ),
        );
        let popup = egui::Popup::from_toggle_button_response(&response)
            .frame(kit::menu_frame().inner_margin(egui::Margin::same(12)))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        if kit::show_popup(&response, popup, |ui| self.help(ui)).is_none() && !open {
            response.on_hover_ui(|ui| self.help(ui));
        }
    }

    fn help(self, ui: &mut Ui) {
        ui.set_width(HELP_WIDTH.min((ui.ctx().content_rect().width() - 40.0).max(80.0)));
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(kit::text(
            self.label(),
            kit::size::BODY,
            kit::MEDIUM,
            theme::text_primary(),
        ));
        ui.label(kit::text(
            self.hint(),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ));
    }
}
