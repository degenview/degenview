//! Alpaca candles: `{"bars": [{"t": ISO, "o", "h", "l", "c", "v", "vw"}], "next_page_token"}`,
//! newest first, between a `start` and an `end`. A page can end well short of its `limit` (about
//! five weeks of intraday bars on IEX, measured 2026-12-05), so only an answer without a token
//! has reached the `start`. The free plan serves SIP and Blue Ocean data 15 minutes late, which
//! decides the feed (`plan`) and the requests worth making.
//!
//! On that plan the regular session's intraday bars are two feeds joined: SIP, the consolidated
//! tape, for every bar it has in full, and IEX, one venue with a few percent of the volume but
//! real time, for the bars newer than that. Each later request replaces those with SIP's.
//!
//! An option contract's bars are another endpoint (`v1beta1/options/bars?symbols=`), the same
//! shape under `bars.{symbol}`, from February 2024, and taken to be 15 minutes late on any plan.

use super::wire::bars_statuses;
use super::{Alpaca, BARS_URL};
use crate::candles::market_plan;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::credentials::AlpacaAuth;
use crate::ports::http::{Pace, Request};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource, Span};
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::market::bucket::{self, Grid};
use degenview_market_core::market::feed::{AlpacaFeed, AlpacaPlan};
use degenview_market_core::market::option;
use degenview_market_core::market::session::{self, SessionMode};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe, VenueSymbol};
use serde_json::Value;
use std::collections::BTreeMap;

/// Prices are adjusted for splits only, as TradingView shows a stock unless told otherwise.
/// `all` also takes dividends out, which moves every bar before an ex-date.
const ADJUSTMENT: &str = "split";

const DAY_MS: i64 = 86_400_000;
const OPTION_BARS_URL: &str = "https://data.alpaca.markets/v1beta1/options/bars";
/// 2024-02-01, where Alpaca's option data begins.
const OPTIONS_EARLIEST_MS: i64 = 1_706_745_600_000;
/// The shortest window an intraday request for a contract looks through: many go days between
/// trades, so what are the newest bars may be weeks old.
const OPTION_LOOKBACK_MS: i64 = 30 * DAY_MS;
/// How far behind real time the free plan serves SIP data. A SIP request ending later than this
/// is refused on that plan, one without an end is silently cut here. A minute of margin over
/// Alpaca's 15.
pub(super) const SIP_DELAY_MS: i64 = 16 * 60_000;

/// How far back a request for the newest bars of a joined series reaches at least: past the
/// delay, and past the ten minutes a held series may be patched with its last few candles
/// (`service::cache`), so that no bar is left with IEX's figures once SIP has it.
const REPLACE_MS: i64 = SIP_DELAY_MS + 20 * 60_000;

/// The longest stretch outside the regular session between two of its bars on a trading day and
/// the next: from a half day's close at 13:00 to 09:30. SIP has bars for most of it.
const OUTSIDE_SESSION_MS: i64 = 21 * 3_600_000;

/// The most bars one request returns.
const MAX_BARS: usize = 10_000;

/// The `timeframe` token Alpaca's API takes for a length it serves natively.
fn token(timeframe: Timeframe) -> String {
    let count = timeframe.count();
    match timeframe.unit() {
        TimeUnit::Second => unreachable!("Alpaca's natives hold no second bars"),
        TimeUnit::Minute => format!("{count}Min"),
        TimeUnit::Hour => format!("{count}Hour"),
        TimeUnit::Day => format!("{count}Day"),
        TimeUnit::Week => format!("{count}Week"),
        TimeUnit::Month => format!("{count}Month"),
    }
}

/// How much wall-clock time a bar's worth of data spans on average. Markets are open about
/// 6.5 of 24 hours and five days of seven, so intraday bars are far apart in time.
fn gap_factor(timeframe: Timeframe) -> f64 {
    match timeframe.unit() {
        TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => 6.0,
        TimeUnit::Day => 2.0,
        TimeUnit::Week => 1.6,
        TimeUnit::Month => 1.5,
    }
}

/// The shortest window worth asking for: a long weekend or a holiday holds no intraday bar,
/// and a request for the newest few bars must still reach the last session.
fn min_lookback_ms(timeframe: Timeframe) -> i64 {
    if timeframe.is_intraday() {
        7 * DAY_MS
    } else {
        0
    }
}

/// Where a bar of `timeframe` that opens at `open_ms` ends: a millisecond before the next opens.
/// Alpaca stamps days, weeks and months at New York midnight, so the offset into the UTC day is
/// kept; across a clock change it lands an hour off New York midnight.
fn close_ms(timeframe: Timeframe, open_ms: i64) -> i64 {
    let next = match timeframe.unit() {
        TimeUnit::Month => {
            let day_start = open_ms.div_euclid(DAY_MS) * DAY_MS;
            bucket::next_bucket_start_ms(timeframe, day_start) + (open_ms - day_start)
        }
        _ => open_ms + timeframe.nominal_ms(),
    };
    next - 1
}

/// Which of Alpaca's bars a request is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Series {
    Share(AlpacaFeed),
    Contract,
}

impl Series {
    fn of(symbol: &str, bar: Timeframe, session: SessionMode, plan: AlpacaPlan) -> Self {
        if option::parse(symbol).is_some() {
            Self::Contract
        } else {
            Self::Share(AlpacaFeed::for_bars(bar, session, plan))
        }
    }

    /// Whether these are completed with SIP's history: IEX's bars, which only a plan that gets SIP
    /// late is given.
    fn is_joined(self) -> bool {
        self == Self::Share(AlpacaFeed::Iex)
    }

    /// Whether `plan` may serve these [`SIP_DELAY_MS`] late.
    fn is_delayed(self, plan: AlpacaPlan) -> bool {
        match self {
            Self::Share(feed) => feed.is_delayed(plan),
            Self::Contract => true,
        }
    }

    fn statuses(self) -> Statuses {
        match self {
            Self::Share(feed) => bars_statuses(feed),
            // As SIP's: a 403 is data the plan does not include, not the keys.
            Self::Contract => bars_statuses(AlpacaFeed::Sip),
        }
    }

    /// Where its data begins: an earlier start only costs Alpaca a refusal.
    fn earliest_ms(self) -> i64 {
        match self {
            Self::Share(_) => EARLIEST_MS,
            Self::Contract => OPTIONS_EARLIEST_MS,
        }
    }

