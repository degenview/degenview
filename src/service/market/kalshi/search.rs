//! Kalshi's series list, and the search over it: the series that match a query, then the open
//! events of each.

use super::wire::probability;
use super::{BASE_URL, Kalshi};
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::Request;
use crate::service::market::venue::prediction::whole_dollars;
use crate::service::market::venue::search::{EventInfo, EventStats, SearchResult};
use crate::service::market::venue::search::{Found, SymbolSearch};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(super) struct Series {
    ticker: String,
    title: String,
    category: String,
    tags: Vec<String>,
}

pub(super) type SeriesStore = Mutex<Option<(Instant, Vec<Series>)>>;

impl Kalshi {
    /// The series list is one unpaginated request (~18 MB), held in memory for 12 hours.
    fn series_list(&self) -> Result<Vec<Series>, ProviderError> {
        if let Some((fetched, list)) = self.series.lock().ok().and_then(|guard| guard.clone())
            && fetched.elapsed() < Duration::from_secs(12 * 3_600)
        {
            return Ok(list);
        }

        let url = format!("{BASE_URL}/series");
        let body = self.http.fetch(
            DataSource::Kalshi,
            &Request::get(&url).max_body_bytes(32 * 1024 * 1024),
        )?;
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| ProviderError::malformed(DataSource::Kalshi, error))?;

        let list: Vec<Series> = value
            .get("series")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|series| {
                let ticker = series.get("ticker").and_then(Value::as_str)?.to_owned();
                let title = series
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if title.is_empty() {
                    return None;
                }
                let category = series
                    .get("category")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let tags = series
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                Some(Series {
                    ticker,
                    title,
                    category,
                    tags,
                })
            })
            .collect();

        if let Ok(mut guard) = self.series.lock() {
            *guard = Some((Instant::now(), list.clone()));
        }
        Ok(list)
    }

    fn open_events(&self, series: &str) -> Result<Vec<Value>, ProviderError> {
        let url = format!(
            "{BASE_URL}/events?series_ticker={series}&status=open&with_nested_markets=true&limit=20"
        );
        let body = self.http.fetch(DataSource::Kalshi, &Request::get(&url))?;
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| ProviderError::malformed(DataSource::Kalshi, error))?;
        Ok(value
            .get("events")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .to_vec())
    }
}

fn rank_series(series: &[Series], query: &str, limit: usize) -> Vec<Series> {
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let phrase = words.join(" ");

    let mut scored: Vec<(i64, Series)> = Vec::new();
    for item in series {
        let title = item.title.to_lowercase();
        let ticker = item.ticker.to_lowercase();
        let mut haystack = format!("{title} {ticker} {}", item.category.to_lowercase());
        for tag in &item.tags {
            haystack.push(' ');
            haystack.push_str(&tag.to_lowercase());
        }
        if !words.iter().all(|word| haystack.contains(word)) {
            continue;
        }
        let score = if title.starts_with(&phrase) {
            0
        } else if title.contains(&format!(" {phrase}")) {
            1
        } else if ticker.starts_with(&phrase) || ticker.starts_with(&format!("kx{phrase}")) {
            2
        } else if title.contains(&phrase) {
            3
        } else {
            4
        };
        scored.push((score, item.clone()));
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.title.len().cmp(&b.1.title.len()))
            .then_with(|| a.1.ticker.cmp(&b.1.ticker))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, series)| series)
        .collect()
}

impl SymbolSearch for Kalshi {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let q = query.trim().to_owned();
        if q.is_empty() {
            return Ok(Found::none());
        }
        let series = self.series_list()?;
        let matches = rank_series(&series, &q, 8);

        let mut results = Vec::new();
        for matched in matches {
            for event in self.open_events(&matched.ticker)? {
                let series_ticker = event
                    .get("series_ticker")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| matched.ticker.clone());
                let event_title = event
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|title| !title.is_empty())
                    .unwrap_or(&matched.title)
                    .to_owned();
                let markets = event
                    .get("markets")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let tradable: Vec<&Value> = markets
                    .iter()
                    .filter(|market| market.get("status").and_then(Value::as_str) == Some("active"))
                    .collect();
                let is_single = tradable.len() == 1;
                let stats = event_stats(&event, &tradable);

