//! Search over the terminal's symbol list, by the broker's name or the symbol's description.

use super::{MetaTrader, failed};
use crate::error::ProviderError;
use crate::ports::terminal::TerminalSymbol;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::metatrader::Kind;
use degenview_market_core::market::search_text::normalize;

/// A broker lists thousands of symbols; these many are ranked and shown.
const HITS: usize = 30;

impl SymbolSearch for MetaTrader {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let needle = normalize(query);
        if needle.is_empty() {
            return Ok(Found::none());
        }
        let symbols = self.terminal.symbols().map_err(failed)?;
        // By name first: what the descriptions add must not crowd those out.
        let named = |symbol: &&TerminalSymbol| normalize(&symbol.name).contains(&needle);
        let described = |symbol: &&TerminalSymbol| {
            !named(symbol) && normalize(&symbol.description).contains(&needle)
        };
        let hits = symbols
            .iter()
            .filter(named)
            .chain(symbols.iter().filter(described))
            .map(hit)
            .collect();
        Ok(Found::ranked(hits, needle, Cut::First(HITS)))
    }
}

fn hit(symbol: &TerminalSymbol) -> SearchResult {
    let kind = Kind::of_path(&symbol.path);
    let pair = kind.is_pair() && !symbol.base.is_empty() && symbol.base != symbol.currency;
    let described = !symbol.description.trim().is_empty();
    let label = if described && !pair {
        format!(
            "{}{NAME_SEPARATOR}{}",
            symbol.name,
            symbol.description.trim()
        )
    } else {
        symbol.name.clone()
    };
    let result = SearchResult::new(DataSource::MetaTrader, label, symbol.name.as_str())
        .fund(kind == Kind::Fund);
    if pair {
        result.pair(symbol.base.as_str(), symbol.currency.as_str())
    } else {
        result
    }
}
