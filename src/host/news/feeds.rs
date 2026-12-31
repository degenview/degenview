//! Where [`super::NewsHost`] gets its stories: the app's feeds, or a test's.

use crate::service::keychain::api_keys;
use crate::service::keychain::key_standing::KeyStamp;
use crate::service::news::{self, Error, stream};
use crate::service::notify::Notify;
use crate::service::stream::{Lease, Stream};
use degenview_market::alpaca::NewsPage;
use degenview_market_core::DataSource;
use degenview_market_core::news::{Article, NewsFeed};

/// The feeds, as the host asks them. All but [`Self::alpaca_stamp`] and [`Self::stream`] block.
pub trait Feeds: Send + Sync {
    /// `None` with nobody signed in to Alpaca.
    fn alpaca(&self, tickers: &[String], page: Option<&str>) -> Result<Option<NewsPage>, Error>;
    fn yahoo(&self, term: &str) -> Result<Vec<Article>, Error>;
    fn publication(&self, feed: NewsFeed) -> Result<Vec<Article>, Error>;
    fn coin_name(&self, ticker: &str) -> Option<String>;
    /// How Alpaca's login stands, readable on a frame.
    fn alpaca_stamp(&self) -> Option<KeyStamp>;
    /// Alpaca's socket, where there is one.
    fn stream(&self, lease: Lease, repaint: Notify, inbox: stream::Inbox) -> Option<Stream>;
}

/// The feeds of the running app.
pub struct AppFeeds;

impl Feeds for AppFeeds {
    fn alpaca(&self, tickers: &[String], page: Option<&str>) -> Result<Option<NewsPage>, Error> {
        news::alpaca(tickers, page)
    }

    fn yahoo(&self, term: &str) -> Result<Vec<Article>, Error> {
        news::yahoo(term)
    }

    fn publication(&self, feed: NewsFeed) -> Result<Vec<Article>, Error> {
        news::publication(feed)
    }

    fn coin_name(&self, ticker: &str) -> Option<String> {
        news::coin_name(ticker)
    }

    fn alpaca_stamp(&self) -> Option<KeyStamp> {
        api_keys::key_stamp(DataSource::Alpaca)
    }

    fn stream(&self, lease: Lease, repaint: Notify, inbox: stream::Inbox) -> Option<Stream> {
        Some(stream::open(lease, repaint, inbox))
    }
}
