//! The Options tab: a US stock or ETF is chosen first, then one of its contracts. The stock's row
//! says which source lists the chain. The pull-down beside the tabs then names the expiry date, a
//! switch above the strikes calls or puts, and the box narrows the strikes.

pub mod rows;

use crate::service::work_queue::{self, Pending};
use degenview_market::error::ProviderError;
use degenview_market::venue::options::{OptionChain, OptionQuote};
use degenview_market::venue::search::{NAME_SEPARATOR, SearchResult};
use degenview_market_core::DataSource;
use degenview_market_core::market::option::{self, Right};
use degenview_market_core::market::well_known;
use eframe::egui;
use std::collections::HashMap;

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

    pub fn set_right(&mut self, right: Right) {
        if let Some(open) = &mut self.open
            && open.right != right
        {
            open.right = right;
            open.aim = Some(Aim::Money);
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

    /// The contracts of the open side whose strike begins as `filter` does, lowest first.
    pub fn contracts(&self, filter: &str) -> Vec<ContractRow> {
        let (Some(source), Some(chain), Some(expiry)) =
            (self.source(), self.chain(), self.expiry())
        else {
            return Vec::new();
        };
        let quotes = match self.right() {
            Right::Call => &chain.calls,
            Right::Put => &chain.puts,
        };
        let filter = filter.trim();
        quotes
            .iter()
            .filter(|quote| option::strike_text(quote.strike).starts_with(filter))
            .map(|quote| ContractRow {
                result: result(source, &quote.symbol),
                quote: quote.clone(),
                expiry,
            })
            .collect()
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
        let rows = options.contracts("");
        assert_eq!(rows.len(), 3);
        let strikes: Vec<f64> = rows.iter().map(|row| row.quote.strike).collect();
        assert_eq!(options.take_aim(&strikes), Some(1));
        assert_eq!(options.take_aim(&strikes), None);
    }

    #[test]
    fn the_box_narrows_the_strikes_and_a_side_with_none_is_empty() {
        let mut options = answered(&CALLS, 200.0);
        let narrowed = options.contracts("21");
        assert_eq!(narrowed.len(), 1);
        assert_eq!(
            narrowed[0].result.company(),
            Some("AAPL Dec 18 2026 210 Call")
        );
        options.set_right(Right::Put);
        assert!(options.contracts("").is_empty());
        assert_eq!(options.expiries().len(), 2);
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
        assert_eq!(options.contracts("")[0].result.source, YAHOO);
        options.open(DataSource::Alpaca, "AAPL");
        assert!(options.answer().is_none(), "Yahoo's answer is not Alpaca's");
        assert!(options.expiries().is_empty());
    }
}
