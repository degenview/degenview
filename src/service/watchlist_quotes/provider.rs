//! Where the quote engine gets prices from: the venues, one batched call per source. Tests
//! substitute a recorder for the live provider, or run the real venues on fake ports.

use crate::model::watchlist::daily_change::{DailyChange, day_reference, reference_candles};
use crate::service::{wiring, work_queue};
use degenview_market::error::ProviderError;
use degenview_market::venue::Venue;
use degenview_market::venue::quotes::{Background, Outcome, QuoteRequest};
use degenview_market::venues::Venues;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, InstrumentId, Listing};

/// How a source's prices reach the engine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Supply {
    /// A source with no prices to give (a portfolio card, an index chart).
    None,
    /// A ticker socket carries them, and one request a round fills in what it has not answered.
    Streamed,
    /// Its markets are pools on many networks: a price is asked for by network.
    Pools,
    /// One batched request a round.
    Polled,
}

impl Supply {
    /// How the prices of `venue`'s `market` are had, by what the venue can do. A socket the venue
    /// cannot open (a missing key) is no supply of its own: the source is polled.
    pub fn of(venue: &dyn Venue, market: Market) -> Self {
        if venue.quotes().is_none() {
            Self::None
        } else if venue
            .quote_stream()
            .is_some_and(|stream| stream.carries(market) && stream.available())
        {
            Self::Streamed
        } else if venue.pool_chains().is_some() {
            Self::Pools
        } else {
            Self::Polled
        }
    }
}

/// What the engine asks for prices of: a source's markets in one round, answered by `Outcome`.
pub trait QuoteProvider: Send + Sync {
    /// How the prices of `listing`'s markets are had.
    fn supply(&self, listing: Listing) -> Supply;

    /// `requests` are all of `listing`'s markets.
    fn quotes(&self, listing: Listing, requests: &[QuoteRequest])
    -> Result<Outcome, ProviderError>;

    /// The most markets of `listing` one call carries; none for a source that gives no prices.
    fn batch_size(&self, listing: Listing) -> usize;

    /// The network of a pair of `source` saved without one, from its address.
    fn resolve_chain(&self, source: DataSource, address: &str) -> Option<String>;

    /// Whether `source`'s trades come from the shared trade socket for the selected row alone, not
    /// every visible market of the source (Alpaca's free plan carries one connection and a small
    /// symbol allowance).
    fn named_only(&self, _source: DataSource) -> bool {
        false
    }

    /// The previous daily close of `instrument` as of `now_ms` (of its market's day: the UTC day
    /// for crypto, the 17:00 New York trading day for forex), the price its change since the
    /// close is measured from. `None` when it has not traded today or has no such day.
    ///
    /// A provider with no candles to read gives none, as a test's stand-in does.
    fn day_reference(
        &self,
        _instrument: &InstrumentId,
        _now_ms: i64,
    ) -> Result<Option<f64>, ProviderError> {
        Ok(None)
    }
}

/// The prices the venues give.
pub struct LiveProvider<'a> {
    venues: &'a Venues,
    /// Where the work a venue leaves for after a round goes, with the source it is for.
    later: Box<dyn Fn(DataSource, Background) + Send + Sync + 'a>,
}

impl LiveProvider<'static> {
    /// The app's venues. What they leave for after a round runs on their lane, so a slow look-up
    /// (Oanda's prices a day ago) cannot hold this round's prices back.
    pub fn app() -> Self {
        Self::over(wiring::venues(), |source, job| {
            for lookup in job.into_jobs() {
                work_queue::submit_quote_background(source, lookup);
            }
        })
    }
}

impl<'a> LiveProvider<'a> {
    pub fn over(
        venues: &'a Venues,
        later: impl Fn(DataSource, Background) + Send + Sync + 'a,
    ) -> Self {
        Self {
            venues,
            later: Box::new(later),
        }
    }
}

