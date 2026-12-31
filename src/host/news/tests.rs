use super::*;
use degenview_market::alpaca::NewsPage;
use std::time::Instant;

/// Feeds that answer from memory: Alpaca has two pages, Yahoo one story, the publishers none.
#[derive(Default)]
struct Fake {
    signed_out: bool,
    broken: bool,
    coin: Option<String>,
    revision: Mutex<u64>,
    asked: Mutex<Vec<String>>,
}

fn story(id: &str, feed: NewsFeed, published_ms: i64) -> Article {
    Article {
        id: id.to_owned(),
        feed,
        publisher: "p".to_owned(),
        headline: id.to_owned(),
        body: String::new(),
        url: None,
        published_ms,
        tickers: vec!["AAPL".to_owned()],
    }
}

impl Feeds for Fake {
    fn alpaca(&self, _: &[String], page: Option<&str>) -> Result<Option<NewsPage>, Error> {
        lock(&self.asked).push(format!("alpaca {page:?}"));
        if self.signed_out {
            return Ok(None);
        }
        if self.broken {
            return Err(Error("down".to_owned()));
        }
        let (id, published_ms, next) = match page {
            None => ("new", 200, Some("2".to_owned())),
            Some(_) => ("old", 100, None),
        };
        Ok(Some(NewsPage {
            articles: vec![story(id, NewsFeed::Alpaca, published_ms)],
            next,
        }))
    }

    fn yahoo(&self, term: &str) -> Result<Vec<Article>, Error> {
        lock(&self.asked).push(format!("yahoo {term}"));
        if self.broken {
            return Err(Error("down".to_owned()));
        }
        Ok(vec![story("searched", NewsFeed::Yahoo, 150)])
    }

    fn publication(&self, _: NewsFeed) -> Result<Vec<Article>, Error> {
        Ok(Vec::new())
    }

    fn coin_name(&self, _: &str) -> Option<String> {
        self.coin.clone()
    }

    fn alpaca_stamp(&self) -> Option<KeyStamp> {
        Some(KeyStamp {
            configured: Some(!self.signed_out),
            run: 1,
            revision: *lock(&self.revision),
        })
    }

    fn stream(&self, _: Lease, _: Notify, _: Inbox) -> Option<Stream> {
        None
    }
}

fn apple() -> Query {
    Query::about([Subject::Share {
        ticker: "AAPL".to_owned(),
    }])
    .expect("a query")
}

