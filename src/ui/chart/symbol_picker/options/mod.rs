//! The Options tab: a US stock or ETF is chosen first, then one of its contracts. The stock's row
//! says which source lists the chain. The pull-down beside the tabs then names the expiry date, the
//! chain lists one strike a row with its call at the left and its put at the right, and the box
//! narrows the strikes. The cursor is on one side at a time (← →); a click or the pointer moves it.

pub mod rows;

use crate::service::work_queue::{self, Pending};
use degenview_market::error::ProviderError;
use degenview_market::venue::options::{OptionChain, OptionQuote};
use degenview_market::venue::search::{NAME_SEPARATOR, SearchResult};
use degenview_market_core::DataSource;
use degenview_market_core::market::option::{self, Right};
use degenview_market_core::market::well_known;
use eframe::egui;
use std::collections::{BTreeMap, HashMap};

/// The source asked where none was chosen: it needs no keys.
pub const DEFAULT_SOURCE: DataSource = DataSource::Yahoo;

type Answer = Result<OptionChain, ProviderError>;
pub type Fetch = fn(DataSource, &str, Option<i64>) -> Answer;
type Key = (DataSource, String, Option<i64>);

/// The row the highlight goes to once the contracts are listed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Aim {
    /// The strike nearest the price of what the contracts are on.
    Money,
    Strike(f64),
}

/// The chain that is open.
#[derive(Clone, Debug)]
struct Open {
    source: DataSource,
    underlying: String,
    /// `None` is the soonest date, until the answer says which that is.
    expiry: Option<i64>,
    right: Right,
    aim: Option<Aim>,
}

/// One contract of the open chain, as a row.
#[derive(Clone, Debug, PartialEq)]
pub struct ContractRow {
    pub result: SearchResult,
    pub quote: OptionQuote,
    /// The date it expires on, as days since 1970-01-01.
    pub expiry: i64,
}

/// Where the share's price falls among the strikes: on the line drawn above or below a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PriceLine {
    pub price: f64,
    /// Under the row, for a price above every strike; else the line is over the row.
    pub below: bool,
}

/// One strike of the open chain: the call and the put that have it.
#[derive(Clone, Debug, PartialEq)]
pub struct StrikeRow {
    pub strike: f64,
    pub call: Option<ContractRow>,
    pub put: Option<ContractRow>,
    /// The side the cursor is on.
    pub side: Right,
    pub price_line: Option<PriceLine>,
    /// The share's price, which a strike's distance and the model's figures are measured from.
    pub underlying_price: Option<f64>,
    /// The most open interest of any contract of the date: what a full bar stands for.
    pub peak_open_interest: u64,
}

impl StrikeRow {
    pub fn contract(&self, side: Right) -> Option<&ContractRow> {
        match side {
            Right::Call => self.call.as_ref(),
            Right::Put => self.put.as_ref(),
        }
    }

    /// The side the cursor is really on here: its own, or the other when this strike has no
    /// contract on it.
    pub fn active_side(&self) -> Right {
        match (self.contract(self.side), self.side) {
            (Some(_), side) => side,
            (None, Right::Call) => Right::Put,
            (None, Right::Put) => Right::Call,
        }
    }

    /// The contract the cursor is on.
    pub fn active(&self) -> Option<&ContractRow> {
        self.contract(self.active_side())
    }
}

/// Which chain the picker is looking at, and the answers it has had.
pub struct Options {
    fetch: Fetch,
    open: Option<Open>,
    answers: HashMap<Key, Answer>,
    pending: HashMap<Key, Pending<Answer>>,
}

impl Options {
    pub fn new(fetch: Fetch) -> Self {
        Self {
            fetch,
            open: None,
            answers: HashMap::new(),
            pending: HashMap::new(),
        }
    }

    /// What the open chain is on; `None` while a stock is still being chosen.
    pub fn underlying(&self) -> Option<&str> {
        self.open.as_ref().map(|open| open.underlying.as_str())
    }

    /// The side of the strikes the cursor is on.
    pub fn right(&self) -> Right {
        self.open.as_ref().map_or(Right::Call, |open| open.right)
    }

    /// Who lists the open chain.
    pub fn source(&self) -> Option<DataSource> {
        self.open.as_ref().map(|open| open.source)
    }

