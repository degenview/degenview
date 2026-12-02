//! IBKR positions: the Open Positions section of a Flex statement, read into the app's own types,
//! so the IBKR tab and the cost-basis line a chart draws need no network of their own.
//!
//! Read-only. Nothing here places, changes or cancels an order. A Flex statement is a snapshot
//! IBKR generates when asked (`flex`), so each position carries the report date the statement is as
//! of: a fill made after that date is not in it.

pub mod flex;
pub mod options;

#[cfg(test)]
mod tests;

use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub use flex::ParsedPositions;
pub use options::{SoldOption, sold_by_market};

/// What a statement row holds. Only stocks, and the options the account has sold against one, are
/// charted: mapping a future or a currency onto a market the app has would draw a line on the wrong
/// instrument, so they are listed with their reason instead.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum AssetCategory {
    Stock,
    /// Options, futures, currencies, bonds and funds: whatever else an IBKR account can hold, as
    /// the statement names it (`OPT`, `CASH`, `BOND`, …).
    Other(String),
}

impl AssetCategory {
    /// Reads `assetCategory`, which is `STK` for a stock in IBKR's exports.
    pub fn of(text: &str) -> Self {
        let text = text.trim();
        if text.eq_ignore_ascii_case("STK") || text.eq_ignore_ascii_case("stock") {
            Self::Stock
        } else {
            Self::Other(text.to_owned())
        }
    }

    pub fn is_stock(&self) -> bool {
        matches!(self, Self::Stock)
    }

    /// Whether the row is an option: `OPT` in IBKR's exports. Which way round the option is held
    /// decides whether it is charted — a short one is drawn on its underlying's chart, a long one is
    /// listed with the rows that have no line.
    pub fn is_option(&self) -> bool {
        matches!(self, Self::Other(name) if name.eq_ignore_ascii_case("OPT"))
    }
}

/// One open position, as the statement reported it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Position {
    /// The IBKR account it is held in (`U1234567`).
    pub account: String,
    /// IBKR's contract id, which outlives a ticker change. Absent from a statement that leaves it
    /// out, or written as something this app cannot hold.
    pub conid: Option<u64>,
    /// The ticker as IBKR writes it: `AAPL`, `BRK B` for a share class.
    pub symbol: String,
    /// The contract's name, for the row's second line.
    pub description: String,
    pub category: AssetCategory,
    /// Where it is listed (`NASDAQ`, `NYSE`, `IBIS`), which is what picks the app's market.
    pub listing_exchange: String,
    /// The currency the position is priced in.
    pub currency: String,
    /// Shares held: negative for a short.
    pub quantity: f64,
    /// What a share cost, fees included: the line a chart draws.
    pub cost_basis_price: f64,
    /// What the whole position cost, when the statement says.
    pub cost_basis_money: Option<f64>,
    /// The mark IBKR valued the position at.
    pub mark_price: Option<f64>,
    /// The position's value at that mark.
    pub position_value: Option<f64>,
    /// The statement's report date, at midnight UTC.
    pub report_date: Option<i64>,
}

impl Position {
    /// The mark against the cost basis, signed so a short whose mark fell reads as a gain. `None`
    /// without a mark in the statement: the app has its own quote for that, not this.
    pub fn unrealized(&self) -> Option<f64> {
        let mark = self.mark_price?;
        Some((mark - self.cost_basis_price) * self.quantity)
    }
}

/// The ticker a chart knows this share class by: IBKR writes `BRK B` for a class a chart lists as
/// `BRK.B`, so a position and a chart are matched on the letters and digits alone.
pub fn market_key(symbol: &str) -> String {
    symbol
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

/// The cost basis a chart of `symbol` draws the line at, from a statement's positions. `None` when
/// the account holds none of that market: a line at zero would claim a position the user has not.
pub fn cost_basis_for(positions: &[Position], symbol: &str) -> Option<f64> {
    let key = market_key(symbol);
    positions
        .iter()
        .find(|position| market_key(&position.symbol) == key)
        .map(|position| position.cost_basis_price)
}

/// Which side of the market a fill was on.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum TradeSide {
    Buy,
    Sell,
}

/// One fill of the statement's Trades section: where, when and at what price the account bought or
/// sold, which is what a chart of that market draws a small arrow from.
///
/// A statement asked for lot-level detail reports each closed lot instead of a fill, with the price
/// and moment the lot was opened; [`flex::parse`] reads those as the buy they were.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Trade {
    /// The IBKR account it was made in (`U1234567`).
    pub account: String,
    /// IBKR's contract id, which outlives a ticker change.
    pub conid: Option<u64>,
    /// The ticker as IBKR writes it: `AAPL`, `BRK B` for a share class.
    pub symbol: String,
    pub category: AssetCategory,
    /// The currency it was traded in.
    pub currency: String,
    pub side: TradeSide,
    /// Shares or contracts, unsigned: the side carries the sign.
    pub quantity: f64,
    /// What a share was filled at, fees not included.
    pub price: f64,
    /// When it filled, in UTC milliseconds.
    pub at_ms: i64,
}

/// A statement's fills by market ([`market_key`]), each market's in the order the statement wrote
/// them: what a chart of that market draws arrows from.
pub fn trades_by_market(trades: &[Trade]) -> HashMap<String, Vec<Trade>> {
    let mut by_market: HashMap<String, Vec<Trade>> = HashMap::new();
    for trade in trades {
        by_market
            .entry(market_key(&trade.symbol))
            .or_default()
            .push(trade.clone());
    }
    by_market
}

/// A row of the statement that is read but not charted, and why: it stays on screen under the list
/// so an option or a closed lot is accounted for rather than silently missing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Skipped {
    pub symbol: String,
    pub category: AssetCategory,
    pub reason: SkipReason,
}

/// Why a row is not in the list.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum SkipReason {
    /// A row that is neither a share nor an option the account sold: a future, a currency, a bond,
    /// or an option held long. Statements stored before the sold options were drawn name it
    /// `NotAStock`, and a stored statement must still read.
    #[serde(alias = "NotAStock")]
    NotAChartable,
    NoSymbol,
    NoCostBasis,
    NoQuantity,
    /// An option the account sold whose expiry and strike the statement does not carry: it has no
    /// place on its underlying's chart.
    NoContract,
}

impl SkipReason {
    /// The reason in the language in use.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::NotAChartable => tr!("Only shares and sold options are charted."),
            Self::NoSymbol => tr!("The statement has no ticker for this row."),
            Self::NoCostBasis => tr!("The statement has no cost basis for this row."),
            Self::NoQuantity => tr!("The position is closed."),
            Self::NoContract => tr!("The statement has no strike or expiry for this option."),
        }
    }
}
