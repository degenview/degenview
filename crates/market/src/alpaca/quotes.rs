//! Alpaca's prices for a watchlist. `/v2/stocks/snapshots` answers every symbol asked for in one
//! request, signed with the user's keys.
//!
//! The paid plan's snapshots are the consolidated tape in real time (`feed=sip`): its prices,
//! volume, closes and extended-hours trades are all in the first answer, and only Blue Ocean's
//! night is asked beside it. The rest of this is the free plan.
//!
//! While the regular session is shut a second round asks the consolidated tape 15 minutes late
//! (`feed=delayed_sip`, served on every plan) for the pre market, post market or night price and
//! the official closes it moves from. IEX holds almost no extended-hours trade and its daily close is its own:
//! both stand in only while the tape names no such price.
//! The exchanges stop from 20:00 to 21:00 New York, where only the overnight venues trade: a symbol
//! the tape has no trade of this night for is priced from Blue Ocean's bars (`feed=boats`).
//! Its answers are held for half a minute: the tape is late anyway, and the account's limit of
//! requests a minute is shared with the charts.

use super::klines::SIP_DELAY_MS;
use super::wire::{MARKET_STATUSES, bars_statuses};
use super::{Alpaca, BARS_URL};
use crate::error::{ErrorKind, ProviderError, Scope};
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use degenview_market_core::calendar::{iso8601, parse_iso8601};
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::feed::AlpacaFeed;
use degenview_market_core::market::option;
use degenview_market_core::market::quote::{
    ExtendedQuote, ExtendedSession, SourceQuote, VolumeKind,
};
use degenview_market_core::market::session;
use serde_json::Value;
use std::borrow::Borrow;
use std::collections::HashMap;

impl QuoteSource for Alpaca {
    fn batch_size(&self, _: Market) -> usize {
        200
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        // Contracts have an endpoint of their own: one named to the stocks' refuses the round.
        let (contracts, shares): (Vec<&QuoteRequest>, Vec<&QuoteRequest>) = requests
            .iter()
            .partition(|request| option::parse(request.symbol.as_str()).is_some());
        if shares.is_empty() {
            return Ok(Fetched::from_quotes(self.option_quotes(&contracts)?));
        }
        if contracts.is_empty() {
            return Ok(Fetched::from_quotes(self.share_quotes(&shares)?));
        }
        // Both: what one endpoint refuses does not cost the other's prices. A symbol it does not
        // know fails the call, so that the caller can tell which one it is.
        let mut outcome = Outcome::default();
        let answers = [
            (&contracts, self.option_quotes(&contracts)),
            (&shares, self.share_quotes(&shares)),
        ];
        for (asked, answer) in answers {
            match answer {
                Ok(quotes) => outcome.quotes.extend(quotes),
                Err(failure) if failure.kind.scope() == Scope::Symbol => return Err(failure),
                Err(failure) => {
                    let symbols = asked
                        .iter()
                        .map(|request| request.symbol.as_str().to_owned())
                        .collect();
                    outcome.absorb(Outcome::failing(symbols, failure));
                }
            }
        }
        Ok(outcome.into())
    }
}