    /// Opens `source`'s chain on `underlying`: the soonest date's calls, at the money.
    pub fn open(&mut self, source: DataSource, underlying: &str) {
        // A failure of an earlier visit is asked again.
        self.answers.retain(|_, answer| answer.is_ok());
        self.open = Some(Open {
            source,
            underlying: underlying.to_uppercase(),
            expiry: None,
            right: Right::Call,
            aim: Some(Aim::Money),
        });
    }

    /// Opens the chain `symbol`'s contract is in, at that contract; false for anything that is
    /// no contract.
    pub fn open_at(&mut self, source: DataSource, symbol: &str) -> bool {
        let Some(contract) = source.option(symbol) else {
            return false;
        };
        self.open(source, &contract.root);
        if let Some(open) = &mut self.open {
            open.expiry = Some(contract.expiry_day);
            open.right = contract.right;
            open.aim = Some(Aim::Strike(contract.strike()));
        }
        true
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    /// Moves the cursor to the call or the put of the strike it is on.
    pub fn set_right(&mut self, right: Right) {
        if let Some(open) = &mut self.open {
            open.right = right;
        }
    }

    pub fn set_expiry(&mut self, expiry: i64) {
        if self.expiry() != Some(expiry)
            && let Some(open) = &mut self.open
        {
            open.expiry = Some(expiry);
            open.aim = Some(Aim::Money);
        }
    }

    /// Reads finished fetches and asks for the open chain's date if it is not held.
    pub fn refresh(&mut self, ctx: &egui::Context) {
        let mut finished = Vec::new();
        for (key, pending) in &mut self.pending {
            if let Some(answer) = pending.poll_or(|| Err(ProviderError::interrupted(key.0))) {
                finished.push((key.clone(), answer));
            }
        }
        for (key, answer) in finished {
            self.pending.remove(&key);
            // The soonest date is also the answer for that date by name.
            if key.2.is_none()
                && let Ok(chain) = &answer
                && let Some(expiry) = chain.expiry
            {
                self.answers
                    .insert((key.0, key.1.clone(), Some(expiry)), answer.clone());
            }
            self.answers.insert(key, answer);
        }
        let Some(open) = &self.open else {
            return;
        };
        let key = (open.source, open.underlying.clone(), open.expiry);
        if !self.answers.contains_key(&key) && !self.pending.contains_key(&key) {
            let (fetch, source, underlying, expiry) = (self.fetch, key.0, key.1.clone(), key.2);
            let job = move || fetch(source, &underlying, expiry);
            let pending = work_queue::start_search(source, Some(ctx.into()), job);
            self.pending.insert(key, pending);
        }
    }

    /// The answer for the open chain's date; `None` while it is on the way.
    pub fn answer(&self) -> Option<&Answer> {
        let open = self.open.as_ref()?;
        let key = (open.source, open.underlying.clone(), open.expiry);
        self.answers.get(&key)
    }

    fn chain(&self) -> Option<&OptionChain> {
        self.answer()?.as_ref().ok()
    }

    /// The date shown: the one chosen, else the one the answer turned out to be.
    pub fn expiry(&self) -> Option<i64> {
        self.open.as_ref()?.expiry.or_else(|| self.chain()?.expiry)
    }

    /// Every date of the open chain, from whichever answer has them: they stay in the pull-down
    /// while another date is on the way.
    pub fn expiries(&self) -> &[i64] {
        let Some(open) = &self.open else {
            return &[];
        };
        self.answers
            .iter()
            .filter(|((source, on, _), _)| *source == open.source && *on == open.underlying)
            .find_map(|(_, answer)| answer.as_ref().ok())
            .map_or(&[], |chain| &chain.expiries)
    }

    pub fn underlying_price(&self) -> Option<f64> {
        self.chain()?.underlying_price
    }

    /// The strikes of the open date that begin as `filter` does, lowest first, each with its call
    /// and its put.
    pub fn strikes(&self, filter: &str) -> Vec<StrikeRow> {
        let (Some(source), Some(chain), Some(expiry)) =
            (self.source(), self.chain(), self.expiry())
        else {
            return Vec::new();
        };
        let filter = filter.trim();
        let row = |quote: &OptionQuote| ContractRow {
            result: result(source, &quote.symbol),
            quote: quote.clone(),
            expiry,
        };
        // A strike is a multiple of a thousandth, which keys it without comparing floats.
        let key = |quote: &OptionQuote| (quote.strike * 1000.0).round() as i64;
        let mut by_strike: BTreeMap<i64, (f64, Option<ContractRow>, Option<ContractRow>)> =
            BTreeMap::new();
        for quote in &chain.calls {
            by_strike
                .entry(key(quote))
                .or_insert((quote.strike, None, None))
                .1 = Some(row(quote));
        }
        for quote in &chain.puts {
            by_strike
                .entry(key(quote))
                .or_insert((quote.strike, None, None))
                .2 = Some(row(quote));
        }
        let peak = chain
            .calls
            .iter()
            .chain(&chain.puts)
            .filter_map(|quote| quote.open_interest)
            .max()
            .unwrap_or(0);
        let side = self.right();
        let mut rows: Vec<StrikeRow> = by_strike
            .into_values()
            .filter(|(strike, ..)| option::strike_text(*strike).starts_with(filter))
            .map(|(strike, call, put)| StrikeRow {
                strike,
                call,
                put,
                side,
                price_line: None,
                underlying_price: chain.underlying_price,
                peak_open_interest: peak,
            })
            .collect();
        if let Some(price) = chain.underlying_price {
            let at = rows.iter().position(|row| row.strike >= price);
            match (at, rows.last_mut()) {
                (Some(at), _) => {
                    rows[at].price_line = Some(PriceLine {
                        price,
                        below: false,
                    });
                }
                (None, Some(last)) => last.price_line = Some(PriceLine { price, below: true }),
                (None, None) => {}
            }
        }
        rows
    }

    /// Which of the listed `strikes` the highlight should move to, once, when they first show.
    pub fn take_aim(&mut self, strikes: &[f64]) -> Option<usize> {
        if strikes.is_empty() {
            return None;
        }
        let price = self.underlying_price();
        let target = match self.open.as_mut()?.aim.take()? {
            Aim::Strike(strike) => strike,
            Aim::Money => price?,
        };
        (0..strikes.len()).min_by(|&a, &b| {
            let from = |at: usize| (strikes[at] - target).abs();
            from(a).total_cmp(&from(b))
        })
    }
}

/// A contract as a market that can be picked: `AAPL261218C00200000 — AAPL Dec 18 2026 200 Call`.
pub fn result(source: DataSource, symbol: &str) -> SearchResult {
    let label = option::parse(symbol).map_or_else(
        || symbol.to_owned(),
        |contract| format!("{symbol}{NAME_SEPARATOR}{}", contract.name()),
    );
    SearchResult::new(source, label, symbol)
}

/// The stocks and funds offered before anything is typed: the well-known ones.
pub fn popular_underlyings(source: DataSource) -> Vec<SearchResult> {
    well_known::STOCKS
        .iter()
        .map(|stock| {
            let label = format!("{}{NAME_SEPARATOR}{}", stock.ticker, stock.company);
            SearchResult::new(source, label, stock.ticker)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(symbol: &str) -> OptionQuote {
        OptionQuote {
            symbol: symbol.to_owned(),
            strike: option::parse(symbol).expect("contract").strike(),
            last: Some(1.0),
            bid: None,
            ask: None,
            volume: None,
            open_interest: None,
            implied_volatility: None,
            in_the_money: false,
        }
    }

    const YAHOO: DataSource = DataSource::Yahoo;

    fn unreachable_fetch(source: DataSource, _: &str, _: Option<i64>) -> Answer {
        Err(ProviderError::interrupted(source))
    }

    /// An open chain with `calls` already answered.
    fn answered(calls: &[&str], price: f64) -> Options {
        let mut options = Options::new(unreachable_fetch);
        options.open(YAHOO, "aapl");
        let expiry = option::parse(calls[0]).expect("contract").expiry_day;
        let chain = OptionChain {
            underlying: "AAPL".into(),
            underlying_price: Some(price),
            expiries: vec![expiry, expiry + 28],
            expiry: Some(expiry),
            calls: calls.iter().map(|symbol| quote(symbol)).collect(),
            puts: Vec::new(),
        };
        options
            .answers
            .insert((YAHOO, "AAPL".into(), None), Ok(chain));
        options
    }

    const CALLS: [&str; 3] = [
        "AAPL261218C00190000",
        "AAPL261218C00200000",
        "AAPL261218C00210000",
    ];

    #[test]
    fn the_highlight_goes_to_the_money_once() {
        let mut options = answered(&CALLS, 202.0);
        let rows = options.strikes("");
        assert_eq!(rows.len(), 3);
        let strikes: Vec<f64> = rows.iter().map(|row| row.strike).collect();
        assert_eq!(options.take_aim(&strikes), Some(1));
        assert_eq!(options.take_aim(&strikes), None);
    }

    #[test]
    fn the_box_narrows_the_strikes_and_a_strike_with_one_side_falls_back_to_it() {
        let mut options = answered(&CALLS, 200.0);
        let narrowed = options.strikes("21");
        assert_eq!(narrowed.len(), 1);
        assert_eq!(
            narrowed[0].active().and_then(|row| row.result.company()),
            Some("AAPL Dec 18 2026 210 Call")
        );
        // The chain has no puts: the cursor on the puts finds the call there is.
        options.set_right(Right::Put);
        let rows = options.strikes("");
        assert_eq!(rows.len(), 3);
        assert!(rows[0].put.is_none());
        assert_eq!(rows[0].active_side(), Right::Call);
        assert_eq!(options.expiries().len(), 2);
    }

    #[test]
    fn a_strike_holds_its_call_and_its_put() {
        let mut options = answered(&CALLS, 200.0);
        let Some(Ok(chain)) = options.answers.get_mut(&(YAHOO, "AAPL".into(), None)) else {
            panic!("answered");
        };
        chain.puts = ["AAPL261218P00200000", "AAPL261218P00220000"]
            .iter()
            .map(|symbol| quote(symbol))
            .collect();
        let rows = options.strikes("");
        let strikes: Vec<f64> = rows.iter().map(|row| row.strike).collect();
        assert_eq!(strikes, [190.0, 200.0, 210.0, 220.0]);
        assert!(rows[1].call.is_some() && rows[1].put.is_some());
        assert!(rows[0].put.is_none());
        assert!(rows[3].call.is_none());
        // The side is the cursor's, where the strike has it.
        assert_eq!(rows[1].active_side(), Right::Call);
        options.set_right(Right::Put);
        let rows = options.strikes("");
        assert_eq!(rows[1].active_side(), Right::Put);
        assert_eq!(rows[0].active_side(), Right::Call);
        assert_eq!(
            rows[3].active().map(|row| row.result.full_symbol.as_str()),
            Some("AAPL261218P00220000")
        );
    }

    #[test]
    fn the_price_line_sits_above_the_first_strike_at_or_over_it() {
        let line = |price: f64| -> Vec<Option<PriceLine>> {
            answered(&CALLS, price)
                .strikes("")
                .iter()
                .map(|row| row.price_line)
                .collect()
        };
        let at = |price, below| Some(PriceLine { price, below });
        assert_eq!(line(202.0), [None, None, at(202.0, false)]);
        assert_eq!(line(200.0), [None, at(200.0, false), None]);
        assert_eq!(line(150.0), [at(150.0, false), None, None]);
        assert_eq!(line(300.0), [None, None, at(300.0, true)]);
    }

    #[test]
    fn a_full_open_interest_bar_is_the_largest_of_the_date() {
        let mut options = answered(&CALLS, 200.0);
        let Some(Ok(chain)) = options.answers.get_mut(&(YAHOO, "AAPL".into(), None)) else {
            panic!("answered");
        };
        chain.calls[1].open_interest = Some(9_000);
        chain.calls[2].open_interest = Some(400);
        let rows = options.strikes("");
        assert!(rows.iter().all(|row| row.peak_open_interest == 9_000));
    }

    #[test]
    fn a_contract_chart_opens_its_own_chain_at_its_strike() {
        let mut options = Options::new(unreachable_fetch);
        assert!(!options.open_at(YAHOO, "AAPL"));
        assert!(!options.open_at(DataSource::Binance, "AAPL261218P00200000"));
        assert!(options.open_at(YAHOO, "AAPL261218P00200000"));
        assert_eq!(options.underlying(), Some("AAPL"));
        assert_eq!(options.right(), Right::Put);
        assert_eq!(
            options.expiry(),
            Some(option::parse("AAPL261218P00200000").unwrap().expiry_day)
        );
        options.close();
        assert_eq!(options.underlying(), None);
    }

    #[test]
    fn each_source_keeps_its_own_chain_of_a_stock() {
        let mut options = answered(&CALLS, 200.0);
        assert_eq!(
            options.strikes("")[0]
                .active()
                .expect("a call")
                .result
                .source,
            YAHOO
        );
        options.open(DataSource::Alpaca, "AAPL");
        assert!(options.answer().is_none(), "Yahoo's answer is not Alpaca's");
        assert!(options.expiries().is_empty());
    }
}
