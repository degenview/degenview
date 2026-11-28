//! The `BASE-QUOTE` ids Coinbase and OKX share.

/// `symbol` as `BASE-QUOTE`: a bare asset is quoted in `bare_quote`.
pub(super) fn canonical(symbol: &str, bare_quote: &str) -> String {
    let id = symbol.trim().to_uppercase().replace('/', "-");
    if id.contains('-') {
        id
    } else {
        format!("{id}-{bare_quote}")
    }
}

/// The quote of an upper-case `BASE-QUOTE`.
pub(super) fn quote_asset(symbol: &str) -> Option<String> {
    let upper = symbol.trim().to_uppercase();
    let (base, quote) = upper.split_once('-')?;
    (!base.is_empty() && !quote.is_empty() && !quote.contains(['-', '/', ' ']))
        .then(|| quote.to_owned())
}
