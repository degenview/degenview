//! Polymarket's events: what search lists of them, and the busiest of the day.

use super::wire::{decode_string_array, probability};
use super::{GAMMA_BASE, Polymarket};
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::ports::http::Request;
use crate::service::market::url::encode_component;
use crate::service::market::venue::prediction::whole_dollars;
use crate::service::market::venue::search::{EventInfo, EventStats, SearchResult};
use crate::service::market::venue::search::{Found, SymbolSearch, Trending};
use serde_json::Value;

/// The search address for a trimmed query.
fn search_url(query: &str) -> String {
    format!(
        "{GAMMA_BASE}/public-search?q={}&limit_per_type=10&events_status=active",
        encode_component(query)
    )
}

impl SymbolSearch for Polymarket {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let q = query.trim().to_owned();
        if q.is_empty() {
            return Ok(Found::none());
        }
        let url = search_url(&q);
        let body = self
            .http
            .fetch(DataSource::Polymarket, &Request::get(&url))?;
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| ProviderError::malformed(DataSource::Polymarket, error))?;

        let events = value
            .get("events")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let results = events.iter().flat_map(event_results).collect();
        Ok(Found::answered(results))
    }
}

/// The first non-empty artwork URL among a Gamma object's `icon` and `image`.
fn artwork(value: &Value) -> Option<String> {
    ["icon", "image"]
        .iter()
        .filter_map(|key| value.get(*key).and_then(Value::as_str))
        .find(|url| !url.is_empty())
        .map(str::to_owned)
}

impl Polymarket {
    /// The artwork of the market behind a YES token, for rows and charts saved without any. `Err`
    /// means the lookup failed (retry soon); `Ok(None)` means the market has no artwork.
    pub fn artwork_for_token(&self, token_id: &str) -> Result<Option<String>, ()> {
        if token_id.is_empty() || !token_id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Ok(None);
        }
        let url = format!("{GAMMA_BASE}/markets?clob_token_ids={token_id}");
        let body = self.http.get(&Request::get(&url)).map_err(|_| ())?;
        let markets: Vec<Value> = serde_json::from_str(&body).map_err(|_| ())?;
        Ok(markets.first().and_then(artwork))
    }
}

/// The open markets of one Gamma event, one result per tradable YES token.
fn event_results(event: &Value) -> Vec<SearchResult> {
    let event_title = event
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let event_artwork = artwork(event);
    let stats = event_stats(event);
    let mut results = Vec::new();
    for market in event
        .get("markets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if market.get("closed").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(token_id) = decode_string_array(&market["clobTokenIds"])
            .into_iter()
            .next()
        else {
            continue;
        };
        let label = market
            .get("groupItemTitle")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| market.get("question").and_then(Value::as_str))
            .unwrap_or_default();
        if label.is_empty() {
            continue;
        }
        let price = probability(&market["bestAsk"]).or_else(|| {
            decode_string_array(&market["outcomePrices"])
                .into_iter()
                .next()
                .and_then(|text| text.parse().ok())
                .filter(|value| (0.0..=1.0).contains(value))
        });
        results.push(SearchResult {
            symbol: label.to_owned(),
            full_symbol: token_id,
            source: crate::model::DataSource::Polymarket,
            price,
            event: Some(EventInfo {
                title: event_title.to_owned(),
                image_url: artwork(market).or_else(|| event_artwork.clone()),
                series: Vec::new(),
                stats: Box::new(stats.clone()),
            }),
            base: None,
            quote: None,
            names: Default::default(),
        });
    }
    results
}

