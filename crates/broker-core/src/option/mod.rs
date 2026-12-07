//! Options the account has sold: what a chart of the underlying draws — the strike it was sold at,
//! the premium that has to be earned back (the band from the strike to breakeven), the day it
//! expires, and the price the shares stood at when it was sold. An option the account has closed is
//! drawn the same way, faded, and stops where it ended; a closed trade also knows what it was bought
//! back for, and so what it made ([`SoldOption::profit`]).
//!
//! One band is one trade, not one contract: the account that sold a contract, bought it back and sold
//! it again made two trades, each counted in its own contracts and each saying what it made.
//!
//! Read-only, like the positions beside them: nothing here places, rolls or closes an option, and an
//! option the account is long is not charted — its premium is not a level the shares have to reach.
//!
//! The premium is the statement's cost basis of the short: what the account was paid a share, fees
//! included. The moment of the sale comes from the statement's Trades section, so a statement that
//! carries only Open Positions marks the strike, the band and the expiry, and no sale. That section
//! is also the only place a closed option is, and the only place what it made is: the positions list
//! what is still held, and [`closed_options`] reads the rest from the fills that opened and closed
//! it.

use crate::statement::{Trade, TradeSide, market_key};
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::market::session;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Which side of the underlying an option gives its holder.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum OptionRight {
    Call,
    Put,
}

impl OptionRight {
    /// The letter a contract's symbol carries: `C` or `P`.
    pub fn letter(self) -> char {
        match self {
            Self::Call => 'C',
            Self::Put => 'P',
        }
    }

    /// Reads `C`, `CALL`, `P` or `PUT`, in any case.
    pub fn of(text: &str) -> Option<Self> {
        match text.trim().to_ascii_uppercase().as_str() {
            "C" | "CALL" => Some(Self::Call),
            "P" | "PUT" => Some(Self::Put),
            _ => None,
        }
    }
}

/// The parts of a contract's symbol: the underlying's ticker, the day the option expires, the right
/// and the strike.
#[derive(Clone, Debug, PartialEq)]
pub struct Contract {
    /// The underlying's ticker as the symbol writes it: `AAPL`, `BRK B`.
    pub underlying: String,
    /// The expiry day, as a count of days from 1 January 1970.
    pub expiry_day: i64,
    pub right: OptionRight,
    pub strike: f64,
}

/// Reads the parts of an option symbol as IBKR writes it: the underlying's ticker first, padded with
/// spaces to six characters (`AAPL  `), then the expiry `yymmdd`, the right `C`/`P` and the strike
/// in thousandths as eight digits (`450.000` is `00450000`).
///
/// The tail is a fixed width, so the ticker is whatever stands before it: a share class with a space
/// (`BRK B`) and an adjusted series' digit (`AAPL1`) both read, and so does a symbol IBKR wrote
/// without the padding. `None` for a name that carries no such tail — a symbol the app cannot put
/// on an expiry and a strike.
pub fn parse_occ(symbol: &str) -> Option<Contract> {
    /// `yymmdd`, the right and the strike in thousandths: what every contract's symbol ends in.
    const TAIL: usize = 15;
    let symbol = symbol.trim();
    if !symbol.is_ascii() {
        return None;
    }
    let head = &symbol[..symbol.len().checked_sub(TAIL)?];
    let tail = &symbol[symbol.len().checked_sub(TAIL)?..];
    let underlying = head.trim();
    if underlying.is_empty() {
        return None;
    }
    let digits = |text: &str| text.chars().all(|character| character.is_ascii_digit());
    let (date, rest) = tail.split_at(6);
    let (right, strike) = rest.split_at(1);
    if !digits(date) || !digits(strike) {
        return None;
    }
    let year = 2000 + date[..2].parse::<i64>().ok()?;
    let month = date[2..4].parse::<i64>().ok()?;
    let day = date[4..].parse::<i64>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let strike = strike.parse::<u64>().ok()? as f64 / 1000.0;
    if strike <= 0.0 {
        return None;
    }
    Some(Contract {
        underlying: underlying.to_owned(),
        expiry_day: days_from_civil(year, month, day),
        right: OptionRight::of(right)?,
        strike,
    })
}

