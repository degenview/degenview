//! Reading a web API: what to ask, and what to make of the answer. Nothing here opens a
//! connection. A host builds a [`Pull`], sends each [`Pull::request`] without following redirects,
//! hands the status to [`Pull::answer`] and, for an answer with rows, the body to
//! [`Pull::advance`], until that says there is no more. [`Pull::complete_up_to`] then says, whether
//! the pull ended well or not, where the next one can start without leaving a gap.
//!
//! A secret is never part of [`RestSettings`]: [`Auth`] says where one goes and the host passes it
//! in. It is only ever sent to the origin the settings name, so neither a redirect nor a "next
//! page" link can carry it elsewhere, and no error here repeats an address's query.

mod link;

use crate::ingest::Span;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use thiserror::Error;
use url::{Host, Url};

/// The most answers one pull takes.
pub const MAX_PAGES: u32 = 1_000;
const MAX_REDIRECTS: u32 = 5;
/// The shortest time between two pulls of one source.
pub const MIN_EVERY_SECS: u64 = 5;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    #[default]
    Get,
    Post,
    Put,
}

/// Where the secret goes.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Auth {
    #[default]
    None,
    /// `Authorization: Bearer <secret>`.
    Bearer,
    /// HTTP Basic, with the secret as the password.
    Basic { user: String },
    /// A header of its own, `X-API-Key: <secret>`.
    Header { name: String },
    /// A query parameter, `?apikey=<secret>`.
    Query { name: String },
    /// In a message a stream sends once connected. Not for requests.
    Message,
}

impl Auth {
    pub fn needs_secret(&self) -> bool {
        !matches!(self, Self::None)
    }
}

/// How an answer that does not hold everything is followed.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Pagination {
    #[default]
    None,
    /// Page numbers from `first`, until a page holds no rows. `param` is the query parameter, or
    /// empty where the address or body says `{page}`.
    Page {
        #[serde(default)]
        param: String,
        first: u32,
    },
    /// The count of rows taken so far, until a page holds no rows (`{offset}`).
    Offset {
        #[serde(default)]
        param: String,
    },
    /// A token in each answer at the JSON Pointer `pointer`, sent with the next request
    /// (`{cursor}`), until an answer has none.
    Cursor {
        #[serde(default)]
        param: String,
        pointer: String,
    },
    /// The next page's address at the JSON Pointer `pointer`.
    NextUrl { pointer: String },
    /// The `Link: <...>; rel="next"` header.
    LinkHeader,
    /// Slices of `span_secs` from the start to now (`{since}` and `{until}`).
    Window { span_secs: u64 },
}

fn every_secs() -> u64 {
    60
}

/// What to ask and how often. The address and the body may say `{since}`, `{since_ms}`,
/// `{since_iso}` and the same for `until`: the newest time already held, and now.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct RestSettings {
    pub url: String,
    #[serde(default)]
    pub method: Method,
    /// Headers that are no secret.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Sent with `POST` and `PUT`, as JSON unless a header says otherwise.
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub pagination: Pagination,
    /// The server gives the rows of all pages oldest first, across every series in them. Only
    /// then can a pull that breaks off say how far it got: no pages that have been seen show what
    /// the next one holds.
    #[serde(default)]
    pub oldest_first: bool,
    #[serde(default = "every_secs")]
    pub every_secs: u64,
    /// Where the first pull starts, for `{since}` and time windows.
    #[serde(default)]
    pub from_ms: Option<i64>,
    /// Plain `http` to another computer, which anyone on the way can read.
    #[serde(default)]
    pub allow_http: bool,
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum RestError {
    #[error("not a web address")]
    Address,
    #[error("the address is not encrypted (http); use https or allow it")]
    PlainHttp,
    #[error("the address holds a user name or password; use the authentication setting")]
    CredentialsInAddress,
    #[error("the query parameter {0:?} looks like a secret; use the authentication setting")]
    SecretInAddress(String),
    #[error("the header {0:?} looks like a secret; use the authentication setting")]
    SecretHeader(String),
    #[error("the header {0:?} cannot be sent")]
    Header(String),
    #[error("no secret is stored for this source")]
    NoSecret,
    #[error("time windows need a time to start from")]
    NoStart,
    #[error("the message holds {0:?} written out; use {{secret}} and the authentication setting")]
    SecretInMessage(String),
    #[error("the request body holds {0:?} written out, which would be stored and exported")]
    SecretInBody(String),
    #[error("a secret in a message is only for streams")]
    MessageAuth,
    #[error("a reply to wait for needs a JSON Pointer and a value, and messages to send after it")]
    Reply,
    #[error("a heartbeat needs a message without the secret, and from 1 to 3600 seconds")]
    Heartbeat,
    #[error("the server points to another server ({0}); nothing was sent there")]
    OtherOrigin(String),
    #[error("too many redirects")]
    Redirects,
    #[error("the server refused the credentials (HTTP {0})")]
    Unauthorized(u16),
    #[error("the server asks to slow down (HTTP 429)")]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("the server answered HTTP {0}")]
    Status(u16),
    #[error("the server keeps pointing to the same page")]
    Loops,
    #[error("more than {MAX_PAGES} pages")]
    TooManyPages,
    #[error("the answer is not JSON, which this pagination needs")]
    NotJson,
}

