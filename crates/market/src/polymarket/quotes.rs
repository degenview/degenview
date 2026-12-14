//! Polymarket's prices for a watchlist, read from its hourly line.

use super::Polymarket;
use crate::error::ProviderError;
use crate::venue::prediction::{self, BATCH};
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;

impl QuoteSource for Polymarket {
    fn batch_size(&self, _: Market) -> usize {
        BATCH
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        Ok(prediction::quotes(self, requests).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    #[test]
    fn a_quote_is_the_last_point_of_the_markets_own_line_against_its_first_of_the_day() {
        let rig = Rig::new();
        let now = Rig::NOON / 1_000;
        rig.http.on(
            "/v2/prices-history?",
            &format!(
                r#"{{"data":[{{"timestamp":{},"price":0.50,"resolution_seconds":600}},{{"timestamp":{},"price":0.55,"resolution_seconds":600}}]}}"#,
                now - 1_200,
                now - 600
            ),
        );
        rig.http.on("/price?token_id=123", r#"{"price":"0.61"}"#);
        let outcome = Polymarket::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(
                    degenview_market_core::DataSource::Polymarket,
                    "123",
                )],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes["123"].price, 0.61);
        assert_eq!(outcome.quotes["123"].previous_day_price, Some(0.50));
        assert_eq!(rig.http.urls().len(), 2);
    }
}
