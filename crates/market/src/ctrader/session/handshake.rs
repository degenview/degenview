//! Opening a connection: the application authenticates, then an account of the access token. An
//! access token cTrader no longer takes is renewed with the refresh token on the way.

use super::network;
use crate::ctrader::wire::{
    classify_error_payload, endpoint, envelope, is_error_payload, open_envelope, payload_type,
    resolve_account_id,
};
use crate::error::{Asked, ErrorKind, ProviderError};
use crate::ports::socket::{Sockets, TextSocket};
use degenview_market_core::DataSource;
use degenview_market_core::market::ctrader::CTraderCredentials;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const STEP_TIMEOUT: Duration = Duration::from_secs(15);

/// Called with the login whose tokens were spent and the one holding their replacements.
pub(super) type Renewed<'a> = dyn FnMut(&CTraderCredentials, &CTraderCredentials) + 'a;

/// An authenticated connection for `login`, and the account it speaks for. `login` holds the
/// renewed tokens afterwards.
pub(super) fn open(
    sockets: &dyn Sockets,
    login: &mut CTraderCredentials,
    renewed: &mut Renewed<'_>,
) -> Result<(Box<dyn TextSocket>, u64), ProviderError> {
    let (url, host, port) = endpoint(login.environment);
    let socket = sockets.connect(url, host, port).map_err(network)?;
    let mut steps = Steps {
        socket,
        sent: 0,
        login,
        renewed,
        has_renewed: false,
    };
    let application = json!({
        "clientId": steps.login.client_id,
        "clientSecret": steps.login.client_secret,
    });
    steps
        .ask(payload_type::APPLICATION_AUTH_REQ, application)?
        .map_err(|refusal| classify_error_payload(Asked::List, &refusal))?;
    if steps.login.access_token.is_empty() {
        steps.renew()?;
    }
    let accounts = steps.authorized(
        payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
        |token| json!({ "accessToken": token }),
    )?;
    let account = resolve_account_id(steps.login, &accounts)?;
    steps.authorized(
        payload_type::ACCOUNT_AUTH_REQ,
        |token| json!({ "ctidTraderAccountId": account, "accessToken": token }),
    )?;
    Ok((steps.socket, account))
}

struct Steps<'a, 'b> {
    socket: Box<dyn TextSocket>,
    sent: u32,
    login: &'a mut CTraderCredentials,
    renewed: &'a mut Renewed<'b>,
    has_renewed: bool,
}

impl Steps<'_, '_> {
    /// Sends one request and reads until its answer: `Err` inside holds cTrader's refusal.
    fn ask(&mut self, request: u32, payload: Value) -> Result<Result<Value, Value>, ProviderError> {
        self.sent += 1;
        let id = format!("auth-{}", self.sent);
        self.socket
            .send(&envelope(&id, request, &payload))
            .map_err(network)?;
        let deadline = Instant::now() + STEP_TIMEOUT;
        while Instant::now() < deadline {
            let Some(message) = self
                .socket
                .receive()
                .map_err(network)?
                .as_deref()
                .and_then(open_envelope)
            else {
                continue;
            };
            if message.id.as_deref() == Some(id.as_str()) {
                return Ok(if is_error_payload(message.payload_type) {
                    Err(message.payload)
                } else {
                    Ok(message.payload)
                });
            }
        }
        Err(network("cTrader did not answer while connecting"))
    }

    /// A request carrying the access token, asked again with a new one if cTrader refuses it.
    fn authorized(
        &mut self,
        request: u32,
        payload: impl Fn(&str) -> Value,
    ) -> Result<Value, ProviderError> {
        let first = payload(&self.login.access_token);
        let refusal = match self.ask(request, first)? {
            Ok(answer) => return Ok(answer),
            Err(refusal) => classify_error_payload(Asked::List, &refusal),
        };
        if refusal.kind != ErrorKind::Unauthorized
            || self.has_renewed
            || self.login.refresh_token.is_empty()
        {
            return Err(refusal);
        }
        self.renew()?;
        let again = payload(&self.login.access_token);
        self.ask(request, again)?
            .map_err(|refusal| classify_error_payload(Asked::List, &refusal))
    }

    fn renew(&mut self) -> Result<(), ProviderError> {
        let payload = json!({ "refreshToken": self.login.refresh_token });
        let answer = self
            .ask(payload_type::REFRESH_TOKEN_REQ, payload)?
            .map_err(|refusal| classify_error_payload(Asked::List, &refusal))?;
        let token = |name: &str| {
            answer
                .get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|token| !token.is_empty())
                .map(str::to_owned)
        };
        let used = self.login.clone();
        self.login.access_token = token("accessToken").ok_or_else(|| {
            ProviderError::malformed(DataSource::CTrader, "missing accessToken in refresh reply")
        })?;
        if let Some(refresh) = token("refreshToken") {
            self.login.refresh_token = refresh;
        }
        self.has_renewed = true;
        (self.renewed)(&used, self.login);
        Ok(())
    }
}
