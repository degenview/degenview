//! What a broker's statement holds: the positions it lists, the fills it reports, the options the
//! account sold, and the rows that could not be turned into a line, each with its reason. The reader
//! ([`crate::ibkr::flex`]) fills them in, the app draws them, and nothing here is IBKR's own: a
//! statement is a snapshot as of a report date, so a fill made after that date is not in it.
//!
//! Read-only. Nothing here places, changes or cancels an order.

use crate::option::SoldOption;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[cfg(test)]
mod tests;

/// The section whose rows are the open positions, compared the way every name here is
/// ([`normalize`]), so `Open Positions` and `openPositions` are one name.
pub(crate) const POSITIONS_SECTION: &str = "openpositions";

/// The section whose rows are the account's fills, compared the way every name here is
/// ([`normalize`]), so `Trades` and `trades` are one name.
pub(crate) const TRADES_SECTION: &str = "trades";

/// The names the section holding the account's net asset value is written under, one per report date,
/// in the account's own currency: IBKR calls it `Equity Summary in Base`, and its XML-style deliveries
/// `NAV in Base` and `NetAssetValue in Base`.
pub(crate) const NAV_SECTIONS: [&str; 3] =
    ["equitysummaryinbase", "navinbase", "netassetvalueinbase"];

/// Whether this app reads `name`'s section into one of its typed tables. A section it does not
/// read is still carried by a [`crate::report::Report`] and can be shown as it is.
pub fn is_read_section(name: &str) -> bool {
    let name = normalize(name);
    name == POSITIONS_SECTION || name == TRADES_SECTION || NAV_SECTIONS.contains(&name.as_str())
}

/// A header or section name, compared ignoring case, spaces, underscores and punctuation: IBKR
/// writes `Cost Basis Price` in its CSV and `costBasisPrice` in its XML, and both must read.
pub(crate) fn normalize(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect()
}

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

    /// Whether the row is a bond: `BOND` in IBKR's exports. A bond has no chart of its own — its
    /// price is a percentage of its face value, which is no share's price — so its fills are listed
    /// in a table of their own rather than among the fills of the shares.
    pub fn is_bond(&self) -> bool {
        matches!(self, Self::Other(name) if name.eq_ignore_ascii_case("BOND"))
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

/// The account's net asset value as the statement's Equity Summary in Base section states it on one
/// report date: what the account was worth in its own currency, and the parts the section splits out.
///
/// The currency is the account's base currency, set on IBKR's site: the section carries no rate, so
/// a figure in another currency is the app's own conversion, never IBKR's.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Nav {
    /// The IBKR account it was reported for (`U1234567`).
    pub account: String,
    /// The account's base currency (`EUR`).
    pub currency: String,
    /// What the account was worth, short positions already taken off.
    pub total: f64,
    /// The cash the account held, when the section splits it out.
    pub cash: Option<f64>,
    /// The shares' value, when the section splits it out.
    pub stocks: Option<f64>,
    /// The contracts' value, negative for the ones the account is short, when the section splits it
    /// out.
    pub options: Option<f64>,
    /// The bonds' value, when the section splits it out. Absent from a statement written down before
    /// the bonds were read, which still reads without them.
    #[serde(default)]
    pub bonds: Option<f64>,
    /// The row's report date, at midnight UTC.
    pub report_date: Option<i64>,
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

/// What one statement gave up: the positions to show, the rows it could not turn into a line with
/// the reason, how many data rows stopped short of the header that describes them, and the names of
/// the sections it did carry — a statement with no positions section is named rather than shown as
/// an empty account.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct ParsedPositions {
    pub positions: Vec<Position>,
    pub skipped: Vec<Skipped>,
    pub unreadable: usize,
    pub sections: Vec<String>,
    /// The options the account has sold: the ones it still holds short and the ones it has closed,
    /// what charts of their underlyings draw bands for.
    #[serde(default)]
    pub options: Vec<SoldOption>,
    /// The account's fills, from the statement's Trades section: the arrows a chart of that market
    /// draws, oldest first. The reader sorts them by their moment, since the statement writes the
    /// section grouped by ticker rather than in time order.
    #[serde(default)]
    pub trades: Vec<Trade>,
    /// The account's option fills, from the same section: the sale that dates a short and the buy
    /// that closes it, oldest first, which is what the bands of the stocks' charts are built from and
    /// what the page lists beside the fills of the shares. Every fill is here, including the ones no
    /// band is drawn from — those are the ones [`trades_skipped`](Self::trades_skipped) counts.
    #[serde(default)]
    pub option_fills: Vec<Trade>,
    /// The account's bond fills, from the same section, oldest first: the page lists them in a table
    /// of their own, since a bond's price is a percentage of its face value and no share's price.
    /// Absent from a statement written down before the bonds were read.
    #[serde(default)]
    pub bond_fills: Vec<Trade>,
    /// How many trade rows were not charted: currencies, rows the statement left without a price, a
    /// moment or a side, and option fills that make no band — a buy of a contract the statement never
    /// sells, or a short option whose close it does not hold and whose expiry is yet to come.
    #[serde(default)]
    pub trades_skipped: usize,
    /// What the account was worth, from the statement's Equity Summary in Base section: one row per
    /// report date, of which the latest is kept. `None` when the query does not ask for that section.
    #[serde(default)]
    pub nav: Option<Nav>,
}

impl ParsedPositions {
    /// The account the positions are held in, when the statement names one.
    pub fn account(&self) -> Option<&str> {
        self.positions
            .first()
            .map(|position| position.account.as_str())
    }

    /// Whether the statement carried the section positions are read from. A query set up for
    /// something else — trades alone, say — then reads as such instead of as an account that holds
    /// nothing, which looks the same in the table and is not the same problem.
    pub fn has_positions_section(&self) -> bool {
        self.sections
            .iter()
            .any(|name| normalize(name) == POSITIONS_SECTION)
    }

    /// Whether the statement carried the section fills are read from: a query that asks for the
    /// positions alone reads as one that never traded, rather than as an account with no fills.
    pub fn has_trades_section(&self) -> bool {
        self.sections
            .iter()
            .any(|name| normalize(name) == TRADES_SECTION)
    }

    /// Whether the statement carried the section the account's net asset value is read from: a query
    /// set up without it says so instead of leaving the page to draw nothing and no reason why.
    pub fn has_nav_section(&self) -> bool {
        self.sections
            .iter()
            .any(|name| NAV_SECTIONS.contains(&normalize(name).as_str()))
    }

    /// The sections the statement carried, as the statement writes them, for a sentence that says
    /// what a statement without positions did contain.
    pub fn section_names(&self) -> impl Iterator<Item = &str> {
        self.sections.iter().map(String::as_str)
    }
}
