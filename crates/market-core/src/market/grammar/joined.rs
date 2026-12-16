//! Venues that write base and quote together, `BTCUSDT`: where the quote ends an id, and which
//! assets only look like pairs. Binance and Bybit share one list of quotes, MEXC and Bitstamp have
//! their own.

/// Quote assets Binance and Bybit pairs end in. The first that ends an id decides, so a longer
/// quote stands before a shorter one inside it (`BTCFDUSD` is BTC/FDUSD, not BTCFD/USD). One that
/// is missing here makes the app ask for another market (`BTCMXN` as `BTCMXNUSDT`), so the quotes
/// of halted markets stay: their history is still served.
const BINANCE_QUOTES: [&str; 50] = [
    "USDSOLD", "BKRW", "IDRT", "BVND", "BIDR", "PAX", "UST", "VAI", "AUD", "RUB", "NGN", "UAH",
    "RON", "CZK", "TRX", "DOGE", "DOT", "RLUSD", "FDUSD", "USDT", "USDC", "USD1", "USDE", "USDS",
    "BUSD", "TUSD", "USDP", "EURI", "DAI", "EUR", "GBP", "TRY", "BRL", "JPY", "ARS", "MXN", "COP",
    "ZAR", "IDR", "THB", "KZT", "AED", "PLN", "USD", "BTC", "ETH", "BNB", "XRP", "SOL", "U",
];

/// `IDR` pairs whose end also reads as the longer `BIDR`.
const IDR_PAIRS_ENDING_IN_BIDR: [&str; 2] = ["ARBIDR", "BNBIDR"];

/// Quote assets MEXC's spot catalog ends its ids in, the dollar stablecoins first.
const MEXC_QUOTES: [&str; 9] = [
    "USDT", "USDC", "USD1", "USDE", "USDF", "EUR", "BRL", "ETH", "BTC",
];

/// Quote assets Bitstamp's spot markets end in (checked against the 252 it lists on 2026-12-07),
/// the longer ones first so `XRPRLUSD` is XRP/RLUSD and not XRPRL/USD.
const BITSTAMP_QUOTES: [&str; 10] = [
    "EURCV", "RLUSD", "USDT", "USDC", "EURC", "USD", "EUR", "GBP", "BTC", "ETH",
];

/// The asset Bitstamp lists whose name ends like a quote. Binance's list does not serve: `SUSD`
/// is Bitstamp's S/USD market.
const BITSTAMP_ASSETS_READING_AS_PAIRS: [&str; 1] = ["PYUSD"];

/// Quotes before which a one-letter base is a real asset (`SUSDT` is S/USDT, `STRY` S/TRY):
/// dollar stablecoins and fiat currencies. Before any other it is part of the asset's own name:
/// `WBTC` is not W/BTC, `TUSD` not T/USD.
const ONE_LETTER_BASE_QUOTES: [&str; 27] = [
    "FDUSD", "USDT", "USDC", "USD1", "USDE", "USDF", "USD", "EUR", "GBP", "TRY", "BRL", "JPY",
    "ARS", "MXN", "COP", "ZAR", "IDR", "THB", "KZT", "AED", "PLN", "AUD", "RUB", "NGN", "UAH",
    "RON", "CZK",
];

/// Assets whose names end like a quote, so that only a list tells them from a pair: `PENGU` is
/// not PENG/U, `SUSD` not S/USD. Those Binance and Bybit have listed, and the other dollar tokens
/// of one letter before `USD`. A name that is also a market (`RENBTC`, REN/BTC) stays a pair.
const ASSETS_READING_AS_PAIRS: [&str; 42] = [
    "1MBABYDOGE",
    "ACU",
    "AEUR",
    "AGPU",
    "AUSD",
    "BABYDOGE",
    "BBSOL",
    "BFUSD",
    "BGBP",
    "BIDR",
    "BNSOL",
    "CUSD",
    "DUSD",
    "EDU",
    "FUSD",
    "GUSD",
    "HUSD",
    "HYUNDAI",
    "KORU",
    "KORUB",
    "KUAISHOU",
    "LUSD",
    "MSTU",
    "MUSD",
    "MUU",
    "NEIROETH",
    "OUSD",
    "PENGU",
    "PUMPBTC",
    "PYUSD",
    "RAYSOL",
    "RWUSD",
    "SKUU",
    "STETH",
    "SUSD",
    "TRU",
    "TRUST",
    "USDBRL",
    "WBETH",
    "XAU",
    "XUSD",
    "ZHIPU",
];

