use super::*;

fn settings(url: &str) -> RestSettings {
    RestSettings {
        url: url.to_owned(),
        every_secs: 60,
        ..RestSettings::default()
    }
}

fn pull(settings: &RestSettings) -> Pull {
    Pull::new(settings, None, 10_000_000).unwrap()
}

#[test]
fn secrets_may_not_be_written_into_the_settings() {
    assert_eq!(
        settings("https://user:pw@api.test/x").validate(),
        Err(RestError::CredentialsInAddress)
    );
    for name in ["apikey", "api_key", "access_token", "key", "client-secret"] {
        let url = format!("https://api.test/x?{name}=1");
        assert_eq!(
            settings(&url).validate(),
            Err(RestError::SecretInAddress(name.to_owned())),
            "{name}"
        );
    }
    for name in ["Authorization", "Cookie", "X-API-Key", "X-Auth-Token"] {
        let mut held = settings("https://api.test/x");
        held.headers.insert(name.to_owned(), "1".to_owned());
        assert_eq!(
            held.validate(),
            Err(RestError::SecretHeader(name.to_owned())),
            "{name}"
        );
    }
    let mut harmless = settings("https://api.test/x?keyword=btc");
    harmless
        .headers
        .insert("Accept".to_owned(), "text/csv".to_owned());
    assert_eq!(harmless.validate(), Ok(()));
    harmless
        .headers
        .insert("X-Note".to_owned(), "a\r\nEvil: 1".to_owned());
    assert_eq!(
        harmless.validate(),
        Err(RestError::Header("X-Note".to_owned()))
    );
}

#[test]
fn plain_http_is_for_this_computer_unless_allowed() {
    for url in [
        "http://localhost:8000/x",
        "http://127.0.0.1/x",
        "http://[::1]/x",
    ] {
        assert_eq!(settings(url).validate(), Ok(()), "{url}");
    }
    let mut remote = settings("http://api.test/x");
    assert_eq!(remote.validate(), Err(RestError::PlainHttp));
    remote.allow_http = true;
    assert_eq!(remote.validate(), Ok(()));
    for url in ["file:///etc/passwd", "ftp://api.test/x", "api.test/x", ""] {
        assert_eq!(settings(url).validate(), Err(RestError::Address), "{url}");
    }
}

#[test]
fn the_secret_goes_where_the_settings_say_and_never_into_debug_output() {
    let mut held = settings("https://api.test/x?a=1");
    for (auth, header, value) in [
        (Auth::Bearer, "Authorization", "Bearer s3cret"),
        // RFC 7617's example.
        (
            Auth::Basic {
                user: "Aladdin".to_owned(),
            },
            "Authorization",
            "Basic QWxhZGRpbjpzM2NyZXQ=",
        ),
        (
            Auth::Header {
                name: "X-API-Key".to_owned(),
            },
            "X-API-Key",
            "s3cret",
        ),
    ] {
        held.auth = auth;
        let request = pull(&held).request(Some("s3cret")).unwrap();
        assert_eq!(request.headers, [(header.to_owned(), value.to_owned())]);
        assert!(!format!("{request:?}").contains("s3cret"));
        assert_eq!(pull(&held).request(None), Err(RestError::NoSecret));
    }
    held.auth = Auth::Query {
        name: "apikey".to_owned(),
    };
    let request = pull(&held).request(Some("s 3&cret")).unwrap();
    assert_eq!(request.url, "https://api.test/x?a=1&apikey=s+3%26cret");
    assert!(!format!("{request:?}").contains("cret"));
}

