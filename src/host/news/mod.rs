//! What the news panel and the charts' news markers read the feeds through: what is held is shared
//! by every window. A feed is asked again when stale while somebody looks; nothing is scheduled, so
//! what nobody looks at asks for nothing.

mod feeds;

#[cfg(test)]
mod tests;

pub use feeds::{AppFeeds, Feeds};

use crate::clock::now_ms;
use crate::model::news::feed::{self, CoinNames};
use crate::model::news::{Query, Subject};
use crate::service::keychain::key_standing::KeyStamp;
use crate::service::news::{Error, PUBLICATIONS, stream::Inbox};
use crate::service::notify::Notify;
use crate::service::stream::{Lease, Stream};
use crate::service::work_queue::{self, Pending};
use degenview_market_core::lock::lock;
use degenview_market_core::news::{Article, NewsFeed};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a page of Alpaca's is good for; its socket brings what is published meanwhile.
const ALPACA_FRESH_MS: i64 = 5 * 60_000;
/// How long a search's or a publisher's answer is good for.
const FRESH_MS: i64 = 3 * 60_000;
/// How soon a feed that failed, or had nobody signed in, is asked again.
const RETRY_MS: i64 = 60_000;
/// The longest a feed that keeps failing is left alone.
const MAX_RETRY_MS: i64 = 15 * 60_000;
/// The most answers kept; past it those looked at longest ago are forgotten.
const MOST_ASKS: usize = 200;
/// The most stories kept of a feed whose older pages nobody has asked for.
const KEPT: usize = 500;
/// The most stories kept off the socket.
const HEARD: usize = 500;
/// How long the socket outlives its last viewer, and how often a viewer comes back to keep it.
const LEASE: Duration = Duration::from_secs(30);
const RENEW: Duration = Duration::from_secs(10);

/// The markets whose news stands for the market as a whole.
const MARKET_WIDE: [&str; 6] = ["^GSPC", "^IXIC", "^DJI", "GC=F", "CL=F", "EURUSD=X"];

/// The news of one query, as far as it is known.
#[derive(Clone, Default)]
pub struct News {
    /// Newest first, each story once.
    pub articles: Arc<Vec<Article>>,
    /// Some feed has not answered at all yet.
    pub loading: bool,
    /// Every feed failed, and there is nothing to show.
    pub failed: bool,
    /// Whether older stories can be had ([`NewsHost::older`]).
    pub more: bool,
    pub loading_more: bool,
    /// The older page asked for last did not come.
    pub older_failed: bool,
}

/// One thing asked of one feed.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Ask {
    /// About these tickers, or everything for none.
    Alpaca(Vec<String>),
    Yahoo(Subject),
    Publication(NewsFeed),
}

/// What is asked for the stories of `query`.
fn asks(query: &Query) -> Vec<Ask> {
    let mut asks = Vec::new();
    let publications = || {
        PUBLICATIONS
            .iter()
            .map(|(feed, _, _)| Ask::Publication(*feed))
    };
    match query {
        Query::Everything => {
            asks.push(Ask::Alpaca(Vec::new()));
            asks.extend(MARKET_WIDE.map(|symbol| {
                Ask::Yahoo(Subject::Quoted {
                    symbol: symbol.to_owned(),
                })
            }));
            asks.extend(publications());
        }
        Query::About(subjects) => {
            let mut tickers: Vec<String> = subjects
                .iter()
                .filter_map(|subject| match subject {
                    Subject::Share { ticker } => Some(ticker.clone()),
                    _ => None,
                })
                .collect();
            tickers.sort();
            tickers.dedup();
            if !tickers.is_empty() {
                asks.push(Ask::Alpaca(tickers));
            }
            asks.extend(subjects.iter().cloned().map(Ask::Yahoo));
            // The publishers write about coins only.
            if subjects
                .iter()
                .any(|subject| matches!(subject, Subject::Coin { .. }))
            {
                asks.extend(publications());
            }
        }
    }
    asks
}

/// One answer.
#[derive(Default)]
struct Answer {
    articles: Vec<Article>,
    /// The next older page, where the feed has pages.
    next: Option<String>,
    /// Whether Alpaca had a login to ask with; `None` from the other feeds.
    signed_in: Option<bool>,
    /// Nobody was asked: no login, or a coin with no name to search for.
    skipped: bool,
}

/// What asking came to.
struct Fetched {
    /// A coin's ticker and name, learnt on the way, whatever became of the request.
    coin: Option<(String, String)>,
    answer: Result<Answer, Error>,
}