/// Words a name of a secret goes by.
pub(crate) fn looks_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['-', '_'], "");
    [
        "authorization",
        "cookie",
        "token",
        "secret",
        "password",
        "apikey",
        "accesskey",
        "signature",
    ]
    .iter()
    .any(|word| name.contains(word))
        || name == "key"
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

fn header_is_sendable(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
        && value
            .bytes()
            .all(|byte| byte == b'\t' || byte >= b' ' && byte != 0x7f)
}

impl RestSettings {
    /// What is wrong with the settings, if anything; the secret is not part of this.
    pub fn validate(&self) -> Result<(), RestError> {
        self.address().map(|_| ())?;
        if self.method != Method::Get
            && let Some(name) = secret_in_body(&self.body)
        {
            return Err(RestError::SecretInBody(name));
        }
        if matches!(self.pagination, Pagination::Window { .. }) && self.from_ms.is_none() {
            return Err(RestError::NoStart);
        }
        if self.auth == Auth::Message {
            return Err(RestError::MessageAuth);
        }
        check_headers(&self.headers, &self.auth)
    }

    /// The address with its placeholders left empty, checked.
    fn address(&self) -> Result<Url, RestError> {
        let filled = fill(&self.url, &Values::default());
        check_address(&filled, "http", "https", self.allow_http)
    }

    /// The server asked, as `https://api.example.com`, to say where a secret will be sent.
    pub fn origin(&self) -> Option<String> {
        Some(self.address().ok()?.origin().ascii_serialization())
    }

    /// `text` without the secret in any form a request carries it in, so that a server which
    /// repeats what it was sent cannot put it on the screen or in a log.
    pub fn redact(&self, text: &str, secret: Option<&str>) -> String {
        self.secret_forms(secret)
            .iter()
            .fold(text.to_owned(), |text, form| {
                text.replace(form.as_str(), "•••")
            })
    }

    /// [`Self::redact`] for bytes in any encoding.
    pub fn redact_bytes(&self, bytes: &[u8], secret: Option<&str>) -> Vec<u8> {
        self.secret_forms(secret)
            .iter()
            .fold(bytes.to_vec(), |bytes, form| {
                replaced(&bytes, form.as_bytes(), "•••".as_bytes())
            })
    }

    /// The ways the secret can be written in an answer.
    fn secret_forms(&self, secret: Option<&str>) -> Vec<String> {
        // Shorter than this, taking it out would garble the text and hide little.
        let Some(secret) = secret.filter(|secret| secret.len() >= 6) else {
            return Vec::new();
        };
        let mut forms = vec![
            secret.to_owned(),
            url::form_urlencoded::byte_serialize(secret.as_bytes()).collect(),
        ];
        if let Auth::Basic { user } = &self.auth {
            forms.push(base64(&format!("{user}:{secret}")));
        }
        // As it stands inside a JSON string.
        let quoted = serde_json::Value::String(secret.to_owned()).to_string();
        forms.push(quoted[1..quoted.len() - 1].to_owned());
        forms
    }