/// Splits an upper-case id that writes base and quote together, unless it is one of the venue's
/// `assets` that only reads as a pair. The first of `quotes` that ends it decides: a shorter
/// quote inside it (`USD` in `BUSD`) is never tried.
fn split_joined<'a>(
    symbol: &'a str,
    quotes: &[&'static str],
    assets: &[&str],
) -> Option<(&'a str, &'static str)> {
    if assets.contains(&symbol) {
        return None;
    }
    let (base, quote) = quotes
        .iter()
        .find_map(|quote| Some((symbol.strip_suffix(quote)?, *quote)))?;
    let named = base.len() > 1 || (base.len() == 1 && ONE_LETTER_BASE_QUOTES.contains(&quote));
    named.then_some((base, quote))
}

/// Splits an upper-case Binance or Bybit pair like `SOLBNB` into `("SOL", "BNB")`, or `None`
/// when it names no pair (a bare asset such as `SOL` or `WBTC`).
pub(super) fn split_binance_pair(symbol: &str) -> Option<(&str, &'static str)> {
    if IDR_PAIRS_ENDING_IN_BIDR.contains(&symbol) {
        return symbol.strip_suffix("IDR").map(|base| (base, "IDR"));
    }
    split_joined(symbol, &BINANCE_QUOTES, &ASSETS_READING_AS_PAIRS)
}

/// Splits an upper-case MEXC id like `BTCUSD1` into `("BTC", "USD1")`, or `None` when it names
/// no pair of its catalog (a bare asset such as `SOL` or `WBTC`).
pub(super) fn split_mexc_pair(symbol: &str) -> Option<(&str, &'static str)> {
    split_joined(symbol, &MEXC_QUOTES, &ASSETS_READING_AS_PAIRS)
}

/// Splits an upper-case Bitstamp id like `BTCEUR` into `("BTC", "EUR")`, or `None` when it names
/// no pair (a bare asset such as `SOL` or `PYUSD`).
pub(super) fn split_bitstamp_pair(symbol: &str) -> Option<(&str, &'static str)> {
    split_joined(symbol, &BITSTAMP_QUOTES, &BITSTAMP_ASSETS_READING_AS_PAIRS)
}

/// `pair` as Binance and Bybit write it: a bare asset is quoted in USDT.
pub(super) fn quoted_in_usdt(pair: &str) -> String {
    if split_binance_pair(pair).is_some() {
        pair.to_owned()
    } else {
        format!("{pair}USDT")
    }
}

/// Tokens whose names end like a quote and never name a pair, on any venue that writes asset and
/// quote apart. What reads as a pair on one venue and is a token on another is that venue's list.
const TOKENS_READING_AS_PAIRS: [&str; 13] = [
    "BABYDOGE", "CBBTC", "CBETH", "EZETH", "FDUSD", "JITOSOL", "LSETH", "PUMPBTC", "PYUSD",
    "RLUSD", "STETH", "WEETH", "WSTETH",
];

/// [`super::SymbolGrammar::joined_pair`] for a venue that writes asset and quote apart. Nothing
/// looks the ticker up, so a token whose name ends like a quote (`WBTC`, `PYUSD`, and the venue's
/// own `tokens`) stays a token; anything else that ends in a quote is the pair, as TradingView's
/// tickers are (`SUSD` is Sonic in dollars).
pub(super) fn written_apart(
    grammar: &dyn super::SymbolGrammar,
    ticker: &str,
    tokens: &[&str],
) -> Option<String> {
    let upper = ticker.to_uppercase();
    if !upper.chars().all(char::is_alphanumeric)
        || TOKENS_READING_AS_PAIRS.contains(&upper.as_str())
        || tokens.contains(&upper.as_str())
    {
        return None;
    }
    let (base, quote) = grammar.split_pair(&upper)?;
    if base.chars().count() == 1 && !ONE_LETTER_BASE_QUOTES.contains(&quote) {
        return None;
    }
    grammar.pair_symbol(base, quote)
}

/// The quotes releases up to 0.6.0-rc.37 read in Binance and Bybit ids. Keys they stored were
/// spelled by this list, so it does not change.
const RELEASED_QUOTES: [&str; 16] = [
    "FDUSD", "USDT", "USDC", "BUSD", "TUSD", "USDP", "DAI", "EUR", "GBP", "TRY", "BRL", "JPY",
    "USD", "BTC", "ETH", "BNB",
];

/// Whether those releases read `symbol` as a pair, and so left it as it was.
fn released_as_pair(symbol: &str) -> bool {
    RELEASED_QUOTES
        .iter()
        .find_map(|quote| symbol.strip_suffix(quote).filter(|base| !base.is_empty()))
        .is_some_and(|base| base.len() > 1)
}

/// The pair a key stored by those releases quoted in USDT again (`SUSDTUSDT` for `SUSDT`): they
/// did not read the pair and took it for a bare asset. `None` when they spelled it as it is.
pub(super) fn requoted_pair(symbol: &str) -> Option<&str> {
    symbol
        .strip_suffix("USDT")
        .filter(|pair| !released_as_pair(pair))
}
