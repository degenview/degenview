//! What is asked of a server or a database being set up, as typed; and the web API and stream
//! forms.

use super::database::DatabaseForm;
use degenview_data::database::{DatabaseError, DatabaseSettings};
use degenview_data::decode::Format;
use degenview_data::rest::{Auth, MIN_EVERY_SECS, Method, Pagination, RestError, RestSettings};
use degenview_data::source::Connector;
use degenview_data::stream::{
    Backfill, DEFAULT_HEARTBEAT_SECS, Heartbeat, Reply, SECRET, StreamSettings,
};
use degenview_data::time::{TimeFormat, TimeReader};
use std::fmt;

/// A secret as typed. It is never shown by `Debug` and never part of a definition.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(if self.0.is_empty() {
            "no secret"
        } else {
            "<redacted>"
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AuthKind {
    #[default]
    None,
    Bearer,
    Header,
    Query,
    Basic,
    /// Streams only.
    Message,
}

impl AuthKind {
    /// What a web API offers; a stream offers [`Self::STREAM`].
    pub const API: [Self; 5] = [
        Self::None,
        Self::Bearer,
        Self::Header,
        Self::Query,
        Self::Basic,
    ];
    pub const STREAM: [Self; 6] = [
        Self::None,
        Self::Message,
        Self::Bearer,
        Self::Header,
        Self::Query,
        Self::Basic,
    ];

    /// Whether it needs a header's, a parameter's or a user's name besides the secret.
    pub fn is_named(self) -> bool {
        matches!(self, Self::Header | Self::Query | Self::Basic)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PageKind {
    #[default]
    None,
    Page,
    Offset,
    Cursor,
    NextUrl,
    LinkHeader,
    Window,
}

impl PageKind {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Page,
        Self::Offset,
        Self::Cursor,
        Self::NextUrl,
        Self::LinkHeader,
        Self::Window,
    ];
}

/// The first step of a source that is asked for its data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Form {
    Web(Box<WebForm>),
    Database(Box<DatabaseForm>),
}

impl Form {
    pub fn settings(&self) -> Result<Asked, FormProblem> {
        match self {
            Self::Web(form) => form.settings(),
            Self::Database(form) => form.settings(),
        }
    }

    /// The key or password as typed.
    pub fn secret(&self) -> &Secret {
        match self {
            Self::Web(form) => &form.secret,
            Self::Database(form) => &form.password,
        }
    }

    pub fn is_stream(&self) -> bool {
        matches!(self, Self::Web(form) if form.stream.is_some())
    }

    /// Whether it does more than fetch from an address, which a person should see.
    pub fn sends_more(&self) -> bool {
        matches!(self, Self::Web(form) if form.sends_more())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormProblem {
    Database(DatabaseError),
    /// The port is not a port number.
    Port,
    /// What the request itself refuses.
    Request(RestError),
    Every,
    From,
    FirstPage,
    Window,
    /// Where the answer says what comes next is not given, or is not a JSON Pointer.
    Pointer,
    /// A header, parameter or user name is missing.
    AuthName,
    /// The seconds of silence are not a number.
    Silence,
    /// The seconds between heartbeats are not a number.
    HeartbeatEvery,
    /// The key goes in a message, and no message says where.
    SecretPlace,
    /// What the history request refuses.
    History(RestError),
}

/// What a form describes.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Api(RestSettings),
    Stream(Box<StreamSettings>),
    Database(DatabaseSettings),
}

impl Asked {
    pub fn needs_secret(&self) -> bool {
        match self {
            Self::Api(request) => request.auth.needs_secret(),
            Self::Stream(stream) => stream.auth.needs_secret(),
            Self::Database(database) => database.needs_secret(),
        }
    }

    /// The server a secret is typed for.
    pub fn origin(&self) -> Option<String> {
        match self {
            Self::Api(request) => request.origin(),
            Self::Stream(stream) => stream.origin(),
            Self::Database(database) => database.origin(),
        }
    }

    /// Whether `connector` is of this: how a history answers is found by asking, not typed.
    pub fn describes(&self, connector: &Connector) -> bool {
        match (self, connector) {
            (Self::Api(typed), Connector::Rest { request, .. }) => typed == request,
            (Self::Database(typed), Connector::Database { database, .. }) => typed == database,
            (Self::Stream(typed), Connector::Stream { stream, .. }) => {
                let history = |settings: &StreamSettings| {
                    settings.backfill.as_ref().map(|held| held.request.clone())
                };
                history(typed) == history(stream)
                    && StreamSettings {
                        backfill: None,
                        ..(**typed).clone()
                    } == StreamSettings {
                        backfill: None,
                        ..(**stream).clone()
                    }
            }
            _ => false,
        }
    }
}

/// What only a stream has.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StreamForm {
    /// Messages to send once connected, one a line.
    pub send: String,
    /// The reply to wait for before `then` goes, as `/pointer=value`; empty to send everything at once.
    pub after: String,
    /// Messages to send once that reply has come, one a line.
    pub then: String,
    pub rows: String,
    pub sequence: String,
    /// The address of the history, empty for none.
    pub history: String,
    /// What a setup says about the history request besides its address.
    history_kept: RestSettings,
    pub silence_secs: String,
    /// A message to send every so often; empty for none.
    pub heartbeat: String,
    pub heartbeat_secs: String,
}

impl Default for StreamForm {
    fn default() -> Self {
        Self {
            send: String::new(),
            after: String::new(),
            then: String::new(),
            rows: String::new(),
            sequence: String::new(),
            history: String::new(),
            history_kept: RestSettings {
                every_secs: 60,
                ..RestSettings::default()
            },
            silence_secs: "60".to_owned(),
            heartbeat: String::new(),
            heartbeat_secs: DEFAULT_HEARTBEAT_SECS.to_string(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebForm {
    pub url: String,
    pub method: Method,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub auth: AuthKind,
    /// The header's or parameter's name, or the user name.
    pub auth_name: String,
    /// Typed now; empty keeps what is stored.
    pub secret: Secret,
    pub pages: PageKind,
    pub page_param: String,
    pub pointer: String,
    pub first_page: String,
    pub window_minutes: String,
    pub every_secs: String,
    /// Where the first reading starts, as an ISO 8601 date or time.
    pub from: String,
    /// Plain `http` or `ws` to another computer.
    pub allow_http: bool,
    /// What a stream has besides; `None` for a web API.
    pub stream: Option<StreamForm>,
    /// The pages come oldest first, which only the person knows.
    pub oldest_first: bool,
}

impl Default for WebForm {
    fn default() -> Self {
        Self {
            url: String::new(),
            method: Method::Get,
            headers: Vec::new(),
            body: String::new(),
            auth: AuthKind::None,
            auth_name: String::new(),
            secret: Secret::default(),
            pages: PageKind::None,
            page_param: String::new(),
            pointer: String::new(),
            first_page: "1".to_owned(),
            window_minutes: "1440".to_owned(),
            every_secs: "60".to_owned(),
            from: String::new(),
            allow_http: false,
            stream: None,
            oldest_first: false,
        }
    }
}

/// Where a first reading starts, as typed.
pub(super) fn start(text: &str) -> Result<Option<i64>, FormProblem> {
    match text.trim() {
        "" => Ok(None),
        text => TimeReader::new(TimeFormat::Iso8601, "UTC")
            .and_then(|reader| reader.read(text))
            .map(Some)
            .map_err(|_| FormProblem::From),
    }
}

pub(super) fn time_text(ms: i64) -> String {
    let Ok(at) = jiff::Timestamp::from_millisecond(ms) else {
        return String::new();
    };
    let text = at.to_string();
    text.strip_suffix("T00:00:00Z")
        .map_or_else(|| text.clone(), str::to_owned)
}

impl WebForm {
    /// An empty form for a stream.
    pub fn for_stream() -> Self {
        Self {
            stream: Some(StreamForm::default()),
            ..Self::default()
        }
    }

    pub fn of_stream(settings: &StreamSettings) -> Self {
        let mut stream = StreamForm {
            send: settings.send.join("\n"),
            after: settings
                .after
                .as_ref()
                .map(|reply| format!("{}={}", reply.pointer, reply.equals))
                .unwrap_or_default(),
            then: settings.then.join("\n"),
            rows: settings.rows.clone(),
            sequence: settings.sequence.clone(),
            silence_secs: settings.silence_secs.to_string(),
            heartbeat: settings
                .heartbeat
                .as_ref()
                .map(|heartbeat| heartbeat.message.clone())
                .unwrap_or_default(),
            heartbeat_secs: settings.heartbeat.as_ref().map_or_else(
                || DEFAULT_HEARTBEAT_SECS.to_string(),
                |heartbeat| heartbeat.every_secs.to_string(),
            ),
            ..StreamForm::default()
        };
        let mut from = String::new();
        if let Some(backfill) = &settings.backfill {
            stream.history = backfill.request.url.clone();
            from = backfill.request.from_ms.map(time_text).unwrap_or_default();
            stream.history_kept = backfill.request.clone();
        }
        let mut form = Self {
            url: settings.url.clone(),
            headers: settings
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            from,
            allow_http: settings.allow_plain,
            stream: Some(stream),
            ..Self::default()
        };
        form.set_auth(&settings.auth);
        form
    }

    /// As [`Self::from_file`], for a stream.
    pub fn from_file_stream(settings: &StreamSettings) -> Self {
        Self {
            allow_http: false,
            ..Self::of_stream(settings)
        }
    }

    fn set_auth(&mut self, auth: &Auth) {
        let (kind, name) = match auth {
            Auth::None => (AuthKind::None, None),
            Auth::Bearer => (AuthKind::Bearer, None),
            Auth::Basic { user } => (AuthKind::Basic, Some(user)),
            Auth::Header { name } => (AuthKind::Header, Some(name)),
            Auth::Query { name } => (AuthKind::Query, Some(name)),
            Auth::Message => (AuthKind::Message, None),
        };
        self.auth = kind;
        if let Some(name) = name {
            self.auth_name.clone_from(name);
        }
    }

    pub fn of(settings: &RestSettings) -> Self {
        let mut form = Self {
            url: settings.url.clone(),
            method: settings.method,
            headers: settings
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
            body: settings.body.clone(),
            every_secs: settings.every_secs.to_string(),
            from: settings.from_ms.map(time_text).unwrap_or_default(),
            allow_http: settings.allow_http,
            oldest_first: settings.oldest_first,
            ..Self::default()
        };
        form.set_auth(&settings.auth);
        match &settings.pagination {
            Pagination::None => {}
            Pagination::Page { param, first } => {
                form.pages = PageKind::Page;
                form.page_param.clone_from(param);
                form.first_page = first.to_string();
            }
            Pagination::Offset { param } => {
                form.pages = PageKind::Offset;
                form.page_param.clone_from(param);
            }
            Pagination::Cursor { param, pointer } => {
                form.pages = PageKind::Cursor;
                form.page_param.clone_from(param);
                form.pointer.clone_from(pointer);
            }
            Pagination::NextUrl { pointer } => {
                form.pages = PageKind::NextUrl;
                form.pointer.clone_from(pointer);
            }
            Pagination::LinkHeader => form.pages = PageKind::LinkHeader,
            Pagination::Window { span_secs } => {
                form.pages = PageKind::Window;
                form.window_minutes = (span_secs / 60).to_string();
            }
        }
        form
    }

    /// A request that came in a file someone may have written for another purpose: what weakens
    /// the connection is not taken from it.
    pub fn from_file(settings: &RestSettings) -> Self {
        Self {
            allow_http: false,
            ..Self::of(settings)
        }
    }

    /// Whether it sends more than an address and a sign-in, which a person should see.
    pub fn sends_more(&self) -> bool {
        self.method != Method::Get
            || !self.headers.is_empty()
            || self
                .stream
                .as_ref()
                .is_some_and(|stream| !stream.history.is_empty())
    }

    fn auth(&self) -> Result<Auth, FormProblem> {
        let name = self.auth_name.trim().to_owned();
        if self.auth.is_named() && name.is_empty() {
            return Err(FormProblem::AuthName);
        }
        Ok(match self.auth {
            AuthKind::None => Auth::None,
            AuthKind::Bearer => Auth::Bearer,
            AuthKind::Basic => Auth::Basic { user: name },
            AuthKind::Header => Auth::Header { name },
            AuthKind::Query => Auth::Query { name },
            AuthKind::Message => Auth::Message,
        })
    }

    /// Whether the pages are given in an order of the server's own: time windows are asked for
    /// from the oldest on.
    pub fn has_ordered_pages(&self) -> bool {
        !matches!(self.pages, PageKind::None | PageKind::Window)
    }

    fn pagination(&self) -> Result<Pagination, FormProblem> {
        let param = self.page_param.trim().to_owned();
        let pointer = || {
            let pointer = self.pointer.trim();
            pointer
                .starts_with('/')
                .then(|| pointer.to_owned())
                .ok_or(FormProblem::Pointer)
        };
        Ok(match self.pages {
            PageKind::None => Pagination::None,
            PageKind::Page => Pagination::Page {
                param,
                first: self
                    .first_page
                    .trim()
                    .parse()
                    .map_err(|_| FormProblem::FirstPage)?,
            },
            PageKind::Offset => Pagination::Offset { param },
            PageKind::Cursor => Pagination::Cursor {
                param,
                pointer: pointer()?,
            },
            PageKind::NextUrl => Pagination::NextUrl {
                pointer: pointer()?,
            },
            PageKind::LinkHeader => Pagination::LinkHeader,
            PageKind::Window => match self.window_minutes.trim().parse::<u32>() {
                Ok(minutes) if minutes > 0 => Pagination::Window {
                    span_secs: u64::from(minutes) * 60,
                },
                _ => return Err(FormProblem::Window),
            },
        })
    }

    /// The request or stream as typed, or the first thing wrong with it.
    pub fn settings(&self) -> Result<Asked, FormProblem> {
        match &self.stream {
            Some(stream) => self
                .stream_settings(stream)
                .map(Box::new)
                .map(Asked::Stream),
            None => self.request().map(Asked::Api),
        }
    }

    fn named_headers(&self) -> std::collections::BTreeMap<String, String> {
        self.headers
            .iter()
            .filter(|(name, _)| !name.trim().is_empty())
            .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
            .collect()
    }

    fn stream_settings(&self, stream: &StreamForm) -> Result<StreamSettings, FormProblem> {
        let pointer = |text: &str| {
            let text = text.trim();
            (text.is_empty() || text.starts_with('/'))
                .then(|| text.to_owned())
                .ok_or(FormProblem::Pointer)
        };
        let lines = |text: &str| -> Vec<String> {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let send = lines(&stream.send);
        let then = lines(&stream.then);
        let auth = self.auth()?;
        if auth == Auth::Message
            && !send
                .iter()
                .chain(&then)
                .any(|message| message.contains(SECRET))
        {
            return Err(FormProblem::SecretPlace);
        }
        // `/state=AUTHORIZED`; a text without its `=` has no value, which `validate` refuses.
        let after = match stream.after.trim() {
            "" => None,
            text => {
                let (pointer, equals) = text.split_once('=').unwrap_or((text, ""));
                Some(Reply {
                    pointer: pointer.trim().to_owned(),
                    equals: equals.trim().to_owned(),
                })
            }
        };
        let mut settings = StreamSettings {
            url: self.url.trim().to_owned(),
            headers: self.named_headers(),
            auth,
            send,
            then,
            after,
            rows: pointer(&stream.rows)?,
            sequence: pointer(&stream.sequence)?,
            backfill: None,
            heartbeat: match stream.heartbeat.trim() {
                "" => None,
                message => Some(Heartbeat {
                    message: message.to_owned(),
                    every_secs: stream
                        .heartbeat_secs
                        .trim()
                        .parse()
                        .map_err(|_| FormProblem::HeartbeatEvery)?,
                }),
            },
            silence_secs: stream
                .silence_secs
                .trim()
                .parse()
                .map_err(|_| FormProblem::Silence)?,
            allow_plain: self.allow_http,
        };
        settings.validate().map_err(FormProblem::Request)?;
        let history = stream.history.trim();
        if !history.is_empty() {
            let mut request = RestSettings {
                url: history.to_owned(),
                from_ms: start(&self.from)?,
                allow_http: self.allow_http,
                ..stream.history_kept.clone()
            };
            // The stream's sign-in, where the history is on the same server.
            let same = request.origin() == settings.origin();
            request.auth = match &settings.auth {
                Auth::Message => Auth::None,
                auth if same => auth.clone(),
                _ => Auth::None,
            };
            request.validate().map_err(FormProblem::History)?;
            settings.backfill = Some(Backfill {
                request,
                format: Format::Json {
                    rows: String::new(),
                },
            });
        }
        Ok(settings)
    }

    fn request(&self) -> Result<RestSettings, FormProblem> {
        let every_secs = match self.every_secs.trim().parse::<u64>() {
            Ok(seconds) if seconds >= MIN_EVERY_SECS => seconds,
            _ => return Err(FormProblem::Every),
        };
        let from_ms = start(&self.from)?;
        let settings = RestSettings {
            url: self.url.trim().to_owned(),
            method: self.method,
            headers: self.named_headers(),
            body: match self.method {
                Method::Get => String::new(),
                Method::Post | Method::Put => self.body.clone(),
            },
            auth: self.auth()?,
            pagination: self.pagination()?,
            // Only where there are pages whose order could matter.
            oldest_first: self.oldest_first && self.has_ordered_pages(),
            every_secs,
            from_ms,
            allow_http: self.allow_http,
        };
        settings.validate().map_err(FormProblem::Request)?;
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_reads_back_as_the_request_it_was_made_from() {
        let mut form = WebForm {
            url: "https://api.test/v1/x".to_owned(),
            method: Method::Post,
            headers: vec![("Accept".to_owned(), "application/json".to_owned())],
            body: "{}".to_owned(),
            auth: AuthKind::Header,
            auth_name: "X-API-Key".to_owned(),
            from: "2024-03-05".to_owned(),
            ..WebForm::default()
        };
        for pages in PageKind::ALL {
            form.pages = pages;
            form.pointer = match pages {
                PageKind::Cursor | PageKind::NextUrl => "/next".to_owned(),
                _ => String::new(),
            };
            let Ok(Asked::Api(settings)) = form.settings() else {
                panic!("{pages:?}");
            };
            assert_eq!(
                WebForm::of(&settings).settings(),
                Ok(Asked::Api(settings)),
                "{pages:?}"
            );
        }
    }

    #[test]
    fn a_stream_form_reads_back_and_signs_the_history_only_on_the_same_server() {
        let mut form = WebForm {
            url: "wss://api.test/ws".to_owned(),
            auth: AuthKind::Bearer,
            from: "2024-03-05".to_owned(),
            ..WebForm::for_stream()
        };
        let stream = form.stream.as_mut().unwrap();
        stream.send = "{\"op\":\"sub\"}\n\n".to_owned();
        stream.rows = "/data".to_owned();
        stream.history = "https://api.test/history?from={since}".to_owned();
        let Ok(Asked::Stream(settings)) = form.settings() else {
            panic!("{:?}", form.settings());
        };
        assert_eq!(settings.send, [r#"{"op":"sub"}"#]);
        assert_eq!(
            settings.backfill.as_ref().unwrap().request.auth,
            Auth::Bearer
        );
        assert_eq!(
            WebForm::of_stream(&settings).settings(),
            Ok(Asked::Stream(settings))
        );

        form.stream.as_mut().unwrap().history = "https://other.test/history".to_owned();
        let Ok(Asked::Stream(settings)) = form.settings() else {
            panic!("{:?}", form.settings());
        };
        assert_eq!(settings.backfill.as_ref().unwrap().request.auth, Auth::None);

        form.auth = AuthKind::Message;
        assert_eq!(form.settings(), Err(FormProblem::SecretPlace));
    }

    #[test]
    fn a_reply_to_wait_for_is_typed_as_a_pointer_and_a_value_and_read_back() {
        let mut form = WebForm {
            url: "wss://api.test/ws".to_owned(),
            auth: AuthKind::Message,
            ..WebForm::for_stream()
        };
        let stream = form.stream.as_mut().unwrap();
        stream.send = "{\"type\":\"AUTH\",\"token\":\"{secret}\"}".to_owned();
        stream.after = " /state = AUTHORIZED ".to_owned();
        stream.then = "{\"type\":\"SUB\"}\n\n".to_owned();
        let Ok(Asked::Stream(settings)) = form.settings() else {
            panic!("{:?}", form.settings());
        };
        assert_eq!(
            settings.after,
            Some(Reply {
                pointer: "/state".to_owned(),
                equals: "AUTHORIZED".to_owned(),
            })
        );
        assert_eq!(settings.then, [r#"{"type":"SUB"}"#]);
        assert_eq!(
            WebForm::of_stream(&settings).settings(),
            Ok(Asked::Stream(settings))
        );

        // A reply without a value, or without anything to send after it, is refused.
        let stream = form.stream.as_mut().unwrap();
        stream.after = "/state".to_owned();
        assert_eq!(form.settings(), Err(FormProblem::Request(RestError::Reply)));
        let stream = form.stream.as_mut().unwrap();
        stream.after = "/state=AUTHORIZED".to_owned();
        stream.then.clear();
        assert_eq!(form.settings(), Err(FormProblem::Request(RestError::Reply)));
        // The key may be where the messages after the reply say it, and nowhere else.
        let stream = form.stream.as_mut().unwrap();
        stream.send = "{\"type\":\"SETUP\"}".to_owned();
        stream.then = "{\"type\":\"AUTH\",\"token\":\"{secret}\"}".to_owned();
        assert!(matches!(form.settings(), Ok(Asked::Stream(_))));
        form.stream.as_mut().unwrap().then = "{}".to_owned();
        assert_eq!(form.settings(), Err(FormProblem::SecretPlace));
    }

    #[test]
    fn a_heartbeat_is_typed_as_a_message_and_seconds_and_read_back() {
        let mut form = WebForm {
            url: "wss://api.test/ws".to_owned(),
            ..WebForm::for_stream()
        };
        let Ok(Asked::Stream(settings)) = form.settings() else {
            panic!("{:?}", form.settings());
        };
        assert_eq!(settings.heartbeat, None, "none unless a message is typed");

        let stream = form.stream.as_mut().unwrap();
        stream.heartbeat = " {\"type\":\"KEEPALIVE\"} ".to_owned();
        let Ok(Asked::Stream(settings)) = form.settings() else {
            panic!("{:?}", form.settings());
        };
        assert_eq!(
            settings.heartbeat,
            Some(Heartbeat {
                message: r#"{"type":"KEEPALIVE"}"#.to_owned(),
                every_secs: DEFAULT_HEARTBEAT_SECS,
            })
        );
        let read = WebForm::of_stream(&settings);
        assert_eq!(read.settings(), Ok(Asked::Stream(settings)));

        let stream = form.stream.as_mut().unwrap();
        stream.heartbeat_secs = "often".to_owned();
        assert_eq!(form.settings(), Err(FormProblem::HeartbeatEvery));
        form.stream.as_mut().unwrap().heartbeat_secs = "0".to_owned();
        assert_eq!(
            form.settings(),
            Err(FormProblem::Request(RestError::Heartbeat))
        );
        // Seconds nobody typed do not matter while there is no message.
        let stream = form.stream.as_mut().unwrap();
        stream.heartbeat.clear();
        stream.heartbeat_secs = "often".to_owned();
        assert!(matches!(form.settings(), Ok(Asked::Stream(_))));
    }

    #[test]
    fn a_request_from_a_file_does_not_bring_plain_http_with_it() {
        let settings = RestSettings {
            url: "http://api.test/x".to_owned(),
            method: Method::Post,
            every_secs: 60,
            allow_http: true,
            ..RestSettings::default()
        };
        let form = WebForm::from_file(&settings);
        assert!(!form.allow_http && form.sends_more());
        assert_eq!(
            form.settings(),
            Err(FormProblem::Request(RestError::PlainHttp))
        );
    }

    #[test]
    fn what_is_missing_is_said_and_the_secret_is_not_shown() {
        let mut form = WebForm {
            url: "https://api.test/x".to_owned(),
            every_secs: "1".to_owned(),
            secret: Secret("s3cret".to_owned()),
            ..WebForm::default()
        };
        assert!(!format!("{form:?}").contains("s3cret"));
        assert_eq!(form.settings(), Err(FormProblem::Every));
        form.every_secs = "5".to_owned();
        form.auth = AuthKind::Query;
        assert_eq!(form.settings(), Err(FormProblem::AuthName));
        form.auth = AuthKind::None;
        form.pages = PageKind::Cursor;
        form.pointer = "next".to_owned();
        assert_eq!(form.settings(), Err(FormProblem::Pointer));
        form.pages = PageKind::Window;
        assert_eq!(
            form.settings(),
            Err(FormProblem::Request(RestError::NoStart))
        );
        form.from = "yesterday".to_owned();
        assert_eq!(form.settings(), Err(FormProblem::From));
    }
}