                for market in tradable {
                    let Some(market_ticker) = market.get("ticker").and_then(Value::as_str) else {
                        continue;
                    };
                    let short = market
                        .get("yes_sub_title")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let label = if is_single {
                        market.get("title").and_then(Value::as_str).or(short)
                    } else {
                        short.or_else(|| market.get("title").and_then(Value::as_str))
                    }
                    .unwrap_or_default();
                    if label.is_empty() {
                        continue;
                    }
                    let ask = probability(&market["yes_ask_dollars"]).filter(|p| *p > 0.0);
                    let price = ask.or_else(|| probability(&market["last_price_dollars"]));
                    results.push(SearchResult {
                        symbol: label.to_owned(),
                        full_symbol: format!("{series_ticker}/{market_ticker}"),
                        source: crate::model::DataSource::Kalshi,
                        price,
                        event: Some(EventInfo {
                            title: event_title.clone(),
                            image_url: None,
                            series: Vec::new(),
                            stats: Box::new(stats.clone()),
                        }),
                        base: None,
                        quote: None,
                        names: Default::default(),
                    });
                }
            }
        }
        Ok(Found::answered(results))
    }
}

/// What Kalshi says about an event, summed over its open markets: the contracts traded and held,
/// and the first close.
fn event_stats(event: &Value, markets: &[&Value]) -> EventStats {
    let total = |key: &str| {
        markets
            .iter()
            .filter_map(|market| whole_dollars(&market[key]))
            .reduce(|sum, each| sum + each)
    };
    EventStats {
        volume: total("volume_fp"),
        volume_24h: total("volume_24h_fp"),
        liquidity: None,
        open_interest: total("open_interest_fp"),
        ends_at_ms: markets
            .iter()
            .filter_map(|market| market.get("close_time").and_then(Value::as_str))
            .filter_map(crate::calendar::parse_timestamp)
            .min(),
        category: event
            .get("category")
            .and_then(Value::as_str)
            .filter(|category| !category.is_empty())
            .map(str::to_owned),
        about: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::venue::search::{Cut, Order};

    fn venue(rig: &Rig) -> Kalshi {
        Kalshi::new(&rig.context())
    }

    const MARKET: &str = "KXBTC/KXBTC-26NOV16-T100";

    #[test]
    fn search_reads_the_series_list_once_and_the_open_events_of_each_match() {
        let rig = Rig::new();
        rig.http.on(
            "/series",
            r#"{"series":[{"ticker":"KXBTC","title":"Bitcoin price","category":"Crypto","tags":["BTC"]},
                          {"ticker":"KXRAIN","title":"Rain in Paris","category":"Weather"}]}"#,
        );
        let events = r#"{"events":[{"series_ticker":"KXBTC","title":"Bitcoin on Nov 16","category":"Crypto","markets":[
            {"ticker":"KXBTC-26NOV16-T100","status":"active","title":"Above 100k?","yes_sub_title":"100k","yes_ask_dollars":"0.5600"}
        ]}]}"#;
        rig.http.on("/events?series_ticker=KXBTC", events);
        rig.http.on("/events?series_ticker=KXBTC", events);
        let kalshi = venue(&rig);
        let found = kalshi.search_tickers("bitcoin").expect("hits");
        assert_eq!((found.order, found.cut), (Order::Answered, Cut::All));
        let found = found.hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].full_symbol, MARKET);
        assert_eq!(found[0].price, Some(0.56));
        kalshi.search_tickers("btc").expect("hits");
        let sent = rig.http.sent();
        let series: Vec<_> = sent
            .iter()
            .filter(|sent| sent.url.ends_with("/series"))
            .collect();
        assert_eq!(series.len(), 1, "{:?}", rig.http.urls());
        assert_eq!(series[0].max_body_bytes, Some(32 * 1024 * 1024));
        assert_eq!(sent.len(), 3);
    }

    #[test]
    fn ranks_series_by_prefix_then_length() {
        let series = vec![
            Series {
                ticker: "KXFEDDEC26".into(),
                title: "Fed decision".into(),
                category: "Economics".into(),
                tags: vec![],
            },
            Series {
                ticker: "KXBTCDEC26".into(),
                title: "Bitcoin above $100k".into(),
                category: "Crypto".into(),
                tags: vec![],
            },
        ];
        let ranked = rank_series(&series, "fed", 8);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].ticker, "KXFEDDEC26");
    }

    #[test]
    fn an_events_figures_add_up_over_its_open_markets_and_end_at_the_first_close() {
        let event = serde_json::json!({"category": "Economics"});
        let a = serde_json::json!({"volume_fp": "100.5", "volume_24h_fp": "10", "open_interest_fp": "40",
            "close_time": "2026-12-10T04:59:00Z"});
        let b = serde_json::json!({"volume_fp": "200", "close_time": "2026-11-30T00:00:00Z"});
        let stats = event_stats(&event, &[&a, &b]);
        assert_eq!(stats.volume, Some(301));
        assert_eq!(stats.volume_24h, Some(10));
        assert_eq!(stats.open_interest, Some(40));
        assert_eq!(stats.liquidity, None);
        assert_eq!(stats.category.as_deref(), Some("Economics"));
        assert_eq!(
            stats.ends_at_ms,
            crate::calendar::parse_timestamp("2026-11-30 00:00")
        );
    }
}
