//! Hyperliquid's watchlist prices. `metaAndAssetCtxs` answers every perpetual of one dex as
//! `[meta, contexts]`, the contexts in the order of the meta's `universe`; `spotMetaAndAssetCtxs`
//! answers every spot pair, each context naming its `coin`. A context is the same object the
//! sockets push as `activeAssetCtx`.

use super::Hyperliquid;
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use degenview_market_core::{DataSource, Listing};
use serde_json::{Value, json as query};
use std::collections::{BTreeMap, HashMap};

/// One call answers every market of a dex, or all spot pairs.
const BATCH: usize = 2_000;

/// The dex a perpetual belongs to: `xyz` for `xyz:SP500`, none for a market of the main dex.
fn dex_of(id: &str) -> Option<&str> {
    id.split_once(':').map(|(dex, _)| dex)
}

impl QuoteSource for Hyperliquid {
    fn batch_size(&self, _: Market) -> usize {
        BATCH
    }

    /// One question per dex the perpetuals are in, one for the spot pairs. A question that fails
    /// fails only its markets, and a rate limit stops the rest.
    fn fetch_quotes(
        &self,
        market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let mut books: BTreeMap<Option<&str>, Vec<&str>> = BTreeMap::new();
        for request in requests {
            let id = request.symbol.as_str();
            let dex = match market {
                Market::Spot => None,
                Market::Perpetual => dex_of(id),
            };
            books.entry(dex).or_default().push(id);
        }
        let mut outcome = Outcome::default();
        let mut limited: Option<ProviderError> = None;
        for (dex, asked) in books {
            let answer = match &limited {
                Some(failure) => Err(failure.clone()),
                None => self.book(market, dex),
            };
            match answer {
                Ok(book) => {
                    for id in asked {
                        match book.get(id) {
                            Some(quote) => {
                                outcome
                                    .quotes
                                    .extend(quote.clone().map(|quote| (id.to_owned(), quote)));
                            }
                            // The answer is everything the venue lists there.
                            None => {
                                outcome.rejected.insert(id.to_owned());
                                outcome.complete = true;
                            }
                        }
                    }
                }
                Err(failure) => {
                    if failure.is_rate_limited() {
                        limited = Some(failure.clone());
                    }
                    outcome
                        .failed
                        .push((asked.iter().map(|id| (*id).to_owned()).collect(), failure));
                }
            }
        }
        Ok(outcome.into())
    }
}

impl Hyperliquid {
    /// The prices of every market of one answer.
    fn book(&self, market: Market, dex: Option<&str>) -> Result<Book, ProviderError> {
        let asked = match (market, dex) {
            (Market::Spot, _) => query!({"type": "spotMetaAndAssetCtxs"}),
            (Market::Perpetual, None) => query!({"type": "metaAndAssetCtxs"}),
            (Market::Perpetual, Some(dex)) => query!({"type": "metaAndAssetCtxs", "dex": dex}),
        };
        parse(market, &self.info(market, &asked, false)?)
    }
}

/// A market's price and its 24 hours: the mark price, the price a day ago (`prevDayPx`, a rolling
/// reference) and the notional traded in the day (`dayNtlVlm`, in dollars). `None` for a market
/// with no price.
pub(super) fn context_quote(context: &Value) -> Option<SourceQuote> {
    let price = number(context.get("markPx")).filter(|price| *price > 0.0)?;
    let volume = number(context.get("dayNtlVlm"));
    Some(SourceQuote {
        price,
        previous_day_price: number(context.get("prevDayPx")).filter(|price| *price > 0.0),
        bid: None,
        ask: None,
        volume_24h: volume,
        volume_kind: volume.map(|_| VolumeKind::QuoteCurrency),
        timestamp_ms: None,
        extended: None,
        market_closed: false,
        trade_time_unknown: false,
        own: Vec::new(),
    })
}

/// Every market an answer lists, with its price if it has one.
type Book = HashMap<String, Option<SourceQuote>>;

/// Perpetuals: `[{"universe":[{"name":"BTC",…}]},[{"markPx":"…",…}]]`, paired by position. Spot:
/// `[{"universe":[…],"tokens":[…]},[{"coin":"@107","markPx":"…",…}]]`. A list of nothing is not
/// an answer: it would call every market unknown.
fn parse(market: Market, body: &str) -> Result<Book, ProviderError> {
    let venue = Listing::new(DataSource::Hyperliquid, market);
    let unexpected = || ProviderError::malformed(venue, "unexpected price list");
    let answer = json(venue, body)?;
    let Some([meta, contexts]) = answer.as_array().map(Vec::as_slice) else {
        return Err(unexpected());
    };
    let contexts = contexts.as_array().ok_or_else(unexpected)?;
    let named =
        |name: &Value, context: &Value| Some((name.as_str()?.to_owned(), context_quote(context)));
    let book: Book = match market {
        Market::Spot => contexts
            .iter()
            .filter_map(|context| named(context.get("coin")?, context))
            .collect(),
        Market::Perpetual => meta
            .get("universe")
            .and_then(Value::as_array)
            .ok_or_else(unexpected)?
            .iter()
            .zip(contexts)
            .filter_map(|(listed, context)| named(listed.get("name")?, context))
            .collect(),
    };
    if book.is_empty() {
        return Err(unexpected());
    }
    Ok(book)
}
