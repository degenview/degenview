use super::*;

#[test]
fn html_reads_as_paragraphs_with_entities_and_without_scripts() {
    let html = "<p>Apple&#8217;s shares <b>rose</b> 2&nbsp;%.</p>\
        <script>steal()</script><figure><img src=x><figcaption>no</figcaption></figure>\
        <ul><li>S&amp;P</li><li>Dow &#x2014; flat</li></ul>";
    assert_eq!(
        plain_text(html),
        "Apple’s shares rose 2 %.\n\nS&P\n\nDow — flat"
    );
}

#[test]
fn every_skipped_element_ends_at_its_own_closing_tag_in_any_case() {
    let html = "<SCRIPT>a()</Script>one<style>p{}</STYLE>two".to_owned()
        + &"<script>x</script>".repeat(3)
        + "three";
    assert_eq!(plain_text(&html), "onetwothree");
}

#[test]
fn text_that_is_no_html_stays() {
    for text in [
        "1 < 2 & 3 > 2",
        "AT&T",
        "R&D; up",
        "Fish & chips &notanentity;",
    ] {
        assert_eq!(plain_text(text), text);
    }
    assert_eq!(plain_text("cut <a href=\"x"), "cut");
    assert_eq!(plain_text("<style>p{}</style"), "");
}

#[test]
fn only_web_addresses_are_kept() {
    assert_eq!(
        web_url(" https://example.com/a?b=1 "),
        Some("https://example.com/a?b=1".to_owned())
    );
    for url in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "",
        "https://a b",
    ] {
        assert_eq!(web_url(url), None, "{url}");
    }
}
