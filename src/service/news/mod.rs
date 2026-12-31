//! The news feeds' requests. Alpaca and Yahoo answer through their venues; the crypto publishers'
//! RSS feeds are read here. Everything blocks: [`crate::host::news`] runs it on workers.

pub mod rss;
pub mod stream;
#[cfg(test)]
mod tests;

use crate::model::news::{Subject, subject};
use crate::service::discovery::coin_index;
use crate::service::discovery::names::stock_company;
use crate::service::net::http::{self, Retry};
use degenview_market::alpaca::NewsPage;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::DataSource;
use degenview_market_core::market::well_known;
use degenview_market_core::news::{Article, NewsFeed};

/// The publishers read over RSS, with where each one's feed is.
pub const PUBLICATIONS: [(NewsFeed, &str, &str); 3] = [
    (
        NewsFeed::Cointelegraph,
        "Cointelegraph",
        "https://cointelegraph.com/rss",
    ),
    (
        NewsFeed::TheBlock,
        "The Block",
        "https://www.theblock.co/rss.xml",
    ),
    (NewsFeed::Decrypt, "Decrypt", "https://decrypt.co/feed"),
];

/// Why a feed could not be read. The panel says only that news could not be loaded; this is for
/// the log.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

/// A page of Alpaca's news about `symbols` (all of it for none); `None` with nobody signed in.
pub fn alpaca(symbols: &[String], page: Option<&str>) -> Result<Option<NewsPage>, Error> {
    signed_in(crate::service::wiring::venues().alpaca.news(symbols, page))
}

/// Whether anybody is signed in is the venue's to say: it takes the keys and sign-ins that charts
/// use, the environment's too.
fn signed_in<T>(answer: Result<T, ProviderError>) -> Result<Option<T>, Error> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(error) if error.kind == ErrorKind::MissingKey => Ok(None),
        Err(error) => Err(failure(error)),
    }
}

/// What the feeds can be asked about a market, with what the app knows of its name. Does not block,
/// so a frame may ask.
pub fn subject_of(source: DataSource, symbol: &str) -> Option<Subject> {
    let known = if source == DataSource::CoinGecko {
        coin_index::cached_symbol_for_id(symbol)
    } else {
        stock_company(source, symbol)
    };
    subject(source, symbol, known.as_deref())
}

/// What Yahoo's search finds written about `query`.
pub fn yahoo(query: &str) -> Result<Vec<Article>, Error> {
    crate::service::wiring::venues()
        .yahoo
        .news(query)
        .map_err(failure)
}

/// A venue's failure, for the log: it has no words of its own.
fn failure(error: ProviderError) -> Error {
    Error(format!("{error:?}"))
}

/// The stories a publisher's feed holds now.
pub fn publication(feed: NewsFeed) -> Result<Vec<Article>, Error> {
    let Some((_, publisher, url)) = PUBLICATIONS.iter().find(|(of, _, _)| *of == feed) else {
        return Err(Error(format!("{feed:?} publishes no feed")));
    };
    let xml =
        http::get_text(url, &[], Retry::Transient).map_err(|error| Error(error.to_string()))?;
    rss::parse(feed, publisher, &xml)
        .ok_or_else(|| Error(format!("{publisher}'s answer is no feed")))
}

/// What the coin trading as `ticker` is called, where the app knows.
pub fn coin_name(ticker: &str) -> Option<String> {
    well_known::COINS
        .iter()
        .find(|coin| coin.ticker == ticker)
        .map(|coin| coin.name.to_owned())
        .or_else(|| {
            crate::service::discovery::names::load_coins()
                .by_symbol(ticker)
                .and_then(|coin| coin.name.clone())
        })
}
