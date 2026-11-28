mod quotes;

use super::candles::plan;
use super::catalog::Catalog;
use super::catalog::search::WIDE_HITS;
use super::ports::clock::Clock;
use super::ports::context::MarketContext;
use super::ports::credentials::Credentials;
use super::ports::http::{Http, Request};
use super::venue::Venue;
use super::venue::candles::{CandleRange, CandleSource};
use super::venue::info::{Caching, VenueInfo};
use super::venue::quotes::QuoteSource;
use super::venue::search::SymbolSearch;
use crate::model::market::bucket;
use crate::model::market::feed::AlpacaFeed;
use crate::model::{DataSource, Kline, Listing, TimeUnit, Timeframe};
use crate::service::market::error::{ErrorKind, Statuses};
use crate::service::market::ports::http::Retry;
use crate::service::{ProviderError, SearchResult, rank_results};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

const BARS_URL: &str = "https://data.alpaca.markets/v2/stocks";
const DAY_MS: i64 = 86_400_000;
/// How far behind real time the free plan serves SIP data. A SIP request ending later than this
/// is refused on that plan, one without an end is silently cut here. A minute of margin over
/// Alpaca's 15.
const SIP_DELAY_MS: i64 = 16 * 60_000;

pub struct Alpaca {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    credentials: Arc<dyn Credentials>,
    /// Every tradable asset (the response is tens of megabytes), downloaded at most once a day.
    pub(super) catalog: Catalog<Asset>,
}

impl Alpaca {
    pub fn new(context: &MarketContext) -> Self {
        Self {
            http: context.http.clone(),
            clock: context.clock.clone(),
            credentials: context.credentials.clone(),
            catalog: Catalog::new(Listing::spot(DataSource::Alpaca), "catalog_alpaca", context),
        }
    }

    /// The saved key id and secret.
    fn keys(&self) -> Result<(String, String), ProviderError> {
        self.credentials.alpaca().ok_or(ProviderError::new(
            DataSource::Alpaca,
            ErrorKind::MissingKey,
        ))
    }
}

/// What the statuses of a request that names symbols mean at Alpaca (IEX bars, snapshots): a 400
/// names a symbol it does not know, a 401 or 403 refuses the keys.
pub(in crate::service) const MARKET_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

/// The same for bars of the SIP feed, where a 403 is not the keys: the keys are fine and the Basic
/// plan does not include data that recent (see `bars_window`).
const SIP_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::NotInPlan),
];

/// What the statuses of a bars request mean: they depend on the feed it asks for.
fn bars_statuses(feed: AlpacaFeed) -> Statuses {
    match feed {
        AlpacaFeed::Sip => SIP_STATUSES,
        AlpacaFeed::Iex => MARKET_STATUSES,
    }
}

/// A request that names no symbol (the asset list, Test Connection): a 401 or 403 refuses the keys
/// and a 400 says nothing about any market.
const ACCOUNT_STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

impl Alpaca {
    /// Settings ▸ Alpaca ▸ Test Connection: one bar of one stock, asked for with the given keys
    /// (the ones typed in the fields, saved or not), which is what stock charts need the keys for.
    pub fn test_connection(&self, key_id: &str, secret_key: &str) -> Result<(), ProviderError> {
        let url = format!("{BARS_URL}/AAPL/bars?timeframe=1Day&limit=1&feed=iex");
        self.http
            .fetch(
                DataSource::Alpaca,
                &Request::get(&url)
                    .headers(&[
                        ("APCA-API-KEY-ID", key_id.trim()),
                        ("APCA-API-SECRET-KEY", secret_key.trim()),
                    ])
                    .retry(Retry::Never)
                    .statuses(ACCOUNT_STATUSES),
            )
            .map(|_| ())
    }
}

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

