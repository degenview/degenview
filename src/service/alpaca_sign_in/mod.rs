//! Signing in with Alpaca instead of pasting an API key id and secret.
//!
//! DegenView is a desktop app and cannot keep the client secret of its application at Alpaca, so
//! the exchange runs through `auth.degenview.app` (the `degenview/auth` repository), which holds
//! the secret and stores nothing. The steps:
//!
//! 1. [`begin`] makes a [`Proof`], listens on `127.0.0.1:<port>` and returns the address to open in
//!    the browser: the auth service's `/alpaca/login/`, which sends the user to Alpaca.
//! 2. The user approves at Alpaca. The auth service sends the browser to
//!    `http://127.0.0.1:<port>/callback?grant=…&state=…`, where [`loopback`] takes the answer.
//! 3. The grant and the verifier are posted to `/alpaca/token/`, which answers the access token.
//! 4. The token must work for market data (one bar of a stock) before it is saved; a token that
//!    Alpaca refuses on its data API never replaces the user's keys.
//! 5. It is saved in its own Keychain item beside the keys. The keys are not touched: while a
//!    sign-in exists it signs requests, and removing it brings the keys back
//!    (`api_keys::alpaca_credentials_with`); signing out is removing that item.
//!
//! Alpaca documents no refresh token, no lifetime and no revocation endpoint, so the token is kept
//! until the user signs out; revoking it at Alpaca is theirs to do in Alpaca Connect.

mod loopback;
mod pkce;
#[cfg(test)]
mod tests;

use self::loopback::{Answer, Listener, Waited};
use self::pkce::Proof;
use crate::service::keychain::api_keys::{AlpacaSignIn, AlpacaSignInStore};
use crate::service::notify::Notify;
use crate::service::work_queue::{Pending, SIGN_IN};
use degenview_market::error::ProviderError;
use serde::Deserialize;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The auth service. `DEGENVIEW_AUTH_URL` points a development build at a copy of it.
const AUTH_URL: &str = "https://auth.degenview.app";
const AUTH_URL_ENV: &str = "DEGENVIEW_AUTH_URL";
/// How long the user has at Alpaca. The auth service's own cookie lasts as long.
const APPROVAL_SECONDS: u64 = 600;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ANSWER_BYTES: u64 = 16 * 1024;

/// Why a sign-in did not end with a saved token. The page words each.
#[derive(Debug)]
pub enum Failure {
    /// The user said no at Alpaca.
    Denied,
    /// The user cancelled here.
    Cancelled,
    /// Nobody approved in time.
    TimedOut,
    /// The system gave no randomness or no local port.
    Local,
    /// The auth service could not be reached.
    Network,
    /// The auth service answered something else than a token (the status).
    Service(u16),
    /// The grant was too old or not ours: start again.
    Expired,
    /// Alpaca said no to the swap. Its error code is no use to the person, so it is not kept.
    Refused,
    /// Alpaca gave a token but refused it for market data.
    NotAccepted(ProviderError),
    /// The token could not be saved in the Keychain.
    NotSaved(String),
}

/// A sign-in in progress: the address to open, and the handle the page polls.
pub struct SignIn {
    url: String,
    pending: Pending<Result<AlpacaSignIn, Failure>>,
    cancel: Arc<AtomicBool>,
}

impl SignIn {
    /// Where the browser goes first.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The end of the attempt, once: the saved sign-in, or why not.
    pub fn poll(&mut self) -> Option<Result<AlpacaSignIn, Failure>> {
        self.pending.poll_or(|| Err(Failure::Local))
    }

