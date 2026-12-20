//! Formula markets (`degenview_market_core::market::formula`): a venue with no provider of its
//! own. Its candles are made from its legs', each asked of the venue it names ([`Legs`]) for the
//! same length and span, and its watchlist price from the legs' daily candles.
//!
//! A candle longer than a day is the formula's days rolled up ([`Formula::rolled_up`]).
//!
//! Candles are counted, not timed, and a share's market shuts: the newest hundred hours of a coin
//! can all be later than the newest of a share, and only a fifth of them are hours the share
//! traded. A leg that holds too little up to where the stalest leg ends is paged back to there
//! ([`Formula::reach_back`]), and the legs that reach back the least are then asked for older ones
//! until the formula has what was asked for ([`Formula::fill`]).
//!
//! A leg's failure is the formula's, told as the leg's venue tells it. A leg whose venue serves
//! no time range (`TOTAL2`) has nothing older to page to, so neither has the formula.
//!
//! A leg that is one of the user's value series stands until its next value
//! ([`DataSource::holds_last_value`]): it is asked from the beginning of its history, as the value
//! standing at a bar may be far older than the bar, and where it ends does not move the others
//! back. A price made with the user's data says which values of it it was made with
//! ([`SourceQuote::own`]).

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
use degenview_market_core::market::bucket::FoldPlan;
use degenview_market_core::market::formula::{self, Formula as Expression};
use degenview_market_core::market::quote::{OwnReading, SourceQuote};
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

pub struct Formula {
    legs: Arc<dyn Legs>,
}

/// The most times a formula's legs are asked for older candles. Doubling each time, four reach
/// sixteen times as far, and a share's hours are one in five of a coin's.
const FILL_ROUNDS: usize = 4;
/// The fewest older candles asked at once: about one request's worth, and over a weekend's hours
/// for a refresh that wants only a few.
const FILL_PAGE: usize = 500;
/// The fewest newest candles asked of a leg.
const LEG_FLOOR: usize = 100;

