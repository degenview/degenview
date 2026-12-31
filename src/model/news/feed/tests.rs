use super::*;

fn story(id: &str, feed: NewsFeed, headline: &str, published_ms: i64, body: &str) -> Article {
    Article {
        id: id.to_owned(),
        feed,
        publisher: "p".to_owned(),
        headline: headline.to_owned(),
        body: body.to_owned(),
        url: None,
        published_ms,
        tickers: Vec::new(),
    }
}

fn ids(articles: &[Article]) -> Vec<&str> {
    articles.iter().map(|article| article.id.as_str()).collect()
}

#[test]
fn stories_are_listed_once_newest_first() {
    let mut fuller = story("b", NewsFeed::Alpaca, "Apple rises!", 1_000, "The story.");
    fuller.tickers = vec!["AAPL".to_owned()];
    let merged = merge([
        story("a", NewsFeed::Yahoo, "apple rises", 2_000, ""),
        story("c", NewsFeed::Yahoo, "Older", 500, ""),
        fuller,
        story("c", NewsFeed::Yahoo, "Older", 500, ""),
    ]);
    // The fuller copy of one story, listed at its first publication.
    assert_eq!(ids(&merged), ["b", "c"]);
    assert_eq!(merged[0].published_ms, 1_000);
    assert_eq!(merged[0].tickers, ["AAPL"]);
    // The same when the fuller copy is the later one.
    let merged = merge([
        story("late", NewsFeed::Alpaca, "Apple rises", 2_000, "The story."),
        story("early", NewsFeed::Yahoo, "Apple rises", 1_000, ""),
    ]);
    assert_eq!(ids(&merged), ["late"]);
    assert_eq!(merged[0].published_ms, 1_000);
}

#[test]
fn the_same_headline_a_day_later_is_another_story() {
    let merged = merge([
        story(
            "a",
            NewsFeed::Yahoo,
            "Market wrap",
            SAME_STORY_MS + 2_000,
            "",
        ),
        story("b", NewsFeed::Yahoo, "Market wrap", 1_000, ""),
    ]);
    assert_eq!(ids(&merged), ["a", "b"]);
}

#[test]
fn a_coin_is_found_by_ticker_as_written_or_by_name() {
    let name = "Chainlink".to_owned();
    assert!(mentions("LINK rallies", "LINK", Some(&name)));
    assert!(mentions("Why CHAINLINK rallies", "LINK", Some(&name)));
    assert!(!mentions("A link to the past", "LINK", Some(&name)));
    let sui = "Sui".to_owned();
    assert!(!mentions("Suit filed", "SUI", Some(&sui)));
    let two = "Internet Computer".to_owned();
    assert!(mentions("Internet Computer upgrade", "ICP", Some(&two)));
    // A fork's name begins with the coin's, and is another coin.
    let ether = "Ethereum".to_owned();
    assert!(!mentions("Ethereum Classic jumps", "ETH", Some(&ether)));
    assert!(mentions(
        "Ethereum Classic and Ethereum jump",
        "ETH",
        Some(&ether)
    ));
    let fork = "Ethereum Classic".to_owned();
    assert!(mentions("Ethereum Classic jumps", "ETC", Some(&fork)));
}

#[test]
fn a_name_that_is_an_ordinary_word_counts_only_as_a_name() {
    let safe = "Safe".to_owned();
    assert!(mentions("Safe wallet adds recovery", "SAFE", Some(&safe)));
    assert!(!mentions("A quantum-safe switch", "SAFE", Some(&safe)));
    assert!(!mentions("A Quantum-Safe Switch", "SAFE", Some(&safe)));
    let graph = "The Graph".to_owned();
    assert!(mentions("Why the Graph rallies", "GRT", Some(&graph)));
    assert!(!mentions("The graph shows a rally", "GRT", Some(&graph)));
    // A currency is written small, compounds and all.
    let bitcoin = "Bitcoin".to_owned();
    assert!(mentions(
        "Strategy skips bitcoin purchases",
        "BTC",
        Some(&bitcoin)
    ));
    assert!(mentions(
        "Spot-bitcoin funds see inflows",
        "BTC",
        Some(&bitcoin)
    ));
    // A longer name is found after a hyphen.
    let solana = "Solana".to_owned();
    assert!(mentions("Binance-Solana deal", "SOL", Some(&solana)));
    // A coin whose name is written small is found however a headline writes it.
    let hat = "dogwifhat".to_owned();
    assert!(mentions("Dogwifhat surges", "WIF", Some(&hat)));
}

