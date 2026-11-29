//! Kalshi's prices for a watchlist, read from its hourly line.

use super::Kalshi;
use crate::model::exchange::Market;
use crate::service::market::error::ProviderError;
use crate::service::market::venue::prediction::{self, BATCH};
use crate::service::market::venue::quotes::{Fetched, QuoteRequest, QuoteSource};

impl QuoteSource for Kalshi {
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
    use crate::service::market::ports::fakes::Rig;

    const MARKET: &str = "KXBTC/KXBTC-26NOV16-T100";

    #[test]
    fn a_quote_is_the_last_point_of_the_markets_own_line_against_its_first_of_the_day() {
        let rig = Rig::new();
        let now = Rig::NOON / 1_000;
        rig.http.on(
            "/candlesticks?",
            &format!(
                r#"{{"candlesticks":[
                    {{"end_period_ts":{},"price":{{"close_dollars":"0.5600"}}}},
                    {{"end_period_ts":{},"price":{{"previous_dollars":"0.5400"}}}},
                    {{"end_period_ts":{},"price":{{"close_dollars":"0.5500"}}}}
                ]}}"#,
                now - 600,
                now - 1_200,
                now - 1_800
            ),
        );
        rig.http.on(
            "/markets/KXBTC-26NOV16-T100",
            r#"{"market":{"yes_ask_dollars":"0.5800"}}"#,
        );
        let outcome = Kalshi::new(&rig.context())
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(
                    crate::model::DataSource::Kalshi,
                    MARKET,
                )],
            )
            .expect("priced")
            .outcome;
        assert_eq!(outcome.quotes[MARKET].price, 0.58);
        assert_eq!(outcome.quotes[MARKET].previous_day_price, Some(0.55));
        assert_eq!(rig.http.urls().len(), 2);
    }
}
