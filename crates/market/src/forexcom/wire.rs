//! The signed-in session. A session token is asked for once and reused until the host refuses it;
//! a login the host refused is not sent again for a while, so that a mistyped password cannot
//! lock the account by being retried on every refresh. The broker connection shares the token:
//! a second sign-in may end the first, and the two would put each other out.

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

/// The token held for one username.
struct Held {
    login: ForexComCredentials,
    token: String,
    /// The client account and whether it trades spread bets, once read with this token.
    account: Option<(i64, bool)>,
}

impl Held {
    /// Whether this token is `login`'s. The AppKey opens a session and is no part of one.
    fn serves(&self, login: &ForexComCredentials) -> bool {
        self.login.username == login.username && self.login.password == login.password
    }
}

#[derive(Default)]
struct State {
    held: Vec<Held>,
    /// The logins the host refused, and when.
    refused: Vec<(ForexComCredentials, i64)>,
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
        {
            let mut state = lock(&self.state);
            state
                .held
                .retain(|held| held.login.username != login.username);
            state
                .refused
                .retain(|(refused, _)| refused.username != login.username);
        }
        self.session(login, None).map(|_| ())
    }

    /// The token held for `login`, unless it is `stale`; else the one `open` signs in for, held
    /// from then on. `None` is a login refused lately, which `open` is not asked about. The
    /// caller holds the lock across `open`, so requests that arrive together send one sign-in.
    fn token<E>(
        &self,
        state: &mut State,
        login: &ForexComCredentials,
        stale: Option<&str>,
        open: impl FnOnce() -> Result<String, E>,
        refused_login: impl FnOnce(&E) -> bool,
    ) -> Result<String, Option<E>> {
        if let Some(held) = state.held.iter().find(|held| held.serves(login))
            && Some(held.token.as_str()) != stale
        {
            return Ok(held.token.clone());
        }
        let now = self.clock.now_ms();
        state.refused.retain(|(_, at)| now - at < REFUSED_HOLD_MS);
        if state.refused.iter().any(|(refused, _)| refused == login) {
            return Err(None);
        }
        match open() {
            Ok(token) => {
                // A sign-in may have ended the username's older session.
                state
                    .held
                    .retain(|held| held.login.username != login.username);
                state.held.push(Held {
                    login: login.clone(),
                    token: token.clone(),
                    account: None,
                });
                Ok(token)
            }
            Err(failure) => {
                if refused_login(&failure) {
                    state.refused.push((login.clone(), now));
                }
                Err(Some(failure))
            }
        }
    }

    /// [`Self::token`] for a caller that signs in itself.
    pub(super) fn shared<E>(
        &self,
        login: &ForexComCredentials,
        stale: Option<&str>,
        open: impl FnOnce() -> Result<String, E>,
        refused_login: impl FnOnce(&E) -> bool,
    ) -> Result<String, Option<E>> {
        self.token(&mut lock(&self.state), login, stale, open, refused_login)
    }

    /// The session of `login` other than `stale`, opened if none is held.
    pub(super) fn session(
        &self,
        login: &ForexComCredentials,
        stale: Option<&str>,
    ) -> Result<Session, ProviderError> {
        let mut state = lock(&self.state);
        let mut stale = stale.map(str::to_owned);
        // Twice: a shared token may have ended before the accounts were read with it.
        for _ in 0..2 {
            let token = self
                .token(
                    &mut state,
                    login,
                    stale.as_deref(),
                    || self.sign_in(login),
                    |failure| failure.kind == ErrorKind::Unauthorized,
                )
                .map_err(|failure| failure.unwrap_or_else(|| error(ErrorKind::Unauthorized)))?;
            let held = state.held.iter_mut().find(|held| held.token == token);
            let read = match held.as_ref().and_then(|held| held.account) {
                Some(read) => Some(read),
                None => self.account(login, &token)?,
            };
            let Some((client_account, spread_betting)) = read else {
                stale = Some(token);
                continue;
            };
            if let Some(held) = held {
                held.account = read;
            }
            return Ok(Session {
                token,
                client_account,
                spread_betting,
            });
        }
        Err(error(ErrorKind::Unauthorized))
    }

    fn sign_in(&self, login: &ForexComCredentials) -> Result<String, ProviderError> {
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
        field(&value, "session")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_owned)
            // A second factor, or a password that must be changed, leaves no session: neither
            // can be completed here.
            .ok_or_else(|| error(ErrorKind::Unauthorized))
    }

    /// The client account and whether it trades spread bets; `None` if `token` is no longer
    /// taken.
    fn account(
        &self,
        login: &ForexComCredentials,
        token: &str,
    ) -> Result<Option<(i64, bool)>, ProviderError> {
        let url = format!("{HOST}/v2/UserAccount/ClientAndTradingAccount");
        let answer = self.send(&url, &login.username, token)?;
        if expired(&answer) {
            return Ok(None);
        }
        let value = read(&answer)?;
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
        Ok(Some((client_account, trades("Spread") && !trades("CFD"))))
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
        let mut stale: Option<String> = None;
        loop {
            let session = self.session(login, stale.as_deref())?;
            let url = format!("{TRADING_API}{}", path(&session));
            let answer = self.send(&url, &login.username, &session.token)?;
            if expired(&answer) && stale.is_none() {
                stale = Some(session.token);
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