    /// The address of the newest bars from `start_ms`, without how many pages or where it ends.
    fn url(self, symbol: &str, bar: Timeframe, start_ms: i64, limit: usize) -> String {
        let start = degenview_market_core::calendar::iso8601(start_ms);
        let (timeframe, limit) = (token(bar), limit.clamp(1, MAX_BARS));
        let symbol = encode_component(symbol);
        match self {
            Self::Share(feed) => format!(
                "{BARS_URL}/{symbol}/bars?timeframe={timeframe}&start={start}&limit={limit}\
                 &adjustment={ADJUSTMENT}&feed={}&sort=desc",
                feed.query()
            ),
            Self::Contract => format!(
                "{OPTION_BARS_URL}?symbols={symbol}&timeframe={timeframe}&start={start}\
                 &limit={limit}&sort=desc"
            ),
        }
    }
}

/// Where a request for the newest `requested` bars of `timeframe` starts looking: far enough
/// back to hold them through the gaps between sessions, and never before Alpaca's data begins.
fn lookback_start_ms(series: Series, timeframe: Timeframe, requested: i64, now_ms: i64) -> i64 {
    let span =
        (timeframe.nominal_ms() as f64 * requested.max(1) as f64 * gap_factor(timeframe)) as i64;
    let shortest = match series {
        Series::Contract if timeframe.is_intraday() => OPTION_LOOKBACK_MS,
        _ => min_lookback_ms(timeframe),
    };
    (now_ms - span.max(shortest)).max(series.earliest_ms())
}

impl CandleSource for Alpaca {
    fn request_reach(&self) -> Option<usize> {
        Some(MAX_BARS)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let CandleRequest {
            symbol,
            timeframe,
            span,
        } = *request;
        let plan = market_plan(symbol, timeframe)?;
        let (auth, stamp) = self.signed_in()?;
        let tier = self.plan(&auth, stamp);
        let series = Series::of(symbol.as_str(), plan.base(), symbol.session(), tier);
        match span {
            Span::Latest(asked) => {
                // A few newest candles would leave the joined ones before them as they are.
                let count = if series.is_joined() {
                    let replaced = REPLACE_MS / timeframe.nominal_ms() + 1;
                    asked.max(replaced as usize)
                } else {
                    asked
                };
                let requested = plan.base_count(count).min(MAX_BARS);
                let now = self.clock.now_ms();
                let since = lookback_start_ms(series, plan.base(), requested as i64, now);
                let bars =
                    self.fetch_series(&auth, symbol, tier, plan.base(), since, None, requested)?;
                Ok(plan.shape_since(bars, requested, since, count))
            }
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => {
                // Alpaca's data starts in the 2010s; an earlier start only costs it a refusal.
                let requested = plan.base_count(span.count()).min(MAX_BARS);
                let start = start_ms.max(series.earliest_ms());
                let bars: Vec<Kline> = self
                    .fetch_series(
                        &auth,
                        symbol,
                        tier,
                        plan.base(),
                        start,
                        Some(end_ms),
                        requested,
                    )?
                    .into_iter()
                    .filter(|bar| bar.open_time < end_ms)
                    .collect();
                Ok(plan.shape_since(bars, requested, start, max))
            }
        }
    }
}

/// 2000-01-01.
const EARLIEST_MS: i64 = 946_684_800_000;

/// The window a request for `series` asks Alpaca for, as `(start, end)`; `None` when no request is
/// worth making: the caller's range is empty (`end` not after `start`), or the `start` of a feed
/// `plan` delays falls inside the delay.
///
/// Alpaca refuses a SIP `start` that recent on the free plan (403, with or without an `end`,
/// measured on `1Day` and `1Min`), so none is asked. The same holds for Blue Ocean's feed, whose
/// plans are not known: an account with it in real time loses nothing, as the newest candles are
/// asked from days back and a refresh takes them from there.
///
/// An `end` inside the delay of such a feed is refused too (403), so it is left out and Alpaca
/// applies the account's own entitlement. Capping the `end` instead would hold back an account
/// that is entitled, and differently from a request with no `end`. The caller drops the bars its
/// range does not hold.
fn bars_window(
    series: Series,
    plan: AlpacaPlan,
    start_ms: i64,
    end_ms: Option<i64>,
    now_ms: i64,
) -> Option<(i64, Option<i64>)> {
    if end_ms.is_some_and(|end| end <= start_ms) {
        return None;
    }
    let delayed = series.is_delayed(plan);
    if delayed && start_ms > now_ms - SIP_DELAY_MS {
        return None;
    }
    let end = end_ms.filter(|&end| !delayed || end <= now_ms - SIP_DELAY_MS);
    Some((start_ms, end))
}

impl Alpaca {
    /// The newest `limit` bars of `bar` of the hours `symbol` is asked for, that open from
    /// `start_ms` to `end_ms` (or now), oldest first.
    #[allow(clippy::too_many_arguments)]
    fn fetch_series(
        &self,
        auth: &AlpacaAuth,
        symbol: &VenueSymbol,
        tier: AlpacaPlan,
        bar: Timeframe,
        start_ms: i64,
        end_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let name = symbol.as_str();
        let series = Series::of(name, bar, symbol.session(), tier);
        // A share's regular-session chart drops the extended hours, so they must not count
        // towards what is asked: the newest bars of an evening are all of those.
        let shown = (matches!(series, Series::Share(_))
            && bar.is_intraday()
            && symbol.session() == SessionMode::Regular)
            .then(|| DataSource::Alpaca.session_grid(name, SessionMode::Regular));
        let mut bars = if series.is_joined() {
            self.fetch_joined(auth, name, bar, shown, tier, start_ms, end_ms, limit)?
        } else {
            self.fetch_bars(
                auth, name, bar, series, shown, tier, start_ms, end_ms, limit,
            )?
        };
        // Only a share has a night, and a day is the same whatever hours the chart shows.
        if matches!(series, Series::Share(_))
            && bar.is_intraday()
            && symbol.session() == SessionMode::Hours24
        {
            // A plan without Blue Ocean's feed still has the exchanges' bars, night included.
            // Any other failure is the request's: a series with a hole must not be kept.
            let boats = Series::Share(AlpacaFeed::Boats);
            let night = match self
                .fetch_bars(auth, name, bar, boats, None, tier, start_ms, end_ms, limit)
            {
                Err(error) if error.kind == ErrorKind::NotInPlan => Vec::new(),
                answer => answer?,
            };
            bars = merged(bars, night);
            // Both answers are their newest bars, so the newest of the two together are whole.
            bars.drain(..bars.len().saturating_sub(limit));
        }
        // The newest page of a market with no bars at all is an error; an older page with none is
        // the start of its history.
        if bars.is_empty() && end_ms.is_none() {
            let kind = match series {
                Series::Share(feed) => ErrorKind::NotOnFeed {
                    symbol: name.to_owned(),
                    feed: feed.query().to_uppercase(),
                },
                // A contract nobody has traded in the window.
                Series::Contract => ErrorKind::NoData,
            };
            return Err(ProviderError::new(DataSource::Alpaca, kind));
        }
        Ok(bars)
    }

