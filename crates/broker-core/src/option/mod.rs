//! Options the account has sold and still holds short: what a chart of the underlying draws — the
//! strike it was sold at, the premium that has to be earned back (the band from the strike to
//! breakeven), the day it expires, and the price the shares stood at when it was sold.
//!
//! Read-only, like the positions beside them: nothing here places, rolls or closes an option, and an
//! option the account is long is not charted — its premium is not a level the shares have to reach.
//!
//! The premium is the statement's cost basis of the short: what the account was paid a share, fees
//! included. The moment of the sale comes from the statement's Trades section, so a statement that
//! carries only Open Positions marks the strike, the band and the expiry, and no sale.

use crate::statement::{Trade, market_key};
use degenview_market_core::calendar::days_from_civil;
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

/// An option the account sold and still holds short: what a chart of the underlying draws a band
/// for.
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
    /// What the account was paid a share, fees included.
    pub premium: f64,
    /// The currency the option was sold in.
    pub currency: String,
    /// When the account sold it, in UTC milliseconds: what a chart marks the share price at. `None`
    /// when the statement's Trades section does not hold the sale.
    pub sold_at_ms: Option<i64>,
}

impl SoldOption {
    /// The share price the trade breaks even at: the premium on top of the strike for a call, under
    /// it for a put.
    pub fn breakeven(&self) -> f64 {
        match self.right {
            OptionRight::Call => self.strike + self.premium,
            OptionRight::Put => self.strike - self.premium,
        }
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

/// Marks each short option with the moment it was sold, from the statement's option fills: the
/// earliest opening sale of the same contract is the sale a chart puts the share price at.
///
/// A contract is the same when IBKR's own id says so; a statement that leaves the id out of one of
/// the two sections is matched on the symbol instead, which IBKR pads with spaces in one place and
/// not in another. An option the statement's fills do not hold keeps `None` and is drawn without
/// the mark.
pub fn match_sales(options: &mut [SoldOption], sales: &[Trade]) {
    for option in options.iter_mut() {
        option.sold_at_ms = sales
            .iter()
            .filter(|sale| same_contract(sale, option))
            .map(|sale| sale.at_ms)
            .min();
    }
}

fn same_contract(sale: &Trade, option: &SoldOption) -> bool {
    match (sale.conid, option.conid) {
        (Some(sale), Some(option)) => sale == option,
        _ => market_key(&sale.symbol) == market_key(&option.symbol),
    }
}
