//! Formula markets (`degenview_market_core::market::formula`): a venue with no provider of its
//! own. Its candles are made from its legs', each asked of the venue it names ([`Legs`]) for the
//! same length and span, and its watchlist price from the legs' daily candles.
//!
//! Candles are counted, not timed, and a share's market shuts: the newest hundred hours of a coin
//! can all be later than the newest of a share. A leg that holds too little up to where the
//! stalest leg ends is paged back to there ([`Formula::reach_back`]).
//!
//! A leg's failure is the formula's, told as the leg's venue tells it. A leg whose venue serves
//! no time range (`TOTAL2`) has nothing older to page to, so neither has the formula.

#[cfg(test)]
mod tests;

use super::ports::context::MarketContext;
use super::ports::legs::Legs;
use super::venue::Venue;
use super::venue::candles::{CandleRequest, CandleSource, Candles, Span};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use super::venue::search::{Found, SymbolSearch};
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::formula::{self, Formula as Expression};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

pub struct Formula {
    legs: Arc<dyn Legs>,
}

impl Formula {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            legs: context.legs.clone(),
        }
    }

    /// The candles of each leg of `expression`, asked at once.
    fn leg_series(
        &self,
        expression: &Expression,
        timeframe: Timeframe,
        span: Span,
    ) -> Result<Vec<Vec<Kline>>, ProviderError> {
        std::thread::scope(|scope| {
            let asked: Vec<_> = expression
                .legs()
                .iter()
                .map(|leg| scope.spawn(move || self.leg(leg, timeframe, span)))
                .collect();
            asked
                .into_iter()
                .map(|job| {
                    job.join().unwrap_or_else(|panic| {
                        std::panic::resume_unwind(panic);
                    })
                })
                .collect()
        })
    }

    /// Gives a leg that holds under half of `count` candles up to the newest one of the stalest
    /// leg the older ones it lacks, with one request each.
    fn reach_back(
        &self,
        expression: &Expression,
        timeframe: Timeframe,
        count: usize,
        series: &mut [Vec<Kline>],
    ) -> Result<(), ProviderError> {
        let ends = series.iter().filter_map(|candles| candles.last());
        let Some(end) = ends.map(|candle| candle.open_time).min() else {
            return Ok(());
        };
        for (leg, candles) in expression.legs().iter().zip(series) {
            let held = candles.partition_point(|candle| candle.open_time <= end);
            let Some(first) = candles.first().map(|candle| candle.open_time) else {
                continue;
            };
            if held >= count.div_ceil(2) {
                continue;
            }
            let older = Span::Between {
                start_ms: 0,
                end_ms: first.min(end + 1),
                max: count - held,
            };
            let mut reached = self.leg(leg, timeframe, older)?;
            reached.retain(|candle| candle.open_time < first);
            reached.append(candles);
            *candles = reached;
        }
        Ok(())
    }

    fn leg(
        &self,
        leg: &InstrumentId,
        timeframe: Timeframe,
        span: Span,
    ) -> Result<Vec<Kline>, ProviderError> {
        let symbol = leg.venue_symbol();
        let answer = self.legs.candles(&CandleRequest {
            symbol: &symbol,
            timeframe,
            span,
        });
        match answer {
            Err(error) if error.kind == ErrorKind::NoTimeRange => Ok(Vec::new()),
            answer => answer,
        }
    }
}

/// The formula `symbol` names. A venue symbol holds the canonical text, which names every leg's
/// provider, so who serves the US exchanges does not come into it.
fn expression(symbol: &VenueSymbol) -> Result<Expression, ProviderError> {
    formula::parse(symbol.as_str(), DataSource::Yahoo)
        .map_err(|_| ProviderError::new(DataSource::Formula, ErrorKind::UnknownSymbol))
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Formula,
    // Held, so a chart's refresh asks each leg for its last few candles and not its history.
    caching: Caching::Always(Duration::ZERO),
    pace: None,
};

impl Venue for Formula {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}

impl CandleSource for Formula {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let expression = expression(request.symbol)?;
        let mut series = self.leg_series(&expression, request.timeframe, request.span)?;
        if let Span::Latest(count) = request.span {
            self.reach_back(&expression, request.timeframe, count, &mut series)?;
        }
        let mut candles = formula::combine(&expression, &series, request.timeframe);
        let excess = candles.len().saturating_sub(request.span.count());
        candles.drain(..excess);
        Ok(candles)
    }
}

/// A formula is typed, not searched for: the symbol picker reads it from the box.
impl SymbolSearch for Formula {
    fn search_tickers(&self, _query: &str) -> Result<Found, ProviderError> {
        Ok(Found::none())
    }
}

/// Daily candles read for a price: enough for a share's market and a coin's to have two days in
/// common after a long weekend.
const QUOTE_CANDLES: usize = 10;

impl QuoteSource for Formula {
    fn batch_size(&self, _: Market) -> usize {
        usize::MAX
    }

    /// The newest daily close, against the day's before it. A market two formulas share is asked
    /// once a round.
    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let mut outcome = Outcome {
            complete: true,
            ..Outcome::default()
        };
        let mut asked: HashMap<String, Result<Vec<Kline>, ProviderError>> = HashMap::new();
        for request in requests {
            let id = request.symbol.as_str().to_owned();
            let Ok(expression) = expression(&request.symbol) else {
                outcome.rejected.insert(id);
                continue;
            };
            let series: Result<Vec<_>, _> = expression
                .legs()
                .iter()
                .map(|leg| {
                    asked
                        .entry(leg.key())
                        .or_insert_with(|| {
                            self.leg(leg, Timeframe::DAY_1, Span::Latest(QUOTE_CANDLES))
                        })
                        .clone()
                })
                .collect();
            match series {
                Ok(series) => {
                    let candles = formula::combine(&expression, &series, Timeframe::DAY_1);
                    if let Some((newest, before)) = candles.split_last() {
                        outcome.quotes.insert(
                            id,
                            SourceQuote {
                                price: newest.close,
                                previous_day_price: before.last().map(|candle| candle.close),
                                ..SourceQuote::default()
                            },
                        );
                    }
                }
                Err(error) if error.kind == ErrorKind::UnknownSymbol => {
                    outcome.rejected.insert(id);
                }
                Err(error) => outcome.failed.push((vec![id], error)),
            }
        }
        Ok(outcome.into())
    }
}
