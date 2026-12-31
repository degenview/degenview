//! Alpaca's news: `/v1beta1/news`, newest first and paged by a token, and its socket,
//! `wss://stream.data.alpaca.markets/v1beta1/news`, which sends each story as it is published.
//! Both are signed with the user's login and are on every plan.
//!
//! Measured 2026-12-30 on a free account: at most 50 stories a page (more is refused), the stories
//! are `fiscal.ai`'s about shares (no coin or currency is named), and the oldest is of April 2026.

use super::Alpaca;
use super::wire::ACCOUNT_STATUSES;
use crate::error::ProviderError;
use crate::ports::credentials::AlpacaAuth;
use crate::ports::http::Request;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::news::{Article, NewsFeed, plain_text, web_url};
use serde_json::{Value, json};
use std::time::Duration;

const NEWS_URL: &str = "https://data.alpaca.markets/v1beta1/news";
const STREAM_URL: &str = "wss://stream.data.alpaca.markets/v1beta1/news";
const STREAM_HOST: &str = "stream.data.alpaca.markets";
/// The most Alpaca gives in one page.
const PAGE: usize = 50;
/// News is silent for minutes on end; a connection that has really gone is the ping's to find.
const MAX_SILENCE: Duration = Duration::from_secs(24 * 60 * 60);

/// Stories newest first, and what to ask for the ones before them.
#[derive(Debug, Default)]
pub struct NewsPage {
    pub articles: Vec<Article>,
    pub next: Option<String>,
}

impl Alpaca {
    /// The stories about any of `symbols` (every story for none), from `page` on.
    pub fn news(&self, symbols: &[String], page: Option<&str>) -> Result<NewsPage, ProviderError> {
        let auth = self.auth()?;
        let mut url = format!("{NEWS_URL}?limit={PAGE}&include_content=true&sort=desc");
        if !symbols.is_empty() {
            let symbols = crate::url::encode_component(&symbols.join(","));
            url.push_str(&format!("&symbols={symbols}"));
        }
        if let Some(page) = page {
            let page = crate::url::encode_component(page);
            url.push_str(&format!("&page_token={page}"));
        }
        let body = self.http.fetch(
            DataSource::Alpaca,
            &Request::get(&url)
                .headers(&auth.headers())
                .statuses(ACCOUNT_STATUSES),
        )?;
        parse_page(&body)
    }

    /// The socket of every story, or `None` without a login. It is one connection whatever is
    /// looked at: the reader picks its stories.
    pub fn news_stream(&self) -> Option<Session> {
        let auth = self.credentials.alpaca()?;
        Some(session(&auth))
    }
}

fn session(auth: &AlpacaAuth) -> Session {
    let login = match auth {
        AlpacaAuth::Keys { key_id, secret } => {
            json!({"action": "auth", "key": key_id, "secret": secret})
        }
        AlpacaAuth::Token { bearer } => json!({
            "action": "auth",
            "key": "oauth",
            "secret": bearer.strip_prefix("Bearer ").unwrap_or(bearer),
        }),
    };
    Session {
        url: STREAM_URL.to_owned(),
        host: STREAM_HOST.to_owned(),
        port: 443,
        subscribe: vec![
            login.to_string(),
            json!({"action": "subscribe", "news": ["*"]}).to_string(),
        ],
        message_gap: None,
        after: None,
        max_data_silence: MAX_SILENCE,
        keepalive: Keepalive::Frame,
    }
}

fn parse_page(body: &str) -> Result<NewsPage, ProviderError> {
    let value = json(DataSource::Alpaca, body)?;
    let stories = value
        .get("news")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Alpaca, "no news"))?;
    Ok(NewsPage {
        articles: stories.iter().filter_map(article).collect(),
        next: value
            .get("next_page_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_owned),
    })
}

/// The stories of one message of the socket: an array whose stories are of type `n`.
pub fn news_of_message(text: &str) -> Vec<Article> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message.get("T").and_then(Value::as_str) == Some("n"))
        .filter_map(article)
        .collect()
}

/// Whether a message refuses the connection for good: the login (402) or the plan (409). Anything
/// else is worth trying again.
pub fn news_refused(text: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    value.as_array().into_iter().flatten().any(|message| {
        message.get("T").and_then(Value::as_str) == Some("error")
            && matches!(message.get("code").and_then(Value::as_u64), Some(402 | 409))
    })
}

fn article(story: &Value) -> Option<Article> {
    let text = |key: &str| story.get(key).and_then(Value::as_str).unwrap_or_default();
    let id = story.get("id").and_then(Value::as_u64)?;
    let headline = plain_text(text("headline"));
    let published_ms = parse_iso8601(text("created_at"))?;
    if headline.is_empty() {
        return None;
    }
    let body = match plain_text(text("content")) {
        content if content.is_empty() => plain_text(text("summary")),
        content => content,
    };
    Some(Article {
        id: format!("alpaca:{id}"),
        feed: NewsFeed::Alpaca,
        publisher: publisher(text("source")),
        headline,
        body,
        url: web_url(text("url")),
        published_ms,
        tickers: story
            .get("symbols")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    })
}

/// The publisher's name from Alpaca's feed code (`benzinga`).
fn publisher(source: &str) -> String {
    match source {
        "" => "Alpaca".to_owned(),
        "benzinga" => "Benzinga".to_owned(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests;
