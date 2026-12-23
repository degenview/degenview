//! The shares and funds the program lists, found by the program's own symbol search, kept to those
//! listed in the US and priced in dollars: the markets this source charts.

use super::Ibkr;
use super::wire::{self, provider_error};
use crate::catalog::search::WIDE_HITS;
use crate::error::ProviderError;
use crate::ports::gateway::Share;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::company_name;

/// The US exchanges the program names a share's primary listing by. The over-the-counter markets
/// (`PINK`, `OTC`) are left out: their shares trade on other hours and in other ways.
const US_EXCHANGES: [&str; 7] = ["NASDAQ", "NYSE", "AMEX", "ARCA", "NYSEARCA", "BATS", "IEX"];

/// Whether `share` is one this source charts.
fn is_listed_here(share: &Share) -> bool {
    share.currency.eq_ignore_ascii_case("USD")
        && US_EXCHANGES
            .iter()
            .any(|exchange| share.exchange.eq_ignore_ascii_case(exchange))
}

impl SymbolSearch for Ibkr {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let pattern = wire::typed(query);
        if pattern.is_empty() {
            return Ok(Found::none());
        }
        // The program knows a class share by its space (`BRK B`) and finds nothing for the dot.
        let shares = self
            .gateway
            .search(&wire::ticker(&pattern))
            .map_err(provider_error)?;
        let hits = shares
            .iter()
            .filter(|share| is_listed_here(share))
            .map(|share| {
                let id = wire::id(&share.ticker);
                SearchResult::new(
                    DataSource::Ibkr,
                    format!("{id}{NAME_SEPARATOR}{}", company_name(&share.name)),
                    id,
                )
                .fund(share.fund)
            })
            .collect();
        Ok(Found::ranked(
            hits,
            pattern.to_uppercase(),
            Cut::First(WIDE_HITS),
        ))
    }
}
