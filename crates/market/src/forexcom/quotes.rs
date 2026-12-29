//! FOREX.com's prices for a watchlist. One request per market: the daily bars give the price now
//! (the forming day's close) and the close of the day before, which the change is measured from.

use super::ForexCom;
use super::klines::parse_bars;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::Timeframe;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::forexcom::ForexComCredentials;
use degenview_market_core::market::quote::SourceQuote;

impl ForexCom {
    fn quote(
        &self,
        login: &ForexComCredentials,
        id: &str,
    ) -> Result<Option<SourceQuote>, ProviderError> {
        let number = self.market_number(login, id)?;
        let value = self.api.get(login, |_| {
            format!("/market/{number}/barhistory?interval=DAY&span=1&priceType=MID&PriceBars=2")
        })?;
        let days = parse_bars(&value, Timeframe::DAY_1)?;
        Ok(days.last().map(|today| SourceQuote {
            price: today.close,
            previous_day_price: days.len().checked_sub(2).map(|at| days[at].close),
            volume_24h: None,
            volume_kind: None,
            timestamp_ms: None,
            extended: None,
            // No forming day: the market is shut.
            market_closed: value
                .as_object()
                .and_then(|object| {
                    object
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case("partialPriceBar"))
                })
                .is_none_or(|(_, partial)| partial.is_null()),
            trade_time_unknown: true,
            own: Vec::new(),
        }))
    }
}

impl QuoteSource for ForexCom {
    fn batch_size(&self, _: Market) -> usize {
        20
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let login = self.login()?;
        let mut outcome = Outcome::default();
        for (at, request) in requests.iter().enumerate() {
            let id = request.symbol.as_str();
            match self.quote(&login, id) {
                Ok(Some(quote)) => {
                    outcome.quotes.insert(id.to_owned(), quote);
                }
                Ok(None) => {}
                Err(failure) => match failure.kind {
                    ErrorKind::UnknownSymbol => {
                        outcome.rejected.insert(id.to_owned());
                    }
                    ErrorKind::NoData => {}
                    // The rest would fail the same way: stop asking.
                    _ => {
                        let left = requests[at..]
                            .iter()
                            .map(|request| request.symbol.as_str().to_owned())
                            .collect();
                        outcome.failed.push((left, failure));
                        break;
                    }
                },
            }
        }
        Ok(outcome.into())
    }
}