    /// A short word for what is read: the end of the address's path, or else the server's name.
    pub fn stem(&self) -> String {
        let Ok(url) = self.address() else {
            return String::new();
        };
        url.path_segments()
            .and_then(|mut segments| segments.rfind(|part| !part.is_empty()))
            .map(|part| part.split('.').next().unwrap_or(part).to_owned())
            .filter(|part| !part.is_empty())
            .unwrap_or_else(|| url.host_str().unwrap_or_default().to_owned())
    }

    /// The server's name, for a source's own.
    pub fn host(&self) -> String {
        self.address()
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// `address` as a URL of `plain` or `secure`, with nothing in it that a definition should not
/// hold, and secure unless it stays on this computer or `allow_plain`.
pub(crate) fn check_address(
    address: &str,
    plain: &str,
    secure: &str,
    allow_plain: bool,
) -> Result<Url, RestError> {
    let url = Url::parse(address.trim()).map_err(|_| RestError::Address)?;
    if !(url.scheme() == plain || url.scheme() == secure) || url.host().is_none() {
        return Err(RestError::Address);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(RestError::CredentialsInAddress);
    }
    if url.scheme() == plain && !allow_plain && !is_loopback(&url) {
        return Err(RestError::PlainHttp);
    }
    if let Some((name, _)) = url.query_pairs().find(|(name, _)| looks_secret(name)) {
        return Err(RestError::SecretInAddress(name.into_owned()));
    }
    Ok(url)
}

pub(crate) fn check_headers(
    headers: &BTreeMap<String, String>,
    auth: &Auth,
) -> Result<(), RestError> {
    for (name, value) in headers {
        if looks_secret(name) {
            return Err(RestError::SecretHeader(name.clone()));
        }
        if !header_is_sendable(name, value) {
            return Err(RestError::Header(name.clone()));
        }
    }
    if let Auth::Header { name } = auth
        && !header_is_sendable(name, "")
    {
        return Err(RestError::Header(name.clone()));
    }
    Ok(())
}

/// Puts the secret where `auth` says in a request to `url` with `headers`.
pub(crate) fn authenticate(
    auth: &Auth,
    secret: Option<&str>,
    url: &mut Url,
    headers: &mut Vec<(String, String)>,
) -> Result<(), RestError> {
    let secret = || {
        secret
            .filter(|secret| !secret.is_empty())
            .ok_or(RestError::NoSecret)
    };
    match auth {
        Auth::None => {}
        Auth::Bearer => {
            headers.push(("Authorization".to_owned(), format!("Bearer {}", secret()?)));
        }
        Auth::Basic { user } => {
            let pair = format!("{user}:{}", secret()?);
            headers.push((
                "Authorization".to_owned(),
                format!("Basic {}", base64(&pair)),
            ));
        }
        Auth::Header { name } => headers.push((name.clone(), secret()?.to_owned())),
        Auth::Query { name } => set_query(url, name, secret()?),
        Auth::Message => return Err(RestError::MessageAuth),
    }
    if let Some((name, _)) = headers
        .iter()
        .find(|(name, value)| !header_is_sendable(name, value))
    {
        return Err(RestError::Header(name.clone()));
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Values {
    since_ms: i64,
    until_ms: i64,
    page: u32,
    offset: u64,
    cursor: String,
}

fn iso(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|at| at.to_string())
        .unwrap_or_default()
}

/// `template` with the placeholders it knows filled in; other braces stay, as in a JSON body.
fn fill(template: &str, values: &Values) -> String {
    let known = [
        ("{since}", values.since_ms.div_euclid(1_000).to_string()),
        ("{since_ms}", values.since_ms.to_string()),
        ("{since_iso}", iso(values.since_ms)),
        ("{until}", values.until_ms.div_euclid(1_000).to_string()),
        ("{until_ms}", values.until_ms.to_string()),
        ("{until_iso}", iso(values.until_ms)),
        ("{page}", values.page.to_string()),
        ("{offset}", values.offset.to_string()),
        ("{cursor}", values.cursor.clone()),
    ];
    known
        .iter()
        .fold(template.to_owned(), |text, (name, value)| {
            text.replace(name, value)
        })
}

/// One request to send. Redirects are not to be followed: the answer goes to [`Pull::answer`].
#[derive(Clone, Eq, PartialEq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

impl fmt::Debug for Request {
    /// Without the query, the headers' values or the body, any of which may hold the secret.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let address = self.url.split('?').next().unwrap_or_default();
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        write!(formatter, "{:?} {address} {names:?}", self.method)
    }
}

/// What a status means for the pull.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    /// The body holds rows.
    Rows,
    /// Send [`Pull::request`] again: it now names where the server pointed.
    Moved,
}

/// One bringing up to date, over as many requests as it takes.
#[derive(Debug)]
pub struct Pull {
    settings: RestSettings,
    origin: url::Origin,
    since_ms: i64,
    now_ms: i64,
    page: u32,
    offset: u64,
    cursor: String,
    /// Where the next request goes instead of the settings' address.
    next: Option<Url>,
    /// The start of the window being asked for.
    window_ms: i64,
    /// The newest time any answer has held.
    newest: Option<i64>,
    /// Whether every answer so far began where the one before it ended or later.
    ascending: bool,
    complete: Option<i64>,
    answers: u32,
    redirects: u32,
    visited: BTreeSet<String>,
}

impl Pull {
    /// `complete_ms` is what an earlier pull's [`Self::complete_up_to`] said.
    pub fn new(
        settings: &RestSettings,
        complete_ms: Option<i64>,
        now_ms: i64,
    ) -> Result<Self, RestError> {
        settings.validate()?;
        let since_ms = complete_ms.or(settings.from_ms).unwrap_or(0);
        Ok(Self {
            origin: settings.address()?.origin(),
            since_ms,
            now_ms,
            page: match settings.pagination {
                Pagination::Page { first, .. } => first,
                _ => 0,
            },
            offset: 0,
            cursor: String::new(),
            next: None,
            window_ms: since_ms,
            newest: None,
            ascending: true,
            complete: None,
            answers: 0,
            redirects: 0,
            visited: BTreeSet::new(),
            settings: settings.clone(),
        })
    }

