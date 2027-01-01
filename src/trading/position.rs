//! Orders on an open position and the leverage of a market, for any venue that holds positions.
//!
//! A position is closed or protected by an order that can only reduce it, so a mistake or a late
//! answer never opens one the other way. Leverage belongs to the market on the account: it is
//! changed by itself, after its own confirmation, and never along with an order.

use degenview_brokers::{Approved, Decimal, MarginMode, MarginTerms, MarketRef, PositionSide};

use super::draft::{DraftCheck, PreviewResult, SubmitResult};
use super::model::Binding;
use super::task::Task;
use crate::i18n::{tr, tr_c};
use crate::model::broker::ticket::PriceStep;

/// What an order does to a position.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PositionAction {
    CloseAtMarket,
    CloseAtLimit,
    StopLoss,
    TakeProfit,
}

impl PositionAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::CloseAtMarket => tr!("Close at market"),
            Self::CloseAtLimit => tr!("Close at a limit"),
            Self::StopLoss => tr!("Stop loss"),
            Self::TakeProfit => tr!("Take profit"),
        }
    }

    pub fn needs_price(self) -> bool {
        !matches!(self, Self::CloseAtMarket)
    }

    /// Whether it waits for its price as a trigger.
    pub fn is_protection(self) -> bool {
        matches!(self, Self::StopLoss | Self::TakeProfit)
    }
}

/// An order on one position, as typed.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionDraft {
    /// The venue's id of the market.
    pub product: String,
    /// Which position, where a market can hold a long and a short.
    pub long: bool,
    pub action: PositionAction,
    pub size_text: String,
    /// The limit, or the price that sets the order off.
    pub price_text: String,
    /// What the venue's preview said and the user agreed to.
    pub approved: Approved,
}

/// The position an order is about, as it is now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PositionFacts {
    /// What the venue calls the market.
    pub market: String,
    pub base_asset: String,
    /// What prices and fees are in.
    pub quote_asset: String,
    pub size: Decimal,
    pub entry: String,
    pub mark: Option<Decimal>,
    pub price_step: PriceStep,
    pub price_precision: Decimal,
    pub size_increment: Decimal,
}

impl PositionFacts {
    /// The mark price on the nearest valid one, for an order's price to start from.
    pub fn start_price(&self) -> Option<Decimal> {
        self.mark.map(|mark| self.price_step.nearest(mark))
    }
}

/// The leverage and margin mode of a market on the account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeverageTerms {
    pub leverage: u32,
    pub isolated: bool,
}

/// What is in force in a market, and what it allows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeverageView {
    pub now: LeverageTerms,
    pub max: u32,
    pub allows_cross: bool,
    pub allows_isolated: bool,
}

/// What a venue with positions is asked about them. Every call answers later or at once with an
/// error; none waits.
pub trait PositionVenue {
    /// The position now; `None` once it is closed.
    fn position(&self, product: &str, long: bool) -> Option<PositionFacts>;

    /// What is held in a chart's market now: whether each position is a long, and its size.
    fn held(&self, market: &MarketRef) -> Vec<(bool, Decimal)>;

    /// What is wrong with an order on a position, as far as is known without asking the venue.
    fn check_position_order(&self, draft: &PositionDraft) -> DraftCheck;

    fn preview_position_order(
        &self,
        draft: &PositionDraft,
        binding: &Binding,
    ) -> Task<Result<PreviewResult, String>>;

    /// Sends it, for the account and connection it was reviewed against.
    fn submit_position_order(&self, draft: &PositionDraft, binding: &Binding)
    -> Task<SubmitResult>;

    /// The venue's id and name of a chart's market, where its leverage can be changed.
    fn leverage_market(&self, market: &MarketRef) -> Option<(String, String)>;

    fn leverage(&self, product: &str) -> Task<Result<LeverageView, String>>;

    /// Changes a market's leverage or margin mode from what the user saw in force, once.
    fn set_leverage(
        &self,
        product: &str,
        from: LeverageTerms,
        to: LeverageTerms,
        binding: &Binding,
    ) -> Task<Result<LeverageView, String>>;
}

pub fn side_word(side: PositionSide) -> &'static str {
    match side {
        PositionSide::Long => tr_c!("position side", "LONG"),
        PositionSide::Short => tr_c!("position side", "SHORT"),
    }
}

pub fn mode_word(isolated: bool) -> &'static str {
    if isolated {
        tr_c!("margin mode", "Isolated")
    } else {
        tr_c!("margin mode", "Cross")
    }
}

/// "5× · Isolated", or as much of it as the venue said.
pub fn leverage_text(leverage: Option<Decimal>, isolated: Option<bool>) -> String {
    let leverage = leverage.map(|leverage| format!("{}×", leverage.normalize()));
    match (leverage, isolated.map(mode_word)) {
        (Some(leverage), Some(mode)) => format!("{leverage} · {mode}"),
        (Some(leverage), None) => leverage,
        (None, Some(mode)) => mode.to_owned(),
        (None, None) => "—".to_owned(),
    }
}

/// The same for terms the venue stated together, or a dash.
pub fn terms_text(terms: Option<MarginTerms>) -> String {
    leverage_text(
        terms.map(|terms| Decimal::from(terms.leverage)),
        terms.map(|terms| terms.mode == MarginMode::Isolated),
    )
}

impl LeverageTerms {
    pub fn text(self) -> String {
        leverage_text(Some(Decimal::from(self.leverage)), Some(self.isolated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leverage_reads_as_much_as_the_venue_said() {
        let five = Some(Decimal::from(5));
        assert_eq!(leverage_text(five, Some(true)), "5× · Isolated");
        assert_eq!(leverage_text(five, None), "5×");
        assert_eq!(leverage_text(None, Some(false)), "Cross");
        assert_eq!(leverage_text(None, None), "—");
        let terms = LeverageTerms {
            leverage: 20,
            isolated: false,
        };
        assert_eq!(terms.text(), "20× · Cross");
    }

    /// The arrows of an empty field count from a price that the market takes: from a mark between two
    /// steps every press would land on one it refuses.
    #[test]
    fn a_price_starts_on_the_markets_step() {
        let d = |text: &str| text.parse::<Decimal>().expect("a number");
        let mut facts = PositionFacts {
            market: "BTC".to_owned(),
            base_asset: "BTC".to_owned(),
            quote_asset: "USDC".to_owned(),
            size: d("1"),
            entry: String::new(),
            mark: Some(d("91234.56")),
            price_step: PriceStep::fixed(d("0.5")),
            price_precision: d("0.5"),
            size_increment: d("0.001"),
        };
        assert_eq!(facts.start_price(), Some(d("91234.5")));
        facts.mark = None;
        assert_eq!(facts.start_price(), None);
    }

    #[test]
    fn only_a_close_at_market_needs_no_price() {
        for action in [
            PositionAction::CloseAtLimit,
            PositionAction::StopLoss,
            PositionAction::TakeProfit,
        ] {
            assert!(action.needs_price(), "{action:?}");
        }
        assert!(!PositionAction::CloseAtMarket.needs_price());
        assert!(!PositionAction::CloseAtLimit.is_protection());
    }
}
