//! A web API being set up: the request as typed.

use degenview_data::rest::{Auth, MIN_EVERY_SECS, Method, Pagination, RestError, RestSettings};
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
}

impl AuthKind {
    pub const ALL: [Self; 5] = [
        Self::None,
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebProblem {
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
    pub allow_http: bool,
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
            oldest_first: false,
        }
    }
}

fn time_text(ms: i64) -> String {
    let Ok(at) = jiff::Timestamp::from_millisecond(ms) else {
        return String::new();
    };
    let text = at.to_string();
    text.strip_suffix("T00:00:00Z")
        .map_or_else(|| text.clone(), str::to_owned)
}

impl WebForm {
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
        match &settings.auth {
            Auth::None => {}
            Auth::Bearer => form.auth = AuthKind::Bearer,
            Auth::Basic { user } => {
                form.auth = AuthKind::Basic;
                form.auth_name.clone_from(user);
            }
            Auth::Header { name } => {
                form.auth = AuthKind::Header;
                form.auth_name.clone_from(name);
            }
            Auth::Query { name } => {
                form.auth = AuthKind::Query;
                form.auth_name.clone_from(name);
            }
        }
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
        self.method != Method::Get || !self.headers.is_empty()
    }

    fn auth(&self) -> Result<Auth, WebProblem> {
        let name = self.auth_name.trim().to_owned();
        if self.auth.is_named() && name.is_empty() {
            return Err(WebProblem::AuthName);
        }
        Ok(match self.auth {
            AuthKind::None => Auth::None,
            AuthKind::Bearer => Auth::Bearer,
            AuthKind::Basic => Auth::Basic { user: name },
            AuthKind::Header => Auth::Header { name },
            AuthKind::Query => Auth::Query { name },
        })
    }

    /// Whether the pages are given in an order of the server's own: time windows are asked for
    /// from the oldest on.
    pub fn has_ordered_pages(&self) -> bool {
        !matches!(self.pages, PageKind::None | PageKind::Window)
    }

    fn pagination(&self) -> Result<Pagination, WebProblem> {
        let param = self.page_param.trim().to_owned();
        let pointer = || {
            let pointer = self.pointer.trim();
            pointer
                .starts_with('/')
                .then(|| pointer.to_owned())
                .ok_or(WebProblem::Pointer)
        };
        Ok(match self.pages {
            PageKind::None => Pagination::None,
            PageKind::Page => Pagination::Page {
                param,
                first: self
                    .first_page
                    .trim()
                    .parse()
                    .map_err(|_| WebProblem::FirstPage)?,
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
                _ => return Err(WebProblem::Window),
            },
        })
    }

    /// The request as typed, or the first thing wrong with it.
    pub fn settings(&self) -> Result<RestSettings, WebProblem> {
        let every_secs = match self.every_secs.trim().parse::<u64>() {
            Ok(seconds) if seconds >= MIN_EVERY_SECS => seconds,
            _ => return Err(WebProblem::Every),
        };
        let from_ms = match self.from.trim() {
            "" => None,
            text => Some(
                TimeReader::new(TimeFormat::Iso8601, "UTC")
                    .and_then(|reader| reader.read(text))
                    .map_err(|_| WebProblem::From)?,
            ),
        };
        let settings = RestSettings {
            url: self.url.trim().to_owned(),
            method: self.method,
            headers: self
                .headers
                .iter()
                .filter(|(name, _)| !name.trim().is_empty())
                .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
                .collect(),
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
        settings.validate().map_err(WebProblem::Request)?;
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
            let settings = form.settings().unwrap();
            assert_eq!(WebForm::of(&settings).settings(), Ok(settings), "{pages:?}");
        }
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
            Err(WebProblem::Request(RestError::PlainHttp))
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
        assert_eq!(form.settings(), Err(WebProblem::Every));
        form.every_secs = "5".to_owned();
        form.auth = AuthKind::Query;
        assert_eq!(form.settings(), Err(WebProblem::AuthName));
        form.auth = AuthKind::None;
        form.pages = PageKind::Cursor;
        form.pointer = "next".to_owned();
        assert_eq!(form.settings(), Err(WebProblem::Pointer));
        form.pages = PageKind::Window;
        assert_eq!(
            form.settings(),
            Err(WebProblem::Request(RestError::NoStart))
        );
        form.from = "yesterday".to_owned();
        assert_eq!(form.settings(), Err(WebProblem::From));
    }
}
