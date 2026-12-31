//! Market news: one headline as a feed gave it. Reading feeds is `degenview-market`'s and the
//! app's; choosing and ordering what is shown is the app's model.

mod text;

pub use text::plain_text;

/// Where a headline was read from. Its publisher may be someone else: Yahoo and Alpaca carry
/// other people's stories.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum NewsFeed {
    Alpaca,
    Yahoo,
    Cointelegraph,
    TheBlock,
    Decrypt,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Article {
    /// Unique across feeds, and the same each time the feed gives the story.
    pub id: String,
    pub feed: NewsFeed,
    /// The name shown beside the headline.
    pub publisher: String,
    pub headline: String,
    /// As much of the story as the feed gives, as plain text with a blank line between
    /// paragraphs. Empty where it gives a headline alone.
    pub body: String,
    /// The story's page, `http` or `https` only ([`web_url`]), so it can be handed to a browser.
    pub url: Option<String>,
    pub published_ms: i64,
    /// The markets the feed names for the story, as it writes them (`AAPL`, `GC=F`).
    pub tickers: Vec<String>,
}

/// `url` if a browser may be handed it: a feed's text is not trusted with another scheme.
pub fn web_url(url: &str) -> Option<String> {
    let url = url.trim();
    let web = url.starts_with("https://") || url.starts_with("http://");
    let plain = !url.chars().any(|c| c.is_whitespace() || c.is_control());
    (web && plain).then(|| url.to_owned())
}

#[cfg(test)]
mod tests;
