//! Figures as they are written.

use crate::model::chart::events::text;
use crate::model::watchlist::quote::compact_number;
use degenview_fundamentals::{MetricId, MetricUnit, ValuationId};

/// A metric's figure.
pub fn metric(metric: MetricId, value: f64) -> String {
    let signed = |text: String| {
        if value < 0.0 {
            format!("−{text}")
        } else {
            text
        }
    };
    match metric.unit() {
        MetricUnit::MoneyPerShare => signed(text::amount(value.abs())),
        MetricUnit::Money | MetricUnit::Shares => signed(compact_number(value.abs())),
        MetricUnit::Percent => signed(format!("{:.2}%", value.abs())),
        MetricUnit::Times => signed(format!("{:.2}", value.abs())),
    }
}

/// A valuation figure.
pub fn valuation(id: ValuationId, value: f64) -> String {
    match id {
        ValuationId::MarketCap | ValuationId::EnterpriseValue => {
            let sign = if value < 0.0 { "−" } else { "" };
            format!("{sign}{}", compact_number(value.abs()))
        }
        ValuationId::PriceToEarnings
        | ValuationId::PriceToSales
        | ValuationId::PriceToBook
        | ValuationId::EvToEbitda => format!("{value:.2}").replace('-', "−"),
        ValuationId::EarningsYield
        | ValuationId::DividendYield
        | ValuationId::FreeCashFlowYield => format!("{value:.2}%").replace('-', "−"),
    }
}
