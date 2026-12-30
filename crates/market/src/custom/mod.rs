//! The user's own series as a venue. It asks nobody: connectors put observations in the store, and
//! this reads them, as what was known by now. docs/custom-data.md.

use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::series::SeriesLibrary;
use super::venue::Venue;
use super::venue::candles::{CandleRequest, CandleSource, Candles, KeptCandles, Span};
use super::venue::info::{Caching, OlderPages, VenueInfo};
use super::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use super::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, SymbolSearch};
use crate::error::{ErrorKind, ProviderError};
use degenview_data_core::{
    CandleCache, CandleQuery, DataKind, Range, ReadError, SeriesRef, SymbolDefinition, latest_value,
};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use std::sync::Arc;

pub struct Custom {
    series: Arc<dyn SeriesLibrary>,
    clock: Arc<dyn Clock>,
    /// Candles read lately: a series that grows is not read again from its observations.
    read: CandleCache,
}

fn error(kind: ErrorKind) -> ProviderError {
    ProviderError::new(DataSource::Custom, kind)
}

fn read_failed(failure: ReadError, timeframe: Timeframe) -> ProviderError {
    error(match failure {
        ReadError::Timeframe => ErrorKind::Unsupported { timeframe },
        ReadError::Field => ErrorKind::UnknownSymbol,
        ReadError::Store(failure) => ErrorKind::Archive(failure.0),
    })
}

impl Custom {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            series: context.series.clone(),
            clock: context.clock.clone(),
            read: CandleCache::new(),
        }
    }

    /// The series and field `symbol` names.
    fn resolve(&self, symbol: &str) -> Result<(SymbolDefinition, SeriesRef), ProviderError> {
        let unknown = || error(ErrorKind::UnknownSymbol);
        let name = SeriesRef::parse(symbol).map_err(|_| unknown())?;
        let definition = self
            .series
            .definitions()
            .iter()
            .find(|definition| definition.code == name.code)
            .cloned()
            .ok_or_else(unknown)?;
        Ok((definition, name))
    }

    /// What can be known by now ends just after this: a value published for later is not shown
    /// early.
    fn now_ends_ms(&self) -> i64 {
        self.clock.now_ms().saturating_add(1)
    }

    /// The newest value of `symbol`; its time is when that was known.
    pub fn quote(&self, symbol: &str) -> Result<Option<SourceQuote>, ProviderError> {
        let (definition, name) = self.resolve(symbol)?;
        let store = self
            .series
            .observations()
            .map_err(|failure| error(ErrorKind::Archive(failure.0)))?;
        let latest = |until| {
            latest_value(
                store.as_ref(),
                &definition,
                name.field.as_ref(),
                Some(until),
            )
            .map_err(|failure| read_failed(failure, Timeframe::DAY_1))
        };
        let Some((known_ms, price)) = latest(self.now_ends_ms())? else {
            return Ok(None);
        };
        // The change of the day is from the last value of the days before.
        let day = definition
            .grid()
            .bucket_start_ms(Timeframe::DAY_1, known_ms);
        let previous = latest(day)?.map(|(_, value)| value);
        // A candle is stamped with its open, but its close is of a later moment: when it last
        // arrived while forming, and the end of its time after that. Alerts and freshness go by
        // it, so a candle updated in place moves and one closed long ago does not.
        let traded_ms = match definition.resolution {
            Some(length) if definition.kind == DataKind::Candles => {
                let newest = Range {
                    from_ms: None,
                    until_ms: Some(self.now_ends_ms()),
                    newest: Some(1),
                };
                let found = store
                    .read(&definition.code, newest)
                    .map_err(|failure| error(ErrorKind::Archive(failure.0)))?;
                let end_ms = definition.grid().next_bucket_start_ms(length, known_ms);
                found.last().map_or(known_ms, |candle| {
                    candle.ingested_ms.min(end_ms).max(known_ms)
                })
            }
            _ => known_ms,
        };
        Ok(Some(SourceQuote {
            price,
            previous_day_price: previous,
            timestamp_ms: Some(traded_ms),
            ..SourceQuote::default()
        }))
    }
}