fn fetch(feeds: &dyn Feeds, ask: &Ask, page: Option<&str>) -> Fetched {
    let coin = match ask {
        Ask::Yahoo(Subject::Coin { ticker }) => {
            feeds.coin_name(ticker).map(|name| (ticker.clone(), name))
        }
        _ => None,
    };
    let answer = request(
        feeds,
        ask,
        coin.as_ref().map(|(_, name)| name.as_str()),
        page,
    );
    Fetched { coin, answer }
}

fn request(
    feeds: &dyn Feeds,
    ask: &Ask,
    coin: Option<&str>,
    page: Option<&str>,
) -> Result<Answer, Error> {
    let mut answer = Answer::default();
    match ask {
        Ask::Alpaca(tickers) => {
            let found = feeds.alpaca(tickers, page)?;
            answer.signed_in = Some(found.is_some());
            answer.skipped = found.is_none();
            if let Some(found) = found {
                answer.articles = found.articles;
                answer.next = found.next;
            }
        }
        Ask::Yahoo(subject) => match subject.search_term(coin) {
            Some(term) => {
                answer.articles = feeds.yahoo(&term)?;
                if let Subject::Coin { ticker } = subject {
                    answer
                        .articles
                        .retain(|article| feed::tags_coin(article, ticker));
                }
            }
            None => answer.skipped = true,
        },
        Ask::Publication(feed) => answer.articles = feeds.publication(*feed)?,
    }
    Ok(answer)
}

/// What is held of one [`Ask`].
#[derive(Default)]
struct Held {
    articles: Vec<Article>,
    next: Option<String>,
    /// Older pages were asked for, so `next` is theirs and nothing is dropped.
    paged: bool,
    answered: bool,
    failed: bool,
    /// The last answer came of asking nobody, so it says nothing about whether news can be had.
    skipped: bool,
    /// Failures in a row, of the newest stories and of older pages.
    failures: u32,
    older_failures: u32,
    looked_ms: i64,
    due_ms: i64,
    pending: Option<Pending<Fetched>>,
    older: Option<Pending<Fetched>>,
    /// Not before this is a failed older page asked for again.
    older_due_ms: i64,
}

impl Held {
    /// Takes the newest stories. A page with more behind it that reaches none of the held ones
    /// leaves a hole before them, so they are let go and paged for again.
    fn refresh(&mut self, articles: Vec<Article>, next: Option<String>) {
        let apart = !articles.is_empty()
            && !self.articles.is_empty()
            && !articles
                .iter()
                .any(|new| self.articles.iter().any(|held| held.id == new.id));
        if next.is_some() && apart {
            self.articles.clear();
            self.paged = false;
            self.older = None;
        }
        self.add(articles);
        if !self.paged {
            self.next = next;
        }
    }

    /// Adds `articles`, a newer copy of a story replacing the held one.
    fn add(&mut self, articles: Vec<Article>) {
        let new: HashSet<&str> = articles.iter().map(|article| article.id.as_str()).collect();
        self.articles
            .retain(|article| !new.contains(article.id.as_str()));
        self.articles.extend(articles);
        self.articles
            .sort_by_key(|article| std::cmp::Reverse(article.published_ms));
        if !self.paged {
            self.articles.truncate(KEPT);
        }
    }
}

#[derive(Default)]
struct State {
    held: HashMap<Ask, Held>,
    /// What each query last came to, and the generation it was made of.
    merged: HashMap<Query, (u64, Arc<Vec<Article>>)>,
    /// Counts changes to what is held.
    generation: u64,
    coins: CoinNames,
    signed_in: bool,
    key: Option<KeyStamp>,
    stream: Option<Stream>,
    lease: Lease,
    inbox: Inbox,
    heard: Vec<Article>,
    /// When each story dated ahead of this clock was first had.
    ahead: HashMap<String, i64>,
}

/// A cheap handle: clones share what is held.
#[derive(Clone)]
pub struct NewsHost {
    state: Arc<Mutex<State>>,
    viewers: Arc<Mutex<HashSet<egui::ViewportId>>>,
    feeds: Arc<dyn Feeds>,
}

impl Default for NewsHost {
    fn default() -> Self {
        Self::new(Arc::new(AppFeeds))
    }
}

impl NewsHost {
    pub fn new(feeds: Arc<dyn Feeds>) -> Self {
        Self {
            state: Arc::default(),
            viewers: Arc::default(),
            feeds,
        }
    }