/// An option the account sold — one it still holds short, or one it has closed: what a chart of the
/// underlying draws a band for.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SoldOption {
    /// The underlying's ticker as IBKR writes it (`AAPL`, `BRK B`): the market whose chart draws it.
    pub underlying: String,
    /// The contract's symbol, as the statement writes it (`AAPL  260116C00200000`).
    pub symbol: String,
    /// The underlying's contract id, which outlives a ticker change.
    pub conid: Option<u64>,
    pub right: OptionRight,
    pub strike: f64,
    /// The instant the option expires, in UTC milliseconds: the session's open on its expiry day.
    pub expiry_ms: i64,
    /// Contracts sold, unsigned: the sign was the statement's, and it says which way the trade went.
    pub contracts: f64,
    /// What the account was paid a share: the statement's cost basis of the short, fees included,
    /// or — for an option the statement holds only fills of — the price it was sold at.
    pub premium: f64,
    /// The currency the option was sold in.
    pub currency: String,
    /// When the account sold it, in UTC milliseconds: what a chart marks the share price at. `None`
    /// when the statement's Trades section does not hold the sale.
    pub sold_at_ms: Option<i64>,
    /// When the option was closed — bought back, or carried to its expiry — in UTC milliseconds,
    /// and `None` while the account still holds it short.
    #[serde(default)]
    pub closed_at_ms: Option<i64>,
    /// What the account paid a share to close it, averaged over the contracts it sold: the price of
    /// the fills that bought the short back, and nothing for contracts carried into their expiry,
    /// which cost nothing to let go. `None` while the account still holds it short, and for a
    /// statement that holds only what is still open.
    #[serde(default)]
    pub bought_back: Option<f64>,
}

/// The shares a contract stands for: 100, as a listed option is written, which is what turns a
/// premium a share into the sum a trade made.
const SHARES_PER_CONTRACT: f64 = 100.0;

impl SoldOption {
    /// Whether the account has closed it: bought it back, or carried it to its expiry.
    pub fn is_closed(&self) -> bool {
        self.closed_at_ms.is_some()
    }

    /// The instant its band ends at: the moment it was closed, or its expiry, whichever came first.
    pub fn ends_at(&self) -> i64 {
        match self.closed_at_ms {
            Some(closed) if closed < self.expiry_ms => closed,
            _ => self.expiry_ms,
        }
    }
    /// The share price the trade breaks even at: the premium on top of the strike for a call, under
    /// it for a put.
    pub fn breakeven(&self) -> f64 {
        match self.right {
            OptionRight::Call => self.strike + self.premium,
            OptionRight::Put => self.strike - self.premium,
        }
    }

    /// What the trade made, in the option's currency: the premium it was sold for less the premium
    /// it was bought back at, over the shares the contracts stand for — the premium kept, before
    /// commissions. `None` while the account still holds it short: a trade that has not ended has
    /// made nothing yet.
    pub fn profit(&self) -> Option<f64> {
        let bought_back = self.bought_back?;
        Some((self.premium - bought_back) * self.contracts * SHARES_PER_CONTRACT)
    }

    /// What the account was paid for the contracts, in the option's currency: the premium a share,
    /// over the shares the contracts stand for, fees included. It is the most the trade can make if
    /// the shares never reach the strike.
    pub fn premium_collected(&self) -> f64 {
        self.premium * self.contracts * SHARES_PER_CONTRACT
    }

    /// The market the underlying's chart is found by ([`market_key`]).
    pub fn market(&self) -> String {
        market_key(&self.underlying)
    }
}

/// The statement's short options by market ([`market_key`] of their underlying), each market's in
/// the order the statement wrote them: what a chart of that market draws bands for.
pub fn sold_by_market(options: &[SoldOption]) -> HashMap<String, Vec<SoldOption>> {
    let mut by_market: HashMap<String, Vec<SoldOption>> = HashMap::new();
    for option in options {
        by_market
            .entry(option.market())
            .or_default()
            .push(option.clone());
    }
    by_market
}

/// Marks each short option with the moment it was sold, from the statement's option fills: the sale
/// that opened the short the account holds now, which is what a chart puts the share price at — a
/// contract sold, bought back and sold again is marked at the second sale, not the first.
///
/// A contract is the same when IBKR's own id says so; a statement that leaves the id out of one of
/// the two sections is matched on the symbol instead, which IBKR pads with spaces in one place and
/// not in another. An option the statement's fills do not hold keeps `None` and is drawn without
/// the mark.
pub fn match_sales(options: &mut [SoldOption], fills: &[Trade]) {
    for option in options.iter_mut() {
        option.sold_at_ms = open_sale(fills, option);
    }
}

