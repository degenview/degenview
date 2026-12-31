use super::*;
use crate::alpaca::tests::{KEY_HEADERS, headers_of};
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;

const PAGE_ONE: &str = r#"{"news":[
{"id":152086250,"headline":"Apple&#39;s price target raised","source":"fiscal.ai","author":"",
 "created_at":"2026-12-30T01:01:19Z","updated_at":"2026-12-30T01:01:19Z","content":"",
 "summary":"Yorkville reaffirmed its rating.","url":"https://example.com/a","symbols":["AAPL"]},
{"id":2,"headline":"Body from content","source":"benzinga","created_at":"2026-12-29T20:00:00Z",
 "content":"<p>First.</p><p>Second &amp; last.</p>","summary":"short","url":"javascript:x","symbols":[]},
{"id":3,"headline":"","created_at":"2026-12-29T20:00:00Z"}
],"next_page_token":"MTc5ODQ5==" }"#;

#[test]
fn a_page_of_stories_is_read_and_says_how_to_go_on() {
    let rig = Rig::new();
    rig.credentials.save_alpaca("key-id", "secret");
    rig.http.on("/v1beta1/news?", PAGE_ONE);
    let symbols = ["AAPL".to_owned(), "BRK.B".to_owned()];
    let page = Alpaca::new(&rig.context())
        .news(&symbols, Some("MQ==|1"))
        .expect("news");
    let sent = rig.http.sent();
    assert_eq!(
        sent[0].url,
        "https://data.alpaca.markets/v1beta1/news?limit=50&include_content=true&sort=desc\
         &symbols=AAPL%2CBRK.B&page_token=MQ%3D%3D%7C1"
    );
    assert_eq!(headers_of(&sent[0]), KEY_HEADERS);
    assert_eq!(page.next.as_deref(), Some("MTc5ODQ5=="));
    let [first, second] = page.articles.as_slice() else {
        panic!("two stories: {:?}", page.articles);
    };
    assert_eq!(first.id, "alpaca:152086250");
    assert_eq!(first.headline, "Apple's price target raised");
    assert_eq!(first.publisher, "fiscal.ai");
    assert_eq!(first.body, "Yorkville reaffirmed its rating.");
    assert_eq!(first.url.as_deref(), Some("https://example.com/a"));
    assert_eq!(first.published_ms, 1_798_592_479_000);
    assert_eq!(first.tickers, ["AAPL"]);
    assert_eq!(second.publisher, "Benzinga");
    assert_eq!(second.body, "First.\n\nSecond & last.");
    assert_eq!(second.url, None);
}

#[test]
fn the_last_page_names_no_next_one() {
    let page = parse_page(r#"{"news":[],"next_page_token":null}"#).expect("news");
    assert!(page.articles.is_empty());
    assert_eq!(page.next, None);
    assert!(parse_page(r#"{"message":"forbidden"}"#).is_err());
}

#[test]
fn without_a_login_nothing_is_asked_or_streamed() {
    let rig = Rig::new();
    let alpaca = Alpaca::new(&rig.context());
    let error = alpaca.news(&[], None).expect_err("no login");
    assert_eq!(error.kind, ErrorKind::MissingKey);
    assert!(alpaca.news_stream().is_none());
    assert!(rig.http.sent().is_empty());
}

#[test]
fn the_socket_signs_in_then_asks_for_every_story() {
    let session = session(&AlpacaAuth::keys("id", "secret"));
    assert_eq!(session.url, "wss://stream.data.alpaca.markets/v1beta1/news");
    let sent: Vec<Value> = session
        .subscribe
        .iter()
        .map(|message| serde_json::from_str(message).expect("json"))
        .collect();
    assert_eq!(
        sent,
        [
            json!({"action": "auth", "key": "id", "secret": "secret"}),
            json!({"action": "subscribe", "news": ["*"]}),
        ]
    );
}

#[test]
fn only_stories_are_read_off_the_socket() {
    assert!(news_of_message(r#"[{"T":"success","msg":"authenticated"}]"#).is_empty());
    let stories = news_of_message(
        r#"[{"T":"n","id":9,"headline":"Live","source":"fiscal.ai",
            "created_at":"2026-12-30T22:00:00Z","summary":"","content":"","url":"https://e.com",
            "symbols":["TSLA"]}]"#,
    );
    assert_eq!(stories.len(), 1);
    assert_eq!(stories[0].tickers, ["TSLA"]);
    assert!(news_refused(
        r#"[{"T":"error","code":402,"msg":"auth failed"}]"#
    ));
    assert!(!news_refused(
        r#"[{"T":"error","code":406,"msg":"connection limit exceeded"}]"#
    ));
}