    fn values(&self) -> Values {
        let until_ms = match self.settings.pagination {
            Pagination::Window { span_secs } => self
                .window_ms
                .saturating_add(span_ms(span_secs))
                .min(self.now_ms),
            _ => self.now_ms,
        };
        Values {
            since_ms: match self.settings.pagination {
                Pagination::Window { .. } => self.window_ms,
                _ => self.since_ms,
            },
            until_ms,
            page: self.page,
            offset: self.offset,
            cursor: self.cursor.clone(),
        }
    }

    pub fn request(&self, secret: Option<&str>) -> Result<Request, RestError> {
        let values = self.values();
        let mut url = match &self.next {
            Some(next) => next.clone(),
            None => {
                // A cursor is the server's text: it goes into an address as one value.
                let address = Values {
                    cursor: encoded(&self.cursor),
                    ..values.clone()
                };
                let mut url = Url::parse(fill(&self.settings.url, &address).trim())
                    .map_err(|_| RestError::Address)?;
                let param = match &self.settings.pagination {
                    Pagination::Page { param, .. } => Some((param, values.page.to_string())),
                    Pagination::Offset { param } => Some((param, values.offset.to_string())),
                    Pagination::Cursor { param, .. } => {
                        (!self.cursor.is_empty()).then(|| (param, self.cursor.clone()))
                    }
                    _ => None,
                };
                if let Some((name, value)) = param.filter(|(name, _)| !name.is_empty()) {
                    set_query(&mut url, name, &value);
                }
                url
            }
        };
        // Checked again: a placeholder must not have changed where the request goes.
        self.same_origin(&url)?;
        let mut headers: Vec<(String, String)> = self
            .settings
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        authenticate(&self.settings.auth, secret, &mut url, &mut headers)?;
        let body = match self.settings.method {
            Method::Get => None,
            Method::Post | Method::Put => {
                if !headers
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                {
                    headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
                }
                let form = headers.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("content-type") && value.contains("urlencoded")
                });
                let body = Values {
                    cursor: if form {
                        encoded(&self.cursor)
                    } else {
                        in_json_string(&self.cursor)
                    },
                    ..values.clone()
                };
                Some(fill(&self.settings.body, &body).into_bytes())
            }
        };
        Ok(Request {
            method: self.settings.method,
            url: url.into(),
            headers,
            body,
        })
    }

    fn same_origin(&self, url: &Url) -> Result<(), RestError> {
        if url.origin() == self.origin {
            Ok(())
        } else {
            Err(RestError::OtherOrigin(
                url.host_str().unwrap_or_default().to_owned(),
            ))
        }
    }

    /// Where `reference`, relative or whole, points from the request just sent.
    fn resolve(&self, reference: &str) -> Result<Url, RestError> {
        let sent = match &self.next {
            Some(next) => next.clone(),
            None => Url::parse(fill(&self.settings.url, &self.values()).trim())
                .map_err(|_| RestError::Address)?,
        };
        let url = sent.join(reference).map_err(|_| RestError::Address)?;
        self.same_origin(&url)?;
        Ok(url)
    }

    /// Takes the status of the answer to [`Self::request`]. `location` and `retry_after` are the
    /// headers of those names.
    pub fn answer(
        &mut self,
        status: u16,
        location: Option<&str>,
        retry_after: Option<&str>,
    ) -> Result<Answer, RestError> {
        match status {
            200..=299 => {
                self.redirects = 0;
                Ok(Answer::Rows)
            }
            301 | 302 | 303 | 307 | 308 => {
                self.redirects += 1;
                if self.redirects > MAX_REDIRECTS {
                    return Err(RestError::Redirects);
                }
                let location = location.ok_or(RestError::Status(status))?;
                self.next = Some(self.resolve(location)?);
                Ok(Answer::Moved)
            }
            401 | 403 => Err(RestError::Unauthorized(status)),
            429 => Err(RestError::RateLimited {
                retry_after_secs: retry_after.and_then(|seconds| seconds.trim().parse().ok()),
            }),
            _ => Err(RestError::Status(status)),
        }
    }

    /// The time up to which this pull has everything the server had from where it started.
    /// `None` while it cannot tell: pages have to be read to the end, unless they are time windows
    /// or the server is said to give the oldest first.
    pub fn complete_up_to(&self) -> Option<i64> {
        self.complete
    }

    /// Takes an answer with rows: `rows` is how many it held, `times` the times of those that
    /// could be read, `link` its `Link` header. Says whether there is another request to send.
    pub fn advance(
        &mut self,
        body: &[u8],
        rows: u64,
        times: Span,
        link: Option<&str>,
    ) -> Result<bool, RestError> {
        self.answers += 1;
        if let Some((first, last)) = times {
            self.ascending &= self.newest.is_none_or(|newest| first >= newest);
            self.newest = self.newest.max(Some(last));
        }
        let asked_until = self.values().until_ms;
        let more = match self.settings.pagination.clone() {
            Pagination::None => false,
            Pagination::Page { .. } => {
                self.page = self.page.saturating_add(1);
                self.next = None;
                rows > 0
            }
            Pagination::Offset { .. } => {
                self.offset = self.offset.saturating_add(rows);
                self.next = None;
                rows > 0
            }
            Pagination::Cursor { pointer, .. } => match text_at(body, &pointer)? {
                Some(cursor) if cursor != self.cursor => {
                    self.cursor = cursor;
                    self.next = None;
                    true
                }
                Some(_) => return Err(RestError::Loops),
                None => false,
            },
            Pagination::NextUrl { pointer } => match text_at(body, &pointer)? {
                Some(reference) => self.follow(&reference)?,
                None => false,
            },
            Pagination::LinkHeader => match link.and_then(link::next) {
                Some(reference) => self.follow(reference)?,
                None => false,
            },
            Pagination::Window { span_secs } => {
                self.window_ms = self.window_ms.saturating_add(span_ms(span_secs));
                self.next = None;
                self.window_ms < self.now_ms
            }
        };
        if !more {
            self.complete = self.complete.max(self.newest);
        } else if let Pagination::Window { span_secs } = self.settings.pagination {
            // Windows are asked for from the oldest on, so one long past is done even when it
            // held nothing. A recent one may still get rows published late, and is done only as
            // far as rows were seen.
            let long_past =
                asked_until.min(self.now_ms.saturating_sub(late_ms(span_ms(span_secs))));
            let long_past = Some(long_past).filter(|point| *point > self.since_ms);
            self.complete = self.complete.max(self.newest).max(long_past);
        } else if self.settings.oldest_first && self.ascending && self.answers >= 2 {
            // Two pages in order, so that a wrong setting does not skip what comes after one.
            self.complete = self.complete.max(self.newest);
        }
        if more && self.answers >= MAX_PAGES {
            return Err(RestError::TooManyPages);
        }
        Ok(more)
    }

    fn follow(&mut self, reference: &str) -> Result<bool, RestError> {
        let url = self.resolve(reference)?;
        if !self.visited.insert(url.as_str().to_owned()) {
            return Err(RestError::Loops);
        }
        self.next = Some(url);
        Ok(true)
    }
}