impl Alpaca {
    fn share_quotes(
        &self,
        requests: &[&QuoteRequest],
    ) -> Result<HashMap<String, SourceQuote>, ProviderError> {
        let (auth, stamp) = self.signed_in()?;
        let symbols = requests
            .iter()
            .map(|request| request.symbol.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let get = |url: String, statuses| {
            // The caller owns backoff: a refused round is not asked again.
            self.http.fetch(
                DataSource::Alpaca,
                &Request::get(&url)
                    .headers(&auth.headers())
                    .retry(Retry::Never)
                    .statuses(statuses),
            )
        };
        let snapshots = |feed: &str| {
            get(
                format!("{BARS_URL}/snapshots?symbols={symbols}&feed={feed}"),
                if feed == "sip" {
                    bars_statuses(AlpacaFeed::Sip)
                } else {
                    MARKET_STATUSES
                },
            )
        };
        let paid = self.plan(&auth, stamp).is_paid();
        let live = if paid {
            snapshots("sip").inspect_err(|error| {
                if error.kind == ErrorKind::NotInPlan {
                    self.forget_plan();
                }
            })?
        } else {
            snapshots("iex")?
        };
        let mut quotes = parse(&live, requests)?;
        let now = self.clock.now_ms();
        if !session::is_trading(now) {
            // IEX's own latest trade, where it was made outside the session, stands in while the
            // tape names none (the quarter of an hour after the close, or a tape that cannot be
            // asked): without it that trade reads as the regular price.
            // A real-time tape stands in for itself, and is read on every round, except at night
            // where Blue Ocean is asked beside it, no more often than the delayed tape is.
            let (mut extended, hold) = if paid {
                let night = night_to_ask(&live, requests, now).is_some();
                (HashMap::new(), if night { EXTENDED_HOLD_MS } else { 0 })
            } else {
                (
                    parse_extended(&live, None, requests, now)?,
                    EXTENDED_HOLD_MS,
                )
            };
            extended.extend(self.extended_quotes(requests, now, hold, || {
                let tape = if paid {
                    live.clone()
                } else {
                    snapshots("delayed_sip")?
                };
                let Some(open) = night_to_ask(&tape, requests, now) else {
                    return Ok((tape, None));
                };
                // A night is at most 48 such bars, so one page holds a whole batch, and a price
                // is stamped within ten minutes of its trade.
                let url = format!(
                    "{BARS_URL}/bars?symbols={symbols}&timeframe=10Min&start={}&limit=10000&feed=boats",
                    iso8601(open)
                );
                // Whatever is wrong with Blue Ocean's answer, or the plan, the tape's stands.
                Ok((tape, get(url, bars_statuses(AlpacaFeed::Boats)).ok()))
            }));
            for (symbol, extended) in extended {
                if let Some(quote) = quotes.get_mut(&symbol) {
                    quote.extended = Some(extended);
                }
            }
        }
        Ok(quotes)
    }
}

/// How long an answer of the delayed tape is used before it is asked again.
const EXTENDED_HOLD_MS: i64 = 30_000;
/// How long a price outlasts the last answer while the tape cannot be asked.
const EXTENDED_KEPT_MS: i64 = 5 * 60_000;

/// What the delayed tape last said of one symbol, and when.
pub(super) struct HeldExtended {
    asked_ms: i64,
    /// The last time it answered: a refused or unreadable round does not move this.
    answered_ms: i64,
    /// `None` where it answered with no extended-hours trade, or never answered.
    quote: Option<ExtendedQuote>,
}

impl Alpaca {
    /// The extended-hours prices of the requested symbols. They are held per symbol, so rounds
    /// that name different symbols (a second page, a split batch) do not ask again for each
    /// other's; `ask` fetches this round's when any of them is not young. A refusal is not
    /// repeated before then, and says nothing about the prices: they stay as they were until
    /// [`EXTENDED_KEPT_MS`] passes without an answer.
    fn extended_quotes(
        &self,
        requests: &[&QuoteRequest],
        now_ms: i64,
        hold_ms: i64,
        ask: impl FnOnce() -> Result<(String, Option<String>), ProviderError>,
    ) -> HashMap<String, ExtendedQuote> {
        let mut held = lock(&self.extended);
        // Symbols nobody has asked for in a while, a session ago among them, are forgotten.
        held.retain(|_, held| (0..EXTENDED_KEPT_MS).contains(&(now_ms - held.asked_ms)));
        let symbols = || requests.iter().map(|request| request.symbol.as_str());
        let young = symbols().all(|symbol| {
            held.get(symbol)
                .is_some_and(|held| now_ms - held.asked_ms < hold_ms)
        });
        if !young {
            let answer = ask().and_then(|(tape, night)| {
                parse_extended(&tape, night.as_deref(), requests, now_ms)
            });
            for symbol in symbols() {
                let held = held.entry(symbol.to_owned()).or_insert(HeldExtended {
                    asked_ms: now_ms,
                    answered_ms: now_ms,
                    quote: None,
                });
                held.asked_ms = now_ms;
                match &answer {
                    Ok(quotes) => {
                        held.answered_ms = now_ms;
                        // An answer never takes a price back to an older trade, or to none while
                        // it still holds: a round that missed Blue Ocean reads the tape, which
                        // may be at the post market or have no trade outside the session.
                        let kept = held.quote.filter(|kept| kept.holds_at(now_ms));
                        held.quote = [kept, quotes.get(symbol).copied()]
                            .into_iter()
                            .flatten()
                            .max_by_key(|quote| quote.timestamp_ms);
                    }
                    Err(_) if now_ms - held.answered_ms >= EXTENDED_KEPT_MS => held.quote = None,
                    Err(_) => {}
                }
            }
        }
        symbols()
            .filter_map(|symbol| Some((symbol.to_owned(), held.get(symbol)?.quote?)))
            .collect()
    }
}

/// When the night to ask Blue Ocean about began: it is night at `now_ms`, its first bars are old
/// enough for every plan to be asked for, and the tape has no trade of it for some symbol.
fn night_to_ask<R: Borrow<QuoteRequest>>(tape: &str, requests: &[R], now_ms: i64) -> Option<i64> {
    if session::extended_session(now_ms) != Some(ExtendedSession::Overnight) {
        return None;
    }
    let open = session::night_open_ms(session::trade_date(now_ms));
    if open > now_ms - SIP_DELAY_MS {
        return None;
    }
    let value: Value = serde_json::from_str(tape).ok()?;
    requests
        .iter()
        .any(|request| !traded_since(value.get(request.borrow().symbol.as_str()), open))
        .then_some(open)
}

/// Whether a snapshot's latest trade was made after `open_ms`.
fn traded_since(snapshot: Option<&Value>, open_ms: i64) -> bool {
    let trade = snapshot.and_then(|snapshot| time(snapshot.pointer("/latestTrade")));
    trade.is_some_and(|trade| trade > open_ms)
}

/// The extended-hours price of each symbol: the latest trade of its consolidated snapshot, or,
/// where that is from before this night, the close of Blue Ocean's newest bar of it.
fn parse_extended<R: Borrow<QuoteRequest>>(
    tape: &str,
    night: Option<&str>,
    requests: &[R],
    now_ms: i64,
) -> Result<HashMap<String, ExtendedQuote>, ProviderError> {
    let value = json(DataSource::Alpaca, tape)?;
    // Unreadable, it is left out like a refusal.
    let night = night.and_then(|night| serde_json::from_str::<Value>(night).ok());
    let open = session::night_open_ms(session::trade_date(now_ms));
    let mut extended = HashMap::new();
    for request in requests {
        let symbol = request.borrow().symbol.as_str();
        let Some(snapshot) = value.get(symbol) else {
            continue;
        };
        let overnight = night
            .as_ref()
            .filter(|_| !traded_since(Some(snapshot), open))
            .and_then(|night| newest_bar(night, symbol))
            // A bar is stamped where it opens, and 20:00 itself is still the post market's.
            .map(|(opened, close)| (opened.max(open + 1), close));
        let trade = overnight.or_else(|| {
            let trade = snapshot.pointer("/latestTrade")?;
            Some((time(Some(trade))?, number(trade.get("p"))?))
        });
        if let Some(quote) = trade.and_then(|trade| extended_quote(snapshot, trade, now_ms)) {
            extended.insert(symbol.to_owned(), quote);
        }
    }
    Ok(extended)
}

/// The opening time and close of the newest bar a multi-symbol bars answer holds of `symbol`.
fn newest_bar(answer: &Value, symbol: &str) -> Option<(i64, f64)> {
    answer
        .get("bars")?
        .get(symbol)?
        .as_array()?
        .iter()
        .filter_map(|bar| Some((time(Some(bar))?, number(bar.get("c"))?)))
        .max_by_key(|(opened, _)| *opened)
}

/// A trade at `timestamp_ms` as an extended-hours price, while it holds at `now_ms`. A post-market
/// price moves from its own day's bar; a night or pre-market one from the newest bar before the day
/// it leads into, whether or not the tape has begun that day's bar.
fn extended_quote(
    snapshot: &Value,
    (timestamp_ms, price): (i64, f64),
    now_ms: i64,
) -> Option<ExtendedQuote> {
    let price = Some(price).filter(|price| *price > 0.0)?;
    let session = session::extended_session(timestamp_ms)?;
    let date = session::trade_date(timestamp_ms);
    // Newest first; a daily bar is stamped at New York midnight.
    let bars: Vec<(i64, f64)> = ["/dailyBar", "/prevDailyBar"]
        .into_iter()
        .filter_map(|name| {
            let bar = snapshot.pointer(name)?;
            Some((session::local_day(time(Some(bar))?), number(bar.get("c"))?))
        })
        .collect();
    let regular = bars.iter().position(|&(day, _)| match session {
        ExtendedSession::Post => day == date,
        ExtendedSession::Pre | ExtendedSession::Overnight => day < date,
    })?;
    let (regular_day, regular_close) = *bars.get(regular).filter(|(_, close)| *close > 0.0)?;
    let quote = ExtendedQuote {
        session,
        price,
        timestamp_ms,
        regular_close,
        previous_close: bars.get(regular + 1).map(|(_, close)| *close),
        regular_close_ms: session::close_ms(regular_day),
    };
    quote.holds_at(now_ms).then_some(quote)
}

/// `/v2/stocks/snapshots`: the latest trade, and the close of the session before its day as the
/// day-change reference. The daily bar stands in while a symbol has no trade yet.
fn parse<R: Borrow<QuoteRequest>>(
    body: &str,
    requests: &[R],
) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Alpaca, body)?;
    let snapshots = value.as_object().ok_or_else(|| {
        ProviderError::malformed(DataSource::Alpaca, "expected a snapshot object")
    })?;
    let mut quotes = HashMap::new();
    for request in requests {
        let request = request.borrow();
        let Some(snapshot) = snapshots.get(request.symbol.as_str()) else {
            continue;
        };
        let trade_ms = time(snapshot.pointer("/latestTrade"));
        let Some((price, priced_ms)) = number(snapshot.pointer("/latestTrade/p"))
            .map(|price| (price, trade_ms))
            .or_else(|| {
                let bar = snapshot.pointer("/dailyBar");
                number(snapshot.pointer("/dailyBar/c")).map(|price| (price, time(bar)))
            })
            .filter(|(price, _)| *price > 0.0)
        else {
            continue;
        };
        let volume = number(snapshot.pointer("/dailyBar/v"));
        quotes.insert(
            request.symbol.as_str().to_owned(),
            SourceQuote {
                price,
                previous_day_price: priced_ms.and_then(|ms| close_before(snapshot, ms)),
                bid: None,
                ask: None,
                volume_24h: volume,
                volume_kind: volume.map(|_| VolumeKind::Shares),
                timestamp_ms: trade_ms,
                extended: None,
                market_closed: false,
                trade_time_unknown: false,
                own: Vec::new(),
            },
        );
    }
    Ok(quotes)
}