/// What Gamma says about an event: the money traded, when it ends and how it resolves.
fn event_stats(event: &Value) -> EventStats {
    let text = |key: &str| {
        event
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    EventStats {
        volume: whole_dollars(&event["volume"]),
        volume_24h: whole_dollars(&event["volume24hr"]),
        liquidity: whole_dollars(&event["liquidity"]),
        open_interest: whole_dollars(&event["openInterest"]),
        ends_at_ms: text("endDate").and_then(|date| crate::calendar::parse_timestamp(&date)),
        category: None,
        about: text("description"),
    }
}

/// The most-traded live events of the last 24 hours, flattened like search results.
impl Trending for Polymarket {
    fn fetch_trending(&self, limit: usize) -> Result<Vec<SearchResult>, ProviderError> {
        let url = format!(
            "{GAMMA_BASE}/events?active=true&closed=false&order=volume24hr&ascending=false&limit={limit}"
        );
        let body = self
            .http
            .fetch(DataSource::Polymarket, &Request::get(&url))?;
        let events: Vec<Value> = serde_json::from_str(&body)
            .map_err(|error| ProviderError::malformed(DataSource::Polymarket, error))?;
        Ok(events.iter().flat_map(event_results).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::venue::search::{Cut, Order};

    fn venue(rig: &Rig) -> Polymarket {
        Polymarket::new(&rig.context())
    }

    #[test]
    fn search_lists_the_open_choices_of_each_event_and_trending_asks_for_the_busiest() {
        let rig = Rig::new();
        let events = r#"{"events":[{"title":"Fed decision","markets":[
            {"groupItemTitle":"Cut","clobTokenIds":"[\"1\",\"2\"]","bestAsk":0.62}]}]}"#;
        rig.http.on("/public-search?q=fed", events);
        rig.http.on(
            "/events?active=true",
            r#"[{"title":"Fed decision","markets":[{"groupItemTitle":"Hold","clobTokenIds":"[\"3\"]"}]}]"#,
        );
        let polymarket = venue(&rig);
        let found = polymarket.search_tickers(" fed ").expect("hits");
        assert_eq!((found.order, found.cut), (Order::Answered, Cut::All));
        let found = found.hits;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].full_symbol, "1");
        let busiest = polymarket.fetch_trending(5).expect("events");
        assert_eq!(busiest[0].full_symbol, "3");
        assert_eq!(
            rig.http.urls(),
            [
                "https://gamma-api.polymarket.com/public-search?q=fed&limit_per_type=10&events_status=active",
                "https://gamma-api.polymarket.com/events?active=true&closed=false&order=volume24hr&ascending=false&limit=5",
            ]
        );
    }

    #[test]
    fn a_query_outside_ascii_is_escaped_in_the_search_address() {
        assert_eq!(
            search_url("比特币 & co"),
            format!(
                "{GAMMA_BASE}/public-search?q=%E6%AF%94%E7%89%B9%E5%B8%81%20%26%20co&limit_per_type=10&events_status=active"
            )
        );
    }

    #[test]
    fn artwork_lookup_refuses_ids_that_are_not_tokens() {
        let rig = Rig::new();
        let polymarket = venue(&rig);
        assert_eq!(polymarket.artwork_for_token(""), Ok(None));
        assert_eq!(polymarket.artwork_for_token("1&limit=500"), Ok(None));
        assert!(rig.http.urls().is_empty());
    }

    #[test]
    fn an_event_lists_its_open_markets_with_yes_tokens() {
        let event = serde_json::json!({"markets": [
            {"groupItemTitle": "Yes wins", "clobTokenIds": "[\"11\",\"12\"]", "bestAsk": 0.62},
            {"question": "Closed one", "closed": true, "clobTokenIds": "[\"21\"]"},
            {"question": "No tokens"},
        ]});
        let results = super::event_results(&event);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].symbol, "Yes wins");
        assert_eq!(results[0].full_symbol, "11");
        assert_eq!(results[0].price, Some(0.62));
    }

    #[test]
    fn a_choice_carries_its_event_title_and_nearest_artwork() {
        let event = serde_json::json!({
            "title": "Fed decision",
            "icon": "https://img/event.png",
            "markets": [
                {"groupItemTitle": "Cut", "clobTokenIds": "[\"1\"]", "image": "https://img/cut.png"},
                {"groupItemTitle": "Hold", "clobTokenIds": "[\"2\"]", "icon": ""},
            ],
        });
        let results = super::event_results(&event);
        let event_of = |index: usize| results[index].event.clone().expect("event");
        assert_eq!(event_of(0).title, "Fed decision");
        assert_eq!(
            event_of(0).image_url.as_deref(),
            Some("https://img/cut.png")
        );
        assert_eq!(
            event_of(1).image_url.as_deref(),
            Some("https://img/event.png")
        );
    }

    #[test]
    fn an_event_carries_what_gamma_says_about_it() {
        let event = serde_json::json!({
            "title": "Fed Decision",
            "volume": 31625166.69, "volume24hr": "4615987.7", "liquidity": 1834558.05,
            "openInterest": 5149829.2, "endDate": "2026-12-10T04:59:00Z",
            "description": "  How the FED decides.  ",
            "markets": [{"groupItemTitle": "Hold", "clobTokenIds": "[\"11\"]", "bestAsk": 0.5}],
        });
        let results = super::event_results(&event);
        let stats = &results[0].event.as_ref().expect("event").stats;
        assert_eq!(stats.volume, Some(31_625_167));
        assert_eq!(stats.volume_24h, Some(4_615_988));
        assert_eq!(stats.liquidity, Some(1_834_558));
        assert_eq!(stats.open_interest, Some(5_149_829));
        assert_eq!(stats.about.as_deref(), Some("How the FED decides."));
        assert_eq!(
            stats.ends_at_ms,
            crate::calendar::parse_timestamp("2026-12-10 04:59")
        );
        // An event that says nothing has nothing.
        let bare = super::event_results(&serde_json::json!({"markets": [
            {"groupItemTitle": "Yes", "clobTokenIds": "[\"1\"]"}
        ]}));
        assert!(bare[0].event.as_ref().expect("event").stats.is_empty());
    }
}
