//! What a series is: the kind of data it holds and what a chart, a script and an alert may say
//! about it. Edited by its owner; only its [`SymbolCode`] is identity.

use crate::code::{FieldName, SymbolCode};
use crate::zone::{ZoneError, zone_rules};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::custom::CustomMarket;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The most decimal places a value is written with.
const MAX_DECIMALS: u8 = 12;

/// What one observation of a series is.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataKind {
    /// Open, high, low, close and perhaps volume over a period.
    Candles,
    /// Executed trades: a price and perhaps a size.
    Trades,
    /// Prices as they change, with nothing traded known.
    Ticks,
    /// Best bid and ask.
    Quotes,
    /// One or several named numbers: a sentiment score, a funding rate, a fund's value.
    Values,
}

/// What a series measures, which decides what may be done with it.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    Price,
    Index,
    Rate,
    Volume,
    Sentiment,
    Economic,
    OnChain,
    Portfolio,
    #[default]
    Other,
}

impl Classification {
    /// Whether a strategy may simulate orders on the series itself: only where its values are
    /// prices. Any series can be read by a strategy on another market.
    pub fn is_price(self) -> bool {
        matches!(self, Self::Price | Self::Index)
    }
}

/// When a series is observed, which decides where its bars are cut.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionCalendar {
    /// Around the clock, with days cut at the series' time zone's midnight.
    #[default]
    Continuous,
    /// The regular US stock session.
    UsEquities,
    /// The currency market's week.
    Forex,
    /// A futures exchange's day.
    Futures,
}

/// When an observation became known, which is when a chart, a backtest or an alert may use it.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "from")]
pub enum Availability {
    /// At its own time.
    #[default]
    EventTime,
    /// As each observation says: the data carries its publication time.
    Published,
    /// A fixed time after its own: a figure released that long after the period it describes.
    Lag { ms: i64 },
}

impl Availability {
    /// Whether a value can be known later than the time it describes.
    pub fn is_point_in_time(self) -> bool {
        !matches!(self, Self::EventTime)
    }
}

/// Which price of a bid and ask series stands for it.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuoteSide {
    #[default]
    Mid,
    Bid,
    Ask,
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum DefinitionError {
    #[error("the series has no name")]
    NoName,
    #[error("at most {MAX_DECIMALS} decimal places")]
    TooManyDecimals,
    #[error("the smallest price step must be a positive number")]
    BadTick,
    #[error(transparent)]
    Zone(#[from] ZoneError),
    #[error("candles need the length of one candle")]
    NoResolution,
    #[error("only a series of values can be published later than the time it describes")]
    PointInTimeKind,
    #[error("a publication delay cannot be negative")]
    NegativeLag,
    #[error("a series of values names at least one field")]
    NoFields,
    #[error("the field {0} is named twice")]
    DuplicateField(FieldName),
}

/// A series' description.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SymbolDefinition {
    pub code: SymbolCode,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The id of the source that supplies it.
    pub source: String,
    pub kind: DataKind,
    #[serde(default)]
    pub class: Classification,
    /// The currency its values are money in, `USD`.
    #[serde(default)]
    pub currency: Option<String>,
    /// What its values count when they are not money, `%` or `BTC`.
    #[serde(default)]
    pub unit: Option<String>,
    /// Decimal places to write; by the size of the value when absent.
    #[serde(default)]
    pub decimals: Option<u8>,
    #[serde(default)]
    pub min_tick: Option<f64>,
    /// IANA name of the zone its days are cut in.
    #[serde(default = "utc")]
    pub time_zone: String,
    #[serde(default)]
    pub calendar: SessionCalendar,
    /// The length of one candle, for [`DataKind::Candles`].
    #[serde(default)]
    pub resolution: Option<Timeframe>,
    /// The named values of a [`DataKind::Values`] series; the first stands for the series.
    #[serde(default)]
    pub fields: Vec<FieldName>,
    #[serde(default)]
    pub quote_side: QuoteSide,
    /// Whether the data carries traded amounts.
    #[serde(default)]
    pub has_volume: bool,
    #[serde(default)]
    pub availability: Availability,
    /// How often a new observation is expected.
    #[serde(default)]
    pub update_every_secs: Option<u64>,
    /// How long without one before the series counts as stale.
    #[serde(default)]
    pub stale_after_secs: Option<u64>,
    /// How many days of observations are kept; all of them when absent.
    #[serde(default)]
    pub retention_days: Option<u32>,
}

fn utc() -> String {
    "UTC".to_owned()
}

