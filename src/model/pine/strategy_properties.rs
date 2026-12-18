//! A strategy's backtest properties as the person sets them: what replaces the capital, order size,
//! commission, slippage and pyramiding its `strategy()` call declares, and whether its orders fill
//! along lower-timeframe candles (the bar magnifier). A chart's instance keeps them
//! ([`PineInstance::properties`](super::instance::PineInstance::properties)); a background backtest
//! is given the same overrides, so both patch the declaration one way.

use degenview_market_core::Timeframe;
use degenview_pine::strategy::{CommissionType, QuantityType, StrategySettings};
use serde::{Deserialize, Serialize};

/// Settings that replace what the script's `strategy()` call declares; `None` keeps the script's.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct SettingOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_capital: Option<f64>,
    /// How large each order is: the amount and what it counts.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "stored_quantity"
    )]
    pub quantity: Option<(QuantityType, f64)>,
    /// Commission as a percentage of the order's value; it also makes the commission a percentage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commission_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slippage_ticks: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pyramiding: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_orders_on_close: Option<bool>,
}

impl SettingOverrides {
    /// Writes the overrides over `settings`, the declaration's.
    pub fn apply(&self, settings: &mut StrategySettings) {
        if let Some(capital) = self.initial_capital {
            settings.initial_capital = capital;
        }
        if let Some((kind, value)) = self.quantity {
            settings.quantity_type = kind;
            settings.quantity_value = value;
        }
        if let Some(percent) = self.commission_percent {
            settings.commission_type = CommissionType::Percent;
            settings.commission_value = percent;
        }
        if let Some(ticks) = self.slippage_ticks {
            settings.slippage = ticks;
        }
        if let Some(pyramiding) = self.pyramiding {
            settings.pyramiding = pyramiding;
        }
        if let Some(on_close) = self.process_orders_on_close {
            settings.process_orders_on_close = on_close;
        }
    }
}

/// The bar magnifier a chart's strategy fills its orders with: off, or on along candles of a
/// timeframe shorter than the chart's.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct BarMagnifier {
    #[serde(default)]
    pub enabled: bool,
    /// The candles' timeframe; `None` is the longest that refines the chart's bars, so it follows
    /// the chart to another timeframe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeframe: Option<Timeframe>,
}

/// All a strategy on a chart runs with besides its inputs.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct StrategyProperties {
    #[serde(flatten)]
    pub overrides: SettingOverrides,
    #[serde(default, skip_serializing_if = "BarMagnifier::is_off")]
    pub magnifier: BarMagnifier,
}

impl BarMagnifier {
    fn is_off(&self) -> bool {
        *self == Self::default()
    }
}

impl StrategyProperties {
    /// Whether the strategy runs as its script declares it.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `quantity` as saved: the engine's type carries no serde of its own.
mod stored_quantity {
    use super::QuantityType;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "snake_case")]
    enum Unit {
        /// A number of contracts (units of the asset).
        Contracts,
        /// An amount of the account's currency.
        Cash,
        PercentOfEquity,
    }

    #[derive(Deserialize, Serialize)]
    struct Stored {
        unit: Unit,
        value: f64,
    }

    pub fn serialize<S: Serializer>(
        quantity: &Option<(QuantityType, f64)>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        quantity
            .map(|(kind, value)| Stored {
                unit: match kind {
                    QuantityType::Fixed => Unit::Contracts,
                    QuantityType::Cash => Unit::Cash,
                    QuantityType::PercentOfEquity => Unit::PercentOfEquity,
                },
                value,
            })
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<(QuantityType, f64)>, D::Error> {
        Ok(Option::<Stored>::deserialize(deserializer)?.map(|stored| {
            let kind = match stored.unit {
                Unit::Contracts => QuantityType::Fixed,
                Unit::Cash => QuantityType::Cash,
                Unit::PercentOfEquity => QuantityType::PercentOfEquity,
            };
            (kind, stored.value)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overrides_replace_only_what_they_set() {
        let mut settings = StrategySettings {
            commission_type: CommissionType::CashPerOrder,
            commission_value: 2.0,
            ..StrategySettings::default()
        };
        let declared = settings.clone();
        SettingOverrides::default().apply(&mut settings);
        assert_eq!(settings, declared);
        SettingOverrides {
            initial_capital: Some(5_000.0),
            quantity: Some((QuantityType::Cash, 250.0)),
            commission_percent: Some(0.1),
            pyramiding: Some(3),
            ..SettingOverrides::default()
        }
        .apply(&mut settings);
        assert_eq!(settings.initial_capital, 5_000.0);
        assert_eq!(
            (settings.quantity_type, settings.quantity_value),
            (QuantityType::Cash, 250.0)
        );
        assert_eq!(settings.commission_type, CommissionType::Percent);
        assert_eq!(settings.commission_value, 0.1);
        assert_eq!(settings.pyramiding, 3);
        assert_eq!(settings.slippage, declared.slippage);
    }

    #[test]
    fn properties_round_trip_and_none_is_written_as_nothing() {
        assert_eq!(
            serde_json::to_value(StrategyProperties::default()).unwrap(),
            serde_json::json!({})
        );
        let properties = StrategyProperties {
            overrides: SettingOverrides {
                initial_capital: Some(1_000.0),
                quantity: Some((QuantityType::Fixed, 0.5)),
                slippage_ticks: Some(2),
                ..SettingOverrides::default()
            },
            magnifier: BarMagnifier {
                enabled: true,
                timeframe: Some(Timeframe::MINUTE_5),
            },
        };
        let json = serde_json::to_value(&properties).unwrap();
        assert_eq!(json["quantity"]["unit"], "contracts");
        assert_eq!(json["magnifier"]["timeframe"], "5m");
        assert_eq!(
            serde_json::from_value::<StrategyProperties>(json).unwrap(),
            properties
        );
    }
}
