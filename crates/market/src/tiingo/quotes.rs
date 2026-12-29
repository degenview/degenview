//! Watchlist prices, read from the archive: the newest kept half hour's close, stamped with when it
//! was downloaded or quoted, and the close a day before it. A round never downloads: a pair with nothing kept, or whose download ended long ago,
//! is brought up to date by a job the round hands back (`Fetched::background`), which runs on
//! Tiingo's lane once the round is in, so the other sources' prices never wait on Tiingo. The
//! socket (`quote_stream`) keeps an open watchlist current in between. A pair with nothing kept
//! says why its last download failed, so the row shows it and the engine backs off; one Tiingo
//! answered with nothing at all is a market it does not know.

use super::Tiingo;
use super::history::{QUOTE_GAP, series};
use crate::error::ProviderError;
use crate::venue::quotes::{Background, Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::market::session::forex;
use std::collections::HashMap;

/// Quotes are read from disk: any number of pairs is one round.
const BATCH: usize = 100;

const DAY_MS: i64 = 86_400_000;

impl QuoteSource for Tiingo {
    fn batch_size(&self, _: Market) -> usize {
        BATCH
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let token = self.token()?;
        let history = &self.history;
        let mut quotes = HashMap::new();
        // Each pair is read on its own, so what is said of one holds whatever else was asked.
        let mut outcome = Outcome {
            complete: true,
            ..Outcome::default()
        };
        let mut due = Vec::new();
        for request in requests {
            let symbol = request.symbol.as_str();
            let series = series(symbol);
            if history.is_due(&series)? {
                due.push(symbol.to_owned());
            }
            let Some(newest) = history.stored(&series, 0, i64::MAX, 1)?.pop() else {
                if let Some(failure) = history.failure(&series)? {
                    outcome.failed.push((vec![symbol.to_owned()], failure));
                } else if history.coverage(&series)?.is_some() {
                    outcome.rejected.insert(symbol.to_owned());
                }
                continue;
            };
            // The price is as new as the download or the quote it came from, not as new as the
            // half hour it stands in.
            let downloaded_to = history.coverage(&series)?.map(|coverage| coverage.end_ms);
            let known_at = downloaded_to.max(self.ticks.priced_at(symbol)).unwrap_or(0);
            // A pair known past the weekend's close stands at the close, however early its last
            // half hour: some markets stop quoting before the others, and nothing after that
            // is missing. A last half hour from before Friday's session says nothing of it.
            let now = history.now_ms();
            let at = match forex::closed_since(now) {
                Some(close) if known_at >= close && newest.close_time > close - DAY_MS => close,
                _ => newest.close_time.min(known_at).min(now),
            };
            quotes.insert(
                symbol.to_owned(),
                SourceQuote {
                    price: newest.close,
                    previous_day_price: self.ticks.day_ago(symbol, at),
                    bid: None,
                    ask: None,
                    volume_24h: None,
                    volume_kind: None,
                    timestamp_ms: Some(at),
                    extended: None,
                    market_closed: false,
                    trade_time_unknown: false,
                    own: Vec::new(),
                },
            );
        }
        let background = history.claim(due).map(|claim| {
            let history = self.history.clone();
            Background::new(move || {
                for symbol in &claim.symbols {
                    // A failure is remembered with the attempt: the next round reports it.
                    let _ = history.bring_up_to_date(&token, &series(symbol), QUOTE_GAP);
                }
            })
        });
        outcome.absorb(Outcome::from_quotes(quotes));
        Ok(Fetched {
            outcome,
            background,
        })
    }
}