/// Expected updates that may be missed before a series is stale.
const MISSED_UPDATES: u64 = 3;

impl SymbolDefinition {
    /// A definition with nothing set beyond what it is.
    pub fn new(code: SymbolCode, source: impl Into<String>, kind: DataKind) -> Self {
        Self {
            name: code.to_string(),
            code,
            description: String::new(),
            source: source.into(),
            kind,
            class: Classification::default(),
            currency: None,
            unit: None,
            decimals: None,
            min_tick: None,
            time_zone: utc(),
            calendar: SessionCalendar::default(),
            resolution: None,
            fields: Vec::new(),
            quote_side: QuoteSide::default(),
            has_volume: false,
            availability: Availability::default(),
            update_every_secs: None,
            stale_after_secs: None,
            retention_days: None,
        }
    }

    /// Everything wrong with the definition; empty when it can be used.
    pub fn problems(&self) -> Vec<DefinitionError> {
        let mut found = Vec::new();
        if self.name.trim().is_empty() {
            found.push(DefinitionError::NoName);
        }
        if self.decimals.is_some_and(|places| places > MAX_DECIMALS) {
            found.push(DefinitionError::TooManyDecimals);
        }
        if self
            .min_tick
            .is_some_and(|tick| !(tick.is_finite() && tick > 0.0))
        {
            found.push(DefinitionError::BadTick);
        }
        if let Err(error) = zone_rules(&self.time_zone) {
            found.push(error.into());
        }
        if self.kind == DataKind::Candles && self.resolution.is_none() {
            found.push(DefinitionError::NoResolution);
        }
        if self.availability.is_point_in_time() && self.kind != DataKind::Values {
            found.push(DefinitionError::PointInTimeKind);
        }
        if matches!(self.availability, Availability::Lag { ms } if ms < 0) {
            found.push(DefinitionError::NegativeLag);
        }
        if self.kind == DataKind::Values {
            if self.fields.is_empty() {
                found.push(DefinitionError::NoFields);
            }
            for (index, field) in self.fields.iter().enumerate() {
                if self.fields[..index].contains(field) {
                    found.push(DefinitionError::DuplicateField(field.clone()));
                }
            }
        }
        found
    }

    /// What the rest of an app asks about it as a market
    /// ([`degenview_market_core::market::custom`]).
    pub fn market(&self) -> CustomMarket {
        CustomMarket {
            grid: self.grid(),
            candles: self.resolution.filter(|_| self.kind == DataKind::Candles),
            decimals: self.decimals,
            currency: self
                .currency
                .as_deref()
                .map(str::trim)
                .filter(|currency| !currency.is_empty())
                .map(str::to_ascii_uppercase),
            syminfo_kind: match self.class {
                Classification::Index => "index",
                Classification::Economic => "economic",
                Classification::Portfolio => "fund",
                _ => "custom",
            },
            has_volume: self.has_volume
                && matches!(self.kind, DataKind::Candles | DataKind::Trades),
            stale_after_secs: self.stale_after_secs(),
            holds_value: self.kind != DataKind::Candles,
            simulates_orders: self.simulates_orders(),
            point_in_time: self.availability.is_point_in_time(),
            min_tick: self.tick(),
        }
    }

    /// Whether a strategy may simulate orders on it: where it is classed as a price, or, with
    /// nothing said of it, where its observations are prices by their kind.
    pub fn simulates_orders(&self) -> bool {
        match self.class {
            Classification::Other => self.kind != DataKind::Values,
            class => class.is_price(),
        }
    }

    /// The smallest step between two values: the one declared, else the last decimal place.
    fn tick(&self) -> Option<f64> {
        self.min_tick
            .filter(|tick| tick.is_finite() && *tick > 0.0)
            .or_else(|| self.decimals.map(|places| 10f64.powi(-i32::from(places))))
    }

    /// Where its bars are cut. An unknown time zone cuts on UTC; [`Self::problems`] reports it.
    pub fn grid(&self) -> Grid {
        match self.calendar {
            SessionCalendar::UsEquities => Grid::UsEquities,
            SessionCalendar::Forex => Grid::Forex,
            SessionCalendar::Futures => Grid::Globex,
            SessionCalendar::Continuous => match zone_rules(&self.time_zone) {
                Ok(rules) if rules.changes.is_empty() && rules.first_offset_ms == 0 => Grid::Utc,
                Ok(rules) => Grid::Zoned(rules),
                Err(_) => Grid::Utc,
            },
        }
    }