/// How long after the time it describes a row is still waited for.
pub const LATE_MS: i64 = 2 * 24 * 60 * 60 * 1_000;

/// How long a window of `span_ms` is waited on: [`LATE_MS`], at most a hundred requests' worth of
/// short windows, and never less than three of them.
fn late_ms(span_ms: i64) -> i64 {
    LATE_MS
        .min(span_ms.saturating_mul(100))
        .max(span_ms.saturating_mul(3))
}

/// The name of a secret written out in a request body, as JSON or as a form.
fn secret_in_body(body: &str) -> Option<String> {
    // Placeholders stand where a number would, so that the body still reads as JSON.
    let filled = fill(body, &Values::default());
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&filled) {
        return crate::stream::literal_secret(&value);
    }
    if body.trim_start().starts_with(['{', '[']) {
        return None;
    }
    url::form_urlencoded::parse(body.as_bytes())
        .find(|(name, value)| looks_secret(name) && !value.is_empty())
        .map(|(name, _)| name.into_owned())
}

/// `bytes` with every `from` written as `to`.
fn replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        match rest.strip_prefix(from).filter(|_| !from.is_empty()) {
            Some(after) => {
                out.extend_from_slice(to);
                rest = after;
            }
            None => {
                out.push(rest[0]);
                rest = &rest[1..];
            }
        }
    }
    out
}

