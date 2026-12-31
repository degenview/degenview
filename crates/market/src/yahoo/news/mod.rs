//! Yahoo Finance's headlines: the `news` of `v1/finance/search`, with no key. It answers one page of
//! at most 50 stories, newest first, for a ticker (`AAPL`, `GC=F`, `EURUSD=X`, `^GSPC`) or a name
//! (`bitcoin`; a coin's ticker finds nothing), and has no way to older ones and no socket.
//!
//! Measured 2026-12-30: `SIE.DE` and `BTC-USD` answer no stories.
//!
//! The request carries no crumb: with one, `bitcoin` answers no stories and without it 48 (measured
//! 2026-12-31; `AAPL`, `ethereum` and `GC=F` answer the same either way).

use super::Yahoo;
use super::auth::Auth;
use super::wire::{LIST_STATUSES, SEARCH_URL, json};
use crate::error::ProviderError;
use degenview_market_core::DataSource;
use degenview_market_core::news::{Article, NewsFeed, plain_text, web_url};
use serde_json::Value;

const COUNT: usize = 50;
/// The latest publication time taken for one, the end of the year 9999 in seconds: what lies past
/// it is no date, and overflows the arithmetic of those that read it.
const LAST_TIME: i64 = 253_402_300_799;

impl Yahoo {
    /// The newest stories about `query`; see the module for what it finds.
    pub fn news(&self, query: &str) -> Result<Vec<Article>, ProviderError> {
        let url = format!(
            "{SEARCH_URL}?q={}&quotesCount=0&newsCount={COUNT}&listsCount=0",
            crate::url::encode_component(query)
        );
        let body = self.send(&url, Auth::Cookie, LIST_STATUSES)?;
        parse(&body)
    }
}

fn parse(body: &str) -> Result<Vec<Article>, ProviderError> {
    let value = json(body)?;
    let stories = value
        .get("news")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no news"))?;
    Ok(stories.iter().filter_map(article).collect())
}

fn article(story: &Value) -> Option<Article> {
    let text = |key: &str| story.get(key).and_then(Value::as_str).unwrap_or_default();
    let id = text("uuid");
    let headline = plain_text(text("title"));
    let published = story
        .get("providerPublishTime")
        .and_then(Value::as_i64)
        .filter(|seconds| (0..=LAST_TIME).contains(seconds))?;
    if id.is_empty() || headline.is_empty() {
        return None;
    }
    let publisher = match text("publisher") {
        "" => "Yahoo Finance",
        publisher => publisher,
    };
    Some(Article {
        id: format!("yahoo:{id}"),
        feed: NewsFeed::Yahoo,
        publisher: publisher.to_owned(),
        headline,
        body: String::new(),
        url: web_url(text("link")),
        published_ms: published * 1_000,
        tickers: story
            .get("relatedTickers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    })
}

#[cfg(test)]
mod tests;
