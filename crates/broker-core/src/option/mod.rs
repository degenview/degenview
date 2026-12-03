//! Options the account has sold: what a chart of the underlying draws — the strike it was sold at,
//! the premium that has to be earned back (the band from the strike to breakeven), the day it
//! expires, and the price the shares stood at when it was sold. An option the account has closed is
//! drawn the same way, faded, and stops where it ended; a closed trade also knows what it was bought
//! back for, and so what it made ([`SoldOption::profit`]).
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
    /// it was bought back at, over the shares the contracts stand for. `None` while the account
    /// still holds it short: a trade that has not ended has made nothing yet.
    pub fn profit(&self) -> Option<f64> {
        let bought_back = self.bought_back?;
        Some((self.premium - bought_back) * self.contracts * SHARES_PER_CONTRACT)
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
/// One band per contract: the earliest sale is what a chart marks the share price at, the price it
/// was sold at is what that contract's sales average to, and what it made is that against the price
/// its closing buys averaged — a closed option having no cost basis in the statement to read
/// instead. Returns the options found and how many fills could not be placed on a chart at all.
pub fn closed_options(
    fills: &[Trade],
    open: &[SoldOption],
    report_day: Option<i64>,
) -> (Vec<SoldOption>, usize) {
    /// The account holds no more than a fraction of a contract.
    const FLAT: f64 = 1e-9;

    // A contract's fills: the symbol carries the expiry, the right and the strike, so two rows of one
    // contract share it however the sections pad it. The oldest fill is what opens it.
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
    for (_, mut group) in by_contract {
        group.sort_by_key(|fill| fill.at_ms);
        let Some(contract) = group.iter().find_map(|fill| parse_occ(&fill.symbol)) else {
            // A name with no expiry and no strike has no place on its underlying's chart.
            unplaced += group.len();
            continue;
        };
        // Still held short: the positions section's row is the band, and a fill of it — a buy of part
        // of the short, say — is not another one.
        if open
            .iter()
            .any(|option| group.iter().any(|fill| same_contract(fill, option)))
        {
            unplaced += group
                .iter()
                .filter(|fill| fill.side == TradeSide::Buy)
                .count();
            continue;
        }
        // Contracts held short (signed, a sale opens), the sale the band is drawn from, the moment
        // it ended, and the two sides of the trade: what the contracts were sold for, and what it
        // cost a share to be rid of them.
        let mut held = 0.0;
        let mut sale: Option<&Trade> = None;
        let mut closed_at = None;
        let mut sold = 0.0;
        let mut sold_value = 0.0;
        let mut paid_back = 0.0;
        for fill in &group {
            match fill.side {
                TradeSide::Sell => {
                    if held >= -FLAT {
                        sale.get_or_insert(fill);
                    }
                    held -= fill.quantity;
                    sold += fill.quantity;
                    sold_value += fill.quantity * fill.price;
                }
                TradeSide::Buy => {
                    // A buy while the short stands is buying part of it back; one the account makes
                    // while it is long is not this trade's.
                    if held < -FLAT {
                        paid_back += fill.quantity.min(-held) * fill.price;
                    }
                    held += fill.quantity;
                    if held.abs() <= FLAT {
                        closed_at = Some(fill.at_ms);
                    }
                }
            }
        }
        let Some(sale) = sale else {
            // A fill that closed something the statement does not open: there is no band to draw.
            unplaced += group.len();
            continue;
        };
        if held > FLAT {
            // More bought than sold: the account ended up long it, which is no band either.
            unplaced += group.len();
            continue;
        }
        if held < -FLAT {
            // Still short at the end of the fills: either the close is in a part of the statement
            // this reader does not hold, or the option expired — which its own day, past the day the
            // statement was taken, says.
            let expired = report_day.is_some_and(|report| contract.expiry_day < report);
            if !expired {
                unplaced += group.len();
                continue;
            }
            closed_at = Some(session::at_local(contract.expiry_day, session::OPEN_MS));
        }
        closed.push(SoldOption {
            underlying: contract.underlying,
            symbol: sale.symbol.clone(),
            conid: sale.conid,
            right: contract.right,
            strike: contract.strike,
            expiry_ms: session::at_local(contract.expiry_day, session::OPEN_MS),
            contracts: sold,
            premium: sold_value / sold,
            currency: sale.currency.clone(),
            sold_at_ms: Some(sale.at_ms),
            closed_at_ms: closed_at,
            // What the whole short cost to be rid of, a share: the closing buys' price, and nothing
            // for the contracts that ran into their expiry, which were never bought back.
            bought_back: Some(paid_back / sold),
        });
    }
    (closed, unplaced)
}