/// The moment the short `option` holds now was opened: the sale that began the trade still running,
/// which is the last one the fills show the account flat before. `None` when the fills hold no sale
/// of the contract at all.
fn open_sale(fills: &[Trade], option: &SoldOption) -> Option<i64> {
    let group: Vec<&Trade> = fills
        .iter()
        .filter(|fill| same_contract(fill, option))
        .collect();
    let (trades, _) = short_trades(&group);
    match trades.iter().rev().find(|trade| trade.held > Short::FLAT) {
        // The trade still standing is the one the positions section holds.
        Some(open) => Some(open.sale.at_ms),
        // Nothing of it stands short in the fills: the earliest trade still dates the band.
        None => trades.first().map(|trade| trade.sale.at_ms),
    }
}

fn same_contract(sale: &Trade, option: &SoldOption) -> bool {
    match (sale.conid, option.conid) {
        (Some(sale), Some(option)) => sale == option,
        _ => market_key(&sale.symbol) == market_key(&option.symbol),
    }
}

/// The options the account has closed, read from the statement's fills: sold to open, and no longer
/// held short — bought back, or carried into its expiry.
///
/// The statement's positions list only what the account still holds, so a closed option is in its
/// Trades section alone: the sale that opened it and, where the statement holds it, the fill that
/// closed it. `fills` are that section's option fills, either side; `open` are the options the
/// positions section still holds short, which their own row draws and a fill of theirs does not; and
/// `report_day` is the day the statement was taken, counted from 1 January 1970, which is what tells
/// an option that expired from one whose closing fill the statement does not hold.
///
/// One band per trade: the sale that opened it is what a chart marks the share price at, the price it
/// was sold at is what that trade's own sales average to, and what it made is that against the price
/// its closing buys averaged — a closed option having no cost basis in the statement to read
/// instead. A contract sold, bought back and sold again is two trades and two bands, never one band
/// of two contracts. Returns the options found and how many fills could not be placed on a chart at
/// all.
pub fn closed_options(
    fills: &[Trade],
    open: &[SoldOption],
    report_day: Option<i64>,
) -> (Vec<SoldOption>, usize) {
    // A contract's fills: the symbol carries the expiry, the right and the strike, so two rows of one
    // contract share it however the sections pad it.
    let mut by_contract: Vec<(String, Vec<&Trade>)> = Vec::new();
    for fill in fills {
        let key = market_key(&fill.symbol);
        match by_contract.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, group)) => group.push(fill),
            None => by_contract.push((key, vec![fill])),
        }
    }
    let mut closed = Vec::new();
    let mut unplaced = 0;
    for (_, group) in by_contract {
        let Some(contract) = group.iter().find_map(|fill| parse_occ(&fill.symbol)) else {
            // A name with no expiry and no strike has no place on its underlying's chart.
            unplaced += group.len();
            continue;
        };
        let (trades, strays) = short_trades(&group);
        unplaced += strays;
        for trade in trades {
            let closed_at = match trade.ending(&contract, open, report_day) {
                Ending::Closed(at) => at,
                Ending::Unplaced { fills } => {
                    unplaced += fills;
                    continue;
                }
            };
            closed.push(trade.band(&contract, closed_at));
        }
    }
    (closed, unplaced)
}

/// How a trade the fills do not close ends.
enum Ending {
    /// It is drawn after all, ended at this moment: its expiry's open, for a short carried into it.
    Closed(Option<i64>),
    /// Nothing is drawn from it, and this many of its fills are counted instead.
    Unplaced { fills: usize },
}

/// One trade of a contract, from the sale that opened it to the buy that left the account flat: what
/// a single band is drawn from.
struct Short<'a> {
    /// The oldest fill of the trade: the sale a chart marks the share price at.
    sale: &'a Trade,
    /// Contracts of the trade the account is still short, zero once it is flat again.
    held: f64,
    /// Contracts the trade sold, which is what it is counted in: a short added to is one trade of
    /// more contracts, not two trades.
    sold: f64,
    /// What those contracts were sold for, a share, times how many.
    sold_value: f64,
    /// What the contracts bought back cost, a share, times how many.
    paid_back: f64,
    /// The moment a buy left the account flat, and `None` while the trade runs on.
    closed_at: Option<i64>,
    /// How many fills make up the trade, and how many of them bought it back: what a trade the
    /// statement does not place leaves uncounted.
    fills: usize,
    buys: usize,
}

