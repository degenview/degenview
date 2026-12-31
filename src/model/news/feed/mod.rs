//! Stories of several feeds as one list: each once, newest first, those about what was asked.

#[cfg(test)]
mod tests;

use super::subject::without_yahoo_id;
use super::{Query, Subject};
use degenview_market_core::news::{Article, NewsFeed};
use std::collections::{HashMap, HashSet};

/// How close two feeds publish what is one story.
const SAME_STORY_MS: i64 = 24 * 3_600_000;
/// The age past which a chart marks no news.
const LATEST_MS: i64 = 24 * 3_600_000;
/// Coins whose names begin with another coin's: a headline naming one is not about the other.
const NAMESAKES: [&str; 5] = [
    "Bitcoin Cash",
    "Bitcoin Gold",
    "Bitcoin SV",
    "Ethereum Classic",
    "Ethereum Name Service",
];

/// Tickers that headlines write in capitals for something else.
const WORDS: [&str; 16] = [
    "ACT", "ALL", "API", "CEO", "CPI", "DAO", "ETF", "FED", "GAS", "GDP", "IPO", "NFT", "ONE",
    "SEC", "USA", "USD",
];

/// The names feeds write a coin by, by its ticker.
pub type CoinNames = HashMap<String, String>;

/// Whether `article` is about one of `query`'s markets. Alpaca names them and Yahoo answers for
/// them; a publisher's feed says nothing, so its headline is read.
pub fn is_about(article: &Article, query: &Query, names: &CoinNames) -> bool {
    let Query::About(subjects) = query else {
        return true;
    };
    subjects.iter().any(|subject| match article.feed {
        NewsFeed::Alpaca => match subject {
            Subject::Share { ticker } => names_ticker(article, ticker),
            _ => false,
        },
        // Yahoo's answers are kept per question, so they are matched by who asked.
        NewsFeed::Yahoo => true,
        NewsFeed::Cointelegraph | NewsFeed::TheBlock | NewsFeed::Decrypt => match subject {
            Subject::Coin { ticker } => mentions(&article.headline, ticker, names.get(ticker)),
            _ => false,
        },
    })
}

fn names_ticker(article: &Article, ticker: &str) -> bool {
    article
        .tickers
        .iter()
        .any(|named| named.eq_ignore_ascii_case(ticker))
}

/// Whether a headline names a coin: its name, as a word of its own that does not begin another
/// coin's name, or its ticker as written (`LINK`, not `link`). A ticker of one or two letters
/// (`U.S.` would be the coins `U` and `S`), or one of [`WORDS`], counts only when marked as a
/// ticker: `$S`, `(S)`.
///
/// A name is written as a name, with its capital (`Graph`, not `the graph`), and a short one is not
/// the end of a compound (`Quantum-Safe`). Publishers write the currencies named `…coin` small
/// (`bitcoin`, `spot-bitcoin`), so those are asked for neither.
pub fn mentions(headline: &str, ticker: &str, name: Option<&String>) -> bool {
    let marked = headline.contains(&format!("({ticker})"))
        || headline
            .split(|c: char| !c.is_alphanumeric() && c != '$')
            .any(|word| word.strip_prefix('$') == Some(ticker));
    let text = headline;
    let headline = words(text);
    let plain = ticker.len() > 2 && !WORDS.contains(&ticker) && ticker != "AI";
    if marked || plain && headline.iter().any(|&(_, word)| word == ticker) {
        return true;
    }
    let Some(name) = name else {
        return false;
    };
    let name: Vec<&str> = words(name).into_iter().map(|(_, word)| word).collect();
    let Some(&last) = name.last() else {
        return false;
    };
    let begins = |at: usize, phrase: &[&str]| {
        headline.len() - at >= phrase.len()
            && headline[at..]
                .iter()
                .zip(phrase)
                .all(|(&(_, a), b)| a.to_lowercase() == b.to_lowercase())
    };
    let namesakes: Vec<Vec<&str>> = NAMESAKES
        .iter()
        .map(|other| words(other).into_iter().map(|(_, word)| word).collect())
        .filter(|other: &Vec<&str>| {
            other.len() > name.len()
                && other
                    .iter()
                    .zip(&name)
                    .all(|(a, b)| a.to_lowercase() == b.to_lowercase())
        })
        .collect();
    let currency = name
        .iter()
        .any(|word| word.to_lowercase().ends_with("coin"));
    let capital = |word: &str| word.starts_with(char::is_uppercase);
    let short = name.len() == 1 && last.chars().count() <= 4;
    (0..headline.len()).any(|at| {
        begins(at, &name)
            && !namesakes.iter().any(|other| begins(at, other))
            && (currency
                || (capital(headline[at + name.len() - 1].1) || !capital(last))
                    && !(short && text[..headline[at].0].ends_with(['-', '‐', '‑'])))
    })
}

/// The words of `text`, each with where it begins.
fn words(text: &str) -> Vec<(usize, &str)> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
        .collect()
}

/// Whether Yahoo tags `article` with the coin trading as `ticker` (`SUI-USD`, `SUI20947-USD`). Its
/// search by a coin's name also answers a company of that name or ticker.
pub fn tags_coin(article: &Article, ticker: &str) -> bool {
    article.tickers.iter().any(|tag| {
        tag.strip_suffix("-USD")
            .is_some_and(|base| without_yahoo_id(base).eq_ignore_ascii_case(ticker))
    })
}

/// `articles` newest first, each once. A story two feeds carry is kept as the one with more of it,
/// listed at the first of their publications.
pub fn merge(articles: impl IntoIterator<Item = Article>) -> Vec<Article> {
    let mut all: Vec<Article> = articles.into_iter().collect();
    // Fullest first among those of one moment, so the kept copy is the one worth opening.
    all.sort_by(|a, b| {
        b.published_ms
            .cmp(&a.published_ms)
            .then_with(|| b.body.len().cmp(&a.body.len()))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut ids = HashSet::new();
    // By headline: where the story is kept, and when its newest copy appeared. The window is
    // measured from that one, or a headline that comes back daily would be one story forever.
    let mut headlines: HashMap<String, (usize, i64)> = HashMap::new();
    let mut kept: Vec<Article> = Vec::with_capacity(all.len());
    for article in all {
        if !ids.insert(article.id.clone()) {
            continue;
        }
        let key: String = article
            .headline
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match headlines.get(&key).copied() {
            Some((at, newest))
                if !key.is_empty() && newest - article.published_ms <= SAME_STORY_MS =>
            {
                let mut other = article;
                if other.body.len() > kept[at].body.len() {
                    std::mem::swap(&mut kept[at], &mut other);
                }
                kept[at].published_ms = kept[at].published_ms.min(other.published_ms);
                if kept[at].tickers.is_empty() {
                    kept[at].tickers = other.tickers;
                }
            }
            _ => {
                headlines.insert(key, (kept.len(), article.published_ms));
                kept.push(article);
            }
        }
    }
    kept.sort_by(|a, b| {
        b.published_ms
            .cmp(&a.published_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    kept
}

/// The story a chart's marker shows: the newest of `articles`, which come newest first, if it is
/// of the last day.
pub fn latest<'a>(
    articles: impl IntoIterator<Item = &'a Article>,
    now_ms: i64,
) -> Option<&'a Article> {
    articles
        .into_iter()
        .next()
        .filter(|article| now_ms - article.published_ms <= LATEST_MS)
}
