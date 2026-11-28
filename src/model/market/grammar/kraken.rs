//! Kraken writes `BASE/QUOTE` in the common tickers, never the legacy `XBT` and `XDG` its own
//! answers use in places; a bare asset is quoted in USD.

use super::SymbolGrammar;

pub struct Grammar;

/// Kraken's own spelling of an asset is the legacy one (`XBT`, `XDG`) in some places; its APIs take
/// the common ticker (`BTC`, `DOGE`) and refuse the legacy one.
fn common_ticker(asset: &str) -> String {
    match asset.to_uppercase().as_str() {
        "XBT" => "BTC".to_owned(),
        "XDG" => "DOGE".to_owned(),
        other => other.to_owned(),
    }
}

impl SymbolGrammar for Grammar {
    fn canonical(&self, symbol: &str) -> String {
        let id = symbol.trim().to_uppercase().replace(['-', ' '], "/");
        match id.split_once('/') {
            Some((base, quote)) => format!("{}/{}", common_ticker(base), common_ticker(quote)),
            None => format!("{}/USD", common_ticker(&id)),
        }
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.trim().to_uppercase();
        let (base, quote) = upper.split_once('/')?;
        (!base.is_empty() && !quote.is_empty() && !quote.contains(['-', '/', ' ']))
            .then(|| quote.to_owned())
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{}/{quote}", common_ticker(base)))
    }
}