#[test]
fn times_are_filled_into_the_address_and_the_body() {
    let mut held = settings("https://api.test/x?from={since}&iso={since_iso}");
    held.method = Method::Post;
    held.body = r#"{"after":{since_ms},"to":{until_ms},"q":{"x":1}}"#.to_owned();
    let request = Pull::new(&held, Some(5_000), 9_000)
        .unwrap()
        .request(None)
        .unwrap();
    assert_eq!(
        request.url,
        "https://api.test/x?from=5&iso=1970-01-01T00:00:05Z"
    );
    assert_eq!(
        request.body.unwrap(),
        br#"{"after":5000,"to":9000,"q":{"x":1}}"#
    );
    assert_eq!(
        request.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
}

#[test]
fn a_redirect_is_followed_only_on_the_same_server() {
    let mut held = settings("https://api.test/v1/x");
    held.auth = Auth::Bearer;
    let mut first = pull(&held);
    assert_eq!(first.answer(302, Some("../v2/x"), None), Ok(Answer::Moved));
    assert_eq!(
        first.request(Some("s")).unwrap().url,
        "https://api.test/v2/x"
    );
    for elsewhere in [
        "https://evil.test/x",
        "http://api.test/x",
        "https://api.test:444/x",
        "//evil.test/x",
        "https://api.test\\@evil.test/x",
    ] {
        let mut pull = pull(&held);
        let outcome = pull.answer(307, Some(elsewhere), None);
        match outcome {
            Err(RestError::OtherOrigin(_)) => {}
            // A backslash reads as a slash: the same server, another path.
            Ok(Answer::Moved) => assert!(
                pull.request(Some("s"))
                    .unwrap()
                    .url
                    .starts_with("https://api.test/"),
                "{elsewhere}"
            ),
            other => panic!("{elsewhere}: {other:?}"),
        }
    }
    let mut round = pull(&held);
    for _ in 0..5 {
        assert_eq!(round.answer(302, Some("/x"), None), Ok(Answer::Moved));
    }
    assert_eq!(
        round.answer(302, Some("/x"), None),
        Err(RestError::Redirects)
    );
}

#[test]
fn statuses_say_what_went_wrong() {
    let held = settings("https://api.test/x");
    assert_eq!(pull(&held).answer(200, None, None), Ok(Answer::Rows));
    assert_eq!(
        pull(&held).answer(403, None, None),
        Err(RestError::Unauthorized(403))
    );
    assert_eq!(
        pull(&held).answer(429, None, Some("30")),
        Err(RestError::RateLimited {
            retry_after_secs: Some(30)
        })
    );
    assert_eq!(
        pull(&held).answer(500, None, None),
        Err(RestError::Status(500))
    );
}

#[test]
fn pages_and_offsets_end_at_an_empty_page() {
    let mut held = settings("https://api.test/x?page=9");
    held.pagination = Pagination::Page {
        param: "page".to_owned(),
        first: 1,
    };
    let mut pages = pull(&held);
    assert_eq!(
        pages.request(None).unwrap().url,
        "https://api.test/x?page=1"
    );
    assert_eq!(pages.advance(b"[]", 2, None, None), Ok(true));
    assert_eq!(
        pages.request(None).unwrap().url,
        "https://api.test/x?page=2"
    );
    assert_eq!(pages.advance(b"[]", 0, None, None), Ok(false));

    held = settings("https://api.test/x?skip={offset}");
    held.pagination = Pagination::Offset {
        param: String::new(),
    };
    let mut offsets = pull(&held);
    assert_eq!(offsets.advance(b"[]", 100, None, None), Ok(true));
    assert_eq!(
        offsets.request(None).unwrap().url,
        "https://api.test/x?skip=100"
    );
}

#[test]
fn a_cursor_is_sent_back_until_the_server_has_none() {
    let mut held = settings("https://api.test/x");
    held.pagination = Pagination::Cursor {
        param: "after".to_owned(),
        pointer: "/meta/next".to_owned(),
    };
    let mut cursors = pull(&held);
    assert_eq!(cursors.request(None).unwrap().url, "https://api.test/x");
    assert_eq!(
        cursors.advance(br#"{"meta":{"next":"a&b=1"}}"#, 1, None, None),
        Ok(true)
    );
    assert_eq!(
        cursors.request(None).unwrap().url,
        "https://api.test/x?after=a%26b%3D1"
    );
    assert_eq!(
        cursors.advance(br#"{"meta":{"next":"a&b=1"}}"#, 1, None, None),
        Err(RestError::Loops)
    );
    assert_eq!(cursors.advance(br#"{"meta":{}}"#, 1, None, None), Ok(false));
    assert_eq!(
        cursors.advance(b"<html>", 1, None, None),
        Err(RestError::NotJson)
    );
}

#[test]
fn next_addresses_stay_on_the_server_and_do_not_circle() {
    let mut held = settings("https://api.test/v1/x");
    held.pagination = Pagination::NextUrl {
        pointer: "/next".to_owned(),
    };
    let mut pages = pull(&held);
    assert_eq!(
        pages.advance(br#"{"next":"x?p=2"}"#, 1, None, None),
        Ok(true)
    );
    assert_eq!(
        pages.request(None).unwrap().url,
        "https://api.test/v1/x?p=2"
    );
    assert_eq!(
        pages.advance(br#"{"next":"x?p=2"}"#, 1, None, None),
        Err(RestError::Loops)
    );
    assert_eq!(
        pull(&held).advance(br#"{"next":"https://evil.test/x"}"#, 1, None, None),
        Err(RestError::OtherOrigin("evil.test".to_owned()))
    );
    held.pagination = Pagination::LinkHeader;
    let mut linked = pull(&held);
    assert_eq!(
        linked.advance(b"", 1, None, Some(r#"</v1/x?p=2>; rel="next""#)),
        Ok(true)
    );
    assert_eq!(linked.advance(b"", 1, None, None), Ok(false));
}

#[test]
fn windows_cover_the_time_from_what_is_held_to_now() {
    let mut held = settings("https://api.test/x?a={since}&b={until}");
    held.pagination = Pagination::Window { span_secs: 4 };
    assert_eq!(held.validate(), Err(RestError::NoStart));
    held.from_ms = Some(0);
    let mut windows = Pull::new(&held, Some(1_000), 10_000).unwrap();
    let mut asked = Vec::new();
    loop {
        asked.push(windows.request(None).unwrap().url);
        if !windows.advance(b"[]", 0, None, None).unwrap() {
            break;
        }
    }
    assert_eq!(
        asked,
        [
            "https://api.test/x?a=1&b=5",
            "https://api.test/x?a=5&b=9",
            "https://api.test/x?a=9&b=10",
        ]
    );
}

#[test]
fn a_pull_does_not_go_on_forever() {
    let mut held = settings("https://api.test/x");
    held.pagination = Pagination::Offset {
        param: "skip".to_owned(),
    };
    let mut pull = pull(&held);
    for _ in 1..MAX_PAGES {
        assert_eq!(pull.advance(b"[]", 1, None, None), Ok(true));
    }
    assert_eq!(
        pull.advance(b"[]", 1, None, None),
        Err(RestError::TooManyPages)
    );
}

#[test]
fn a_source_is_named_after_what_it_reads() {
    let held = settings("https://api.test/v1/funding.json?symbol=BTC");
    assert_eq!(held.stem(), "funding");
    assert_eq!(held.host(), "api.test");
    assert_eq!(settings("https://api.test/").stem(), "api.test");
}

#[test]
fn a_secret_that_comes_back_is_taken_out_of_what_is_shown() {
    let mut held = settings("https://api.test/x");
    held.auth = Auth::Basic {
        user: "Aladdin".to_owned(),
    };
    let echoed = "you sent s 3cret as s+3cret, Basic QWxhZGRpbjpzIDNjcmV0";
    assert_eq!(
        held.redact(echoed, Some("s 3cret")),
        "you sent ••• as •••, Basic •••"
    );
    assert_eq!(held.redact("a1", Some("a1")), "a1");
}

#[test]
fn a_pull_says_how_far_it_got_without_a_gap() {
    let mut held = settings("https://api.test/x?skip={offset}");
    held.pagination = Pagination::Offset {
        param: String::new(),
    };
    // A server that sorts by something else can look so for a while and have older rows later:
    // nothing is said until the end.
    let mut sorted_otherwise = pull(&held);
    sorted_otherwise
        .advance(b"[]", 1, Some((1, 2)), None)
        .unwrap();
    sorted_otherwise
        .advance(b"[]", 1, Some((3, 4)), None)
        .unwrap();
    assert_eq!(sorted_otherwise.complete_up_to(), None);

    // Said to give the oldest first: from the second page on, what was read has no gap.
    held.oldest_first = true;
    let mut ascending = pull(&held);
    ascending.advance(b"[]", 1, Some((1, 2)), None).unwrap();
    assert_eq!(ascending.complete_up_to(), None);
    ascending.advance(b"[]", 1, Some((2, 3)), None).unwrap();
    assert_eq!(ascending.complete_up_to(), Some(3));

    // Said so wrongly of a server that gives the newest first: only the end of the pull tells.
    let mut descending = pull(&held);
    descending.advance(b"[]", 1, Some((5, 6)), None).unwrap();
    descending.advance(b"[]", 1, Some((3, 4)), None).unwrap();
    assert_eq!(descending.complete_up_to(), None);
    descending.advance(b"[]", 0, None, None).unwrap();
    assert_eq!(descending.complete_up_to(), Some(6));

    // A window long past is complete once answered, whether or not it held anything.
    held.pagination = Pagination::Window { span_secs: 4 };
    held.from_ms = Some(0);
    let mut windows = Pull::new(&held, None, 10_000_000).unwrap();
    windows.advance(b"[]", 0, None, None).unwrap();
    assert_eq!(windows.complete_up_to(), Some(4_000));
}

#[test]
fn a_recent_empty_window_is_asked_for_again() {
    let hour = 3_600_000;
    let mut held = settings("https://api.test/x?a={since}&b={until}");
    held.pagination = Pagination::Window { span_secs: 3_600 };
    held.from_ms = Some(0);
    let mut windows = Pull::new(&held, Some(97 * hour), 100 * hour).unwrap();
    // Rows of the hour from 97 may only be published after this.
    assert_eq!(windows.advance(b"[]", 0, None, None), Ok(true));
    assert_eq!(windows.complete_up_to(), None);
    // One that did hold rows is done as far as them.
    let seen = Some((98 * hour, 98 * hour + 5));
    assert_eq!(windows.advance(b"[]", 1, seen, None), Ok(true));
    assert_eq!(windows.complete_up_to(), Some(98 * hour + 5));
}

#[test]
fn a_cursor_in_a_body_is_not_written_as_part_of_an_address() {
    let mut held = settings("https://api.test/x");
    held.method = Method::Post;
    held.body = r#"{"after":"{cursor}"}"#.to_owned();
    held.pagination = Pagination::Cursor {
        param: String::new(),
        pointer: "/next".to_owned(),
    };
    let mut pages = pull(&held);
    pages
        .advance(br#"{"next":"ab\"c=="}"#, 1, None, None)
        .unwrap();
    assert_eq!(
        pages.request(None).unwrap().body.unwrap(),
        br#"{"after":"ab\"c=="}"#
    );
    held.headers.insert(
        "Content-Type".to_owned(),
        "application/x-www-form-urlencoded".to_owned(),
    );
    held.body = "after={cursor}".to_owned();
    let mut pages = pull(&held);
    pages
        .advance(br#"{"next":"a&b=="}"#, 1, None, None)
        .unwrap();
    assert_eq!(
        pages.request(None).unwrap().body.unwrap(),
        b"after=a%26b%3D%3D"
    );
}

#[test]
fn a_key_written_into_a_body_is_not_kept() {
    let mut held = settings("https://api.test/x");
    held.method = Method::Post;
    for body in [
        r#"{"apiKey":"sk-123"}"#,
        r#"{"after":{since},"auth":{"token":"abc"}}"#,
        "q=1&api_key=sk-123",
    ] {
        held.body = body.to_owned();
        assert!(
            matches!(held.validate(), Err(RestError::SecretInBody(_))),
            "{body}"
        );
    }
    held.body = r#"{"after":{since},"keyword":"btc"}"#.to_owned();
    assert_eq!(held.validate(), Ok(()));
}

#[test]
fn a_secret_is_taken_out_of_an_answer_in_any_encoding() {
    let held = settings("https://api.test/x");
    // Latin-1: the é alone is no UTF-8.
    let answer = b"name,key\nCaf\xE9,s3cret-key\n";
    assert_eq!(
        held.redact_bytes(answer, Some("s3cret-key")),
        [&b"name,key\nCaf\xE9,"[..], "•••".as_bytes(), b"\n"].concat()
    );
}
