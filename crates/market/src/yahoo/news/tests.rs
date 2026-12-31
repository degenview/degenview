use super::*;
use crate::ports::fakes::Rig;

const ANSWER: &str = r#"{"explains":[],"count":2,"quotes":[],"news":[
{"uuid":"3a31","title":"Borrowing Mistakes","publisher":"Trefis",
 "link":"https://finance.yahoo.com/a.html","providerPublishTime":1798662655,"type":"STORY",
 "relatedTickers":["SPY","AAPL"]},
{"uuid":"","title":"No id","providerPublishTime":1},
{"uuid":"far","title":"No such time","providerPublishTime":9223372036854775807}
]}"#;

#[test]
fn stories_are_read_with_their_publisher_and_markets() {
    let rig = Rig::new();
    rig.http.on("/v1/finance/search?", ANSWER);
    let stories = Yahoo::new(&rig.context()).news("GC=F").expect("news");
    assert_eq!(
        rig.http.sent()[0].url,
        "https://query2.finance.yahoo.com/v1/finance/search?q=GC%3DF&quotesCount=0&newsCount=50&listsCount=0"
    );
    let [story] = stories.as_slice() else {
        panic!("one story: {stories:?}");
    };
    assert_eq!(story.id, "yahoo:3a31");
    assert_eq!(story.publisher, "Trefis");
    assert_eq!(story.published_ms, 1_798_662_655_000);
    assert_eq!(story.tickers, ["SPY", "AAPL"]);
    assert!(story.body.is_empty());
}

#[test]
fn an_answer_without_news_is_malformed() {
    assert!(parse(r#"{"finance":{"error":null}}"#).is_err());
    assert!(parse(r#"{"news":[]}"#).expect("none").is_empty());
}

#[test]
fn a_session_gives_the_request_its_cookie_but_no_crumb() {
    let rig = Rig::new();
    rig.http.on_raw("/v1/finance/search?", 401, "", &[]);
    rig.http.on_raw("fc.yahoo.com", 404, "", &["A3=x; Path=/"]);
    rig.http.on("getcrumb", "crumb1");
    rig.http.on("/v1/finance/search?", ANSWER);
    Yahoo::new(&rig.context()).news("bitcoin").expect("news");
    let last = rig.http.sent().pop().expect("sent");
    assert!(!last.url.contains("crumb="), "{}", last.url);
    assert!(
        last.headers
            .iter()
            .any(|(name, value)| name == "Cookie" && value == "A3=x")
    );
}