    /// The stories of `query`, asking the feeds again where stale. With `live`, Alpaca's socket is
    /// kept open while `ctx`'s window keeps asking. The window repaints when an answer comes.
    pub fn view(&self, ctx: &egui::Context, query: &Query, live: bool) -> News {
        let now = now_ms();
        let mut state = lock(&self.state);
        lock(&self.viewers).insert(ctx.viewport_id());
        self.follow_key(&mut state);
        hear(&mut state);
        let asks = asks(query);
        let mut wait = i64::MAX;
        for ask in &asks {
            wait = wait.min(self.keep_fresh(ctx, &mut state, ask, now));
        }
        if live {
            self.listen(ctx, &mut state);
            if state.stream.is_some() {
                wait = wait.min(RENEW.as_millis() as i64);
            }
        }
        if wait < i64::MAX {
            ctx.request_repaint_after(Duration::from_millis(wait.max(0) as u64));
        }
        let articles = merged(&mut state, query, &asks);
        forget_idle(&mut state);
        let held = |ask: &Ask| state.held.get(ask);
        let alpaca = asks.iter().find(|ask| matches!(ask, Ask::Alpaca(_)));
        let alpaca = alpaca.and_then(held);
        // A failed older page may be asked for again then; nothing else would draw the window.
        if let Some(held) = alpaca.filter(|held| held.older_failures > 0 && held.older_due_ms > now)
        {
            ctx.request_repaint_after(Duration::from_millis((held.older_due_ms - now) as u64));
        }
        News {
            loading: asks
                .iter()
                .any(|ask| !held(ask).is_some_and(|h| h.answered)),
            failed: articles.is_empty() && all_failed(asks.iter().map(held)),
            more: alpaca.is_some_and(|held| held.next.is_some()),
            loading_more: alpaca.is_some_and(|held| held.older.is_some()),
            older_failed: alpaca.is_some_and(|held| held.older_failures > 0),
            articles,
        }
    }

    /// Asks for the page of stories older than the ones `query` has, if there is one.
    pub fn older(&self, ctx: &egui::Context, query: &Query) {
        let now = now_ms();
        let mut state = lock(&self.state);
        for ask in asks(query) {
            let Some(held) = state.held.get_mut(&ask) else {
                continue;
            };
            let Some(page) = held.next.clone() else {
                continue;
            };
            if held.older.is_some() || now < held.older_due_ms {
                continue;
            }
            let feeds = Arc::clone(&self.feeds);
            held.older = Some(work_queue::NEWS.start(Some(self.notify(ctx)), move || {
                fetch(feeds.as_ref(), &ask, Some(&page))
            }));
        }
    }

    /// Takes what has come for `ask`, asks again when due, and returns how long until it is.
    fn keep_fresh(&self, ctx: &egui::Context, state: &mut State, ask: &Ask, now: i64) -> i64 {
        let held = state.held.entry(ask.clone()).or_default();
        held.looked_ms = now;
        let lost = || Fetched {
            coin: None,
            answer: Err(Error("the request was lost".to_owned())),
        };
        if let Some(fetched) = held.pending.as_mut().and_then(|p| p.poll_or(lost)) {
            held.pending = None;
            held.answered = true;
            held.failed = fetched.answer.is_err();
            held.skipped = fetched.answer.as_ref().is_ok_and(|answer| answer.skipped);
            state.coins.extend(fetched.coin);
            state.generation += 1;
            match fetched.answer {
                Ok(mut answer) => {
                    date(&mut state.ahead, &mut answer.articles, now);
                    let fresh = match (ask, answer.signed_in) {
                        (_, Some(false)) => RETRY_MS,
                        (Ask::Alpaca(_), _) => ALPACA_FRESH_MS,
                        _ => FRESH_MS,
                    };
                    held.due_ms = now + fresh;
                    held.failures = 0;
                    held.refresh(answer.articles, answer.next);
                    state.signed_in = answer.signed_in.unwrap_or(state.signed_in);
                }
                Err(error) => {
                    eprintln!("DegenView: news: {ask:?}: {error}");
                    held.due_ms = now + retry_in(held.failures);
                    held.failures = held.failures.saturating_add(1);
                }
            }
        }
        if let Some(fetched) = held.older.as_mut().and_then(|p| p.poll_or(lost)) {
            held.older = None;
            state.generation += 1;
            match fetched.answer {
                Ok(answer) => {
                    held.paged = true;
                    held.older_failures = 0;
                    held.add(answer.articles);
                    held.next = answer.next;
                }
                Err(error) => {
                    eprintln!("DegenView: news: an older page of {ask:?}: {error}");
                    held.older_due_ms = now + retry_in(held.older_failures);
                    held.older_failures = held.older_failures.saturating_add(1);
                }
            }
        }
        if held.pending.is_some() {
            return i64::MAX;
        }
        if now >= held.due_ms {
            let feeds = Arc::clone(&self.feeds);
            let ask = ask.clone();
            held.pending = Some(work_queue::NEWS.start(Some(self.notify(ctx)), move || {
                fetch(feeds.as_ref(), &ask, None)
            }));
            return i64::MAX;
        }
        held.due_ms - now
    }