/// The `t` of a snapshot's trade or bar.
fn time(entry: Option<&Value>) -> Option<i64> {
    entry?.get("t")?.as_str().and_then(parse_iso8601)
}

/// The close of the newest session before the New York day of `price_ms`. A snapshot's
/// `dailyBar` is the newest session that has one, which is not today's before the open: which of
/// the two bars precedes the price is told by their days, not by their names.
pub(super) fn close_before(snapshot: &Value, price_ms: i64) -> Option<f64> {
    let day = session::local_day(price_ms);
    let bar = ["/dailyBar", "/prevDailyBar"]
        .into_iter()
        .filter_map(|name| snapshot.pointer(name))
        .find(|bar| time(Some(bar)).is_some_and(|ms| session::local_day(ms) < day))?;
    number(bar.get("c"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpaca::tests::basic;
    use crate::error::Scope;
    use crate::ports::fakes::{Rig, Sent};
    use crate::ports::http::Error;
    use crate::venue::quotes::Outcome;

    #[test]
    fn prefers_the_latest_trade_and_falls_back_to_the_daily_bar() {
        let body = r#"{
            "AAPL":{"latestTrade":{"p":190.5,"t":"2024-01-16T15:00:00Z"},"dailyBar":{"c":190,"v":1000,"t":"2024-01-16T05:00:00Z"},"prevDailyBar":{"c":188,"t":"2024-01-12T05:00:00Z"}},
            "TSLA":{"dailyBar":{"c":200,"v":5}},
            "ZERO":{"latestTrade":{"p":0}}
        }"#;
        let quotes = parse(
            body,
            &[
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "aapl"),
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "TSLA"),
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "ZERO"),
                QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "MISSING"),
            ],
        )
        .unwrap();
        assert_eq!(quotes.len(), 2);
        let aapl = &quotes["AAPL"];
        assert_eq!((aapl.price, aapl.previous_day_price), (190.5, Some(188.0)));
        assert_eq!(aapl.volume_kind, Some(VolumeKind::Shares));
        assert_eq!(aapl.timestamp_ms, Some(1_705_417_200_000));
        assert_eq!(quotes["TSLA"].price, 200.0);
        assert_eq!(quotes["TSLA"].previous_day_price, None);
    }

    /// The daily bars of Friday 27 and Wednesday 25 November 2026 (Thursday is a holiday), as
    /// New York midnight, which Alpaca writes in UTC; RFC 3339 allows the offset form too.
    const UTC_DAYS: [&str; 2] = ["2026-11-27T05:00:00Z", "2026-11-25T05:00:00Z"];
    const OFFSET_DAYS: [&str; 2] = ["2026-11-27T00:00:00-05:00", "2026-11-25T00:00:00-05:00"];

    /// The day-change reference of one symbol with those daily bars and a trade at `at`.
    fn reference(at: &str, [daily, previous]: [&str; 2]) -> Option<f64> {
        let body = format!(
            r#"{{"AAPL":{{"latestTrade":{{"p":358,"t":"{at}"}},
                "dailyBar":{{"c":358.68,"t":"{daily}"}},
                "prevDailyBar":{{"c":355.58,"t":"{previous}"}}}}}}"#
        );
        let request = QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "AAPL");
        parse(&body, &[request]).unwrap()["AAPL"].previous_day_price
    }

    #[test]
    fn before_the_open_the_change_is_from_the_daily_bar() {
        // Monday 08:09 New York: the daily bar is still Friday's.
        for days in [UTC_DAYS, OFFSET_DAYS] {
            assert_eq!(
                reference("2026-11-30T13:09:44.123456789Z", days),
                Some(358.68)
            );
        }
    }

    #[test]
    fn in_and_after_the_daily_bars_session_the_change_is_from_the_one_before() {
        // Friday in the session, and Friday 19:59 New York, which is Saturday in UTC.
        for days in [UTC_DAYS, OFFSET_DAYS] {
            for at in [
                "2026-11-27T17:00:00Z",
                "2026-11-27T12:00:00-05:00",
                "2026-11-28T00:59:00Z",
                "2026-11-27T19:59:00-05:00",
            ] {
                assert_eq!(reference(at, days), Some(355.58), "{at} {days:?}");
            }
        }
    }

    #[test]
    fn a_symbol_with_no_trade_is_priced_and_compared_by_its_daily_bars() {
        let body = r#"{"AAPL":{"dailyBar":{"c":358.68,"t":"2026-11-27T05:00:00Z"},
            "prevDailyBar":{"c":355.58,"t":"2026-11-25T05:00:00Z"}}}"#;
        let request = QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "AAPL");
        let quotes = parse(body, &[request]).unwrap();
        assert_eq!(quotes["AAPL"].price, 358.68);
        assert_eq!(quotes["AAPL"].previous_day_price, Some(355.58));
        assert_eq!(quotes["AAPL"].timestamp_ms, None);
    }

    const SNAPSHOTS: &str = r#"{"AAPL":{"latestTrade":{"p":190.5,"t":"2024-01-15T15:00:00Z"},"dailyBar":{"c":190,"v":1000},"prevDailyBar":{"c":188}}}"#;

    fn fetch(rig: &Rig) -> Result<Outcome, ProviderError> {
        basic(rig)
            .fetch_quotes(
                Market::Spot,
                &[
                    QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "aapl"),
                    QuoteRequest::plain(degenview_market_core::DataSource::Alpaca, "TSLA"),
                ],
            )
            .map(|fetched| fetched.outcome)
    }

    #[test]
    fn a_round_is_one_signed_request_for_every_symbol_that_is_never_asked_again() {
        let rig = Rig::new();
        rig.credentials.save_alpaca("key-id", "secret");
        rig.http.on("/v2/stocks/snapshots", SNAPSHOTS);
        // 11:00 New York, in the session.
        rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
        let outcome = fetch(&rig).expect("priced");
        assert_eq!(outcome.quotes["AAPL"].price, 190.5);
        assert_eq!(
            rig.http.sent(),
            [Sent {
                url: "https://data.alpaca.markets/v2/stocks/snapshots?symbols=AAPL,TSLA&feed=iex"
                    .to_owned(),
                headers: vec![
                    ("APCA-API-KEY-ID".to_owned(), "key-id".to_owned()),
                    ("APCA-API-SECRET-KEY".to_owned(), "secret".to_owned()),
                ],
                retry: Retry::Never,
                max_body_bytes: None,
                pace: None,
                body: None,
            }]
        );
        assert_eq!(rig.credentials.alpaca_lookups(), 1);
    }

    #[test]
    fn without_keys_nothing_is_asked() {
        let rig = Rig::new();
        assert_eq!(fetch(&rig).unwrap_err().kind, ErrorKind::MissingKey);
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn a_400_names_an_unknown_symbol_and_the_keys_and_a_limit_are_the_sources() {
        let kind = |status: u16| {
            let rig = Rig::new();
            rig.credentials.save_alpaca("key-id", "secret");
            rig.http.fail("/v2/stocks/snapshots", Error::Status(status));
            fetch(&rig).unwrap_err().kind
        };
        assert_eq!(kind(400).scope(), Scope::Symbol);
        assert_eq!(kind(401), ErrorKind::Unauthorized);
        assert_eq!(kind(403), ErrorKind::Unauthorized);
        assert_eq!(kind(429), ErrorKind::RateLimited);
        assert_eq!(kind(404).scope(), Scope::Source);
    }
}

