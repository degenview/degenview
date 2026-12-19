//! Economic releases (CPI, rate decisions, payrolls): what one is, which charts mark them and
//! which economies' releases a market follows. Pure.
//!
//! The rules are TradingView's, seen on its chart on 2026-12-19: only the most important releases
//! are marked; a market follows the economies of its currencies (`EURUSD`: the euro area and the
//! US, `BTCUSD` and `XAUUSD`: the US, `BTCEUR`: the euro area, `ETHBTC`: none). Index CFDs, the
//! dollar index and crypto market caps are marked too. TradingView offers shares and the cash
//! indices exchanges publish (`SP:SPX`) none; here they can be switched on. The calendar
//! panel's own rules are in [`week`].

#[cfg(test)]
mod tests;
pub mod week;

use degenview_market_core::DataSource;
use degenview_market_core::market::contract::ContractKind;
use degenview_market_core::market::emblem::{self, Mark};
use degenview_market_core::market::grammar::biquote;
use serde::{Deserialize, Serialize};

/// One release or event of an economy.
#[derive(Clone, Debug, PartialEq)]
pub struct EconomicEvent {
    /// When it is published, or the day it falls on where [`Self::exact_time`] is off.
    pub at_ms: i64,
    /// The economy's two-letter code in lower case: `us`, `eu`.
    pub country: String,
    /// As the provider names it; data, not translated.
    pub name: String,
    pub actual: Option<f64>,
    pub forecast: Option<f64>,
    /// The figure before this one, as last revised.
    pub prior: Option<f64>,
    pub unit: Unit,
    /// Decimals the figures are published with.
    pub digits: u8,
    /// Whether the time of day is known, not only the date.
    pub exact_time: bool,
    /// How much the provider rates it. Charts mark only [`Importance::High`].
    pub importance: Importance,
    /// The provider's category; none for one it names no category of, or one not known here.
    pub sector: Option<Sector>,
}

/// How much a release matters, as the provider rates it.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum Importance {
    /// A holiday.
    #[default]
    None,
    Low,
    Medium,
    High,
}

/// What a release is about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Sector {
    Gdp,
    Jobs,
    Prices,
    Money,
    Trade,
    Government,
    Business,
    Consumer,
    Housing,
    Market,
    Holidays,
}

impl Sector {
    pub const ALL: [Self; 11] = [
        Self::Gdp,
        Self::Jobs,
        Self::Prices,
        Self::Money,
        Self::Trade,
        Self::Government,
        Self::Business,
        Self::Consumer,
        Self::Housing,
        Self::Market,
        Self::Holidays,
    ];
}

/// An economy the calendar carries, named as the provider names it; data, not translated.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Country {
    /// The two-letter code, in lower case once read.
    pub code: String,
    pub name: String,
}

/// How a release's figures are written.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Unit {
    pub percent: bool,
    /// The letter of the figures' magnitude: `K`, `M`, `B`, `T`.
    pub scale: Option<char>,
}

impl EconomicEvent {
    /// A figure as TradingView writes it: `2.9%`, `181K`, `1.191M`; a dash for none.
    pub fn figure(&self, value: Option<f64>) -> String {
        let Some(value) = value else {
            return "—".to_owned();
        };
        let mut text = format!("{value:.*}", usize::from(self.digits.min(6)));
        if text.contains('.') {
            text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
        }
        if text == "-0" {
            text.remove(0);
        }
        if let Some(scale) = self.unit.scale {
            text.push(scale);
        }
        if self.unit.percent {
            text.push('%');
        }
        text
    }
}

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
        || source.biquote_class(symbol) == Some(biquote::Class::Index)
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
    if source.biquote_class(symbol) == Some(biquote::Class::Index) {
        return index_economy(source, symbol).into_iter().collect();
    }
    let base = match source.contract(symbol) {
        // Yahoo's pairs are named `EURUSD=X`, and typed `EURUSD`.
        Some(contract) if contract.kind == ContractKind::Currency => contract
            .aliases
            .first()
            .and_then(|pair| pair.get(..3))
            .map(str::to_owned),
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
