//! Price-alert webhooks: the message a trigger posts. The `{{placeholder}}` rules themselves
//! live in [`degenview_bars::alert_message`], which Pine's `alert()` shares.

use crate::model::alert::{AlertAsset, AlertTriggerEvent, PriceUnit};
pub use degenview_bars::alert_message::*;

/// The placeholders a price alert has a value for, which its editor offers. It watches a price and
/// no bars, so the others a script's alert fills (`{{open}}`, `{{time}}`, `{{interval}}`, …) have
/// no value here and stay as written.
pub const PRICE_ALERT_PLACEHOLDERS: [&str; 4] = ["ticker", "exchange", "close", "timenow"];

/// What an alert with a webhook but no message of its own posts: an empty message counts as none.
pub fn webhook_template(message: Option<&str>) -> &str {
    message
        .filter(|message| !message.is_empty())
        .unwrap_or(DEFAULT_PRICE_ALERT_TEMPLATE)
}

/// The placeholder values of an alert on `asset` at `price`, in the alert's own `unit`: for a
/// trigger the price that crossed the target, which is what `{{close}}` is. The editor's example
/// is made here too, so it never shows a value the alert would not send.
pub fn price_alert_context(
    asset: &AlertAsset,
    unit: PriceUnit,
    price: Option<f64>,
    now_ms: i64,
) -> AlertMessageContext {
    AlertMessageContext {
        ticker: Some(asset.instrument.canonical_symbol()),
        exchange: Some(asset.source().display_name().to_owned()),
        close: price.map(|price| match unit {
            PriceUnit::Quote => price,
            // A converted price has as many digits as its rate: send what a person would read,
            // as the alert states prices.
            PriceUnit::Converted(_) => unit.plain_price_text(asset, price).parse().unwrap_or(price),
        }),
        now_ms,
        ..AlertMessageContext::default()
    }
}

/// The rendered webhook body for a trigger.
pub fn render_for_event(message: Option<&str>, event: &AlertTriggerEvent, now_ms: i64) -> String {
    let context = price_alert_context(&event.asset, event.unit, Some(event.observed_value), now_ms);
    render(webhook_template(message), &context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::AlertCurrency;
    use degenview_market_core::{DataSource, InstrumentId};

    // 2024-05-01 13:45:30 UTC.
    const NOW: i64 = 1_714_571_130_000;

    fn btc() -> AlertAsset {
        AlertAsset::new(
            InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            "BTC",
            "Bitcoin",
        )
    }

    #[test]
    fn an_empty_alert_message_falls_back_to_the_default_template() {
        assert_eq!(webhook_template(None), "{{ticker}} alert: {{close}}");
        assert_eq!(webhook_template(Some("")), "{{ticker}} alert: {{close}}");
        assert_eq!(webhook_template(Some("BUY {{ticker}}")), "BUY {{ticker}}");
    }

    #[test]
    fn a_price_alert_fills_exactly_the_placeholders_it_offers() {
        let context = price_alert_context(&btc(), PriceUnit::Quote, Some(70_050.5), NOW);
        for name in SUPPORTED_PLACEHOLDERS {
            let token = format!("{{{{{name}}}}}");
            assert_eq!(
                render(&token, &context) != token,
                PRICE_ALERT_PLACEHOLDERS.contains(&name),
                "{token}"
            );
        }
        assert_eq!(
            render("{{exchange}} {{ticker}} {{close}} {{timenow}}", &context),
            "Binance BTCUSDT 70050.5 2024-05-01T13:45:30Z"
        );
    }

    #[test]
    fn close_is_the_quote_without_float_noise_and_a_converted_price_as_shown() {
        let close = |unit, price| {
            render(
                "{{close}}",
                &price_alert_context(&btc(), unit, Some(price), NOW),
            )
        };
        assert_eq!(close(PriceUnit::Quote, 1.084_567), "1.084567");
        assert_eq!(close(PriceUnit::Quote, 151.37 * 3.0), "454.11");
        assert_eq!(
            close(
                PriceUnit::Converted(AlertCurrency::Eur),
                83_356.009_999_999_98
            ),
            "83356.01"
        );
    }
}