    /// The field names a [`crate::SeriesRef`] may add to the code.
    pub fn addressable_fields(&self) -> Vec<FieldName> {
        match self.kind {
            DataKind::Quotes => ["BID", "ASK", "MID", "SPREAD"]
                .into_iter()
                .filter_map(|name| FieldName::parse(name).ok())
                .collect(),
            DataKind::Values => self.fields.clone(),
            DataKind::Candles | DataKind::Trades | DataKind::Ticks => Vec::new(),
        }
    }

    /// Whether `field` names something this series has; the series itself always does.
    pub fn has_field(&self, field: Option<&FieldName>) -> bool {
        field.is_none_or(|field| self.addressable_fields().contains(field))
    }

    /// The age at which the newest observation is stale: as set, else a few missed updates, else
    /// never, for data with no schedule.
    pub fn stale_after_secs(&self) -> Option<u64> {
        self.stale_after_secs.or_else(|| {
            self.update_every_secs
                .map(|every| every.saturating_mul(MISSED_UPDATES))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> SymbolDefinition {
        let mut definition = SymbolDefinition::new(
            SymbolCode::parse("CPI").unwrap(),
            "source",
            DataKind::Values,
        );
        definition.fields = vec![FieldName::parse("value").unwrap()];
        definition
    }

    #[test]
    fn a_sound_definition_has_no_problems() {
        assert_eq!(values().problems(), []);
    }

    #[test]
    fn every_fault_is_reported_at_once() {
        let mut definition = values();
        definition.name = "  ".to_owned();
        definition.decimals = Some(30);
        definition.min_tick = Some(0.0);
        definition.time_zone = "Mars/Olympus".to_owned();
        definition.fields.push(definition.fields[0].clone());
        definition.availability = Availability::Lag { ms: -1 };
        assert_eq!(definition.problems().len(), 6);
    }

    #[test]
    fn orders_are_simulated_on_prices_only() {
        let of = |kind, class| {
            let mut definition =
                SymbolDefinition::new(SymbolCode::parse("S").unwrap(), "source", kind);
            definition.class = class;
            definition.market().simulates_orders
        };
        // With nothing said of what it measures, the kind of observation decides.
        for kind in [
            DataKind::Candles,
            DataKind::Trades,
            DataKind::Ticks,
            DataKind::Quotes,
        ] {
            assert!(of(kind, Classification::Other), "{kind:?}");
        }
        assert!(!of(DataKind::Values, Classification::Other));
        assert!(of(DataKind::Values, Classification::Price));
        assert!(of(DataKind::Values, Classification::Index));
        assert!(!of(DataKind::Candles, Classification::Sentiment));
        assert!(!of(DataKind::Ticks, Classification::Rate));
    }

    #[test]
    fn the_smallest_step_is_declared_or_the_last_decimal_place() {
        let mut definition = values();
        assert_eq!(definition.market().min_tick, None);
        definition.decimals = Some(2);
        assert_eq!(definition.market().min_tick, Some(0.01));
        definition.min_tick = Some(0.25);
        assert_eq!(definition.market().min_tick, Some(0.25));
        assert!(!definition.market().point_in_time);
        definition.availability = Availability::Published;
        assert!(definition.market().point_in_time);
    }

    #[test]
    fn only_values_may_be_published_late() {
        let mut candles = SymbolDefinition::new(
            SymbolCode::parse("OHLC").unwrap(),
            "source",
            DataKind::Candles,
        );
        candles.availability = Availability::Published;
        assert_eq!(
            candles.problems(),
            [
                DefinitionError::NoResolution,
                DefinitionError::PointInTimeKind
            ]
        );
    }

    #[test]
    fn days_are_cut_by_the_zone_unless_a_session_says_otherwise() {
        let mut definition = values();
        assert_eq!(definition.grid(), Grid::Utc);
        definition.time_zone = "Asia/Tokyo".to_owned();
        assert!(matches!(definition.grid(), Grid::Zoned(_)));
        definition.calendar = SessionCalendar::UsEquities;
        assert_eq!(definition.grid(), Grid::UsEquities);
    }

    #[test]
    fn a_definition_saved_with_little_reads_back_with_defaults() {
        let saved = r#"{"code":"x","name":"X","source":"s","kind":"ticks"}"#;
        let definition: SymbolDefinition = serde_json::from_str(saved).unwrap();
        assert_eq!(definition.time_zone, "UTC");
        assert_eq!(definition.availability, Availability::EventTime);
        assert_eq!(definition.stale_after_secs(), None);
    }
}
