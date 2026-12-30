//! What the feeds can be asked about a market. A market none can be asked about (a prediction
//! market, a formula, a user's own series) has no news.

#[cfg(test)]
mod tests;

use degenview_market_core::DataSource;
use degenview_market_core::exchange::Exchange;
use degenview_market_core::market::index::{self, StockIndex};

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
            Self::Listing { symbol, company } => {
                Some(company.clone().unwrap_or_else(|| symbol.clone()))
            }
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
/// is known.
pub fn subject(source: DataSource, symbol: &str, company: Option<&str>) -> Option<Subject> {
    if source.is_prediction_market() || source.is_line_chart() || source == DataSource::Custom {
        return None;
    }
    if source == DataSource::Formula || source.open_interest_of(symbol).is_some() {
        return None;
    }
    if let Some(option) = source.option(symbol) {
        return Some(Subject::Share {
            ticker: option.root,
        });
    }
    if source.is_us_stock(symbol) {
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
    let quoted = |symbol: String| Some(Subject::Quoted { symbol });
    if source == DataSource::Yahoo
        && (source.index(symbol).is_some() || source.contract(symbol).is_some())
    {
        return quoted(symbol.to_uppercase());
    }
    let base = source
        .multiple_of(symbol)
        .unwrap_or_else(|| source.base_asset(symbol))
        .to_uppercase();
    if let Some(future) = commodity(&base) {
        return quoted(future.to_owned());
    }
    if let Some(found) = index_named(&base) {
        return quoted(found.symbol.to_owned());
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
    // A market counted in thousands (`1000PEPE`) is news about the coin.
    let ticker = match Exchange::of(source) {
        Some(exchange) => exchange.coin_of(&base).to_owned(),
        None => base,
    };
    (kind == "crypto" && !ticker.is_empty()).then_some(Subject::Coin { ticker })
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

/// The index a CFD on it is named after (`US500`, `NAS100`, `SPX500`).
fn index_named(base: &str) -> Option<&'static StockIndex> {
    let base = match base {
        "SPX500" => "SPX",
        "US30" | "DJ30" | "WS30" => "DJI",
        "DE30" | "DE40" | "GER30" | "GER40" => "DAX",
        "UK100" => "FTSE",
        "JP225" | "JPN225" => "N225",
        other => other,
    };
    index::matching(base).find(|found| found.is_ticker(base))
}