    /// Stops waiting for the browser. The attempt ends with [`Failure::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Drop for SignIn {
    /// A page that forgets the attempt must not leave a listener open.
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The auth service's address: the default, or the development override when it is an `http(s)`
/// address with nothing after the host.
fn auth_url() -> String {
    auth_url_from(std::env::var(AUTH_URL_ENV).ok().as_deref())
}

fn auth_url_from(configured: Option<&str>) -> String {
    configured
        .map(|url| url.trim().trim_end_matches('/'))
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .map_or_else(|| AUTH_URL.to_owned(), str::to_owned)
}

/// Starts a sign-in: listens, and runs the rest on a worker that calls `notify` when it ends.
pub fn begin(notify: Option<Notify>) -> Result<SignIn, Failure> {
    begin_with(notify, auth_url(), Arc::new(Live))
}

fn begin_with(
    notify: Option<Notify>,
    auth: String,
    steps: Arc<dyn Steps>,
) -> Result<SignIn, Failure> {
    let proof = Proof::new().map_err(|_| Failure::Local)?;
    let listener = Listener::bind().map_err(|_| Failure::Local)?;
    let port = listener.port().map_err(|_| Failure::Local)?;
    let url = format!(
        "{auth}/alpaca/login/?port={port}&challenge={}&state={}",
        proof.challenge, proof.state
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    let pending = SIGN_IN.start(notify, move || {
        let deadline = Instant::now() + Duration::from_secs(APPROVAL_SECONDS);
        run(&listener, &proof, &stop, deadline, &*steps, &auth)
    });
    Ok(SignIn {
        url,
        pending,
        cancel,
    })
}

/// What happens after the browser is sent away, with the network and the Keychain behind
/// [`Steps`] so a test can stand in for them.
fn run(
    listener: &Listener,
    proof: &Proof,
    cancel: &AtomicBool,
    deadline: Instant,
    steps: &dyn Steps,
    auth: &str,
) -> Result<AlpacaSignIn, Failure> {
    let grant = match listener.wait(&proof.state, cancel, deadline) {
        Waited::Answer(Answer::Grant(grant)) => grant,
        Waited::Answer(Answer::Denied) => return Err(Failure::Denied),
        Waited::Cancelled => return Err(Failure::Cancelled),
        Waited::TimedOut => return Err(Failure::TimedOut),
    };
    let sign_in = steps.exchange(auth, &grant, &proof.verifier)?;
    steps.check(&sign_in.access_token)?;
    steps.save(&sign_in)?;
    Ok(sign_in)
}

/// The three steps with the outside world.
trait Steps: Send + Sync {
    /// Swaps the grant for Alpaca's token at the auth service.
    fn exchange(&self, auth: &str, grant: &str, verifier: &str) -> Result<AlpacaSignIn, Failure>;
    /// Asks Alpaca's market data for something with the token.
    fn check(&self, access_token: &str) -> Result<(), Failure>;
    fn save(&self, sign_in: &AlpacaSignIn) -> Result<(), Failure>;
}

struct Live;

impl Steps for Live {
    fn exchange(&self, auth: &str, grant: &str, verifier: &str) -> Result<AlpacaSignIn, Failure> {
        let url = format!("{auth}/alpaca/token/");
        let agent = crate::service::net::agent::for_url(&url, |config| {
            config
                .timeout_global(Some(REQUEST_TIMEOUT))
                .max_redirects(0)
                .max_redirects_will_error(false)
                .http_status_as_error(false)
                .user_agent("DegenView")
        });
        let body = serde_json::json!({ "grant": grant, "verifier": verifier }).to_string();
        let mut response = agent
            .post(&url)
            .header("Content-Type", "application/json")
            .send(body.as_str())
            .map_err(|_| Failure::Network)?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(MAX_ANSWER_BYTES)
            .read_to_end(&mut bytes)
            .map_err(|_| Failure::Network)?;
        token_from_answer(status, &String::from_utf8_lossy(&bytes))
    }

    fn check(&self, access_token: &str) -> Result<(), Failure> {
        crate::service::alpaca_test_sign_in(access_token).map_err(Failure::NotAccepted)
    }

    fn save(&self, sign_in: &AlpacaSignIn) -> Result<(), Failure> {
        AlpacaSignInStore::shared()
            .save(sign_in)
            .map_err(|error| Failure::NotSaved(error.0))
    }
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Option<String>,
    scope: Option<String>,
    error: Option<String>,
}

/// What the auth service's answer to the token request means (its README lists the statuses).
fn token_from_answer(status: u16, body: &str) -> Result<AlpacaSignIn, Failure> {
    let answer: Option<TokenAnswer> = serde_json::from_str(body).ok();
    match status {
        200 => {
            let answer = answer.ok_or(Failure::Service(status))?;
            let access_token = answer
                .access_token
                .filter(|token| !token.trim().is_empty())
                .ok_or(Failure::Service(status))?;
            // What was asked for, when Alpaca does not say what it granted.
            let scope = answer
                .scope
                .filter(|scope| !scope.trim().is_empty())
                .unwrap_or_else(|| "data".to_owned());
            Ok(AlpacaSignIn {
                access_token,
                scope,
            })
        }
        400 => Err(match answer.as_ref().and_then(|a| a.error.as_deref()) {
            Some("invalid_grant") => Failure::Expired,
            Some("provider_refused") => Failure::Refused,
            _ => Failure::Service(status),
        }),
        _ => Err(Failure::Service(status)),
    }
}
