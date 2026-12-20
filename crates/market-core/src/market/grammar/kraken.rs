//! Kraken writes `BASE/QUOTE` in the common tickers, never the legacy `XBT` and `XDG` its own
//! answers use in places, and an asset it lists under a name of its own (Nano's `NANO`, whose
//! ticker is `XNO`) by that name; a bare asset is quoted in USD.

use super::{SymbolGrammar, joined, split_at_longest_quote};

pub struct Grammar;

/// Listed here and ending like a quote, with no such pair listed (checked 2026-12-10).
const TOKENS_READING_AS_PAIRS: [&str; 6] = ["AIXBT", "APXUSD", "CMETH", "LSSOL", "OUSD", "TGBP"];

const LEGACY: [(&str, &str); 2] = [("XBT", "BTC"), ("XDG", "DOGE")];

/// The assets Kraken lists under a name of its own, each by the ticker the coin lists know it by
/// and the name Kraken uses; Kraken does not know that ticker. Nano (`XNO`) is `NANO` there. Terra
/// Luna Classic (`LUNC`) kept the `LUNA` it had before the new Terra took that ticker elsewhere
/// (checked by price on 2026-12-19).
const OWN_NAMES: [(&str, &str); 2] = [("XNO", "NANO"), ("LUNC", "LUNA")];

/// What Kraken prices pairs in besides the shared quotes (checked against its listing on
/// 2026-12-08), without the two of [`LOOKALIKE_PAIRS`].
const QUOTES: [&str; 13] = [
    "SOFID", "EURCV", "EUROP", "EURC", "FIDD", "USD1", "USDD", "USDQ", "USDR", "XBT", "AED", "DAI",
    "SOL",
];

/// The only markets priced in AUSD and RLUSD. As quotes those would misread dollar pairs (`ADAUSD`
/// as AD in AUSD, `PEARLUSD` as PEA in RLUSD), so they are known by the whole pair.
const LOOKALIKE_PAIRS: [(&str, &str); 3] = [("XBT", "AUSD"), ("BTC", "AUSD"), ("XRP", "RLUSD")];

/// Kraken's own spelling of an asset is the legacy one (`XBT`, `XDG`) in some places; its APIs take
/// the common ticker (`BTC`, `DOGE`) and refuse the legacy one. An asset it lists under a name of its
/// own (`NANO`) is asked for by that name, however the other venues write it (`XNO`).
fn common_ticker(asset: &str) -> String {
    let upper = asset.to_uppercase();
    LEGACY
        .iter()
        .chain(&OWN_NAMES)
        .find(|(other, _)| *other == upper)
        .map_or(upper, |(_, listed)| (*listed).to_owned())
}

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        let id = symbol.to_uppercase().replace(['-', ' '], "/");
        match id.split_once('/') {
            Some((base, quote)) => format!("{}/{}", common_ticker(base), common_ticker(quote)),
            None => format!("{}/USD", common_ticker(&id)),
        }
    }

    fn listed_as(&self, needle: &str) -> String {
        LEGACY
            .iter()
            .chain(&OWN_NAMES)
            .fold(needle.to_owned(), |text, (other, listed)| {
                text.replace(other, listed)
            })
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.to_uppercase();
        let (base, quote) = upper.split_once('/')?;
        (!base.is_empty() && !quote.is_empty() && !quote.contains(['-', '/', ' ']))
            .then(|| quote.to_owned())
    }

    fn extra_quotes(&self) -> &'static [&'static str] {
        &QUOTES
    }

    /// A quote in the legacy spelling (`ETHXBT`) is read as the common one.
    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        let lookalike = LOOKALIKE_PAIRS
            .iter()
            .find(|(base, quote)| symbol.strip_suffix(quote) == Some(*base));
        if let Some((base, quote)) = lookalike {
            return Some((&symbol[..base.len()], *quote));
        }
        let (base, quote) = split_at_longest_quote(symbol, self.extra_quotes())?;
        let common = LEGACY.iter().find(|(legacy, _)| *legacy == quote);
        Some((base, common.map_or(quote, |(_, common)| *common)))
    }

    fn joined_pair(&self, ticker: &str) -> Option<String> {
        joined::written_apart(self, ticker, &TOKENS_READING_AS_PAIRS)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{}/{quote}", common_ticker(base)))
    }

    /// A market of an asset Kraken lists under a name of its own wears the name and artwork of the
    /// coin the coin lists know by another ticker: `LUNA/USD` is Luna Classic's, `LUNC`, and
    /// `LUNA2/USD` the new Terra's, `LUNA`.
    fn multiple_of(&self, id: &str) -> Option<String> {
        let base = self.base_asset(id);
        // Only read this way round: asking for `LUNA` here stays Luna Classic.
        if base == "LUNA2" {
            return Some("LUNA".to_owned());
        }
        OWN_NAMES
            .iter()
            .find(|(_, listed)| *listed == base)
            .map(|(other, _)| (*other).to_owned())
    }
}
