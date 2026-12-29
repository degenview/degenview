//! The signed-in session. A session token is asked for once and reused until the host refuses it;
//! a login the host refused is not sent again for a while, so that a mistyped password cannot
//! lock the account by being retried on every refresh.

use super::ForexCom;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::clock::Clock;
use crate::ports::http::{self, Answer, Http, Request, Retry};
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use degenview_market_core::market::forexcom::ForexComCredentials;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const HOST: &str = "https://ciapi.cityindex.com";
const TRADING_API: &str = "https://ciapi.cityindex.com/TradingAPI";

/// How long a refused login waits before the host is asked about it again.
const REFUSED_HOLD_MS: i64 = 10 * 60 * 1_000;

/// StoneX's own error codes, carried in the body of a failed answer.
const BAD_CREDENTIALS: i64 = 4010;
const BAD_SESSION: i64 = 4011;
const NO_DATA: i64 = 5001;
const THROTTLED: i64 = 5002;

impl ForexCom {
    /// The saved login, once per answer: what is fetched next is fetched with it.
    pub(super) fn login(&self) -> Result<ForexComCredentials, ProviderError> {
        self.credentials
            .forexcom()
            .map(|login| login.trimmed())
            .filter(ForexComCredentials::is_complete)
            .ok_or(error(ErrorKind::MissingKey))
    }
}

pub(super) fn error(kind: ErrorKind) -> ProviderError {
    ProviderError::new(DataSource::ForexCom, kind)
}

pub(super) fn malformed(detail: impl std::fmt::Display) -> ProviderError {
    ProviderError::malformed(DataSource::ForexCom, detail)
}

/// The value of `name` in `object`, in whatever case the host wrote it: its version 1 answers
/// are `PascalCase`, its version 2 ones `camelCase`.
pub(super) fn field<'a>(object: &'a Value, name: &str) -> Option<&'a Value> {
    object
        .as_object()?
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
        .filter(|value| !value.is_null())
}

/// A whole number, also when written with a fraction (`401484347.0`).
pub(super) fn integer(value: &Value) -> Option<i64> {
    let number = value.as_number()?;
    number.as_i64().or_else(|| {
        number
            .to_string()
            .strip_suffix(".0")
            .and_then(|digits| digits.parse().ok())
    })
}

/// A signed-in session of one login.
#[derive(Clone)]
pub(super) struct Session {
    token: String,
    /// The client account market searches are made for.
    pub client_account: i64,
    /// Whether that account trades spread bets and no CFDs, which decides the markets listed.
    pub spread_betting: bool,
}

#[derive(Default)]
struct State {
    /// The session of the login it was opened with.
    open: Option<(ForexComCredentials, Session)>,
    /// The login the host refused, and when.
    refused: Option<(ForexComCredentials, i64)>,
}

/// StoneX's API over the venue's `Http`.
#[derive(Clone)]
pub(super) struct Api {
    http: Arc<dyn Http>,
    clock: Arc<dyn Clock>,
    state: Arc<Mutex<State>>,
}

impl Api {
    pub(super) fn new(http: Arc<dyn Http>, clock: Arc<dyn Clock>) -> Self {
        Self {
            http,
            clock,
            state: Arc::default(),
        }
    }

    /// Signs in with `login` whatever is held, for Test Connection.
    pub(super) fn test(&self, login: &ForexComCredentials) -> Result<(), ProviderError> {
        let mut state = lock(&self.state);
        state.open = None;
        state.refused = None;
        self.open(&mut state, login).map(|_| ())
    }

    /// The session of `login`, opened if none is held. The lock is held across the sign-in, so
    /// requests that arrive together send one.
    pub(super) fn session(&self, login: &ForexComCredentials) -> Result<Session, ProviderError> {
        let mut state = lock(&self.state);
        match &state.open {
            Some((held, session)) if held == login => Ok(session.clone()),
            _ => self.open(&mut state, login),
        }
    }

    fn open(
        &self,
        state: &mut State,
        login: &ForexComCredentials,
    ) -> Result<Session, ProviderError> {
        let now = self.clock.now_ms();
        if let Some((refused, at)) = &state.refused
            && refused == login
            && now - at < REFUSED_HOLD_MS
        {
            return Err(error(ErrorKind::Unauthorized));
        }
        let session = self.sign_in(login).inspect_err(|failure| {
            if failure.kind == ErrorKind::Unauthorized {
                state.refused = Some((login.clone(), now));
            }
        })?;
        state.open = Some((login.clone(), session.clone()));
        Ok(session)
    }