    /// The newest `limit` bars of the exchanges from a plan that gets SIP late: SIP's where its
    /// bar is complete, IEX's where it is not yet. See [`joined`].
    #[allow(clippy::too_many_arguments)]
    fn fetch_joined(
        &self,
        auth: &AlpacaAuth,
        symbol: &str,
        bar: Timeframe,
        shown: Option<Grid>,
        tier: AlpacaPlan,
        start_ms: i64,
        end_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        // A bar that opens before this has closed longer ago than SIP is behind.
        let complete_before = self.clock.now_ms() - SIP_DELAY_MS - bar.nominal_ms();
        let sip = Series::Share(AlpacaFeed::Sip);
        let history =
            self.fetch_bars(auth, symbol, bar, sip, shown, tier, start_ms, end_ms, limit)?;
        let iex = Series::Share(AlpacaFeed::Iex);
        let since = start_ms.max(complete_before);
        let recent = self.fetch_bars(auth, symbol, bar, iex, shown, tier, since, end_ms, limit)?;
        let mut bars = joined(history, recent, complete_before);
        bars.drain(..bars.len().saturating_sub(limit));
        Ok(bars)
    }

    /// The newest `limit` bars of `series`, oldest first; with `shown`, of those its session
    /// trades.
    #[allow(clippy::too_many_arguments)]
    fn fetch_bars(
        &self,
        auth: &AlpacaAuth,
        symbol: &str,
        bar: Timeframe,
        series: Series,
        shown: Option<Grid>,
        tier: AlpacaPlan,
        start_ms: i64,
        end_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let Some((start, end)) = bars_window(series, tier, start_ms, end_ms, self.clock.now_ms())
        else {
            return Ok(Vec::new());
        };
        // While the session is shut a page holds a night's bars more, so that a few wanted ones
        // are still one request.
        let outside = shown.map_or(0, |_| {
            let delay = if series.is_delayed(tier) {
                SIP_DELAY_MS
            } else {
                0
            };
            let newest = self.clock.now_ms() - delay;
            let wanted = bar.nominal_ms().saturating_mul(limit as i64);
            if end_ms.is_none() && all_in_session(newest, wanted) {
                0
            } else {
                (OUTSIDE_SESSION_MS / bar.nominal_ms()) as usize
            }
        });
        let mut url = series.url(symbol, bar, start, limit.saturating_add(outside));
        if let Some(end) = end {
            // Alpaca's `end` includes the bar that opens on it and ours does not. Left in, that
            // bar would take one of the `limit` and the caller, which drops it, would get one
            // fewer than there are. Bars open on whole seconds, so the millisecond before is
            // enough: it is written as the second before.
            url.push_str(&format!(
                "&end={}",
                degenview_market_core::calendar::iso8601(end - 1)
            ));
        }
        // The same request again with each page's token, until there are enough bars or the
        // answer reaches `start`. Newest first, so what is enough is the newest. A long history
        // is what spends Alpaca's budget, so the pages after the first wait for room in it. The
        // first never does: a refresh is one page, and some are asked on the UI thread.
        let mut bars = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let page_url = match &next {
                Some(token) => format!("{url}&page_token={}", encode_component(token)),
                None => url.clone(),
            };
            let body = self
                .http
                .fetch(
                    DataSource::Alpaca,
                    &Request::get(&page_url)
                        .headers(&auth.headers())
                        .statuses(series.statuses())
                        .paced(Pace::Alpaca {
                            waits: next.is_some(),
                        }),
                )
                .inspect_err(|error| {
                    // The paid plan has SIP: a refusal of it says the plan has changed.
                    if tier.is_paid()
                        && series == Series::Share(AlpacaFeed::Sip)
                        && error.kind == ErrorKind::NotInPlan
                    {
                        self.forget_plan();
                    }
                })?;
            let page = parse_bars(&body, series, symbol, bar)?;
            bars.extend(
                page.bars
                    .into_iter()
                    .filter(|kline| shown.is_none_or(|grid| grid.is_traded(bar, kline.open_time))),
            );
            next = page.next_page_token;
            if next.is_none() || bars.len() >= limit {
                break;
            }
        }
        bars.truncate(limit);
        bars.sort_by_key(|candle| candle.open_time);
        Ok(bars)
    }
}

/// Whether the `length` up to `newest` is all of one regular session.
fn all_in_session(newest: i64, length: i64) -> bool {
    // A session is 6.5 hours and the next is further off, so both ends trading say it is one.
    length < 13 * 1_800_000 && session::is_trading(newest) && session::is_trading(newest - length)
}

/// SIP's `history` and IEX's `recent` bars as one series. SIP's bar stands where it opens before
/// `complete_before`. Later ones it holds only in part, up to where its delay cuts them, so IEX's
/// takes their place; where IEX has none, SIP's part is better than a hole.
fn joined(history: Vec<Kline>, recent: Vec<Kline>, complete_before: i64) -> Vec<Kline> {
    let mut series: BTreeMap<i64, Kline> = history
        .into_iter()
        .map(|bar| (bar.open_time, bar))
        .collect();
    for bar in recent {
        if bar.open_time >= complete_before {
            series.insert(bar.open_time, bar);
        } else {
            series.entry(bar.open_time).or_insert(bar);
        }
    }
    series.into_values().collect()
}

/// The exchanges' bars and Blue Ocean's as one series. Blue Ocean trades the night alone, and its
/// bar stands where it has one: two venues' bars of one time say nothing of which traded first or
/// last, so an open and a close picked across them could be prices the market never had in that
/// order. The exchanges' bars fill the times it has none.
fn merged(bars: Vec<Kline>, night: Vec<Kline>) -> Vec<Kline> {
    let mut series: BTreeMap<i64, Kline> =
        bars.into_iter().map(|bar| (bar.open_time, bar)).collect();
    series.extend(night.into_iter().map(|bar| (bar.open_time, bar)));
    series.into_values().collect()
}

/// One answer of the bars endpoint.
struct Page {
    /// Newest first, as the request asks.
    bars: Vec<Kline>,
    /// What asks for the bars older than these; none once the answer reaches its `start`.
    next_page_token: Option<String>,
}

