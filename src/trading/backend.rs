//! The one interface every venue implements for the trading screens.
//!
//! The order sheet is written against this trait, so adding a broker adds an adapter and nothing in
//! the sheet. (The live orders panel and the chart's order lines are not on it yet.) Reading is synchronous and cheap (an
//! `Arc` snapshot or a locked read); a screen calls these every frame. Anything that waits on a
//! network is a command with a handle that is polled, and arrives with the order entry.

use degenview_brokers::{Decimal, MarketRef, Side};

use crate::model::broker::chart::Unavailable as ChartUnavailable;

use super::broker::commands::BrokerCommands;
use super::draft::{CancelResult, DraftCheck, PreviewResult, SubmitResult, TradeDraft};
use super::model::{
    AccountStats, AccountStrip, Amount, BackendState, BalanceRow, Binding, ChartLines, FillRow,
    MarketAccess, Note, OrderRow, PositionRow, QuoteView, VenueInfo,
};
use super::sizing::SizingFacts;
use super::task::Task;

pub trait TradingBackend: Send + Sync {
    fn info(&self) -> VenueInfo;

    fn state(&self) -> BackendState;

    /// The account the orders go to; `None` while there is none to show.
    fn account(&self) -> Option<AccountStrip>;

    /// The account's numbers for the strip at the top of the orders panel. Calling it says the
    /// prices behind them are wanted, so call it every frame the strip is drawn.
    fn stats(&self) -> Option<AccountStats>;

    /// What can be spent on an order of `side` in `market`: the quote asset to buy, the base asset
    /// to sell (a venue that nets positions counts its free funds either way).
    fn available(&self, market: &MarketRef, side: Side) -> Option<Amount>;

    /// What sizes and exits typed as money or percentages are worked out from. `None` where a size
    /// is only typed in units: an order of real money does not change size by itself as its price
    /// moves.
    fn sizing(&self, _market: &MarketRef) -> Option<SizingFacts> {
        None
    }

    /// Whether the chart's market is this venue's and what may be asked of it.
    fn market(&self, market: &MarketRef) -> MarketAccess;

    /// The market's best prices. Calling it says something on screen wants them, so a venue that
    /// reads them on demand keeps doing so; call it every frame they are drawn.
    fn quote(&self, market: &MarketRef) -> Option<QuoteView>;

    /// Every order the venue knows of, working and finished, newest first.
    fn orders(&self) -> Vec<OrderRow>;

    /// What is wrong with the order as typed, and what it would cost as far as can be known without
    /// asking the venue. Cheap: called every frame.
    fn check(&self, market: &MarketRef, draft: &TradeDraft) -> DraftCheck;

    /// The largest size of `side` in `market` the account can afford at `price` (the reference price
    /// when `None`), a whole number of the market's size increments.
    fn max_size(&self, market: &MarketRef, side: Side, price: Option<Decimal>) -> Option<Decimal>;

    /// The account and connection an order made now would go to. Read once, when a preview is
    /// asked for, and handed back to `preview` and `submit`.
    fn binding(&self) -> Binding;

    /// Asks the venue what the order would do, without placing it. The draft must be complete.
    /// Refused if `binding` is no longer the account and connection the venue is using.
    fn preview(
        &self,
        market: &MarketRef,
        draft: &TradeDraft,
        binding: &Binding,
    ) -> Task<Result<PreviewResult, String>>;

    /// Sends the order. The draft must be complete. Refused, with nothing sent, unless `binding` is
    /// still the account and connection the venue is using: the one the order was reviewed against.
    fn submit(
        &self,
        market: &MarketRef,
        draft: &TradeDraft,
        binding: &Binding,
    ) -> Task<SubmitResult>;

    /// Sentences about the connection the orders panel shows above its tables (a key that can only
    /// view, orders held for another account, the last error). Empty when there is nothing to say.
    fn notes(&self) -> Vec<Note> {
        Vec::new()
    }

    /// Whether the panel offers a new order: the venue is ready and the credential may trade.
    fn can_order(&self) -> bool {
        self.state().is_ready()
    }

    /// The most recent executions the venue holds, in no particular order.
    fn recent_fills(&self) -> Vec<FillRow> {
        Vec::new()
    }

    /// What the account holds, one row per asset it holds any of.
    fn balances(&self) -> Vec<BalanceRow> {
        Vec::new()
    }

    /// Whether the venue holds positions on margin rather than assets.
    fn holds_positions(&self) -> bool {
        false
    }

    /// Whether the venue is only read: nothing is offered that would change the account.
    fn read_only(&self) -> bool {
        false
    }

    /// The open positions. Calling it says something on screen shows them, so a venue that reads
    /// them on demand keeps doing so; call it every frame they are drawn.
    ///
    /// `None` while they have not been read, which is not the same as there being none.
    fn positions(&self) -> Option<Vec<PositionRow>> {
        None
    }

    /// Why a chart of `market` offers no order entry here, or `None` when it does. `replay` is
    /// whether the chart is a replay, whose prices are history.
    fn chart_unavailable(
        &self,
        _market: Option<&MarketRef>,
        _replay: bool,
    ) -> Option<ChartUnavailable> {
        Some(ChartUnavailable::NotAMarket)
    }

    /// What a chart of `market` draws: the price step and a line for each working order. `None`
    /// when the market is not one of this venue's or nothing has been read yet.
    fn chart_lines(&self, _market: &MarketRef) -> Option<ChartLines> {
        None
    }

    /// What a connected broker can be asked beyond taking an order (cancel several, look one up,
    /// read older orders and fills, edit one in place). A venue that has none answers `None`.
    fn broker_commands(&self) -> Option<&dyn BrokerCommands> {
        None
    }

    /// Cancels the working order with this id (an [`OrderRow::id`](super::model::OrderRow::id)).
    fn cancel(&self, order_id: &str) -> Task<CancelResult>;
}