impl<'a> Short<'a> {
    /// The account holds no more than a fraction of a contract.
    const FLAT: f64 = 1e-9;

    /// The trade `sale` opens, with nothing of it sold yet.
    fn opened(sale: &'a Trade) -> Self {
        Self {
            sale,
            held: 0.0,
            sold: 0.0,
            sold_value: 0.0,
            paid_back: 0.0,
            closed_at: None,
            fills: 0,
            buys: 0,
        }
    }

    /// How the trade ends: where a buy left the account flat, that buy's moment. A trade still short
    /// at the end of the fills is the positions section's own — which draws it, and whose buys are
    /// not another band — or one carried into its expiry, or one whose close is in a part of the
    /// statement this reader does not hold.
    fn ending(&self, contract: &Contract, open: &[SoldOption], report_day: Option<i64>) -> Ending {
        if self.held <= Self::FLAT {
            return Ending::Closed(self.closed_at);
        }
        if open.iter().any(|option| same_contract(self.sale, option)) {
            return Ending::Unplaced { fills: self.buys };
        }
        if !report_day.is_some_and(|report| contract.expiry_day < report) {
            return Ending::Unplaced { fills: self.fills };
        }
        Ending::Closed(Some(session::at_local(
            contract.expiry_day,
            session::OPEN_MS,
        )))
    }

    /// The band this trade draws, ended at `closed_at`: what it was sold for, and what it cost to be
    /// rid of — a share each, over the contracts it sold.
    fn band(&self, contract: &Contract, closed_at: Option<i64>) -> SoldOption {
        SoldOption {
            underlying: contract.underlying.clone(),
            symbol: self.sale.symbol.clone(),
            conid: self.sale.conid,
            right: contract.right,
            strike: contract.strike,
            expiry_ms: session::at_local(contract.expiry_day, session::OPEN_MS),
            contracts: self.sold,
            premium: self.sold_value / self.sold,
            currency: self.sale.currency.clone(),
            sold_at_ms: Some(self.sale.at_ms),
            closed_at_ms: closed_at,
            // What the trade cost to be rid of, a share: the closing buys' price, and nothing for
            // contracts that ran into their expiry, which were never bought back.
            bought_back: Some(self.paid_back / self.sold),
        }
    }
}

/// The trades a contract's fills make, in the order the account made them: a sale while the account
/// is flat opens one, a sale while a short stands adds to it, and a buy that leaves the account flat
/// ends it. A contract sold, bought back and sold again is two trades — two bands, each saying what
/// that trade made rather than what both did together.
///
/// Beside them, how many fills opened no trade at all: a buy the statement holds with no sale of that
/// contract before it closes a short the statement does not show.
fn short_trades<'a>(group: &[&'a Trade]) -> (Vec<Short<'a>>, usize) {
    // Oldest first: a statement lists its rows in the order it was asked for, not in the order they
    // were made.
    let mut ordered: Vec<&Trade> = group.to_vec();
    ordered.sort_by_key(|fill| fill.at_ms);
    let mut trades: Vec<Short> = Vec::new();
    let mut stray = 0;
    for fill in ordered {
        match fill.side {
            TradeSide::Sell => {
                if trades.last().is_none_or(|trade| trade.held <= Short::FLAT) {
                    trades.push(Short::opened(fill));
                }
                let trade = trades.last_mut().expect("a trade was just opened");
                trade.held += fill.quantity;
                trade.sold += fill.quantity;
                trade.sold_value += fill.quantity * fill.price;
                trade.fills += 1;
            }
            TradeSide::Buy => {
                // A buy while the short stands is buying part of it back; one the account makes while
                // it is long is not this trade's, and opens nothing.
                let Some(trade) = trades.last_mut().filter(|trade| trade.held > Short::FLAT) else {
                    stray += 1;
                    continue;
                };
                let bought = fill.quantity.min(trade.held);
                trade.paid_back += bought * fill.price;
                trade.held -= bought;
                trade.fills += 1;
                trade.buys += 1;
                if trade.held <= Short::FLAT {
                    trade.closed_at = Some(fill.at_ms);
                }
            }
        }
    }
    (trades, stray)
}