#[cfg(test)]
mod extended_tests {
    use super::*;
    use crate::alpaca::tests::basic;
    use crate::ports::clock::Clock;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;

    /// `/snapshots?feed=delayed_sip` of AAPL, taken 05:38 New York on 1 December 2026, cut to what
    /// is read. TradingView showed 354.00 (-1.27%) and a pre-market 352.47 then.
    const PRE: &str = r#"{"AAPL":{"latestTrade":{"p":352.455,"t":"2026-12-01T10:21:31.671971509Z"},
        "dailyBar":{"c":354,"t":"2026-11-30T05:00:00Z"},
        "prevDailyBar":{"c":358.54,"t":"2026-11-27T05:00:00Z"}}}"#;

    fn aapl() -> Vec<QuoteRequest> {
        vec![QuoteRequest::plain(DataSource::Alpaca, "AAPL")]
    }

    /// The answer to a snapshot of `trade`, read `now`.
    fn extended(trade: &str, daily: &str, previous: &str, now: &str) -> Option<ExtendedQuote> {
        let body = format!(
            r#"{{"AAPL":{{"latestTrade":{{"p":10,"t":"{trade}"}},
                "dailyBar":{{"c":9,"t":"{daily}"}},
                "prevDailyBar":{{"c":8,"t":"{previous}"}}}}}}"#
        );
        parse_extended(&body, None, &aapl(), parse_iso8601(now).unwrap())
            .unwrap()
            .remove("AAPL")
    }

    #[test]
    fn a_pre_market_trade_moves_from_the_last_regular_close() {
        let now = parse_iso8601("2026-12-01T10:38:00Z").unwrap();
        let quote = parse_extended(PRE, None, &aapl(), now).unwrap()["AAPL"];
        assert_eq!(quote.session, ExtendedSession::Pre);
        assert_eq!((quote.price, quote.regular_close), (352.455, 354.0));
        assert_eq!(quote.previous_close, Some(358.54));
        // Monday's close, 16:00 New York.
        assert_eq!(
            Some(quote.regular_close_ms),
            parse_iso8601("2026-11-30T21:00:00Z")
        );
        let (change, percent) = quote.change();
        assert!((change + 1.545).abs() < 1e-9 && (percent + 0.4364).abs() < 1e-3);
    }

    #[test]
    fn a_post_market_trade_moves_from_its_own_days_close() {
        // 17:00 New York on the 30th.
        let quote = extended(
            "2026-11-30T22:00:00Z",
            "2026-11-30T05:00:00Z",
            "2026-11-27T05:00:00Z",
            "2026-11-30T22:15:00Z",
        )
        .unwrap();
        assert_eq!(quote.session, ExtendedSession::Post);
        assert_eq!(
            (quote.regular_close, quote.previous_close),
            (9.0, Some(8.0))
        );
    }

    #[test]
    fn a_night_trade_moves_from_the_close_before_the_day_it_leads_into() {
        // 22:00 New York on Monday the 30th, then 02:00 on Tuesday, before the tape has a bar of
        // the 1st and after.
        let monday = ["2026-11-30T05:00:00Z", "2026-11-27T05:00:00Z"];
        let rolled = ["2026-12-01T05:00:00Z", "2026-11-30T05:00:00Z"];
        for trade in ["2026-12-01T03:00:00Z", "2026-12-01T07:00:00Z"] {
            for (days, closes) in [(monday, (9.0, Some(8.0))), (rolled, (8.0, None))] {
                let quote = extended(trade, days[0], days[1], "2026-12-01T07:15:00Z").unwrap();
                assert_eq!(quote.session, ExtendedSession::Overnight);
                assert_eq!((quote.regular_close, quote.previous_close), closes);
                assert_eq!(
                    Some(quote.regular_close_ms),
                    parse_iso8601("2026-11-30T21:00:00Z")
                );
            }
        }
        // Sunday night leads into Monday and moves from Friday.
        let quote = extended(
            "2026-12-07T02:30:00Z",
            "2026-12-04T05:00:00Z",
            "2026-12-03T05:00:00Z",
            "2026-12-07T02:45:00Z",
        )
        .unwrap();
        assert_eq!(quote.session, ExtendedSession::Overnight);
        assert_eq!(quote.regular_close, 9.0);
    }

    #[test]
    fn a_post_market_price_outlasts_the_start_of_the_next_days_bar() {
        // 19:59 New York on the 30th, read at 20:14.
        let quote = extended(
            "2026-12-01T00:59:00Z",
            "2026-12-01T05:00:00Z",
            "2026-11-30T05:00:00Z",
            "2026-12-01T01:14:00Z",
        )
        .unwrap();
        assert_eq!(quote.session, ExtendedSession::Post);
        assert_eq!(quote.regular_close, 8.0);
    }

    #[test]
    fn a_trade_of_the_session_or_from_before_the_last_open_is_no_extended_price() {
        let days = ["2026-11-30T05:00:00Z", "2026-11-27T05:00:00Z"];
        let evening = "2026-11-30T23:00:00Z";
        // 11:00 New York, in the session.
        assert_eq!(
            extended("2026-11-30T16:00:00Z", days[0], days[1], evening),
            None
        );
        // A pre-market trade of a day whose session has opened since.
        assert_eq!(
            extended("2026-11-30T10:00:00Z", days[0], days[1], evening),
            None
        );
        // A post-market trade of the Friday before, a session ago.
        assert_eq!(
            extended("2026-11-27T20:00:00Z", days[0], days[1], evening),
            None
        );
        // A post-market trade whose own session has no bar yet.
        assert_eq!(
            extended(
                "2026-12-01T22:00:00Z",
                days[0],
                days[1],
                "2026-12-01T22:15:00Z"
            ),
            None
        );
    }

    fn fetch_at(rig: &Rig) -> (HashMap<String, SourceQuote>, Vec<String>) {
        rig.credentials.save_alpaca("key-id", "secret");
        rig.http.on(
            "feed=iex",
            r#"{"AAPL":{"latestTrade":{"p":352.57,"t":"2026-11-30T20:59:59Z"}}}"#,
        );
        rig.http.on("feed=delayed_sip", PRE);
        let outcome = basic(rig)
            .fetch_quotes(Market::Spot, &aapl())
            .expect("quotes")
            .outcome;
        (outcome.quotes, rig.http.urls())
    }

    #[test]
    fn the_delayed_tape_is_asked_once_in_half_a_minute() {
        let rig = Rig::new();
        rig.credentials.save_alpaca("key-id", "secret");
        // Each recorded reply is given once.
        for _ in 0..7 {
            rig.http
                .on("feed=iex", r#"{"AAPL":{"latestTrade":{"p":352.57}}}"#);
        }
        for _ in 0..2 {
            rig.http.on("feed=delayed_sip", PRE);
        }
        let alpaca = basic(&rig);
        let round = || {
            let fetched = alpaca.fetch_quotes(Market::Spot, &aapl()).expect("quotes");
            assert!(fetched.outcome.quotes["AAPL"].extended.is_some());
            rig.clock.advance(std::time::Duration::from_secs(5));
        };
        let delayed = || {
            let asked = rig.http.urls();
            asked
                .iter()
                .filter(|url| url.ends_with("feed=delayed_sip"))
                .count()
        };
        for _ in 0..6 {
            round();
        }
        assert_eq!(delayed(), 1);
        round();
        assert_eq!(delayed(), 2);
    }

    const IEX: &str = r#"{"AAPL":{"latestTrade":{"p":352.57}},"TSLA":{"latestTrade":{"p":413}}}"#;

    fn delayed_asks(rig: &Rig) -> usize {
        let asked = rig.http.urls();
        asked
            .iter()
            .filter(|url| url.ends_with("feed=delayed_sip"))
            .count()
    }

    #[test]
    fn a_refused_round_keeps_the_price_for_a_while_and_is_not_repeated_at_once() {
        let rig = Rig::new();
        rig.credentials.save_alpaca("key-id", "secret");
        for _ in 0..80 {
            rig.http.on("feed=iex", IEX);
        }
        // One answer; every later request for the tape fails.
        rig.http.on("feed=delayed_sip", PRE);
        let alpaca = basic(&rig);
        let round = || {
            let fetched = alpaca.fetch_quotes(Market::Spot, &aapl()).expect("quotes");
            rig.clock.advance(std::time::Duration::from_secs(5));
            fetched.outcome.quotes["AAPL"]
                .extended
                .map(|quote| quote.price)
        };
        // Five minutes of rounds, one every five seconds.
        for number in 0..60 {
            assert_eq!(round(), Some(352.455), "round {number}");
        }
        assert_eq!(
            delayed_asks(&rig),
            10,
            "once in half a minute, refused or not"
        );
        assert_eq!(round(), None, "too long without an answer");
    }

    #[test]
    fn two_pages_of_symbols_do_not_ask_again_for_each_other() {
        let rig = Rig::new();
        rig.credentials.save_alpaca("key-id", "secret");
        for _ in 0..6 {
            rig.http.on("feed=iex", IEX);
        }
        for _ in 0..2 {
            rig.http.on("feed=delayed_sip", PRE);
        }
        let alpaca = basic(&rig);
        let tesla = vec![QuoteRequest::plain(DataSource::Alpaca, "TSLA")];
        for _ in 0..3 {
            let first = alpaca.fetch_quotes(Market::Spot, &aapl()).expect("quotes");
            alpaca.fetch_quotes(Market::Spot, &tesla).expect("quotes");
            assert!(first.outcome.quotes["AAPL"].extended.is_some());
            rig.clock.advance(std::time::Duration::from_secs(5));
        }
        assert_eq!(delayed_asks(&rig), 2, "one for each page");
    }

    /// 20:30 New York on Monday 16 November 2026: the exchanges are paused and the tape's last
    /// trade is the post market's.
    #[test]
    fn the_first_hour_of_the_night_is_priced_from_blue_ocean() {
        const TAPE: &str = r#"{"AAPL":{"latestTrade":{"p":352.9,"t":"2026-11-17T00:59:00Z"},
            "dailyBar":{"c":354,"t":"2026-11-16T05:00:00Z"},
            "prevDailyBar":{"c":358.54,"t":"2026-11-13T05:00:00Z"}}}"#;
        const NIGHT: &str =
            r#"{"bars":{"AAPL":[{"c":351.5,"t":"2026-11-17T01:00:00Z"}]},"next_page_token":null}"#;
        let priced = |night: Option<Error>| {
            let rig = Rig::new();
            rig.clock
                .advance(std::time::Duration::from_secs(13 * 3_600 + 1_800));
            rig.credentials.save_alpaca("key-id", "secret");
            rig.http.on("feed=iex", IEX);
            rig.http.on("feed=delayed_sip", TAPE);
            match night {
                Some(error) => rig.http.fail("feed=boats", error),
                None => rig.http.on("feed=boats", NIGHT),
            };
            let alpaca = basic(&rig);
            let fetched = alpaca.fetch_quotes(Market::Spot, &aapl()).expect("quotes");
            let asked = rig.http.urls();
            assert!(
                asked.iter().any(|url| url
                    .contains("/bars?symbols=AAPL&timeframe=10Min&start=2026-11-17T01:00:00.000Z")),
                "{asked:?}"
            );
            fetched.outcome.quotes["AAPL"].extended.unwrap()
        };
        let quote = priced(None);
        assert_eq!(quote.session, ExtendedSession::Overnight);
        assert_eq!((quote.price, quote.regular_close), (351.5, 354.0));
        // A plan refused that feed, or a feed that fails, keeps what the tape says.
        for status in [403, 422, 500] {
            let quote = priced(Some(Error::Status(status)));
            assert_eq!(
                (quote.session, quote.price),
                (ExtendedSession::Post, 352.9),
                "{status}"
            );
        }
        // Once priced, a round without Blue Ocean does not fall back to the post market.
        let rig = Rig::new();
        rig.clock
            .advance(std::time::Duration::from_secs(13 * 3_600 + 1_800));
        rig.credentials.save_alpaca("key-id", "secret");
        for _ in 0..2 {
            rig.http.on("feed=iex", IEX);
            rig.http.on("feed=delayed_sip", TAPE);
        }
        rig.http.on("feed=boats", NIGHT);
        let alpaca = basic(&rig);
        for _ in 0..2 {
            let fetched = alpaca.fetch_quotes(Market::Spot, &aapl()).expect("quotes");
            assert_eq!(
                fetched.outcome.quotes["AAPL"].extended.unwrap().price,
                351.5
            );
            rig.clock.advance(std::time::Duration::from_secs(31));
        }
    }

    /// A thinly traded stock at 20:30 New York: the tape's last trade is inside the session, so
    /// Blue Ocean is its only price outside it.
    #[test]
    fn a_night_price_outlasts_a_round_that_has_none() {
        const TAPE: &str = r#"{"AAPL":{"latestTrade":{"p":354,"t":"2026-11-16T20:59:30Z"},
            "dailyBar":{"c":354,"t":"2026-11-16T05:00:00Z"}}}"#;
        const NIGHT: &str =
            r#"{"bars":{"AAPL":[{"c":351.5,"t":"2026-11-17T01:10:00Z"}]},"next_page_token":null}"#;
        let rig = Rig::new();
        rig.clock
            .advance(std::time::Duration::from_secs(13 * 3_600 + 1_800));
        rig.credentials.save_alpaca("key-id", "secret");
        for _ in 0..2 {
            rig.http.on("feed=iex", IEX);
            rig.http.on("feed=delayed_sip", TAPE);
        }
        rig.http.on("feed=boats", NIGHT);
        let alpaca = basic(&rig);
        for round in 0..2 {
            let fetched = alpaca.fetch_quotes(Market::Spot, &aapl()).expect("quotes");
            let quote = fetched.outcome.quotes["AAPL"].extended;
            assert_eq!(quote.map(|quote| quote.price), Some(351.5), "round {round}");
            rig.clock.advance(std::time::Duration::from_secs(31));
        }
    }

    /// 16:05 New York: the delayed tape has not reached the close, IEX has traded past it.
    #[test]
    fn an_iex_trade_past_the_close_is_the_extended_price_until_the_tape_has_one() {
        const IEX_POST: &str = r#"{"AAPL":{"latestTrade":{"p":352,"t":"2026-11-16T21:01:00Z"},
            "dailyBar":{"c":354,"t":"2026-11-16T05:00:00Z"},
            "prevDailyBar":{"c":358,"t":"2026-11-13T05:00:00Z"}}}"#;
        const BEHIND: &str = r#"{"AAPL":{"latestTrade":{"p":353.9,"t":"2026-11-16T20:50:00Z"},
            "dailyBar":{"c":353.9,"t":"2026-11-16T05:00:00Z"}}}"#;
        const AHEAD: &str = r#"{"AAPL":{"latestTrade":{"p":351,"t":"2026-11-16T21:03:00Z"},
            "dailyBar":{"c":354.1,"t":"2026-11-16T05:00:00Z"}}}"#;
        let priced = |tape: Option<&str>| {
            let rig = Rig::new();
            rig.clock
                .advance(std::time::Duration::from_secs(9 * 3_600 + 300));
            rig.credentials.save_alpaca("key-id", "secret");
            rig.http.on("feed=iex", IEX_POST);
            if let Some(tape) = tape {
                rig.http.on("feed=delayed_sip", tape);
            }
            let fetched = basic(&rig)
                .fetch_quotes(Market::Spot, &aapl())
                .expect("quotes");
            fetched.outcome.quotes["AAPL"].extended.expect("extended")
        };
        // A tape behind the close, and one that does not answer.
        for tape in [Some(BEHIND), None] {
            let quote = priced(tape);
            assert_eq!(quote.session, ExtendedSession::Post);
            assert_eq!((quote.price, quote.regular_close), (352.0, 354.0));
            assert_eq!(quote.previous_close, Some(358.0));
        }
        let quote = priced(Some(AHEAD));
        assert_eq!((quote.price, quote.regular_close), (351.0, 354.1));
    }

    #[test]
    fn a_paid_account_asks_blue_ocean_no_more_often_than_a_free_one() {
        const TAPE: &str = r#"{"AAPL":{"latestTrade":{"p":354,"t":"2026-11-16T20:59:30Z"},
            "dailyBar":{"c":354,"t":"2026-11-16T05:00:00Z"}}}"#;
        let rig = Rig::new();
        rig.clock
            .advance(std::time::Duration::from_secs(13 * 3_600 + 1_800));
        rig.credentials.save_alpaca("key-id", "secret");
        rig.http.on("feed=sip", TAPE).on("feed=sip", TAPE);
        rig.http.fail("feed=boats", Error::Status(403));
        let alpaca = Alpaca::new(&rig.context());
        alpaca.assume_plan(degenview_market_core::market::feed::AlpacaPlan::AlgoTraderPlus);
        for _ in 0..2 {
            alpaca.fetch_quotes(Market::Spot, &aapl()).expect("quotes");
            rig.clock.advance(std::time::Duration::from_secs(5));
        }
        let asked = rig.http.urls();
        let boats = asked.iter().filter(|url| url.contains("feed=boats"));
        assert_eq!(boats.count(), 1, "{asked:?}");
    }

    #[test]
    fn a_shut_session_asks_the_delayed_tape_and_an_open_one_does_not() {
        let rig = Rig::new();
        // The rig stands at 07:00 New York on Monday 16 November 2026.
        assert!(!session::is_trading(rig.clock.now_ms()));
        let (quotes, urls) = fetch_at(&rig);
        assert_eq!(urls.len(), 2);
        assert!(urls[1].ends_with("feed=delayed_sip"), "{urls:?}");
        assert_eq!(quotes["AAPL"].price, 352.57, "the IEX price stays");
        assert_eq!(quotes["AAPL"].extended.unwrap().price, 352.455);

        let open = Rig::new();
        // 11:00 New York.
        open.clock
            .advance(std::time::Duration::from_secs(4 * 3_600));
        let (quotes, urls) = fetch_at(&open);
        assert_eq!(urls.len(), 1);
        assert_eq!(quotes["AAPL"].extended, None);
    }

    #[test]
    fn a_round_of_both_keeps_the_shares_when_the_contracts_are_refused() {
        let rig = Rig::new();
        rig.credentials.save_alpaca("key-id", "secret");
        rig.http.on(
            "/v2/stocks/snapshots?",
            r#"{"AAPL":{"latestTrade":{"p":190.5,"t":"2026-11-13T20:00:00Z"}}}"#,
        );
        // Nothing answers the options endpoint.
        let requests = [
            QuoteRequest::plain(DataSource::Alpaca, "AAPL261218C00200000"),
            QuoteRequest::plain(DataSource::Alpaca, "AAPL"),
        ];
        let outcome = basic(&rig)
            .fetch_quotes(Market::Spot, &requests)
            .expect("a round")
            .outcome;
        assert_eq!(outcome.quotes["AAPL"].price, 190.5);
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(outcome.failed[0].0, ["AAPL261218C00200000"]);
        let asked = rig.http.urls();
        assert!(
            asked[0].starts_with(
                "https://data.alpaca.markets/v1beta1/options/snapshots?symbols=AAPL261218C00200000&"
            ),
            "{asked:?}"
        );
        assert!(
            asked[1].contains("/v2/stocks/snapshots?symbols=AAPL&"),
            "{asked:?}"
        );
    }
}