impl QuoteProvider for LiveProvider<'_> {
    fn supply(&self, listing: Listing) -> Supply {
        Supply::of(self.venues.venue(listing.source), listing.market)
    }

    fn quotes(
        &self,
        listing: Listing,
        requests: &[QuoteRequest],
    ) -> Result<Outcome, ProviderError> {
        if requests.is_empty() {
            return Ok(Outcome::default());
        }
        let Some(venue) = self.venues.venue(listing.source).quotes() else {
            return Ok(Outcome::default());
        };
        let fetched = venue.fetch_quotes(listing.market, requests)?;
        if let Some(job) = fetched.background {
            (self.later)(listing.source, job);
        }
        Ok(fetched.outcome)
    }

    fn batch_size(&self, listing: Listing) -> usize {
        self.venues
            .venue(listing.source)
            .quotes()
            .map_or(0, |venue| venue.batch_size(listing.market))
    }

    fn resolve_chain(&self, source: DataSource, address: &str) -> Option<String> {
        self.venues
            .venue(source)
            .pool_chains()?
            .resolve_chain(address)
    }

    fn named_only(&self, source: DataSource) -> bool {
        self.venues
            .venue(source)
            .quote_stream()
            .is_some_and(|stream| stream.named_only())
    }

    fn day_reference(
        &self,
        instrument: &InstrumentId,
        now_ms: i64,
    ) -> Result<Option<f64>, ProviderError> {
        let Some(grid) = DailyChange::day_grid(instrument.source) else {
            return Ok(None);
        };
        // The candles the market's own day is read from, as a glance: a source that keeps its
        // downloads (Tiingo's budget) is read, not asked.
        let (timeframe, count) = reference_candles(grid, now_ms);
        let candles = crate::service::glance_klines(
            instrument.source,
            &instrument.canonical_symbol(),
            timeframe,
            count as u32,
        )?;
        Ok(day_reference(grid, &candles, now_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::ports::fakes::Rig;
    use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
    use std::sync::Mutex;

    const PRICING: &str = r#"{"prices":[{"instrument":"EUR_USD","bids":[{"price":"1.0850"}],"asks":[{"price":"1.0852"}],"time":"2026-11-16T12:00:00Z"}]}"#;

    fn oanda_rig() -> Rig {
        let rig = Rig::new();
        rig.credentials.save_oanda(OandaCredentials {
            account_id: "101-001".into(),
            access_token: "tok".into(),
            environment: OandaEnvironment::Practice,
        });
        for _ in 0..3 {
            rig.http.on("/pricing", PRICING);
        }
        rig
    }

    #[test]
    fn what_a_venue_leaves_for_later_is_handed_to_the_lane_apart_from_the_prices() {
        let rig = oanda_rig();
        let venues = Venues::new(&rig.context());
        let jobs = Mutex::new(Vec::new());
        let provider = LiveProvider::over(&venues, |source, job| {
            jobs.lock().unwrap().push((source, job));
        });
        let listing = Listing::from(DataSource::Oanda);
        let outcome = provider
            .quotes(
                listing,
                &[QuoteRequest::plain(DataSource::Oanda, "EUR_USD")],
            )
            .expect("priced");
        assert_eq!(outcome.quotes["EUR_USD"].price, 1.0851);
        let submitted = jobs.lock().unwrap().len();
        assert_eq!(submitted, 1);
        assert_eq!(jobs.lock().unwrap()[0].0, DataSource::Oanda);
    }

    #[test]
    fn a_job_the_lane_drops_unrun_does_not_end_the_refreshes_for_the_session() {
        let rig = oanda_rig();
        let venues = Venues::new(&rig.context());
        let jobs = Mutex::new(Vec::new());
        let provider = LiveProvider::over(&venues, |_, job| jobs.lock().unwrap().push(job));
        let listing = Listing::from(DataSource::Oanda);
        let round = || {
            provider
                .quotes(
                    listing,
                    &[QuoteRequest::plain(DataSource::Oanda, "EUR_USD")],
                )
                .expect("priced")
        };

        round();
        round();
        assert_eq!(jobs.lock().unwrap().len(), 1, "one refresh at a time");
        jobs.lock().unwrap().clear();
        round();
        assert_eq!(
            jobs.lock().unwrap().len(),
            1,
            "a dropped job gave its claim back"
        );
    }

    #[test]
    fn a_source_with_no_prices_has_no_batch_and_the_batch_is_the_venues_own() {
        let venues = Venues::new(&Rig::new().context());
        let provider = LiveProvider::over(&venues, |_, _| {});
        assert_eq!(
            provider.batch_size(Listing::from(DataSource::CoinMarketCap)),
            0
        );
        assert_eq!(provider.batch_size(Listing::from(DataSource::Oanda)), 100);
        assert_eq!(
            provider.batch_size(Listing::new(DataSource::Binance, Market::Perpetual)),
            usize::MAX
        );
    }

    #[test]
    fn a_network_is_found_by_the_venue_that_has_pools() {
        let rig = Rig::new();
        rig.http.on(
            "/search?q=0xabc",
            r#"{"pairs":[{"chainId":"base","pairAddress":"0xabc"}]}"#,
        );
        let venues = Venues::new(&rig.context());
        let provider = LiveProvider::over(&venues, |_, _| {});
        assert_eq!(
            provider.resolve_chain(DataSource::DexScreener, "0xabc"),
            Some("base".to_owned())
        );
        assert_eq!(provider.resolve_chain(DataSource::Binance, "0xabc"), None);
        assert_eq!(
            rig.http.urls().len(),
            1,
            "only the venue with pools was asked"
        );
    }
}
