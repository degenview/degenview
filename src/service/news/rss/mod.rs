//! A publisher's RSS 2.0 feed as stories. Only the feed's own summary is taken, never the full
//! article some feeds also carry: the story links to its publisher for that.

#[cfg(test)]
mod tests;

use degenview_market_core::news::{Article, NewsFeed, plain_text, web_url};

/// The stories of the feed `xml`; `None` when it is not one. An item without a headline or a
/// publication time is left out.
pub fn parse(feed: NewsFeed, publisher: &str, xml: &str) -> Option<Vec<Article>> {
    let document = roxmltree::Document::parse(xml.trim_start()).ok()?;
    let channel = document
        .root_element()
        .children()
        .find(|node| node.has_tag_name("channel"))?;
    let stories = channel
        .children()
        .filter(|node| node.has_tag_name("item"))
        .filter_map(|item| {
            // The plain `title`, not a namespaced one such as `media:title`.
            let text = |tag: &str| -> String {
                item.children()
                    .find(|node| {
                        node.tag_name().name() == tag && node.tag_name().namespace().is_none()
                    })
                    .and_then(|node| node.text())
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            };
            let headline = plain_text(&text("title")).replace('\n', " ");
            let published_ms = jiff::fmt::rfc2822::parse(&text("pubDate"))
                .ok()?
                .timestamp()
                .as_millisecond();
            let link = text("link");
            let id = match text("guid") {
                guid if guid.is_empty() => link.clone(),
                guid => guid,
            };
            (!headline.is_empty() && !id.is_empty()).then(|| Article {
                id: format!("{feed:?}:{id}"),
                feed,
                publisher: publisher.to_owned(),
                headline,
                body: plain_text(&text("description")),
                url: web_url(&link),
                published_ms,
                tickers: Vec::new(),
            })
        })
        .collect();
    Some(stories)
}