impl Formula {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            legs: context.legs.clone(),
        }
    }

    /// The candles in `span`, from the legs' candles of `timeframe`.
    fn made(
        &self,
        expression: &Expression,
        timeframe: Timeframe,
        span: Span,
    ) -> Result<Vec<Kline>, ProviderError> {
        let asked = from_before(span, timeframe);
        let mut series = self.gathered(expression, timeframe, asked)?;
        self.fill(expression, timeframe, span, &mut series)?;
        Ok(combined(expression, &series, timeframe, span))
    }

    /// The candles in `span` of a `timeframe` longer than a day: the formula's days rolled
    /// up. Each leg is asked for as many days as those candles can hold, which spans at least as
    /// many of them whichever days its market trades, so nothing is filled in afterwards.
    fn rolled_up(
        &self,
        expression: &Expression,
        timeframe: Timeframe,
        span: Span,
    ) -> Result<Vec<Kline>, ProviderError> {
        let plan = FoldPlan::new(timeframe, &[Timeframe::DAY_1])
            .ok_or_else(|| ProviderError::unsupported(DataSource::Formula, timeframe))?;
        let days = match from_before(span, Timeframe::DAY_1) {
            Span::Latest(count) => Span::Latest(plan.base_count(count)),
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => Span::Between {
                start_ms,
                end_ms,
                max: plan.base_count(max),
            },
        };
        let rolled = |series: &[Vec<Kline>]| {
            let daily = formula::combine(expression, series, Timeframe::DAY_1);
            let mut candles = formula::roll_up(&daily, timeframe);
            within(span, &mut candles);
            let part = daily
                .first()
                .filter(|day| !formula::opens_its_bucket(day, timeframe))
                .map(|day| formula::roll_up(std::slice::from_ref(day), timeframe)[0].open_time);
            let first = candles.first().map(|candle| candle.open_time);
            (candles, part.is_some() && part == first)
        };
        let mut series = self.gathered(expression, Timeframe::DAY_1, days)?;
        let (mut candles, late) = rolled(&series);
        if late && candles.len() <= span.count() {
            let whole = self.complete_first(expression, plan, candles[0].open_time, &mut series);
            candles = rolled(&series).0;
            // Left out, the next older page brings it whole.
            if !whole {
                candles.remove(0);
            }
        }
        Ok(candles)
    }

    /// Asks the legs that start within the candle opening at `open_ms` for its earlier days: a
    /// venue may have sent only part of them (an archive still being downloaded), and an older
    /// page would end where the candle opens. Nothing comes where a market began there. False when
    /// the rest cannot be had: a leg failed, or its venue keeps no older ones.
    fn complete_first(
        &self,
        expression: &Expression,
        plan: FoldPlan,
        open_ms: i64,
        series: &mut [Vec<Kline>],
    ) -> bool {
        let start_ms = open_ms.saturating_sub(formula::lead_ms(plan.base()));
        let mut whole = true;
        for (leg, candles) in expression.legs().iter().zip(series) {
            let first = candles.first().map(|candle| candle.open_time);
            let Some(end_ms) = first.filter(|first| *first > start_ms) else {
                continue;
            };
            if holds_all(leg, candles) {
                whole = false;
                continue;
            }
            let rest = Span::Between {
                start_ms,
                end_ms,
                max: plan.per_target(),
            };
            whole &= self.prepend(leg, plan.base(), rest, candles).is_ok();
        }
        whole
    }

    /// The legs' candles of `timeframe` for `span`, a leg that has run on past the others paged
    /// back to them.
    fn gathered(
        &self,
        expression: &Expression,
        timeframe: Timeframe,
        span: Span,
    ) -> Result<Vec<Vec<Kline>>, ProviderError> {
        // A refresh asks for a handful, of which a share and a coin may have none in common. A
        // leg is held by the series cache, which refreshes its end, so a longer one costs no
        // more than a short one.
        let asked = match span {
            Span::Latest(count) => Span::Latest(count.max(LEG_FLOOR)),
            between => between,
        };
        let mut series = self.leg_series(expression, timeframe, asked)?;
        if let Span::Latest(count) = span {
            self.reach_back(expression, timeframe, count, &mut series)?;
        }
        Ok(series)
    }

    /// The candles of each leg of `expression`, asked at once.
    fn leg_series(
        &self,
        expression: &Expression,
        timeframe: Timeframe,
        span: Span,
    ) -> Result<Vec<Vec<Kline>>, ProviderError> {
        let inherit = &self.legs.inherit();
        std::thread::scope(|scope| {
            let asked: Vec<_> = expression
                .legs()
                .iter()
                .map(|leg| {
                    scope.spawn(move || {
                        inherit();
                        self.leg(leg, timeframe, span)
                    })
                })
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
        // A standing value is as good now as when it came: it ends nowhere.
        let ends = expression
            .legs()
            .iter()
            .zip(series.iter())
            .filter(|(leg, _)| !stands(leg))
            .filter_map(|(_, candles)| candles.last());
        // The end of that bar: a share's hour opens on the half, and pairs with the coin's hour
        // that opens half an hour later.
        let Some(end) = ends
            .map(|candle| candle.open_time.saturating_add(timeframe.nominal_ms()))
            .min()
        else {
            return Ok(());
        };
        for (leg, candles) in expression.legs().iter().zip(series) {
            let held = candles.partition_point(|candle| candle.open_time < end);
            let Some(first) = candles.first().map(|candle| candle.open_time) else {
                continue;
            };
            // With nothing newer than `end`, a short leg is one with a short history.
            if stands(leg) || held >= count.div_ceil(2) || held == candles.len() {
                continue;
            }
            let older = Span::Between {
                start_ms: 0,
                end_ms: first.min(end),
                max: count - held,
            };
            self.prepend(leg, timeframe, older, candles)?;
        }
        Ok(())
    }

    /// Asks the legs that reach back the least for older candles, twice as many each time, until
    /// the formula has the candles `span` asks for, no leg has older ones or [`FILL_ROUNDS`] are
    /// spent.
    fn fill(
        &self,
        expression: &Expression,
        timeframe: Timeframe,
        span: Span,
        series: &mut [Vec<Kline>],
    ) -> Result<(), ProviderError> {
        let start_ms = match from_before(span, timeframe) {
            Span::Latest(_) => 0,
            Span::Between { start_ms, .. } => start_ms,
        };
        for _ in 0..FILL_ROUNDS {
            if combined(expression, series, timeframe, span).len() >= span.count() {
                break;
            }
            let firsts = series.iter().map(|candles| candles.first());
            let Some(firsts) = firsts
                .map(|first| first.map(|candle| candle.open_time))
                .collect::<Option<Vec<_>>>()
            else {
                break;
            };
            let Some(shortest) = firsts.iter().copied().max() else {
                break;
            };
            let mut grew = false;
            let mut failed = None;
            for ((leg, candles), first) in expression.legs().iter().zip(&mut *series).zip(firsts) {
                // Venues stamp one bar differently: within a bar of the shortest is as short.
                if first.saturating_add(timeframe.nominal_ms()) <= shortest
                    || holds_all(leg, candles)
                {
                    continue;
                }
                let older = Span::Between {
                    start_ms,
                    end_ms: first,
                    max: candles.len().max(span.count()).max(FILL_PAGE),
                };
                match self.prepend(leg, timeframe, older, candles) {
                    Ok(more) => grew |= more,
                    Err(error) => failed = Some(error),
                }
            }
            if let Some(error) = failed {
                // Bars already made are not lost to a failed page. With none, say why: an
                // empty answer would read as the end of the history.
                return if combined(expression, series, timeframe, span).is_empty() {
                    Err(error)
                } else {
                    Ok(())
                };
            }
            if !grew {
                break;
            }
        }
        Ok(())
    }

    /// Puts the candles `older` names ahead of those held; whether there were any.
    fn prepend(
        &self,
        leg: &InstrumentId,
        timeframe: Timeframe,
        older: Span,
        candles: &mut Vec<Kline>,
    ) -> Result<bool, ProviderError> {
        let first = candles.first().map_or(i64::MAX, |candle| candle.open_time);
        let mut reached = self.leg(leg, timeframe, older)?;
        reached.retain(|candle| candle.open_time < first);
        let grew = !reached.is_empty();
        reached.append(candles);
        *candles = reached;
        Ok(grew)
    }

    fn leg(
        &self,
        leg: &InstrumentId,
        timeframe: Timeframe,
        span: Span,
    ) -> Result<Vec<Kline>, ProviderError> {
        let symbol = leg.venue_symbol();
        // The value standing where a range starts is from before it.
        let span = match span {
            Span::Between { end_ms, max, .. } if stands(leg) => Span::Between {
                start_ms: 0,
                end_ms,
                max,
            },
            span => span,
        };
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

/// `span` as the legs are asked it: a leg's candle of the bucket that opens at its start may
/// itself open before that.
fn from_before(span: Span, timeframe: Timeframe) -> Span {
    match span {
        Span::Between {
            start_ms,
            end_ms,
            max,
        } => Span::Between {
            start_ms: start_ms.saturating_sub(formula::lead_ms(timeframe)).max(0),
            end_ms,
            max,
        },
        latest => latest,
    }
}

/// Keeps the formula's candles that open in `span`. The legs' own times do not say: a bar they
/// stamp differently takes its bucket's, which may be where the range ends.
fn within(span: Span, candles: &mut Vec<Kline>) {
    if let Span::Between {
        start_ms, end_ms, ..
    } = span
    {
        candles.retain(|candle| (start_ms..end_ms).contains(&candle.open_time));
    }
}

/// The formula's candles of `series` that open in `span`.
fn combined(
    expression: &Expression,
    series: &[Vec<Kline>],
    timeframe: Timeframe,
    span: Span,
) -> Vec<Kline> {
    let mut candles = formula::combine(expression, series, timeframe);
    within(span, &mut candles);
    candles
}

/// Whether the value of `leg` stands until its next one.
fn stands(leg: &InstrumentId) -> bool {
    leg.source.holds_last_value(&leg.symbol)
}

/// Whether `candles` are as many as the venue of `leg` ever has, so older ones are not to be had.
fn holds_all(leg: &InstrumentId, candles: &[Kline]) -> bool {
    leg.source
        .candles_kept()
        .is_some_and(|kept| candles.len() >= kept)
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
        let timeframe = request.timeframe;
        let mut candles = if formula::leg_timeframe(timeframe) == timeframe {
            self.made(&expression, timeframe, request.span)?
        } else {
            self.rolled_up(&expression, timeframe, request.span)?
        };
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

/// How often a price is made again because the user's data changed while it was being made.
const OWN_RETRIES: usize = 2;

/// The legs' daily candles by [`InstrumentId::key`], read once a round.
type Asked = HashMap<String, Result<Vec<Kline>, ProviderError>>;

impl Formula {
    /// The daily candles a price of `expression` is made from, and the newest of the user's own
    /// series among its legs. The two belong together: a price made from values older than the
    /// readings beside it would pass off an import as a move. The user's candles are therefore not
    /// kept from one formula of a round to the next.
    fn priced(
        &self,
        expression: &Expression,
        asked: &mut Asked,
    ) -> Result<(Vec<Vec<Kline>>, Vec<OwnReading>), ProviderError> {
        let mut own = self.readings(expression)?;
        let mut tries = 0;
        loop {
            let series = expression
                .legs()
                .iter()
                .map(|leg| {
                    let read = || self.leg(leg, Timeframe::DAY_1, Span::Latest(QUOTE_CANDLES));
                    if leg.source == DataSource::Custom {
                        read()
                    } else {
                        asked.entry(leg.key()).or_insert_with(read).clone()
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            let after = self.readings(expression)?;
            // A feed that never pauses is read as it is: what it brings is new.
            if after == own || tries == OWN_RETRIES {
                return Ok((series, after));
            }
            own = after;
            tries += 1;
        }
    }

    fn readings(&self, expression: &Expression) -> Result<Vec<OwnReading>, ProviderError> {
        let mut readings = Vec::new();
        for leg in expression.legs() {
            if leg.source != DataSource::Custom {
                continue;
            }
            if let Some(quote) = self.legs.own_quote(&leg.venue_symbol())? {
                readings.push(OwnReading {
                    series: leg.symbol.clone(),
                    known_ms: quote.timestamp_ms.unwrap_or_default(),
                    value: quote.price,
                });
            }
        }
        Ok(readings)
    }
}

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
        let mut asked = Asked::new();
        for request in requests {
            let id = request.symbol.as_str().to_owned();
            let Ok(expression) = expression(&request.symbol) else {
                outcome.rejected.insert(id);
                continue;
            };
            match self.priced(&expression, &mut asked) {
                Ok((series, own)) => {
                    let candles = formula::combine(&expression, &series, Timeframe::DAY_1);
                    if let Some((newest, before)) = candles.split_last() {
                        outcome.quotes.insert(
                            id,
                            SourceQuote {
                                price: newest.close,
                                previous_day_price: before.last().map(|candle| candle.close),
                                own,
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
