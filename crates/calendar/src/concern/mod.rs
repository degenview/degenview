//! Which charts mark releases and which economies' releases a market follows.
//!
//! The rules are TradingView's, seen on its chart on 2026-12-19: a market follows the economies of
//! its currencies (`EURUSD`: the euro area and the US, `BTCUSD` and `XAUUSD`: the US, `BTCEUR`:
//! the euro area, `ETHBTC`: none). Index CFDs, the dollar index and crypto market caps are marked
//! too. TradingView offers shares and the cash indices exchanges publish (`SP:SPX`) none; here
//! they can be switched on.

#[cfg(test)]
mod tests;

use degenview_market_core::DataSource;
use degenview_market_core::market::cme;
use degenview_market_core::market::contract::ContractKind;
use degenview_market_core::market::emblem::{self, Mark};
use degenview_market_core::market::grammar::biquote;

/// How a chart of a market offers economic releases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Offer {
    /// Marked unless switched off: the markets TradingView marks.
    Marked,
    /// Marked only where switched on: shares and cash indices, which TradingView never marks.
    OnRequest,
}

/// How a chart of `symbol` offers releases; `None` for a market of no economy (a prediction
/// market, a formula, a synthetic index) and for a user's own series.
pub fn offered(source: DataSource, symbol: &str) -> Option<Offer> {
    if source.is_prediction_market() || source.is_line_chart() {
        return None;
    }
    let kind = source.syminfo_kind(symbol);
    if matches!(kind, "crypto" | "forex" | "futures")
        || source.crypto_cap(symbol).is_some()
        || source.market_class(symbol) == Some(biquote::Class::Index)
    {
        return Some(Offer::Marked);
    }
    let listed = matches!(kind, "stock" | "index")
        && !matches!(source, DataSource::Deriv | DataSource::Custom);
    listed.then_some(Offer::OnRequest)
}

/// The economies whose releases a chart of `symbol` marks, by the currencies it names; empty for
/// a market of none (a coin priced in a coin) and where [`offered`] says no.
pub fn countries(source: DataSource, symbol: &str) -> Vec<&'static str> {
    if offered(source, symbol).is_none() {
        return Vec::new();
    }
    if source.market_class(symbol) == Some(biquote::Class::Index) {
        return index_economy(source, symbol).into_iter().collect();
    }
    let base = match source.contract(symbol) {
        // Yahoo's pairs are named `EURUSD=X`, and typed `EURUSD`.
        Some(contract) if contract.kind == ContractKind::Currency => contract
            .aliases
            .first()
            .and_then(|pair| pair.get(..3))
            .map(str::to_owned),
        // A currency future is named by its exchange's ticker (`6J1!`); the program knows it by
        // the currency.
        _ if source == DataSource::Ibkr
            && let Some((product, _)) = cme::parse(symbol) =>
        {
            Some(product.ib_symbol.to_owned())
        }
        // A share's ticker may spell a currency (`NOK`).
        _ if matches!(source.syminfo_kind(symbol), "stock" | "index") => None,
        _ => Some(source.base_asset(symbol)),
    };
    let quote = source.price_currency(symbol);
    let mut countries: Vec<&'static str> = Vec::new();
    for country in [base.as_deref().and_then(country_of), country_of(&quote)]
        .into_iter()
        .flatten()
    {
        if !countries.contains(&country) {
            countries.push(country);
        }
    }
    countries
}

/// The economy whose currency an index is in, for the indices whose id names none (biquote's
/// `UK100`): the fallback to dollars would give every one of them the US.
fn index_economy(source: DataSource, symbol: &str) -> Option<&'static str> {
    let Some(Mark::Country(country)) = emblem::of(source, symbol)?.back else {
        return None;
    };
    Some(match country {
        "de" | "es" | "fr" | "nl" => "eu",
        other => other,
    })
}

/// The economy behind a currency, or a coin that stands for one.
fn country_of(currency: &str) -> Option<&'static str> {
    // London's pence.
    if currency == "GBp" {
        return Some("gb");
    }
    let code = currency.to_ascii_uppercase();
    Some(match code.as_str() {
        "USD" | "USDT" | "USDC" | "BUSD" | "FDUSD" | "TUSD" | "DAI" | "PYUSD" | "USDE" | "USD1" => {
            "us"
        }
        "EUR" | "EURC" => "eu",
        "GBP" | "GBX" => "gb",
        "JPY" => "jp",
        "CHF" => "ch",
        "CAD" => "ca",
        "AUD" => "au",
        "NZD" => "nz",
        "CNY" | "CNH" => "cn",
        "HKD" => "hk",
        "SGD" => "sg",
        "SEK" => "se",
        "NOK" => "no",
        "DKK" => "dk",
        "PLN" => "pl",
        "CZK" => "cz",
        "HUF" => "hu",
        "RON" => "ro",
        "BGN" => "bg",
        "TRY" => "tr",
        "ZAR" => "za",
        "MXN" => "mx",
        "BRL" => "br",
        "INR" => "in",
        "KRW" => "kr",
        "IDR" => "id",
        "ILS" => "il",
        "RUB" | "RUR" => "ru",
        "SAR" => "sa",
        "AED" => "ae",
        "THB" => "th",
        "MYR" => "my",
        "PHP" => "ph",
        "TWD" => "tw",
        "VND" => "vn",
        "EGP" => "eg",
        "UAH" => "ua",
        "KZT" => "kz",
        "GEL" => "ge",
        _ => return None,
    })
}
