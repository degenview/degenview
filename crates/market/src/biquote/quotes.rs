//! biquote's prices for a watchlist: `/latest` answers the mid price of every symbol asked for,
//! and says which markets are shut. The change column is measured from the previous day's close,
//! read from daily bars in the background (`Outcome::background`) once a day for each market.
//! biquote's own `dayDiffPercent` is not used: it was measured against a close two days back
//! (checked 2026-12-05).

use super::klines::{bars_url, parse_bars};
use super::{BASE_URL, Biquote, DAY_MS};
use crate::error::ProviderError;
use crate::ports::http::{Http, Request, Retry};
use crate::url::encode_component;
use crate::venue::quotes::{Background, Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number, symbols_of};
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Daily bars asked for a previous close: today's, the day before, and the two behind a Sunday
/// evening that Monday's takes in.
const BARS_FOR_PREVIOUS: usize = 4;

/// The UTC day a close was read for, and the close; `None` where there is no earlier day.
type Close = (i64, Option<f64>);

/// The previous close of each market, for the UTC day its price is from. A clone shares it: the
/// socket's ticks are measured from what the polls read.
#[derive(Clone, Default)]
pub(super) struct PreviousCloses {
    known: Arc<Mutex<HashMap<String, Close>>>,
    /// The markets whose close is being read, so rounds do not stack requests.
    pending: Arc<Mutex<HashSet<String>>>,
}

impl PreviousCloses {
    /// The close `symbol`'s change on `day` is measured from, if it has been read.
    pub(super) fn close(&self, symbol: &str, day: i64) -> Option<f64> {
        match lock(&self.known).get(symbol) {
            Some((of, close)) if *of == day => *close,
            _ => None,
        }
    }
}

/// The claim on the markets a background job reads, given back when the job is dropped, run or
/// not.
struct Claim {
    pending: Arc<Mutex<HashSet<String>>>,
    wanted: Vec<(String, i64)>,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut pending = lock(&self.pending);
        for (symbol, _) in &self.wanted {
            pending.remove(symbol);
        }
    }
}

impl QuoteSource for Biquote {
    fn batch_size(&self, _: Market) -> usize {
        50
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let query = requests
            .iter()
            .map(|request| format!("symbols={}", encode_component(request.symbol.as_str())))
            .collect::<Vec<_>>()
            .join("&");
        let url = format!("{BASE_URL}/latest?{query}");
        // The caller owns backoff: a refused round is not asked again.
        let request = Request::get(&url).retry(Retry::Never);
        let body = self.http.fetch(DataSource::Biquote, &request)?;
        let mut quotes = parse(&body, requests)?;

        let mut wanted = Vec::new();
        {
            let known = lock(&self.previous.known);
            let mut pending = lock(&self.previous.pending);
            for (symbol, quote) in &mut quotes {
                let Some(day) = quote.timestamp_ms.map(|at| at.div_euclid(DAY_MS)) else {
                    continue;
                };
                match known.get(symbol) {
                    Some((of, close)) if *of == day => quote.previous_day_price = *close,
                    _ => {
                        if pending.insert(symbol.clone()) {
                            wanted.push((symbol.clone(), day));
                        }
                    }
                }
            }
        }
        let background = (!wanted.is_empty()).then(|| {
            let claim = Claim {
                pending: Arc::clone(&self.previous.pending),
                wanted,
            };
            let known = Arc::clone(&self.previous.known);
            let http = Arc::clone(&self.http);
            Background::new(move || {
                for (symbol, day) in &claim.wanted {
                    if let Ok(close) = previous_close(http.as_ref(), symbol, *day) {
                        lock(&known).insert(symbol.clone(), (*day, close));
                    }
                }
            })
        });

        // `/latest` leaves out what it has no price for: it does not know the market, or has not
        // quoted it in a week.
        let mut outcome = Outcome::from_quotes(quotes);
        outcome.rejected = symbols_of(requests)
            .into_iter()
            .filter(|symbol| !outcome.quotes.contains_key(symbol))
            .collect();
        outcome.complete = true;
        Ok(Fetched {
            outcome,
            background,
        })
    }
}

/// `{"EURUSD":{"symbol":"EURUSD","mid":1.08,"timestamp":ISO,"marketState":"open"|"closed",…}}`.
/// A market is open only when it says so.
fn parse(
    body: &str,
    requests: &[QuoteRequest],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Biquote, body)?;
    let answered = value.as_object().ok_or_else(|| {
        ProviderError::malformed(DataSource::Biquote, "expected quotes by symbol")
    })?;
    Ok(requests
        .iter()
        .filter_map(|request| {
            let symbol = request.symbol.as_str();
            let quote = answered.get(symbol)?;
            let price = number(quote.get("mid")).filter(|price| *price > 0.0)?;
            Some((
                symbol.to_owned(),
                SourceQuote {
                    price,
                    timestamp_ms: quote
                        .get("timestamp")
                        .and_then(Value::as_str)
                        .and_then(parse_iso8601),
                    // A state that is not "open" (the hub also has "unknown") promises nothing.
                    market_closed: quote.get("marketState").and_then(Value::as_str) != Some("open"),
                    ..SourceQuote::default()
                },
            ))
        })
        .collect())
}

/// The close the day `day` (since 1970-01-01, UTC) is measured from.
fn previous_close(http: &dyn Http, symbol: &str, day: i64) -> Result<Option<f64>, ProviderError> {
    let url = bars_url(symbol, Timeframe::DAY_1, BARS_FOR_PREVIOUS, None);
    let body = http.fetch(DataSource::Biquote, &Request::get(&url))?;
    Ok(close_before(
        &parse_bars(&body, symbol, Timeframe::DAY_1)?,
        day,
    ))
}

/// The close of the newest daily bar before `day` among `bars`, oldest first.
pub(super) fn close_before(bars: &[Kline], day: i64) -> Option<f64> {
    bars.iter()
        .rev()
        .find(|bar| bar.open_time.div_euclid(DAY_MS) < day)
        .map(|bar| bar.close)
}
