//! The option chain of a US share: the dates from the program's option parameters, the contracts of
//! one date, and the marks of those near the share's price.
//!
//! The program streams a price per contract and lets a connection hold some 100, so only the
//! contracts of the strikes nearest the share's price are marked. The others are listed with their
//! strike alone and chart like any other.

use super::Ibkr;
use super::wire::{self, provider_error};
use crate::error::ProviderError;
use crate::ports::gateway::OptionMark;
use crate::venue::options::{OptionChain, OptionChains, OptionQuote};
use degenview_market_core::market::option::{self, Right};
use degenview_market_core::market::option_price::days_to_expiry;
use std::collections::HashMap;

/// The most contracts marked in one chain: twenty strikes, call and put.
const MARKED: usize = 40;

impl OptionChains for Ibkr {
    fn fetch_option_chain(
        &self,
        underlying: &str,
        expiry: Option<i64>,
    ) -> Result<OptionChain, ProviderError> {
        let underlying = wire::id(underlying);
        let ticker = wire::ticker(&underlying);
        let mut expiries = self
            .gateway
            .option_expiries(&ticker)
            .map_err(provider_error)?;
        // The program still names the date that ended the day before, which has no contracts.
        let now = self.clock.now_ms();
        expiries.retain(|day| days_to_expiry(*day, now).is_some());
        // A date asked for that has passed since (a chart of its contract) is the soonest one.
        let expiry = expiry.filter(|day| expiries.contains(day));
        let Some(expiry) = expiry.or_else(|| expiries.first().copied()) else {
            return Ok(OptionChain {
                underlying,
                ..OptionChain::default()
            });
        };
        let symbols = self
            .gateway
            .option_contracts(&ticker, expiry)
            .map_err(provider_error)?;
        let mut contracts: Vec<_> = symbols
            .into_iter()
            .filter_map(|symbol| option::parse(&symbol).map(|contract| (symbol, contract)))
            .collect();
        // Without the share's price or the marks the chain still lists what can be charted.
        let price = self
            .gateway
            .prices(&[&ticker])
            .ok()
            .and_then(|prices| prices.first().map(|price| price.last));
        let distance = |strike: f64| price.map_or(strike, |price| (strike - price).abs());
        contracts.sort_by(|a, b| distance(a.1.strike()).total_cmp(&distance(b.1.strike())));
        let near: Vec<&str> = contracts
            .iter()
            .take(if price.is_some() { MARKED } else { 0 })
            .map(|(symbol, _)| symbol.as_str())
            .collect();
        let mut marks: HashMap<String, OptionMark> = self
            .gateway
            .option_marks(&near)
            .unwrap_or_default()
            .into_iter()
            .map(|mark| (mark.symbol.clone(), mark))
            .collect();
        contracts.sort_by(|a, b| a.1.strike().total_cmp(&b.1.strike()));
        let (mut calls, mut puts) = (Vec::new(), Vec::new());
        for (symbol, contract) in contracts {
            let strike = contract.strike();
            let mark = marks.remove(&symbol).unwrap_or_default();
            let (side, in_the_money) = match contract.right {
                Right::Call => (&mut calls, price.is_some_and(|price| strike < price)),
                Right::Put => (&mut puts, price.is_some_and(|price| strike > price)),
            };
            side.push(OptionQuote {
                symbol,
                strike,
                last: mark.last,
                bid: mark.bid,
                ask: mark.ask,
                volume: mark.volume,
                open_interest: mark.open_interest,
                // Solved by the app from the bid and ask.
                implied_volatility: None,
                in_the_money,
            });
        }
        Ok(OptionChain {
            underlying,
            underlying_price: price,
            expiries,
            expiry: Some(expiry),
            calls,
            puts,
        })
    }
}