    /// Forgets Alpaca's answers and socket when its login changes.
    fn follow_key(&self, state: &mut State) {
        let key = self.feeds.alpaca_stamp();
        if key == state.key {
            return;
        }
        // The first look at the Keychain learns of a key that was there all along.
        let changed = state.key.is_some_and(|was| was.configured.is_some());
        state.key = key;
        if changed {
            state.held.retain(|ask, _| !matches!(ask, Ask::Alpaca(_)));
            state.stream = None;
            state.inbox = Inbox::default();
            state.heard.clear();
            state.signed_in = false;
            state.generation += 1;
        }
    }

    /// Keeps the socket open for the next [`LEASE`].
    fn listen(&self, ctx: &egui::Context, state: &mut State) {
        if !state.signed_in || state.inbox.is_refused() {
            return;
        }
        state.lease.renew(LEASE);
        if !state.stream.as_ref().is_some_and(Stream::is_running) {
            state.stream =
                self.feeds
                    .stream(state.lease.clone(), self.notify(ctx), state.inbox.clone());
        }
    }

    /// Repaints every window that has looked.
    fn notify(&self, ctx: &egui::Context) -> Notify {
        let viewers = Arc::clone(&self.viewers);
        let repaint = ctx.clone();
        Notify::new(move || {
            for viewport in lock(&viewers).drain() {
                repaint.request_repaint_of(viewport);
            }
        })
    }
}

/// Whether every feed has answered and every one that was really asked failed.
fn all_failed<'a>(held: impl Iterator<Item = Option<&'a Held>>) -> bool {
    let mut any = false;
    for held in held {
        match held {
            Some(held) if held.answered && held.skipped => {}
            Some(held) if held.answered && held.failed => any = true,
            _ => return false,
        }
    }
    any
}

/// How long after a failure a feed is asked again: twice as long after each one more in a row.
fn retry_in(failures: u32) -> i64 {
    RETRY_MS
        .saturating_mul(1 << failures.min(16))
        .min(MAX_RETRY_MS)
}

/// Keeps what is held to [`MOST_ASKS`], so a day of changing markets does not only add to it.
fn forget_idle(state: &mut State) {
    let over = state.held.len().saturating_sub(MOST_ASKS);
    if over == 0 {
        return;
    }
    let mut idle: Vec<(i64, Ask)> = state
        .held
        .iter()
        .filter(|(_, held)| held.pending.is_none() && held.older.is_none())
        .map(|(ask, held)| (held.looked_ms, ask.clone()))
        .collect();
    idle.sort_by_key(|(looked, _)| *looked);
    for (_, ask) in idle.into_iter().take(over) {
        state.held.remove(&ask);
    }
}

/// Dates what a feed says is still to come by when it was first had, and keeps it there however
/// often it is fetched: a publisher's clock running ahead would else hold its story on top, and
/// keep later ones from reading as new.
fn date(ahead: &mut HashMap<String, i64>, articles: &mut [Article], now: i64) {
    for article in articles {
        if let Some(&had) = ahead.get(&article.id) {
            article.published_ms = article.published_ms.min(had);
        } else if article.published_ms > now {
            ahead.insert(article.id.clone(), now);
            article.published_ms = now;
        }
    }
}

/// Takes what the socket has heard.
fn hear(state: &mut State) {
    let mut heard = state.inbox.take();
    date(&mut state.ahead, &mut heard, now_ms());
    if heard.is_empty() {
        return;
    }
    state.heard.splice(0..0, heard.into_iter().rev());
    state.heard.truncate(HEARD);
    state.generation += 1;
}

/// The list of `query`, made anew only when something held has changed.
fn merged(state: &mut State, query: &Query, asks: &[Ask]) -> Arc<Vec<Article>> {
    if let Some((generation, articles)) = state.merged.get(query)
        && *generation == state.generation
    {
        return Arc::clone(articles);
    }
    let held = asks
        .iter()
        .filter_map(|ask| state.held.get(ask))
        .flat_map(|held| held.articles.iter());
    let articles = Arc::new(feed::merge(
        state
            .heard
            .iter()
            .chain(held)
            .filter(|article| feed::is_about(article, query, &state.coins))
            .cloned(),
    ));
    // The lists of before are made anew when next asked for.
    let generation = state.generation;
    state.merged.retain(|_, (made, _)| *made == generation);
    state
        .merged
        .insert(query.clone(), (generation, Arc::clone(&articles)));
    articles
}
