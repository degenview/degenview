use super::*;

const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/"
     xmlns:content="http://purl.org/rss/1.0/modules/content/">
  <channel>
    <title>Example</title>
    <item>
      <media:title>A picture's caption</media:title>
      <title><![CDATA[Bitcoin &amp; ether rise]]></title>
      <link>https://example.com/a</link>
      <guid isPermaLink="false">1</guid>
      <pubDate>Wed, 30 Dec 2026 10:00:00 +0000</pubDate>
      <description><![CDATA[<p><img src="x.jpg"></p><p>The <b>summary</b>.</p>]]></description>
      <content:encoded><![CDATA[<p>The whole article.</p>]]></content:encoded>
    </item>
    <item>
      <title>Undated</title>
      <link>https://example.com/b</link>
    </item>
    <item>
      <title>No guid, odd link</title>
      <link>javascript:alert(1)</link>
      <pubDate>Wed, 30 Dec 2026 11:00:00 GMT</pubDate>
    </item>
  </channel>
</rss>"#;

#[test]
fn a_feed_becomes_stories_with_its_summary_and_a_web_link() {
    let stories = parse(NewsFeed::Decrypt, "Decrypt", FEED).expect("a feed");
    assert_eq!(stories.len(), 2);
    let first = &stories[0];
    assert_eq!(first.id, "Decrypt:1");
    assert_eq!(first.headline, "Bitcoin & ether rise");
    assert_eq!(first.body, "The summary.");
    assert_eq!(first.url.as_deref(), Some("https://example.com/a"));
    assert_eq!(first.published_ms, 1_798_624_800_000);
    assert_eq!(stories[1].url, None);
}

#[test]
fn a_page_that_is_not_a_feed_is_none() {
    assert_eq!(parse(NewsFeed::Decrypt, "Decrypt", "<html></html>"), None);
    assert_eq!(
        parse(NewsFeed::Decrypt, "Decrypt", "Just a moment..."),
        None
    );
}