/// Where a request for the newest `requested` bars of `timeframe` starts looking: far enough
/// back to hold them through the gaps between sessions, and never before Alpaca's data begins.
fn lookback_start_ms(timeframe: Timeframe, requested: i64, now_ms: i64) -> i64 {
    let span =
        (timeframe.nominal_ms() as f64 * requested.max(1) as f64 * gap_factor(timeframe)) as i64;
    (now_ms - span.max(min_lookback_ms(timeframe))).max(EARLIEST_MS)
}

impl CandleSource for Alpaca {
    fn fetch_klines(
        &self,
        symbol: &str,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        let plan = plan(DataSource::Alpaca, timeframe)?;
        let requested = plan.base_count(limit as usize).min(MAX_BARS);
        let since = lookback_start_ms(plan.base(), requested as i64, self.clock.now_ms());
        let bars = self.fetch_bars(symbol, plan.base(), since, None, requested)?;
        Ok(plan.shape_since(bars, requested, since, limit as usize))
    }
}

impl CandleRange for Alpaca {
    fn fetch_klines_range(
        &self,
        symbol: &str,
        timeframe: Timeframe,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let plan = plan(DataSource::Alpaca, timeframe)?;
        // Alpaca's data starts in the 2010s; an earlier start only costs it a refusal.
        let start = start_ms.max(EARLIEST_MS);
        let requested = plan.base_count(max).min(MAX_BARS);
        let bars: Vec<Kline> = self
            .fetch_bars(symbol, plan.base(), start, Some(end_ms), requested)?
            .into_iter()
            .filter(|bar| bar.open_time < end_ms)
            .collect();
        Ok(plan.shape_since(bars, requested, start, max))
    }
}

impl SymbolSearch for Alpaca {
    fn search_tickers(&self, query: &str) -> Result<Vec<SearchResult>, ProviderError> {
        // Credentials first: with none saved, a cached list must not make search seem available.
        let (key, secret) = self.keys()?;
        let assets = self.catalog.get(|| self.download_assets(&key, &secret))?;

        let needle = query.trim().to_uppercase();
        let results: Vec<SearchResult> = assets
            .iter()
            .filter(|asset| {
                asset.symbol.to_uppercase().contains(&needle)
                    || asset.name.to_uppercase().contains(&needle)
            })
            .map(|asset| {
                SearchResult::new(
                    crate::model::DataSource::Alpaca,
                    format!(
                        "{}{}{}",
                        asset.symbol,
                        crate::service::NAME_SEPARATOR,
                        asset.name
                    ),
                    asset.symbol.clone(),
                )
            })
            .collect();
        Ok(rank_results(results, query)
            .into_iter()
            .take(WIDE_HITS)
            .collect())
    }
}

static INFO: VenueInfo = VenueInfo {
    id: DataSource::Alpaca,
    caching: Caching::Always(Duration::ZERO),
    pace: None,
};

impl Venue for Alpaca {
    fn info(&self) -> &'static VenueInfo {
        &INFO
    }

    fn candles(&self) -> &dyn CandleSource {
        self
    }

    fn candle_range(&self) -> Option<&dyn CandleRange> {
        Some(self)
    }

    fn search(&self) -> &dyn SymbolSearch {
        self
    }

    fn quotes(&self) -> Option<&dyn QuoteSource> {
        Some(self)
    }
}

/// One tradable US equity from `/v2/assets`: all the search needs of it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Asset {
    symbol: String,
    name: String,
}

impl Alpaca {
    fn download_assets(&self, key: &str, secret: &str) -> Result<Vec<Asset>, ProviderError> {
        let url = "https://paper-api.alpaca.markets/v2/assets?status=active&asset_class=us_equity";
        let body = self.http.fetch(
            DataSource::Alpaca,
            &Request::get(url)
                .headers(&[("APCA-API-KEY-ID", key), ("APCA-API-SECRET-KEY", secret)])
                .max_body_bytes(32 * 1024 * 1024)
                .statuses(ACCOUNT_STATUSES),
        )?;
        parse_assets(&body)
    }
}

