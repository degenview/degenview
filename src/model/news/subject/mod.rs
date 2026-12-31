//! What the feeds can be asked about a market. A market none can be asked about (a prediction
//! market, a formula, a user's own series) has no news.

#[cfg(test)]
mod tests;

use degenview_market_core::DataSource;
use degenview_market_core::exchange::Exchange;
use degenview_market_core::market::grammar::biquote::Class;
use degenview_market_core::market::index;
use degenview_market_core::market::well_known;

/// A market as the feeds know it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Subject {
    /// A US share or fund, by the ticker Alpaca writes (`BRK.B`).
    Share { ticker: String },
    /// A share listed elsewhere. Yahoo finds nothing under `SIE.DE`, so its company is asked for.
    Listing {
        symbol: String,
        company: Option<String>,
    },
    /// A coin, by ticker. Feeds write about it by name.
    Coin { ticker: String },
    /// An index, future, currency pair or metal, by the Yahoo symbol of it.
    Quoted { symbol: String },
}

impl Subject {
    /// What Yahoo's search is asked for; `coin` is what a coin is called. `None` for a coin with
    /// no known name: a bare ticker finds stories about something else.
    pub fn search_term(&self, coin: Option<&str>) -> Option<String> {
        match self {
            Self::Share { ticker } => Some(ticker.replace('.', "-")),
            // Without its company, only a symbol with an exchange's suffix is safe to ask for: a
            // bare `T` of Moscow is AT&T to Yahoo.
            Self::Listing { symbol, company } => company
                .clone()
                .or_else(|| symbol.contains('.').then(|| symbol.clone())),
            Self::Coin { .. } => coin.map(str::to_lowercase),
            Self::Quoted { symbol } => Some(symbol.clone()),
        }
    }

    /// What a list about this market alone is headed with.
    pub fn label(&self) -> &str {
        match self {
            Self::Share { ticker } | Self::Coin { ticker } => ticker,
            Self::Listing { symbol, .. } | Self::Quoted { symbol } => symbol,
        }
    }
}

/// What the feeds can be asked about `symbol`; `company` is the name of a share's company, where it
/// is known, and for a CoinGecko coin, whose symbol is an id, its ticker.
pub fn subject(source: DataSource, symbol: &str, company: Option<&str>) -> Option<Subject> {
    if source.is_prediction_market() || source.is_line_chart() || source == DataSource::Custom {
        return None;
    }
    if source == DataSource::Formula || source.open_interest_of(symbol).is_some() {
        return None;
    }
    // A pool's token may carry any ticker, and a builder's market on Hyperliquid too: news by
    // that ticker would be about something else.
    if source == DataSource::DexScreener || source.is_builder_market(symbol) {
        return None;
    }
    let coin = |ticker: &str| {
        (!ticker.is_empty()).then(|| Subject::Coin {
            ticker: ticker.to_uppercase(),
        })
    };
    if source == DataSource::CoinGecko {
        return company.and_then(coin);
    }
    if let Some(option) = source.option(symbol) {
        return Some(Subject::Share {
            ticker: option.root,
        });
    }
    let quoted = |symbol: String| Some(Subject::Quoted { symbol });
    if source == DataSource::Yahoo {
        // `^GSPC`, `GC=F`, `JPY=X`.
        if symbol.starts_with('^') || symbol.contains('=') {
            return quoted(symbol.to_uppercase());
        }
        // `BTC-USD`, `SUI20947-USD`; a share class (`BRK-B`) has no currency after the dash.
        if let Some((base, quote)) = symbol.split_once('-')
            && is_currency(&quote.to_uppercase())
        {
            return coin(without_yahoo_id(base));
        }
    }
    // Alpaca writes only its crypto pairs with a slash.
    if source == DataSource::Alpaca
        && let Some((base, _)) = symbol.split_once('/')
    {
        return coin(base);
    }
    // Yahoo writes a US share class with a dash (`BRK-B`): what follows a dot is an exchange
    // (`SHEL.L`), one whose hours the app may not know.
    if source.is_us_stock(symbol) && !(source == DataSource::Yahoo && symbol.contains('.')) {
        let ticker = source.base_asset(symbol).to_uppercase().replace('-', ".");
        return (!ticker.is_empty()).then_some(Subject::Share { ticker });
    }
    if source.is_stock(symbol) {
        return Some(Subject::Listing {
            symbol: source.display_symbol(symbol),
            company: company.map(str::to_owned),
        });
    }
    if source.crypto_cap(symbol).is_some() {
        return None;
    }
    if source == DataSource::Yahoo
        && (source.index(symbol).is_some() || source.contract(symbol).is_some())
    {
        return quoted(symbol.to_uppercase());
    }
    let base = source
        .multiple_of(symbol)
        .unwrap_or_else(|| source.base_asset(symbol))
        .to_uppercase();
    // On a coin exchange the letters an index or a commodity goes by are a coin's (`SPX`,
    // `GOLD`), but for the metals' own codes.
    let coins_only = is_coin_exchange(source);
    if let Some(future) = commodity(&base)
        && (!coins_only || METAL_CODES.contains(&base.as_str()))
    {
        return quoted(future.to_owned());
    }
    if !coins_only && let Some(found) = index_named(&base) {
        return quoted(found.to_owned());
    }
    // A coin exchange's market in a currency (`EURUSDT`) is that currency against the dollar.
    if coins_only && base != "USD" && is_currency(&base) {
        return quoted(format!("{base}USD=X"));
    }
    let kind = source.syminfo_kind(symbol);
    // A forex broker's pairs are of no kind of their own to `syminfo_kind`, which says crypto.
    if kind == "forex" || source.trades_currency(symbol) {
        let currency = source.price_currency(symbol).to_uppercase();
        // A pair's base may still spell both sides (`eurusd`).
        let pair = match base.len() {
            3 => format!("{base}{currency}"),
            _ => base,
        };
        let spelled = pair.len() == 6 && pair.chars().all(|c| c.is_ascii_alphabetic());
        return spelled.then(|| Subject::Quoted {
            symbol: format!("{pair}=X"),
        });
    }
    // A broker's `EURUSD` (Deriv writes `frxEURUSD`) spells both sides of a pair.
    let spelled = base.strip_prefix("FRX").unwrap_or(&base);
    if !coins_only
        && spelled.len() == 6
        && spelled.is_ascii()
        && is_currency(&spelled[..3])
        && is_currency(&spelled[3..])
    {
        return quoted(format!("{spelled}=X"));
    }
    // A market counted in thousands (`1000PEPE`) is news about the coin.
    let ticker = match Exchange::of(source) {
        Some(exchange) => exchange.coin_of(&base).to_owned(),
        None => base,
    };
    // Off the coin exchanges, "crypto" is also what is said of anything unclassed (a broker's
    // `CORN`): only a coin the app knows is taken for one there. A MetaTrader terminal says
    // which of its markets are crypto.
    let known = coins_only
        || source == DataSource::MetaTrader
        || source.market_class(symbol) == Some(Class::Crypto)
        || well_known::COINS.iter().any(|coin| coin.ticker == ticker);
    if kind == "crypto" && known {
        coin(&ticker)
    } else {
        None
    }
}