fn encoded(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// `text` as it stands between the quotes of a JSON string.
fn in_json_string(text: &str) -> String {
    let quoted = serde_json::Value::from(text).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

fn span_ms(span_secs: u64) -> i64 {
    i64::try_from(span_secs.max(1).saturating_mul(1_000)).unwrap_or(i64::MAX)
}

/// The text or number at `pointer`; `None` where there is none, or it is empty or null.
fn text_at(body: &[u8], pointer: &str) -> Result<Option<String>, RestError> {
    let document: Value = serde_json::from_slice(body).map_err(|_| RestError::NotJson)?;
    Ok(match document.pointer(pointer) {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    })
}

/// Sets the query parameter `name`, replacing one of that name.
fn set_query(url: &mut Url, name: &str, value: &str) {
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(held, _)| held != name)
        .map(|(held, value)| (held.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(kept)
        .append_pair(name, value);
}

/// Standard base64, for HTTP Basic.
fn base64(text: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in text.as_bytes().chunks(3) {
        let mut word = [0_u8; 3];
        word[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from_be_bytes([0, word[0], word[1], word[2]]);
        for place in 0..4 {
            if place <= chunk.len() {
                out.push(char::from(
                    ALPHABET[(bits >> (18 - 6 * place)) as usize & 63],
                ));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