#[test]
fn a_query_keeps_what_each_feed_can_say_it_is_about() {
    let about = Query::about([
        Subject::Share {
            ticker: "AAPL".to_owned(),
        },
        Subject::Coin {
            ticker: "BTC".to_owned(),
        },
    ])
    .expect("a query");
    let names = CoinNames::from([("BTC".to_owned(), "Bitcoin".to_owned())]);
    let mut apple = story("a", NewsFeed::Alpaca, "x", 0, "");
    apple.tickers = vec!["AAPL".to_owned()];
    let mut other = apple.clone();
    other.tickers = vec!["MSFT".to_owned()];
    let bitcoin = story("b", NewsFeed::TheBlock, "Bitcoin falls", 0, "");
    let ether = story("c", NewsFeed::Decrypt, "Ether falls", 0, "");
    for (article, kept) in [
        (&apple, true),
        (&other, false),
        (&bitcoin, true),
        (&ether, false),
    ] {
        assert_eq!(is_about(article, &about, &names), kept, "{}", article.id);
        assert!(is_about(article, &Query::Everything, &names));
    }
}

#[test]
fn a_query_asks_each_market_once_and_not_without_end() {
    let coin = |n: usize| Subject::Coin {
        ticker: n.to_string(),
    };
    let query = Query::about((0..100).map(|n| coin(n % 50))).expect("a query");
    let Query::About(subjects) = query else {
        panic!("a query about markets");
    };
    assert_eq!(subjects.len(), Query::MARKETS);
    assert_eq!(Query::about([]), None);
}

#[test]
fn a_chart_marks_only_a_story_of_the_last_day() {
    let stories = [story("a", NewsFeed::Yahoo, "x", 1_000, "")];
    assert!(latest(&stories, 1_000 + LATEST_MS).is_some());
    assert!(latest(&stories, 1_001 + LATEST_MS).is_none());
    assert!(latest(&[], 0).is_none());
}

#[test]
fn a_ticker_that_reads_as_something_else_counts_only_when_marked() {
    assert!(!mentions("U.S. SEC delays a ruling", "S", None));
    assert!(!mentions("S&P 500 hits A new high", "A", None));
    assert!(!mentions("AI stocks rally", "AI", None));
    assert!(!mentions("A spot ETF is filed", "ETF", None));
    assert!(mentions("Sonic ($S) jumps", "S", None));
    assert!(mentions("Sleepless AI (AI) listed", "AI", None));
    assert!(mentions("XRP breaks out", "XRP", None));
}

#[test]
fn a_company_is_not_tagged_as_the_coin_it_shares_a_ticker_with() {
    let mut article = story(
        "y",
        NewsFeed::Yahoo,
        "Sun Communities insider sold shares",
        1,
        "",
    );
    article.tickers = vec!["SUI".to_owned()];
    assert!(!tags_coin(&article, "SUI"));
    article.tickers = vec!["SUI20947-USD".to_owned()];
    assert!(tags_coin(&article, "SUI"));
    article.tickers = vec!["BTC-USD".to_owned()];
    assert!(tags_coin(&article, "BTC"));
    article.tickers = vec!["API3-USD".to_owned()];
    assert!(tags_coin(&article, "API3"));
}

#[test]
fn a_headline_that_comes_back_daily_stays_a_story_of_its_day() {
    const HOUR: i64 = 3_600_000;
    let all = [100, 80, 60].map(|hour| {
        story(
            &hour.to_string(),
            NewsFeed::Alpaca,
            "Daily wrap",
            hour * HOUR,
            "",
        )
    });
    let kept = merge(all);
    assert_eq!(kept.len(), 2);
}