impl CandleSource for Custom {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let (definition, name) = self.resolve(request.symbol.as_str())?;
        let timeframe = request.timeframe;
        let now = self.now_ends_ms();
        let (from_ms, until_ms) = match request.span {
            Span::Latest(_) => (None, now),
            Span::Between {
                start_ms, end_ms, ..
            } => {
                // The bar that opens last before the end is read whole.
                let grid = definition.grid();
                let last = grid.bucket_start_ms(timeframe, end_ms.saturating_sub(1));
                let until = grid.next_bucket_start_ms(timeframe, last).min(now);
                // A page of older history starts at the beginning of time, which for these series
                // can be before 1970.
                ((start_ms > 0).then_some(start_ms), until)
            }
        };
        let store = self
            .series
            .observations()
            .map_err(|failure| error(ErrorKind::Archive(failure.0)))?;
        let bars = self
            .read
            .candles(
                store.as_ref(),
                CandleQuery {
                    definition: &definition,
                    field: name.field.as_ref(),
                    timeframe,
                    until_ms: Some(until_ms),
                    from_ms,
                    count: request.span.count(),
                },
            )
            .map_err(|failure| read_failed(failure, timeframe))?;
        // An empty page of older history says where the series begins, which is not a failure.
        if bars.is_empty() && matches!(request.span, Span::Latest(count) if count > 0) {
            return Err(error(ErrorKind::NoData));
        }
        Ok(bars)
    }

    fn request_reach(&self) -> Option<usize> {
        Some(usize::MAX)
    }
}

impl KeptCandles for Custom {
    fn kept_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        // Everything is kept here: there is no one to ask and nothing to spend.
        self.fetch_candles(request)
    }
}

/// The names a series is listed under: itself, then its further fields.
fn listed(definition: &SymbolDefinition, fields_too: bool) -> impl Iterator<Item = String> {
    let code = definition.code.to_string();
    let fields: Vec<String> = match definition.kind {
        DataKind::Values => definition.fields.iter().skip(1),
        _ => definition.fields.iter().skip(definition.fields.len()),
    }
    .map(|field| format!("{code}.{field}"))
    .collect();
    let quote_fields = (definition.kind == DataKind::Quotes && fields_too)
        .then(|| ["BID", "ASK", "MID", "SPREAD"].map(|field| format!("{code}.{field}")));
    std::iter::once(code)
        .chain(fields)
        .chain(quote_fields.into_iter().flatten())
}

impl SymbolSearch for Custom {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        Ok(self.known_tickers(query))
    }

    fn known_tickers(&self, query: &str) -> Found {
        let needle = query.trim().to_ascii_uppercase();
        // `CODE.` asks for the fields of a series.
        let fields_too = needle.contains('.');
        let hits = self
            .series
            .definitions()
            .iter()
            .flat_map(|definition| {
                let name = definition.name.trim();
                let description = definition
                    .description
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim();
                let named = [name, description]
                    .iter()
                    .any(|text| text.to_ascii_uppercase().contains(&needle));
                // What the series is, beyond its code: its name, else its description.
                let said = if name.eq_ignore_ascii_case(definition.code.as_str()) {
                    description
                } else {
                    name
                };
                listed(definition, fields_too)
                    .filter(|symbol| named || symbol.contains(&needle))
                    .map(|symbol| {
                        let label = if said.is_empty() {
                            symbol.clone()
                        } else {
                            format!("{symbol}{NAME_SEPARATOR}{said}")
                        };
                        SearchResult::new(DataSource::Custom, label, symbol)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        Found::ranked(hits, needle, Cut::All)
    }
}

impl QuoteSource for Custom {
    fn batch_size(&self, _market: Market) -> usize {
        usize::MAX
    }

    fn fetch_quotes(
        &self,
        _market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let mut outcome = Outcome {
            complete: true,
            ..Outcome::default()
        };
        for request in requests {
            let symbol: &VenueSymbol = &request.symbol;
            match self.quote(symbol.as_str()) {
                Ok(Some(quote)) => {
                    outcome.quotes.insert(symbol.as_str().to_owned(), quote);
                }
                // A series with nothing in it yet is not one that does not exist.
                Ok(None) => {}
                Err(failure) if failure.kind == ErrorKind::UnknownSymbol => {
                    outcome.rejected.insert(symbol.as_str().to_owned());
                }
                Err(failure) => outcome
                    .failed
                    .push((vec![symbol.as_str().to_owned()], failure)),
            }
        }
        Ok(outcome.into())
    }
}

impl Venue for Custom {
    fn info(&self) -> &'static VenueInfo {
        static INFO: VenueInfo = VenueInfo {
            id: DataSource::Custom,
            // Reading is local, and a cached answer would hide what has just arrived.
            caching: Caching::Never,
            // The user's data may be rewritten at any time.
            older_pages: OlderPages::Refetch,
            pace: None,
        };
        &INFO
    }

    fn candles(&self) -> Candles<'_> {
        Candles::Ranged(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn kept(&self) -> Option<&dyn KeptCandles> {
        Some(self)
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}

#[cfg(test)]
mod tests;
