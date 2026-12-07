//! IBKR's Flex Web Service: the two requests that bring a statement, and what IBKR's answers mean.
//!
//! `SendRequest` asks IBKR to build the statement and answers a reference code; `GetStatement` then
//! either hands the statement over or says it is still being built. Both are plain GETs paced to
//! IBKR's one-a-second, ten-a-minute limit, and both are read here, so a caller only ever sees a
//! statement, a refusal or a wait.
//!
//! The statement's own format is the query's choice on IBKR's site. This app reads the CSV one; an
//! XML answer is reported as such rather than parsed into nonsense.

use super::{FlexError, Transport};
use std::time::Duration;

/// Where a statement is asked for.
const SEND_REQUEST: &str =
    "https://ndcdyn.interactivebrokers.com/AccountManagement/FlexWebService/SendRequest";
/// Where it is collected once IBKR has built it.
const GET_STATEMENT: &str =
    "https://ndcdyn.interactivebrokers.com/AccountManagement/FlexWebService/GetStatement";
/// IBKR serves one request a second and ten a minute: a second between two keeps under both.
const PACING: Duration = Duration::from_secs(1);
/// How long one statement is waited for. IBKR builds a year of history in tens of seconds.
const DEADLINE: Duration = Duration::from_secs(90);
/// The pauses between attempts while IBKR builds the statement; the last holds.
const WAITS: [Duration; 6] = [
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(5),
    Duration::from_secs(8),
    Duration::from_secs(10),
    Duration::from_secs(10),
];
/// IBKR's "not ready yet" codes: the statement is being built, or is incomplete so far, and asking
/// again shortly is what it says to do.
const BUILDING_CODES: [&str; 3] = ["1003", "1004", "1019"];

/// One statement's CSV text: asked for with `token` and `query_id`, waited for while IBKR builds it.
/// `sleep` is the pause between two requests, so a test pays nothing for the pacing.
pub fn statement(
    token: &str,
    query_id: &str,
    transport: &dyn Transport,
    mut sleep: impl FnMut(Duration),
) -> Result<String, FlexError> {
    let url = format!(
        "{SEND_REQUEST}?t={}&q={}&v=3",
        encode(token),
        encode(query_id)
    );
    let reference = match read(&transport.get(&url)?)? {
        // A first request is never answered with a statement: it answers the code to collect one
        // with, or a refusal.
        Answer::Statement(reference) => reference,
        Answer::Building => return Err(FlexError::StillBuilding),
        Answer::Refused { code, message } => return Err(FlexError::Refused { code, message }),
    };
    let mut waited = Duration::ZERO;
    let mut attempt = 0;
    // IBKR's limit is one request a second: the pause comes before every collection, the first
    // included, so two requests never leave closer together than that.
    sleep(PACING);
    waited += PACING;
    loop {
        let url = format!(
            "{GET_STATEMENT}?t={}&q={}&v=3",
            encode(token),
            encode(&reference)
        );
        match read(&transport.get(&url)?)? {
            Answer::Statement(csv) => return Ok(csv),
            Answer::Building => {
                let wait = WAITS[attempt.min(WAITS.len() - 1)];
                if waited + wait > DEADLINE {
                    return Err(FlexError::StillBuilding);
                }
                sleep(wait);
                waited += wait;
                attempt += 1;
            }
            Answer::Refused { code, message } => {
                return Err(FlexError::Refused { code, message });
            }
        }
    }
}

/// What one answer holds.
enum Answer {
    /// The statement's own text: a reference code, from `SendRequest`, or the CSV itself.
    Statement(String),
    /// IBKR has not finished building it.
    Building,
    /// IBKR would not make it.
    Refused {
        code: Option<String>,
        message: String,
    },
}

/// Reads one answer. IBKR answers an envelope in XML until the statement is ready, and then the
/// statement itself, so a body that is not an envelope is the statement.
fn read(body: &str) -> Result<Answer, FlexError> {
    let trimmed = body.trim_start();
    if !trimmed.starts_with('<') {
        return Ok(Answer::Statement(body.to_owned()));
    }
    if tag(trimmed, "FlexQueryResponse").is_some() {
        // The statement arrived in the XML format its query asks for; this app reads the CSV one.
        return Err(FlexError::XmlStatement);
    }
    let Some(status) = tag(trimmed, "Status") else {
        return Err(FlexError::Unreadable);
    };
    let code = tag(trimmed, "ErrorCode").map(str::to_owned);
    let message = tag(trimmed, "ErrorMessage").unwrap_or_default().to_owned();
    if status.eq_ignore_ascii_case("Success") {
        return match tag(trimmed, "ReferenceCode") {
            Some(reference) if !reference.is_empty() => Ok(Answer::Statement(reference.to_owned())),
            _ => Err(FlexError::Unreadable),
        };
    }
    if code
        .as_deref()
        .is_some_and(|code| BUILDING_CODES.contains(&code))
    {
        return Ok(Answer::Building);
    }
    Ok(Answer::Refused { code, message })
}

/// The text of `name`'s element: IBKR writes one flat envelope, so a hand-read tag is less than an
/// XML crate the app does not otherwise need. An opening tag may carry attributes — a statement's
/// root does — and a longer name that merely starts the same way is another element.
fn tag<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut from = 0;
    while let Some(offset) = body[from..].find(&open) {
        let after = from + offset + open.len();
        let rest = &body[after..];
        match rest.chars().next() {
            // `<Name>`: the text follows the tag.
            Some('>') => {
                let text = &rest[1..];
                let end = text.find(&close)?;
                return Some(text[..end].trim());
            }
            // `<Name attributes>`: the opening tag ends at its first `>`.
            Some(character) if character.is_whitespace() => {
                let text = &rest[rest.find('>')? + 1..];
                let end = text.find(&close)?;
                return Some(text[..end].trim());
            }
            // `<Name/>` holds nothing.
            Some('/') if rest.starts_with("/>") => return Some(""),
            _ => from = after,
        }
    }
    None
}

/// Percent-encodes a token or a query id for a query string. Both are alphanumeric in practice, so
/// this only keeps a value that is not from breaking the URL.
fn encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.trim().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(byte));
            }
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}