fn parse_assets(body: &str) -> Result<Vec<Asset>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Alpaca, error))?;
    Ok(value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|asset| asset.get("tradable").and_then(Value::as_bool) == Some(true))
        .filter_map(|asset| {
            Some(Asset {
                symbol: asset.get("symbol")?.as_str()?.to_owned(),
                name: asset.get("name")?.as_str()?.to_owned(),
            })
        })
        .collect())
}

/// 2000-01-01.
const EARLIEST_MS: i64 = 946_684_800_000;

/// The window a request on `feed` asks Alpaca for, as `(start, end)`; `None` when no request is
/// worth making: the caller's range is empty (`end` not after `start`), or a SIP `start` falls
/// inside the free plan's delay.
///
/// Alpaca refuses a SIP `start` that recent on the free plan (403, with or without an `end`,
/// measured on `1Day` and `1Min`). SIP only serves bars of a day and longer, and such a bar opens
/// at the session start, so a bar opening at or after a `start` in the last minutes does not exist
/// yet on any plan: skipping the request loses nothing.
///
/// A SIP `end` inside the free plan's delay is refused (403), so it is left out and Alpaca applies
/// the account's own entitlement: real time on a paid plan, cut at the delay on Basic. Capping the
/// `end` instead would hold a paid account 16 minutes behind, and differently from a request with
/// no `end`. The caller drops the bars its range does not hold.
fn bars_window(
    feed: AlpacaFeed,
    start_ms: i64,
    end_ms: Option<i64>,
    now_ms: i64,
) -> Option<(i64, Option<i64>)> {
    if end_ms.is_some_and(|end| end <= start_ms) {
        return None;
    }
    if feed == AlpacaFeed::Sip && start_ms > now_ms - SIP_DELAY_MS {
        return None;
    }
    let end = match (feed, end_ms) {
        (AlpacaFeed::Sip, Some(end)) if end > now_ms - SIP_DELAY_MS => None,
        (_, end) => end,
    };
    Some((start_ms, end))
}

impl Alpaca {
    /// The newest `limit` bars of `bar` that open from `start_ms` to `end_ms` (or now), oldest
    /// first.
    fn fetch_bars(
        &self,
        symbol: &str,
        bar: Timeframe,
        start_ms: i64,
        end_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let (key, secret) = self.keys()?;
        let feed = AlpacaFeed::for_bars(bar);
        let Some((start, end)) = bars_window(feed, start_ms, end_ms, self.clock.now_ms()) else {
            return Ok(Vec::new());
        };
        let mut url = format!(
            "{BARS_URL}/{}/bars?timeframe={}&start={}&limit={}&adjustment=all&feed={}&sort=desc",
            symbol.to_uppercase(),
            token(bar),
            crate::format::iso8601(start),
            limit.clamp(1, MAX_BARS),
            feed.query()
        );
        if let Some(end) = end {
            url.push_str(&format!("&end={}", crate::format::iso8601(end)));
        }
        let body = self.http.fetch(
            DataSource::Alpaca,
            &Request::get(&url)
                .headers(&[("APCA-API-KEY-ID", &key), ("APCA-API-SECRET-KEY", &secret)])
                .statuses(bars_statuses(feed)),
        )?;
        let mut bars = parse_bars(&body, bar)?;
        // The newest page of a market with no bars at all is an error; an older page with none is
        // the start of its history.
        if bars.is_empty() && end_ms.is_none() {
            return Err(ProviderError::new(
                DataSource::Alpaca,
                ErrorKind::NotOnFeed {
                    symbol: symbol.to_uppercase(),
                    feed: feed.query().to_uppercase(),
                },
            ));
        }
        bars.sort_by_key(|candle| candle.open_time);
        Ok(bars)
    }
}