/// Looks again and again, as frames would, until `done`.
fn look_until(host: &NewsHost, ctx: &egui::Context, done: impl Fn(&News) -> bool) -> News {
    let started = Instant::now();
    loop {
        let news = host.view(ctx, &apple(), false);
        if done(&news) {
            return news;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ids(news: &News) -> Vec<&str> {
    news.articles.iter().map(|a| a.id.as_str()).collect()
}

#[test]
fn every_feed_of_a_share_is_asked_once_and_older_pages_on_demand() {
    let fake = Arc::new(Fake::default());
    let host = NewsHost::new(fake.clone());
    let ctx = egui::Context::default();
    assert!(host.view(&ctx, &apple(), false).loading);
    let news = look_until(&host, &ctx, |news| !news.loading);
    assert_eq!(ids(&news), ["new", "searched"]);
    assert!(news.more);
    host.older(&ctx, &apple());
    let news = look_until(&host, &ctx, |news| news.articles.len() == 3);
    assert_eq!(ids(&news), ["new", "searched", "old"]);
    assert!(!news.more);
    let mut asked = lock(&fake.asked).clone();
    asked.sort();
    assert_eq!(asked, ["alpaca None", "alpaca Some(\"2\")", "yahoo AAPL"]);
}

#[test]
fn a_list_without_alpaca_still_has_the_other_feeds() {
    let host = NewsHost::new(Arc::new(Fake {
        signed_out: true,
        ..Fake::default()
    }));
    let ctx = egui::Context::default();
    let news = look_until(&host, &ctx, |news| !news.loading);
    assert_eq!(ids(&news), ["searched"]);
    assert!(!news.failed && !news.more);
}

#[test]
fn a_list_no_feed_could_fill_says_so_signed_in_or_not() {
    for signed_out in [false, true] {
        let host = NewsHost::new(Arc::new(Fake {
            broken: true,
            signed_out,
            ..Fake::default()
        }));
        let ctx = egui::Context::default();
        // Signed out, Alpaca's login is not asked about, so the fake answers without failing.
        let news = look_until(&host, &ctx, |news| !news.loading);
        assert!(news.failed, "signed out: {signed_out}");
    }
}

#[test]
fn a_coins_name_is_learnt_though_the_search_for_it_fails() {
    let fake = Fake {
        broken: true,
        coin: Some("Bitcoin".to_owned()),
        ..Fake::default()
    };
    let ask = Ask::Yahoo(Subject::Coin {
        ticker: "BTC".to_owned(),
    });
    let fetched = fetch(&fake, &ask, None);
    assert!(fetched.answer.is_err());
    assert_eq!(fetched.coin, Some(("BTC".to_owned(), "Bitcoin".to_owned())));
}

#[test]
fn a_newest_page_that_reaches_nothing_held_starts_the_list_over() {
    let page = |ids: &[(&str, i64)]| -> Vec<Article> {
        ids.iter()
            .map(|(id, at)| story(id, NewsFeed::Alpaca, *at))
            .collect()
    };
    let held_ids =
        |held: &Held| -> Vec<String> { held.articles.iter().map(|a| a.id.clone()).collect() };
    let mut held = Held::default();
    held.refresh(page(&[("b", 2), ("a", 1)]), Some("2".to_owned()));
    held.paged = true;
    held.next = Some("9".to_owned());
    // It reaches `b`: what was paged for stays.
    held.refresh(page(&[("c", 3), ("b", 2)]), Some("2".to_owned()));
    assert_eq!(held_ids(&held), ["c", "b", "a"]);
    assert_eq!(held.next.as_deref(), Some("9"));
    // It reaches nothing: between it and `c` are stories only paging finds.
    held.refresh(page(&[("z", 90), ("y", 80)]), Some("2".to_owned()));
    assert_eq!(held_ids(&held), ["z", "y"]);
    assert_eq!(held.next.as_deref(), Some("2"));
    assert!(!held.paged);
}

#[test]
fn a_story_dated_ahead_of_this_clock_is_dated_by_when_it_was_had() {
    let mut ahead = HashMap::new();
    let mut stories = [
        story("late", NewsFeed::Yahoo, 500),
        story("now", NewsFeed::Yahoo, 90),
    ];
    date(&mut ahead, &mut stories, 100);
    assert_eq!(stories.map(|a| a.published_ms), [100, 90]);
    // Fetched again later it has not moved, even once its stamp is in the past.
    for now in [200, 900] {
        let mut again = [story("late", NewsFeed::Yahoo, 500)];
        date(&mut ahead, &mut again, now);
        assert_eq!(again[0].published_ms, 100);
    }
}

#[test]
fn another_login_asks_alpaca_again() {
    let fake = Arc::new(Fake::default());
    let host = NewsHost::new(fake.clone());
    let ctx = egui::Context::default();
    look_until(&host, &ctx, |news| !news.loading);
    *lock(&fake.revision) += 1;
    look_until(&host, &ctx, |news| !news.loading);
    let asked = lock(&fake.asked);
    assert_eq!(
        asked.iter().filter(|a| *a == "alpaca None").count(),
        2,
        "{asked:?}"
    );
}

#[test]
fn the_market_as_a_whole_is_asked_of_every_feed() {
    let asks = asks(&Query::Everything);
    assert!(asks.contains(&Ask::Alpaca(Vec::new())));
    assert!(asks.contains(&Ask::Publication(NewsFeed::Decrypt)));
    assert!(asks.iter().any(|ask| matches!(ask, Ask::Yahoo(_))));
}

#[test]
fn a_feed_that_keeps_failing_is_asked_ever_more_rarely() {
    assert_eq!(retry_in(0), RETRY_MS);
    assert_eq!(retry_in(1), 2 * RETRY_MS);
    assert_eq!(retry_in(u32::MAX), MAX_RETRY_MS);
}

#[test]
fn the_answers_looked_at_longest_ago_are_forgotten_first() {
    let mut state = State::default();
    for at in 0..MOST_ASKS + 2 {
        let held = Held {
            looked_ms: at as i64,
            ..Held::default()
        };
        state.held.insert(Ask::Alpaca(vec![at.to_string()]), held);
    }
    forget_idle(&mut state);
    assert_eq!(state.held.len(), MOST_ASKS);
    assert!(state.held.values().all(|held| held.looked_ms >= 2));
}