/// Whether every market of `source` that is no share is a coin's.
fn is_coin_exchange(source: DataSource) -> bool {
    use DataSource::*;
    matches!(
        source,
        Binance
            | Coinbase
            | Okx
            | Kraken
            | Bybit
            | Bitget
            | KuCoin
            | BingX
            | Gate
            | Mexc
            | Pionex
            | Bitvavo
            | Bitstamp
            | Bitpanda
            | Robinhood
            | Hyperliquid
    )
}

/// `base` without the number Yahoo ends a coin's symbol with to tell it from a namesake
/// (`SUI20947`). It has four digits or more; a ticker's own are fewer (`API3`, `C98`).
pub(super) fn without_yahoo_id(base: &str) -> &str {
    let ticker = base.trim_end_matches(|c: char| c.is_ascii_digit());
    if !ticker.is_empty() && base.len() - ticker.len() >= 4 {
        ticker
    } else {
        base
    }
}

/// The codes of the spot metals, which no coin trades as.
const METAL_CODES: [&str; 4] = ["XAU", "XAG", "XPT", "XPD"];

fn is_currency(code: &str) -> bool {
    matches!(
        code,
        "USD"
            | "EUR"
            | "JPY"
            | "GBP"
            | "CHF"
            | "CAD"
            | "AUD"
            | "NZD"
            | "SEK"
            | "NOK"
            | "DKK"
            | "PLN"
            | "HUF"
            | "CZK"
            | "TRY"
            | "ZAR"
            | "MXN"
            | "HKD"
            | "SGD"
            | "CNH"
            | "CNY"
            | "ILS"
    )
}

/// The US future whose news a spot metal or an energy CFD follows.
fn commodity(base: &str) -> Option<&'static str> {
    Some(match base {
        "XAU" | "XAUUSD" | "GOLD" => "GC=F",
        "XAG" | "XAGUSD" | "SILVER" => "SI=F",
        "XPT" | "XPTUSD" => "PL=F",
        "XPD" | "XPDUSD" => "PA=F",
        "XCU" | "COPPER" => "HG=F",
        "WTICO" | "USOIL" | "WTI" => "CL=F",
        "BCO" | "UKOIL" | "BRENT" => "BZ=F",
        "NATGAS" | "XNG" => "NG=F",
        _ => return None,
    })
}

/// Yahoo's symbol of the index a CFD on it is named after (`US500`, `NAS100`, `DE30`).
fn index_named(base: &str) -> Option<&'static str> {
    Some(match base {
        "SPX500" => "^GSPC",
        "US30" | "DJ30" | "WS30" => "^DJI",
        "DE30" | "DE40" | "GER30" | "GER40" => "^GDAXI",
        "UK100" => "^FTSE",
        "JP225" | "JPN225" => "^N225",
        "FR40" | "FRA40" => "^FCHI",
        "EU50" => "^STOXX50E",
        "HK33" | "HK50" => "^HSI",
        "AU200" | "AUS200" => "^AXJO",
        other => {
            return index::matching(other)
                .find(|found| found.is_ticker(other))
                .map(|found| found.symbol);
        }
    })
}