    fn sign_in(&self, login: &ForexComCredentials) -> Result<Session, ProviderError> {
        let body = json!({
            "UserName": login.username,
            "Password": login.password,
            "AppKey": login.app_key,
            "AppVersion": "1",
            "AppComments": "",
        });
        let url = format!("{HOST}/v2/session");
        let answer = self
            .http
            .post_json(&Request::get(&url), &body.to_string())
            .map_err(|failure| ProviderError::http(DataSource::ForexCom, failure))?;
        let value = read(&answer)?;
        let Some(token) = field(&value, "session")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
        else {
            // A second factor, or a password that must be changed, leaves no session: neither
            // can be completed here.
            return Err(error(ErrorKind::Unauthorized));
        };
        self.accounts(login, token)
    }

    fn accounts(&self, login: &ForexComCredentials, token: &str) -> Result<Session, ProviderError> {
        let url = format!("{HOST}/v2/UserAccount/ClientAndTradingAccount");
        let value = read(&self.send(&url, &login.username, token)?)?;
        let client_account = field(&value, "clientAccounts")
            .and_then(Value::as_array)
            .and_then(|accounts| accounts.first())
            .and_then(|account| field(account, "clientAccountId"))
            .and_then(integer)
            .ok_or_else(|| malformed("no client account"))?;
        let trades = |kind: &str| {
            field(&value, "tradingAccounts")
                .and_then(Value::as_array)
                .is_some_and(|accounts| {
                    accounts.iter().any(|account| {
                        let says = |name: &str, word: &str| {
                            field(account, name)
                                .and_then(Value::as_str)
                                .is_some_and(|held| held.eq_ignore_ascii_case(word))
                        };
                        says("tradingAccountType", kind) && !says("tradingAccountStatus", "Closed")
                    })
                })
        };
        Ok(Session {
            token: token.to_owned(),
            client_account,
            spread_betting: trades("Spread") && !trades("CFD"),
        })
    }

    fn send(&self, url: &str, username: &str, token: &str) -> Result<Answer, ProviderError> {
        self.http
            .get_raw(
                &Request::get(url)
                    .headers(&[("UserName", username), ("Session", token)])
                    .retry(Retry::Never),
            )
            .map_err(|failure| ProviderError::http(DataSource::ForexCom, failure))
    }

    /// A signed GET of `path` under the trading API. A session the host no longer takes is
    /// replaced, once.
    pub(super) fn get(
        &self,
        login: &ForexComCredentials,
        path: impl Fn(&Session) -> String,
    ) -> Result<Value, ProviderError> {
        let mut renewed = false;
        loop {
            let session = self.session(login)?;
            let url = format!("{TRADING_API}{}", path(&session));
            let answer = self.send(&url, &login.username, &session.token)?;
            if expired(&answer) && !renewed {
                renewed = true;
                let mut state = lock(&self.state);
                // Another request may already have replaced it.
                if state
                    .open
                    .as_ref()
                    .is_some_and(|(_, held)| held.token == session.token)
                {
                    state.open = None;
                }
                continue;
            }
            return read(&answer);
        }
    }
}

fn error_code(body: &str) -> Option<i64> {
    let value: Value = serde_json::from_str(body).ok()?;
    integer(field(&value, "errorCode")?)
}

/// Whether the answer says the session is no longer taken.
fn expired(answer: &Answer) -> bool {
    error_code(&answer.body).map_or(answer.status == 401, |code| code == BAD_SESSION)
}

/// The document of a successful answer, or what its refusal means.
fn read(answer: &Answer) -> Result<Value, ProviderError> {
    let code = error_code(&answer.body).filter(|code| *code != 0);
    let kind = match (code, answer.status) {
        (Some(BAD_CREDENTIALS | BAD_SESSION), _) => ErrorKind::Unauthorized,
        (Some(NO_DATA), _) => ErrorKind::NoData,
        (Some(THROTTLED), _) | (_, 429) => ErrorKind::RateLimited,
        (None, 200..=299) => {
            return serde_json::from_str(&answer.body).map_err(malformed);
        }
        (_, 401 | 403) => ErrorKind::Unauthorized,
        (_, status) => ErrorKind::Transport(http::Error::Status(status)),
    };
    Err(error(kind))
}