/// `{"bars": [{"t": ISO, "o", "h", "l", "c", "v", "vw"}], "next_page_token": text or null}`; a
/// contract's bars are under its symbol, as the endpoint answers several at once.
fn parse_bars(
    body: &str,
    series: Series,
    symbol: &str,
    length: Timeframe,
) -> Result<Page, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Alpaca, error))?;
    let held = value.get("bars");
    let bars = match series {
        Series::Share(_) => held,
        Series::Contract => held.and_then(|bars| bars.get(symbol)),
    };
    let bars = bars
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut out = Vec::with_capacity(bars.len());
    for bar in bars {
        let (Some(t), Some(o), Some(h), Some(l), Some(c)) = (
            bar.get("t").and_then(Value::as_str).and_then(parse_iso8601),
            bar.get("o").and_then(Value::as_f64),
            bar.get("h").and_then(Value::as_f64),
            bar.get("l").and_then(Value::as_f64),
            bar.get("c").and_then(Value::as_f64),
        ) else {
            continue;
        };
        let volume = bar.get("v").and_then(Value::as_f64).unwrap_or(0.0);
        out.push(Kline {
            open_time: t,
            close_time: close_ms(length, t),
            open: o,
            high: h,
            low: l,
            close: c,
            volume,
        });
    }
    let next_page_token = value
        .get("next_page_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned);
    Ok(Page {
        bars: out,
        next_page_token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alpaca::tests::{DAYS, KEY_HEADERS, headers_of, venue};
    use crate::candles::plan;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http;
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::{Timeframe, VenueSymbol};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Alpaca, text)
    }

    #[test]
    fn the_newest_bars_are_one_request_signed_with_the_saved_keys_and_come_back_oldest_first() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol("aapl"), Timeframe::DAY_1, 3))
            .expect("bars");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        // The clock stands at noon on 2026-11-16 and three daily bars are looked for six days back
        // (two days a bar, for the weekends between sessions).
        assert_eq!(
            sent[0].url,
            "https://data.alpaca.markets/v2/stocks/AAPL/bars?timeframe=1Day\
             &start=2026-11-10T12:00:00.000Z&limit=3&adjustment=split&feed=sip&sort=desc"
        );
        assert_eq!(headers_of(&sent[0]), KEY_HEADERS);
        assert_eq!(sent[0].retry, http::Retry::Transient);
        assert_eq!(bars.len(), 3);
        assert!(
            bars.windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time)
        );
        assert_eq!(rig.credentials.alpaca_lookups(), 1);
    }

    /// A page of daily bars of these days of November 2026, newest first, as Alpaca answers one.
    fn page_of(days: &[u32], token: Option<&str>) -> String {
        let bars: Vec<String> = days
            .iter()
            .map(|day| {
                format!(r#"{{"t":"2026-11-{day:02}T05:00:00Z","o":1,"h":2,"l":1,"c":2,"v":1}}"#)
            })
            .collect();
        let token = token.map_or_else(|| "null".to_owned(), |token| format!(r#""{token}""#));
        format!(
            r#"{{"bars":[{}],"next_page_token":{token}}}"#,
            bars.join(",")
        )
    }

    fn days_of(bars: &[Kline]) -> Vec<i64> {
        bars.iter()
            .map(|bar| (bar.open_time - day_ms(2026, 11, 1)) / DAY_MS + 1)
            .collect()
    }

    #[test]
    fn a_short_page_is_followed_by_its_token_until_the_count_is_there() {
        let rig = Rig::new();
        // The fake gives the first route that matches, so the token's come first.
        rig.http
            .on("page_token=second%3D", &page_of(&[11, 10], Some("third")))
            .on("/AAPL/bars?", &page_of(&[13, 12], Some("second=")));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 3))
            .expect("bars");
        assert_eq!(days_of(&bars), [11, 12, 13]);
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 2, "no page past the count: {urls:?}");
        assert_eq!(urls[1], format!("{}&page_token=second%3D", urls[0]));
        // Only the page after the first holds back when the budget a minute is spent.
        let paces: Vec<_> = rig.http.sent().iter().map(|sent| sent.pace).collect();
        assert_eq!(
            paces,
            [
                Some(http::Pace::Alpaca { waits: false }),
                Some(http::Pace::Alpaca { waits: true }),
            ]
        );
    }

    #[test]
    fn a_page_without_a_token_has_reached_the_start() {
        let rig = Rig::new();
        rig.http
            .on("page_token=second", &page_of(&[11], None))
            .on("/AAPL/bars?", &page_of(&[13, 12], Some("second")));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::DAY_1,
                day_ms(2026, 11, 1),
                day_ms(2026, 11, 14),
                10,
            ))
            .expect("bars");
        assert_eq!(days_of(&bars), [11, 12, 13]);
        assert_eq!(rig.http.urls().len(), 2);
    }

    #[test]
    fn a_range_names_both_ends_and_keeps_what_opens_inside_it() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        let (start, end) = (day_ms(2026, 11, 10), day_ms(2026, 11, 13));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::DAY_1,
                start,
                end,
                10,
            ))
            .expect("bars");
        let url = rig.http.urls().remove(0);
        assert!(
            url.contains(&format!(
                "&start={}",
                degenview_market_core::calendar::iso8601(start)
            )),
            "{url}"
        );
        assert!(url.ends_with("&end=2026-11-12T23:59:59.000Z"), "{url}");
        // The bar that opens at 05:00 on the 13th is after the range's end.
        assert_eq!(bars.len(), 2);
    }

    /// Older candles are asked up to the open of a bar already held. Alpaca counts a bar on its
    /// `end` against the limit, so the end sent stops short of it.
    #[test]
    fn a_range_ending_on_a_bars_open_does_not_ask_alpaca_for_that_bar() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        // A daily bar opens at New York's midnight, 05:00 UTC in November.
        let on_a_bar = day_ms(2026, 11, 12) + 5 * 3_600_000;
        let aapl = symbol("AAPL");
        let request =
            CandleRequest::between(&aapl, Timeframe::DAY_1, day_ms(2026, 11, 1), on_a_bar, 2);
        venue(&rig).fetch_candles(&request).expect("bars");
        let url = rig.http.urls().remove(0);
        assert!(url.contains("&limit=2&"), "{url}");
        assert!(url.ends_with("&end=2026-11-12T04:59:59.000Z"), "{url}");
    }

    #[test]
    fn a_market_with_no_bars_is_an_error_for_the_newest_page_and_the_start_for_an_older_one() {
        let rig = Rig::new();
        rig.http.on("/ZZZZ/bars?", r#"{"bars":null}"#);
        let alpaca = venue(&rig);
        assert_eq!(
            alpaca
                .fetch_candles(&CandleRequest::latest(&symbol("zzzz"), Timeframe::DAY_1, 3))
                .unwrap_err()
                .kind,
            ErrorKind::NotOnFeed {
                symbol: "ZZZZ".to_owned(),
                feed: "SIP".to_owned()
            }
        );
        rig.http.on("/ZZZZ/bars?", r#"{"bars":null}"#);
        let older = alpaca
            .fetch_candles(&CandleRequest::between(
                &symbol("ZZZZ"),
                Timeframe::DAY_1,
                day_ms(2026, 1, 1),
                day_ms(2026, 2, 1),
                10,
            ))
            .expect("an older page");
        assert!(older.is_empty());
    }

    #[test]
    fn what_alpaca_refuses_is_told_by_kind() {
        let kind_of = |status| {
            let rig = Rig::new();
            rig.http.fail("/bars?", http::Error::Status(status));
            venue(&rig)
                .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 3))
                .unwrap_err()
                .kind
        };
        assert_eq!(kind_of(400), ErrorKind::UnknownSymbol);
        assert_eq!(kind_of(401), ErrorKind::Unauthorized);
        // Daily bars come from the SIP feed, where Basic refuses data that recent with a key that
        // is fine.
        assert_eq!(kind_of(403), ErrorKind::NotInPlan);
        assert_eq!(kind_of(429), ErrorKind::RateLimited);
    }

    #[test]
    fn a_bar_stamped_with_an_offset_opens_at_the_same_instant() {
        let open_time = |t: &str| {
            let body = format!(r#"{{"bars":[{{"t":"{t}","o":1,"h":2,"l":1,"c":2}}]}}"#);
            share_bars(&body, Timeframe::DAY_1).unwrap().bars[0].open_time
        };
        assert_eq!(
            open_time("2026-11-27T00:00:00-05:00"),
            open_time("2026-11-27T05:00:00Z")
        );
    }

    #[test]
    fn folds_monthly_into_quarterly() {
        let jan = degenview_market_core::calendar::days_from_civil(2026, 1, 1) * 86_400_000;
        let feb = degenview_market_core::calendar::days_from_civil(2026, 2, 1) * 86_400_000;
        let apr = degenview_market_core::calendar::days_from_civil(2026, 4, 1) * 86_400_000;
        let bars = vec![
            Kline {
                open_time: jan,
                close_time: jan,
                open: 10.0,
                high: 11.0,
                low: 9.0,
                close: 10.5,
                volume: 1.0,
            },
            Kline {
                open_time: feb,
                close_time: feb,
                open: 10.5,
                high: 12.0,
                low: 10.0,
                close: 11.0,
                volume: 2.0,
            },
            Kline {
                open_time: apr,
                close_time: apr,
                open: 11.0,
                high: 11.5,
                low: 10.8,
                close: 11.2,
                volume: 1.0,
            },
        ];
        let folded = bucket::Grid::Utc.fold(&bars, Timeframe::MONTH_3, false);
        assert_eq!(folded.len(), 2);
        assert_eq!(folded[0].open_time, jan);
        assert_eq!(folded[0].high, 12.0);
        assert_eq!(folded[0].low, 9.0);
        assert_eq!(folded[1].open_time, apr);
    }

    fn day_ms(year: i64, month: i64, day: i64) -> i64 {
        degenview_market_core::calendar::days_from_civil(year, month, day) * DAY_MS
    }

    fn one_bar(time: &str) -> String {
        format!(r#"{{"bars":[{{"t":"{time}","o":1,"h":2,"l":0.5,"c":1.5,"v":10}}]}}"#)
    }

    #[test]
    fn an_hourly_bar_closes_a_millisecond_before_the_next_hour() {
        let bars = share_bars(&one_bar("2026-10-09T14:00:00Z"), Timeframe::HOUR_1)
            .unwrap()
            .bars;
        assert_eq!(bars[0].close_time, bars[0].open_time + 3_600_000 - 1);
    }

    #[test]
    fn a_daily_bar_keeps_alpacas_new_york_midnight_offset() {
        let bars = share_bars(&one_bar("2026-10-09T04:00:00Z"), Timeframe::DAY_1)
            .unwrap()
            .bars;
        assert_eq!(bars[0].open_time, day_ms(2026, 10, 9) + 4 * 3_600_000);
        assert_eq!(bars[0].close_time, day_ms(2026, 10, 10) + 4 * 3_600_000 - 1);
    }

    #[test]
    fn a_monthly_bar_closes_before_the_next_month_opens() {
        let bars = share_bars(&one_bar("2026-11-01T04:00:00Z"), Timeframe::MONTH_1)
            .unwrap()
            .bars;
        assert_eq!(bars[0].close_time, day_ms(2026, 12, 1) + 4 * 3_600_000 - 1);
        let february = share_bars(&one_bar("2024-02-01T05:00:00Z"), Timeframe::MONTH_1)
            .unwrap()
            .bars;
        assert_eq!(
            february[0].close_time,
            day_ms(2024, 3, 1) + 5 * 3_600_000 - 1,
            "a leap February has 29 days"
        );
        let december = share_bars(&one_bar("2026-12-01T05:00:00Z"), Timeframe::MONTH_1)
            .unwrap()
            .bars;
        assert_eq!(
            december[0].close_time,
            day_ms(2027, 1, 1) + 5 * 3_600_000 - 1
        );
    }

    #[test]
    fn a_weekly_bar_spans_seven_days() {
        let bars = share_bars(&one_bar("2026-10-05T04:00:00Z"), Timeframe::WEEK_1)
            .unwrap()
            .bars;
        assert_eq!(bars[0].close_time, bars[0].open_time + 7 * DAY_MS - 1);
    }

    #[test]
    fn natives_map_to_alpacas_own_tokens() {
        let tokens: Vec<String> = DataSource::Alpaca
            .natives()
            .iter()
            .map(|native| token(*native))
            .collect();
        assert_eq!(
            tokens,
            [
                "1Min", "5Min", "15Min", "30Min", "1Hour", "1Day", "1Week", "1Month"
            ]
        );
    }

    fn request(timeframe: &str, limit: usize) -> (String, usize) {
        let plan = plan(DataSource::Alpaca, Timeframe::parse(timeframe).unwrap()).unwrap();
        (token(plan.base()), plan.base_count(limit))
    }

    #[test]
    fn other_lengths_fold_the_coarsest_native_that_nests() {
        // A stock's session opens at 09:30, so its hours are not Alpaca's clock-hour bars: they
        // fold from the half hours (a fold of two), and so do 3Hour and 4Hour.
        // Each is asked for three times over: Alpaca's answer holds the pre and post market, which
        // the session grid leaves out.
        assert_eq!(request("30m", 100), ("30Min".to_owned(), 3 * 100));
        assert_eq!(request("1h", 100), ("30Min".to_owned(), 3 * 101 * 2));
        assert_eq!(request("4h", 100), ("30Min".to_owned(), 3 * 101 * 8));
        assert_eq!(request("3h", 100), ("30Min".to_owned(), 3 * 101 * 6));
        assert_eq!(request("45m", 100), ("15Min".to_owned(), 3 * 101 * 3));
        assert_eq!(request("22m", 100), ("1Min".to_owned(), 3 * 101 * 22));
        assert_eq!(request("2d", 100), ("1Day".to_owned(), 101 * 2));
        assert_eq!(request("2w", 100), ("1Week".to_owned(), 101 * 2));
        assert_eq!(request("3M", 100), ("1Month".to_owned(), 101 * 3));
        assert_eq!(request("1Y", 500), ("1Month".to_owned(), 501 * 12));
    }

    /// A day of 30 minute bars, 08:00 to 20:00 New York on 24 Nov 2026 (13:00 to 01:00 UTC), as
    /// Alpaca answers them: the pre and post market among them.
    fn half_hours_of_the_24th() -> Vec<Kline> {
        let bars: Vec<String> = (0..24)
            .map(|index| {
                let minutes = 13 * 60 + index * 30;
                let (day, hour, minute) = (24 + minutes / 1440, minutes / 60 % 24, minutes % 60);
                format!(
                    r#"{{"t":"2026-11-{day:02}T{hour:02}:{minute:02}:00Z","o":1,"h":2,"l":0.5,"c":1.5,"v":10}}"#
                )
            })
            .collect();
        share_bars(
            &format!(r#"{{"bars":[{}]}}"#, bars.join(",")),
            Timeframe::new(30, TimeUnit::Minute).unwrap(),
        )
        .unwrap()
        .bars
    }

    #[test]
    fn a_stocks_hours_are_cut_from_the_open_and_leave_out_the_extended_hours() {
        let bars = half_hours_of_the_24th();
        let hour = plan(DataSource::Alpaca, Timeframe::HOUR_1).unwrap();
        let since = day_ms(2026, 11, 24);
        let shown = hour.shape_since(bars.clone(), 1_000, since, 100);
        let open = day_ms(2026, 11, 24) + 14 * 3_600_000 + 30 * 60_000;
        let opens: Vec<i64> = shown.iter().map(|bar| bar.open_time).collect();
        // TradingView, AAPL 24 Nov 2026: 09:30 10:30 ... 15:30 New York, nothing around them.
        assert_eq!(
            opens,
            (0..7)
                .map(|hour| open + hour * 3_600_000)
                .collect::<Vec<_>>()
        );
        assert_eq!(shown[0].close_time, open + 3_600_000 - 1);
        assert_eq!(
            shown[6].close_time,
            open + 6 * 3_600_000 + 30 * 60_000 - 1,
            "the 15:30 candle is half an hour long: it closes at 16:00"
        );
        assert_eq!(shown[0].volume, 20.0);
        let four = plan(
            DataSource::Alpaca,
            Timeframe::new(4, TimeUnit::Hour).unwrap(),
        )
        .unwrap();
        let shown = four.shape_since(bars, 1_000, since, 100);
        let opens: Vec<i64> = shown.iter().map(|bar| bar.open_time).collect();
        assert_eq!(opens, [open, open + 4 * 3_600_000]);
        assert_eq!(shown[1].close_time, open + 6 * 3_600_000 + 30 * 60_000 - 1);
    }

    /// 30 minute bars of Friday 20 Nov 2026 from 04:00 to 20:00 New York, as Alpaca's newest ones
    /// on a weekend: the pre market, the session and the post market.
    fn half_hours_of_friday_20th() -> Vec<Kline> {
        let bars: Vec<String> = (0..32)
            .map(|index| {
                let minutes = 9 * 60 + index * 30;
                let (hour, minute) = (minutes / 60, minutes % 60);
                format!(
                    r#"{{"t":"2026-11-20T{hour:02}:{minute:02}:00Z","o":1,"h":2,"l":0.5,"c":1.5,"v":10}}"#
                )
            })
            .collect();
        share_bars(
            &format!(r#"{{"bars":[{}]}}"#, bars.join(",")),
            Timeframe::new(30, TimeUnit::Minute).unwrap(),
        )
        .unwrap()
        .bars
    }

    #[test]
    fn a_weekends_newest_answer_still_holds_fridays_session() {
        // A tail refresh asks for the newest 3 * (4 + 1) * 2 = 30 half hours; on a weekend those are
        // the extended hours and the session of Friday. The session's hours are all there.
        let raw = half_hours_of_friday_20th();
        let newest: Vec<Kline> = raw[raw.len() - 30..].to_vec();
        let hour = plan(DataSource::Alpaca, Timeframe::HOUR_1).unwrap();
        assert_eq!(hour.base_count(4), 30);
        let shown = hour.shape_since(newest, 30, day_ms(2026, 11, 13), 4);
        let friday_open = day_ms(2026, 11, 20) + 14 * 3_600_000 + 30 * 60_000;
        assert_eq!(shown.len(), 4);
        assert_eq!(
            shown[3].open_time,
            friday_open + 6 * 3_600_000,
            "15:30, the last hour"
        );
        assert_eq!(shown[0].open_time, friday_open + 3 * 3_600_000, "12:30");
    }

    #[test]
    fn a_half_day_ends_at_one_and_leaves_out_what_is_reported_after_it() {
        // MU on 27 Nov 2026, as Alpaca answered it: the last quarter hour of the session, then
        // trades reported after the 13:00 close (18:00 UTC).
        let body = r#"{"bars":[
            {"t":"2026-11-27T17:45:00Z","o":638.05,"h":654.02,"l":635.25,"c":644.56,"v":104804},
            {"t":"2026-11-27T18:00:00Z","o":648.72,"h":650.21,"l":648.22,"c":648.22,"v":258},
            {"t":"2026-11-27T18:45:00Z","o":644.74,"h":645.16,"l":644.74,"c":645.16,"v":50}
        ]}"#;
        let quarter = Timeframe::new(15, TimeUnit::Minute).unwrap();
        let bars = share_bars(body, quarter).unwrap().bars;
        let close = day_ms(2026, 11, 27) + 18 * 3_600_000;
        for timeframe in ["15m", "45m", "1h", "4h"] {
            let timeframe = Timeframe::parse(timeframe).unwrap();
            let plan = plan(DataSource::Alpaca, timeframe).unwrap();
            let shown = plan.shape_since(bars.clone(), 1_000, day_ms(2026, 11, 27), 10);
            assert_eq!(shown.len(), 1, "{timeframe}");
            assert_eq!(shown[0].close, 644.56, "{timeframe}");
            assert_eq!(shown[0].volume, 104_804.0, "{timeframe}");
            assert_eq!(shown[0].close_time, close - 1, "{timeframe}");
        }
    }

    #[test]
    fn the_newest_few_intraday_bars_look_back_over_a_long_weekend() {
        let now = day_ms(2026, 10, 12) + 12 * 3_600_000;
        let start = share_lookback(Timeframe::HOUR_1, 4, now);
        assert_eq!(now - start, 7 * DAY_MS);
        let daily = share_lookback(Timeframe::DAY_1, 4, now);
        assert_eq!(now - daily, 8 * DAY_MS);
    }

    #[test]
    fn a_deep_lookback_stops_where_alpacas_data_begins() {
        let now = day_ms(2026, 10, 12);
        assert_eq!(share_lookback(Timeframe::MONTH_1, 6_012, now), EARLIEST_MS);
    }

    const MINUTE_MS: i64 = 60_000;

    fn now() -> i64 {
        day_ms(2026, 11, 19) + 20 * 3_600_000
    }

    #[test]
    fn a_sip_end_inside_the_delay_is_left_to_the_accounts_entitlement() {
        let start = now() - DAY_MS;
        for end in [now(), now() - 5 * MINUTE_MS, now() - SIP_DELAY_MS + 1] {
            assert_eq!(
                bars_window(
                    Series::Share(AlpacaFeed::Sip),
                    AlpacaPlan::Basic,
                    start,
                    Some(end),
                    now()
                ),
                Some((start, None)),
                "an end {} minutes back",
                (now() - end) / MINUTE_MS
            );
        }
    }

    #[test]
    fn an_end_the_plan_already_serves_is_sent() {
        let start = now() - 3 * DAY_MS;
        let older = now() - 20 * MINUTE_MS;
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Sip),
                AlpacaPlan::Basic,
                start,
                Some(older),
                now()
            ),
            Some((start, Some(older)))
        );
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Sip),
                AlpacaPlan::Basic,
                start,
                None,
                now()
            ),
            Some((start, None))
        );
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Iex),
                AlpacaPlan::Basic,
                start,
                Some(now()),
                now()
            ),
            Some((start, Some(now())))
        );
    }

    #[test]
    fn a_sip_start_inside_the_delay_asks_for_nothing() {
        // The free plan answers 403 to these, with an end or without one.
        for start in [now() - 5 * MINUTE_MS, now() - SIP_DELAY_MS + 1, now()] {
            for end in [None, Some(now())] {
                assert_eq!(
                    bars_window(
                        Series::Share(AlpacaFeed::Sip),
                        AlpacaPlan::Basic,
                        start,
                        end,
                        now()
                    ),
                    None,
                    "a start {} minutes back",
                    (now() - start) / MINUTE_MS
                );
            }
        }
    }

    #[test]
    fn a_sip_start_just_outside_the_delay_is_sent_and_iex_is_never_held_back() {
        let start = now() - SIP_DELAY_MS;
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Sip),
                AlpacaPlan::Basic,
                start,
                None,
                now()
            ),
            Some((start, None))
        );
        let recent = now() - MINUTE_MS;
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Iex),
                AlpacaPlan::Basic,
                recent,
                None,
                now()
            ),
            Some((recent, None))
        );
    }

    #[test]
    fn an_empty_range_asks_for_nothing() {
        let start = now() - DAY_MS;
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Sip),
                AlpacaPlan::Basic,
                start,
                Some(start),
                now()
            ),
            None
        );
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Iex),
                AlpacaPlan::Basic,
                start,
                Some(start - 1),
                now()
            ),
            None
        );
        assert_eq!(
            bars_window(
                Series::Share(AlpacaFeed::Sip),
                AlpacaPlan::Basic,
                now() - 10 * MINUTE_MS,
                Some(now() - 17 * MINUTE_MS),
                now()
            ),
            None
        );
    }

    fn share_bars(body: &str, length: Timeframe) -> Result<Page, ProviderError> {
        parse_bars(body, Series::Share(AlpacaFeed::Sip), "AAPL", length)
    }

    fn share_lookback(length: Timeframe, requested: i64, now_ms: i64) -> i64 {
        let series = Series::Share(AlpacaFeed::for_bars(
            length,
            SessionMode::Regular,
            AlpacaPlan::Basic,
        ));
        lookback_start_ms(series, length, requested, now_ms)
    }

    #[test]
    fn a_contracts_bars_are_asked_of_the_options_endpoint_and_read_under_its_symbol() {
        let rig = Rig::new();
        rig.http.on(
            "/v1beta1/options/bars?",
            r#"{"bars":{"AAPL261218C00200000":[
                {"t":"2026-11-13T05:00:00Z","o":3,"h":4,"l":2.5,"c":3.5,"v":30},
                {"t":"2026-11-12T05:00:00Z","o":2,"h":3,"l":1.5,"c":2.5,"v":20}
            ]},"next_page_token":null}"#,
        );
        let contract = symbol("aapl261218c00200000");
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&contract, Timeframe::DAY_1, 2))
            .expect("bars");
        // No feed and no adjustment: the endpoint takes neither.
        assert_eq!(
            rig.http.urls(),
            [
                "https://data.alpaca.markets/v1beta1/options/bars?symbols=AAPL261218C00200000\
              &timeframe=1Day&start=2026-11-12T12:00:00.000Z&limit=2&sort=desc"
            ]
        );
        assert_eq!(headers_of(&rig.http.sent()[0]), KEY_HEADERS);
        let closes: Vec<f64> = bars.iter().map(|bar| bar.close).collect();
        assert_eq!(closes, [2.5, 3.5]);
    }

    #[test]
    fn a_contract_that_has_not_traded_has_no_history_and_looks_a_month_back() {
        let rig = Rig::new();
        rig.http.on(
            "/v1beta1/options/bars?",
            r#"{"bars":{},"next_page_token":null}"#,
        );
        let contract = symbol("AAPL261218C00200000");
        let none =
            venue(&rig).fetch_candles(&CandleRequest::latest(&contract, Timeframe::MINUTE_1, 10));
        assert_eq!(none.unwrap_err().kind, ErrorKind::NoData);
        let url = rig.http.urls().remove(0);
        assert!(url.contains("&start=2026-10-17T12:00:00.000Z"), "{url}");
    }

    #[test]
    fn a_contracts_bars_are_held_to_the_free_plans_delay() {
        let (start, recent) = (now() - 10 * DAY_MS, now() - 60_000);
        assert_eq!(
            bars_window(
                Series::Contract,
                AlpacaPlan::Basic,
                start,
                Some(recent),
                now()
            ),
            Some((start, None))
        );
        assert_eq!(
            bars_window(Series::Contract, AlpacaPlan::Basic, recent, None, now()),
            None
        );
    }

    /// Bars of Monday 16 Nov 2026 stamped at these UTC hours, newest first: `(hour, close, volume)`.
    fn hours_of_the_16th(bars: &[(u32, f64, f64)]) -> String {
        let bars: Vec<String> = bars
            .iter()
            .map(|(hour, close, volume)| {
                format!(
                    r#"{{"t":"2026-11-16T{hour:02}:00:00Z","o":10,"h":12,"l":9,"c":{close},"v":{volume}}}"#
                )
            })
            .collect();
        format!(r#"{{"bars":[{}]}}"#, bars.join(","))
    }

    #[test]
    fn a_chart_of_the_extended_hours_takes_the_consolidated_tape() {
        let rig = Rig::new();
        // 09:00 UTC is 04:00 in New York, 11:00 UTC still before the open.
        rig.http.on(
            "feed=sip",
            &hours_of_the_16th(&[(11, 11.0, 5.0), (9, 10.5, 3.0)]),
        );
        let extended = symbol("AAPL").in_session(SessionMode::Extended);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&extended, Timeframe::HOUR_1, 2))
            .expect("bars");
        assert_eq!(bars.len(), 2);
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 1);
        // The hour is Alpaca's own: it opens with this session, unlike the regular one's.
        assert!(urls[0].contains("timeframe=1Hour"), "{}", urls[0]);
    }

    #[test]
    fn the_24_hour_session_adds_blue_oceans_night_to_the_exchanges() {
        let rig = Rig::new();
        rig.http.on(
            "feed=sip",
            &hours_of_the_16th(&[(11, 11.0, 5.0), (8, 10.2, 1.0)]),
        );
        rig.http.on(
            "feed=boats",
            &hours_of_the_16th(&[(8, 10.8, 7.0), (6, 10.1, 2.0)]),
        );
        let around = symbol("AAPL").in_session(SessionMode::Hours24);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&around, Timeframe::HOUR_1, 10))
            .expect("bars");
        let shown: Vec<(f64, f64)> = bars.iter().map(|bar| (bar.close, bar.volume)).collect();
        // 08:00 UTC is in both: the bar is Blue Ocean's, whole.
        assert_eq!(shown, [(10.1, 2.0), (10.8, 7.0), (11.0, 5.0)]);
    }

    #[test]
    fn a_plan_without_blue_ocean_still_shows_the_exchanges_day() {
        let rig = Rig::new();
        rig.http
            .on("feed=sip", &hours_of_the_16th(&[(11, 11.0, 5.0)]));
        rig.http.fail("feed=boats", http::Error::Status(403));
        let around = symbol("AAPL").in_session(SessionMode::Hours24);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&around, Timeframe::HOUR_1, 10))
            .expect("the exchanges' bars");
        assert_eq!(bars.len(), 1);

        let rig = Rig::new();
        rig.http
            .on("feed=sip", &hours_of_the_16th(&[(11, 11.0, 5.0)]));
        rig.http.fail("feed=boats", http::Error::Status(500));
        venue(&rig)
            .fetch_candles(&CandleRequest::latest(&around, Timeframe::HOUR_1, 10))
            .expect_err("a failure is not a night without trades");
    }

    /// 30 minute bars of Monday 16 Nov 2026 stamped at these UTC times, newest first:
    /// `(hour, minute, close, volume)`.
    fn half_hours_of_the_16th(bars: &[(u32, u32, f64, f64)]) -> String {
        let bars: Vec<String> = bars
            .iter()
            .map(|(hour, minute, close, volume)| {
                format!(
                    r#"{{"t":"2026-11-16T{hour:02}:{minute:02}:00Z","o":10,"h":12,"l":9,"c":{close},"v":{volume}}}"#
                )
            })
            .collect();
        format!(r#"{{"bars":[{}]}}"#, bars.join(","))
    }

    /// New York's 11:00 on 16 Nov 2026: a half hour bar is complete on SIP when it opened before
    /// 10:14, and the session opened at 14:30 UTC.
    fn eleven_new_york(rig: &Rig) {
        rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
    }

    #[test]
    fn a_basic_plans_regular_hours_are_sips_history_and_iexs_newest_bars() {
        let rig = Rig::new();
        eleven_new_york(&rig);
        rig.http.on(
            "feed=sip",
            &half_hours_of_the_16th(&[
                (15, 30, 11.0, 300.0),
                (15, 0, 10.0, 1000.0),
                (14, 30, 9.0, 900.0),
                (14, 0, 8.0, 700.0),
            ]),
        );
        rig.http.on(
            "feed=iex",
            &half_hours_of_the_16th(&[(15, 30, 11.5, 8.0), (15, 0, 10.5, 25.0)]),
        );
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("AAPL"),
                Timeframe::MINUTE_30,
                10,
            ))
            .expect("bars");
        let shown: Vec<(f64, f64)> = bars.iter().map(|bar| (bar.close, bar.volume)).collect();
        // The 09:00 New York bar is before the open.
        assert_eq!(shown, [(9.0, 900.0), (10.0, 1000.0), (11.5, 8.0)]);
        let urls = rig.http.urls();
        assert!(
            urls[1].contains("&start=2026-11-16T15:14:00.000Z"),
            "{urls:?}"
        );
    }

    /// In the evening the newest bars Alpaca has are all after the close.
    #[test]
    fn extended_hours_do_not_count_towards_the_candles_asked() {
        let rig = Rig::new();
        rig.http.on(
            "page_token=more",
            &half_hours_of_the_16th(&[(20, 30, 9.0, 900.0)]),
        );
        let evening = half_hours_of_the_16th(&[(23, 30, 11.0, 5.0), (22, 0, 10.0, 5.0)])
            .replace("]}", r#"],"next_page_token":"more"}"#);
        rig.http.on("feed=sip", &evening);
        rig.http.on("feed=iex", r#"{"bars":null}"#);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_30,
                day_ms(2026, 11, 10),
                day_ms(2026, 11, 17),
                1,
            ))
            .expect("bars");
        let shown: Vec<f64> = bars.iter().map(|bar| bar.close).collect();
        assert_eq!(shown, [9.0]);
    }

    #[test]
    fn a_few_newest_candles_reach_back_over_the_ones_sip_had_not_finished() {
        let rig = Rig::new();
        let aapl = symbol("AAPL");
        let bar = one_bar("2026-11-13T15:00:00Z");
        rig.http
            .on("feed=sip", &bar)
            .on("feed=iex", r#"{"bars":null}"#);
        venue(&rig)
            .fetch_candles(&CandleRequest::latest(&aapl, Timeframe::MINUTE_1, 4))
            .expect("bars");
        let urls = rig.http.urls();
        // 37 bars are 36 minutes of delay and patching, asked three times over; a page holds the
        // 1260 minutes outside a session more.
        assert!(urls[0].contains("&limit=1371&"), "{urls:?}");
    }

    #[test]
    fn an_old_page_of_a_basic_plan_asks_sip_alone() {
        let rig = Rig::new();
        rig.http.on("feed=sip", &one_bar("2026-11-12T15:00:00Z"));
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_30,
                day_ms(2026, 11, 2),
                day_ms(2026, 11, 13),
                10,
            ))
            .expect("bars");
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 1, "{urls:?}");
    }

    #[test]
    fn a_day_is_the_same_whatever_hours_the_chart_shows() {
        let rig = Rig::new();
        rig.http.on("feed=sip", DAYS);
        let around = symbol("AAPL").in_session(SessionMode::Hours24);
        venue(&rig)
            .fetch_candles(&CandleRequest::latest(&around, Timeframe::DAY_1, 3))
            .expect("bars");
        assert_eq!(rig.http.urls().len(), 1);
    }
}