/// `{"bars": [{"t": ISO, "o", "h", "l", "c", "v", "vw"}]}` newest first.
fn parse_bars(body: &str, length: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Alpaca, error))?;
    let bars = value
        .get("bars")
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
    Ok(out)
}

/// Alpaca stamps ISO-8601 with optional fractional seconds; milliseconds are plenty.
fn parse_iso8601(text: &str) -> Option<i64> {
    let text = text.trim_end_matches('Z');
    let (date, time) = text.split_once('T')?;
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    let mut t = time.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let minute: i64 = t.next()?.parse().ok()?;
    let second: i64 = t.next()?.split('.').next()?.parse().ok()?;
    let days = crate::format::days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3_600 + minute * 60 + second) * 1_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::ports::http;

    fn venue(rig: &Rig) -> Alpaca {
        rig.credentials.save_alpaca("key-id", "secret");
        Alpaca::new(&rig.context())
    }

    const KEY_HEADERS: [(&str, &str); 2] = [
        ("APCA-API-KEY-ID", "key-id"),
        ("APCA-API-SECRET-KEY", "secret"),
    ];

    fn headers_of(sent: &crate::service::market::ports::fakes::Sent) -> Vec<(&str, &str)> {
        sent.headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    /// Three daily bars, newest first, as Alpaca answers `sort=desc`.
    const DAYS: &str = r#"{"bars":[
        {"t":"2026-11-13T05:00:00Z","o":3,"h":4,"l":2.5,"c":3.5,"v":30},
        {"t":"2026-11-12T05:00:00Z","o":2,"h":3,"l":1.5,"c":2.5,"v":20},
        {"t":"2026-11-11T05:00:00Z","o":1,"h":2,"l":0.5,"c":1.5,"v":10}
    ],"next_page_token":null}"#;

    #[test]
    fn without_saved_keys_nothing_is_asked_and_the_key_is_what_is_missing() {
        let rig = Rig::new();
        let alpaca = Alpaca::new(&rig.context());
        assert_eq!(
            alpaca
                .fetch_klines("AAPL", Timeframe::DAY_1, 3)
                .unwrap_err()
                .kind,
            ErrorKind::MissingKey
        );
        assert_eq!(
            alpaca.search_tickers("apple").unwrap_err().kind,
            ErrorKind::MissingKey
        );
        assert!(rig.http.urls().is_empty());
    }

    #[test]
    fn the_newest_bars_are_one_request_signed_with_the_saved_keys_and_come_back_oldest_first() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        let bars = venue(&rig)
            .fetch_klines("aapl", Timeframe::DAY_1, 3)
            .expect("bars");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        // The clock stands at noon on 2026-11-16 and three daily bars are looked for six days back
        // (two days a bar, for the weekends between sessions).
        assert_eq!(
            sent[0].url,
            "https://data.alpaca.markets/v2/stocks/AAPL/bars?timeframe=1Day\
             &start=2026-11-10T12:00:00.000Z&limit=3&adjustment=all&feed=sip&sort=desc"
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

    #[test]
    fn a_range_names_both_ends_and_keeps_what_opens_inside_it() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        let (start, end) = (day_ms(2026, 11, 10), day_ms(2026, 11, 13));
        let bars = venue(&rig)
            .fetch_klines_range("AAPL", Timeframe::DAY_1, start, end, 10)
            .expect("bars");
        let url = rig.http.urls().remove(0);
        assert!(
            url.contains(&format!("&start={}", crate::format::iso8601(start))),
            "{url}"
        );
        assert!(
            url.ends_with(&format!("&end={}", crate::format::iso8601(end))),
            "{url}"
        );
        // The bar that opens at 05:00 on the 13th is after the range's end.
        assert_eq!(bars.len(), 2);
    }

    #[test]
    fn a_market_with_no_bars_is_an_error_for_the_newest_page_and_the_start_for_an_older_one() {
        let rig = Rig::new();
        rig.http.on("/ZZZZ/bars?", r#"{"bars":null}"#);
        let alpaca = venue(&rig);
        assert_eq!(
            alpaca
                .fetch_klines("zzzz", Timeframe::DAY_1, 3)
                .unwrap_err()
                .kind,
            ErrorKind::NotOnFeed {
                symbol: "ZZZZ".to_owned(),
                feed: "SIP".to_owned()
            }
        );
        rig.http.on("/ZZZZ/bars?", r#"{"bars":null}"#);
        let older = alpaca
            .fetch_klines_range(
                "ZZZZ",
                Timeframe::DAY_1,
                day_ms(2026, 1, 1),
                day_ms(2026, 2, 1),
                10,
            )
            .expect("an older page");
        assert!(older.is_empty());
    }

    #[test]
    fn what_alpaca_refuses_is_told_by_kind() {
        let kind_of = |status| {
            let rig = Rig::new();
            rig.http.fail("/bars?", http::Error::Status(status));
            venue(&rig)
                .fetch_klines("AAPL", Timeframe::DAY_1, 3)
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
    fn the_asset_list_is_downloaded_once_a_day_with_the_keys_and_a_limit_of_its_own() {
        let rig = Rig::new();
        rig.http.on(
            "/v2/assets?",
            r#"[{"symbol":"AAPL","name":"Apple Inc. Common Stock","tradable":true},
                {"symbol":"HALT","name":"Halted Corp","tradable":false}]"#,
        );
        let found = venue(&rig).search_tickers("apple").expect("hits");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].full_symbol, "AAPL");
        venue(&rig).search_tickers("aapl").expect("hits");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://paper-api.alpaca.markets/v2/assets?status=active&asset_class=us_equity"
        );
        assert_eq!(headers_of(&sent[0]), KEY_HEADERS);
        assert_eq!(sent[0].max_body_bytes, Some(32 * 1024 * 1024));
    }

    #[test]
    fn a_connection_test_sends_the_keys_it_is_given_trimmed_and_asks_once() {
        let rig = Rig::new();
        rig.http.on("/AAPL/bars?", DAYS);
        Alpaca::new(&rig.context())
            .test_connection(" key-id ", " secret\n")
            .expect("a connection");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://data.alpaca.markets/v2/stocks/AAPL/bars?timeframe=1Day&limit=1&feed=iex"
        );
        assert_eq!(headers_of(&sent[0]), KEY_HEADERS);
        assert_eq!(sent[0].retry, http::Retry::Never);
        assert_eq!(rig.credentials.alpaca_lookups(), 0);
    }

    #[test]
    fn the_catalog_keeps_only_tradable_named_assets() {
        let body = r#"[
            {"symbol":"AAPL","name":"Apple Inc. Common Stock","tradable":true},
            {"symbol":"HALT","name":"Halted Corp","tradable":false},
            {"symbol":"NONAME","tradable":true}
        ]"#;
        let assets = parse_assets(body).expect("assets");
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].symbol, "AAPL");
        assert_eq!(assets[0].name, "Apple Inc. Common Stock");
        assert!(parse_assets("[").is_err());
    }

    #[test]
    fn parses_iso_timestamps() {
        assert_eq!(
            parse_iso8601("2026-10-09T00:00:00Z"),
            Some(1_791_504_000_000)
        );
        assert_eq!(
            parse_iso8601("2026-10-09T00:00:00.123456Z"),
            Some(1_791_504_000_000)
        );
    }

    #[test]
    fn folds_monthly_into_quarterly() {
        let jan = crate::format::days_from_civil(2026, 1, 1) * 86_400_000;
        let feb = crate::format::days_from_civil(2026, 2, 1) * 86_400_000;
        let apr = crate::format::days_from_civil(2026, 4, 1) * 86_400_000;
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
        crate::format::days_from_civil(year, month, day) * DAY_MS
    }

    fn one_bar(time: &str) -> String {
        format!(r#"{{"bars":[{{"t":"{time}","o":1,"h":2,"l":0.5,"c":1.5,"v":10}}]}}"#)
    }

    #[test]
    fn an_hourly_bar_closes_a_millisecond_before_the_next_hour() {
        let bars = parse_bars(&one_bar("2026-10-09T14:00:00Z"), Timeframe::HOUR_1).unwrap();
        assert_eq!(bars[0].close_time, bars[0].open_time + 3_600_000 - 1);
    }

    #[test]
    fn a_daily_bar_keeps_alpacas_new_york_midnight_offset() {
        let bars = parse_bars(&one_bar("2026-10-09T04:00:00Z"), Timeframe::DAY_1).unwrap();
        assert_eq!(bars[0].open_time, day_ms(2026, 10, 9) + 4 * 3_600_000);
        assert_eq!(bars[0].close_time, day_ms(2026, 10, 10) + 4 * 3_600_000 - 1);
    }

    #[test]
    fn a_monthly_bar_closes_before_the_next_month_opens() {
        let bars = parse_bars(&one_bar("2026-11-01T04:00:00Z"), Timeframe::MONTH_1).unwrap();
        assert_eq!(bars[0].close_time, day_ms(2026, 12, 1) + 4 * 3_600_000 - 1);
        let february = parse_bars(&one_bar("2024-02-01T05:00:00Z"), Timeframe::MONTH_1).unwrap();
        assert_eq!(
            february[0].close_time,
            day_ms(2024, 3, 1) + 5 * 3_600_000 - 1,
            "a leap February has 29 days"
        );
        let december = parse_bars(&one_bar("2026-12-01T05:00:00Z"), Timeframe::MONTH_1).unwrap();
        assert_eq!(
            december[0].close_time,
            day_ms(2027, 1, 1) + 5 * 3_600_000 - 1
        );
    }

    #[test]
    fn a_weekly_bar_spans_seven_days() {
        let bars = parse_bars(&one_bar("2026-10-05T04:00:00Z"), Timeframe::WEEK_1).unwrap();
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
        parse_bars(
            &format!(r#"{{"bars":[{}]}}"#, bars.join(",")),
            Timeframe::new(30, TimeUnit::Minute).unwrap(),
        )
        .unwrap()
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
        parse_bars(
            &format!(r#"{{"bars":[{}]}}"#, bars.join(",")),
            Timeframe::new(30, TimeUnit::Minute).unwrap(),
        )
        .unwrap()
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
    fn an_early_close_is_not_modelled_so_its_last_bucket_still_ends_at_the_full_close() {
        // 28 Nov 2025 closed at 13:00. Candles stop there; a bucket still closes at 16:00.
        let thirty = 30 * 60_000;
        let open = day_ms(2025, 11, 28) + 14 * 3_600_000 + 30 * 60_000;
        let bars: Vec<Kline> = (0..7)
            .map(|index| Kline {
                open_time: open + index * thirty,
                close_time: open + (index + 1) * thirty - 1,
                open: 1.0,
                high: 2.0,
                low: 0.5,
                close: 1.5,
                volume: 10.0,
            })
            .collect();
        let four = plan(
            DataSource::Alpaca,
            Timeframe::new(4, TimeUnit::Hour).unwrap(),
        )
        .unwrap();
        let shown = four.shape_since(bars, 1_000, day_ms(2025, 11, 28), 10);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].open_time, open);
        assert_eq!(shown[0].volume, 70.0);
        // TradingView closes this candle at 13:00; here it is the 09:30 to 13:30 candle's end.
        assert_eq!(shown[0].close_time, open + 4 * 3_600_000 - 1);
    }

    #[test]
    fn the_newest_few_intraday_bars_look_back_over_a_long_weekend() {
        let now = day_ms(2026, 10, 12) + 12 * 3_600_000;
        let start = lookback_start_ms(Timeframe::HOUR_1, 4, now);
        assert_eq!(now - start, 7 * DAY_MS);
        let daily = lookback_start_ms(Timeframe::DAY_1, 4, now);
        assert_eq!(now - daily, 8 * DAY_MS);
    }

    #[test]
    fn a_deep_lookback_stops_where_alpacas_data_begins() {
        let now = day_ms(2026, 10, 12);
        assert_eq!(
            lookback_start_ms(Timeframe::MONTH_1, 6_012, now),
            EARLIEST_MS
        );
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
                bars_window(AlpacaFeed::Sip, start, Some(end), now()),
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
            bars_window(AlpacaFeed::Sip, start, Some(older), now()),
            Some((start, Some(older)))
        );
        assert_eq!(
            bars_window(AlpacaFeed::Sip, start, None, now()),
            Some((start, None))
        );
        assert_eq!(
            bars_window(AlpacaFeed::Iex, start, Some(now()), now()),
            Some((start, Some(now())))
        );
    }

    #[test]
    fn a_sip_start_inside_the_delay_asks_for_nothing() {
        // The free plan answers 403 to these, with an end or without one.
        for start in [now() - 5 * MINUTE_MS, now() - SIP_DELAY_MS + 1, now()] {
            for end in [None, Some(now())] {
                assert_eq!(
                    bars_window(AlpacaFeed::Sip, start, end, now()),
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
            bars_window(AlpacaFeed::Sip, start, None, now()),
            Some((start, None))
        );
        let recent = now() - MINUTE_MS;
        assert_eq!(
            bars_window(AlpacaFeed::Iex, recent, None, now()),
            Some((recent, None))
        );
    }

    #[test]
    fn an_empty_range_asks_for_nothing() {
        let start = now() - DAY_MS;
        assert_eq!(
            bars_window(AlpacaFeed::Sip, start, Some(start), now()),
            None
        );
        assert_eq!(
            bars_window(AlpacaFeed::Iex, start, Some(start - 1), now()),
            None
        );
        assert_eq!(
            bars_window(
                AlpacaFeed::Sip,
                now() - 10 * MINUTE_MS,
                Some(now() - 17 * MINUTE_MS),
                now()
            ),
            None
        );
    }

    fn status_means(statuses: Statuses, code: u16) -> ErrorKind {
        use crate::service::market::ports::http::Error;
        ProviderError::http_with(DataSource::Alpaca, statuses, Error::Status(code)).kind
    }

    #[test]
    fn a_403_is_the_plan_for_sip_bars_and_the_keys_everywhere_else() {
        // Basic refuses data that recent with a key that is fine.
        assert_eq!(
            status_means(super::bars_statuses(AlpacaFeed::Sip), 403),
            ErrorKind::NotInPlan
        );
        for statuses in [
            super::bars_statuses(AlpacaFeed::Iex),
            super::MARKET_STATUSES,
            super::ACCOUNT_STATUSES,
        ] {
            assert_eq!(status_means(statuses, 403), ErrorKind::Unauthorized);
            assert_eq!(status_means(statuses, 401), ErrorKind::Unauthorized);
        }
        assert_eq!(
            status_means(super::bars_statuses(AlpacaFeed::Sip), 401),
            ErrorKind::Unauthorized
        );
    }

    #[test]
    fn a_400_names_an_unknown_symbol_only_where_one_was_asked_for() {
        for feed in [AlpacaFeed::Iex, AlpacaFeed::Sip] {
            assert_eq!(
                status_means(super::bars_statuses(feed), 400),
                ErrorKind::UnknownSymbol
            );
        }
        assert_eq!(
            status_means(super::MARKET_STATUSES, 400),
            ErrorKind::UnknownSymbol
        );
        // The asset list and Test Connection name none.
        assert_eq!(
            status_means(super::ACCOUNT_STATUSES, 400),
            ErrorKind::Transport(crate::service::market::ports::http::Error::Status(400))
        );
    }
}
