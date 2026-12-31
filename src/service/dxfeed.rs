//! dxFeed's connection, as the market engine's [`DxLink`]: what Settings saved, the account's
//! token from the password storage, and one WebSocket conversation at a time.
//!
//! A tastytrade sign-in's quote token is fetched when first needed and served until tastytrade
//! says it expires. The keeper thread renews it well before and reopens the streams with the new
//! one.

use crate::model::custom::Secret;
use crate::model::dxfeed::{Access, Credentials, Endpoint, Settings, SignIn, SignInFailure};
use crate::service::cache;
use crate::service::keychain::data_secrets::DataSecrets;
use crate::service::live;
use crate::service::net::ws;
use crate::service::tastytrade::{self, QuoteToken};
use crate::service::webhook::delivery::SecretStoreError;
use degenview_market::ports::dxlink::{Connection, DxLink, Error};
use degenview_market::venue::socket::Session;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime};
use tungstenite::Message;

/// The name the token is kept under.
const SECRET_ID: &str = "dxfeed";

/// The name the tastytrade credentials are kept under.
const TASTYTRADE_ID: &str = "tastytrade";

/// How long before a quote token expires a new one is asked for, and how long before it is no
/// longer handed out. Told by the wall clock, which runs on while the computer sleeps.
const RENEW_AHEAD: Duration = Duration::from_secs(4 * 60 * 60);
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);
/// How long a failed sign-in waits before the next. Long after a refusal: tastytrade blocks an
/// address after too many failed sign-ins.
const RETRY_UNREACHED: Duration = Duration::from_secs(30);
const RETRY_REFUSED: Duration = Duration::from_secs(15 * 60);
/// How often the keeper looks at the token's age.
const KEEP: Duration = Duration::from_secs(60);

/// How many one-off conversations run at once on a tastytrade sign-in, which allows five
/// connections in all: the live streams need the rest.
const TASTYTRADE_CONVERSATIONS: usize = 2;

/// How often a conversation looks at its deadline while the server is quiet.
const LOOK: Duration = Duration::from_millis(200);

#[derive(Default)]
struct State {
    settings: Settings,
    /// The token once read, so that the password storage is asked only when something needs it.
    token: Option<String>,
    tastytrade: Tastytrade,
}

/// The tastytrade sign-in in force.
#[derive(Default)]
struct Tastytrade {
    /// Counts the changes of the credentials: an answer to older ones is thrown away.
    login: u64,
    quote: Option<Held>,
    failed: Option<(SignInFailure, SystemTime)>,
    signing_in: bool,
    /// A stream was opened before there was a token, or one was open with an older one.
    streams_waiting: bool,
}

/// A quote token in hand.
struct Held {
    connection: Connection,
    renew_at: SystemTime,
    usable_until: SystemTime,
}

impl Held {
    fn new(connection: Connection, now: SystemTime, lifetime: Duration) -> Self {
        // A short-lived token is renewed half way.
        let ahead = RENEW_AHEAD.min(lifetime / 2);
        Self {
            connection,
            renew_at: now + (lifetime - ahead),
            usable_until: now + lifetime.saturating_sub(EXPIRY_MARGIN),
        }
    }
}

/// The sign-in's two sources outside the app, so a test can stand in for them.
trait Broker: Send + Sync {
    fn credentials(&self) -> Option<Credentials>;
    fn quote_token(&self, credentials: &Credentials) -> Result<QuoteToken, SignInFailure>;
    fn now(&self) -> SystemTime;
}

struct Live;

impl Broker for Live {
    fn credentials(&self) -> Option<Credentials> {
        let saved = DataSecrets::shared().read(TASTYTRADE_ID, tastytrade::HOST)?;
        let saved: serde_json::Value = serde_json::from_str(&saved).ok()?;
        let part = |name: &str| Some(Secret(saved.get(name)?.as_str()?.to_owned()));
        Some(Credentials {
            client_secret: part("client_secret")?,
            refresh_token: part("refresh_token")?,
        })
    }

    fn quote_token(&self, credentials: &Credentials) -> Result<QuoteToken, SignInFailure> {
        tastytrade::quote_token(credentials)
    }

    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Lets a limited number run at once; the rest wait for a turn.
#[derive(Default)]
struct Turns {
    taken: Mutex<usize>,
    freed: Condvar,
}

impl Turns {
    fn wait(&self, at_once: usize) -> Turn<'_> {
        let mut taken = self
            .freed
            .wait_while(lock(&self.taken), |taken| *taken >= at_once)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *taken += 1;
        Turn(self)
    }
}

/// One turn, given back when dropped.
struct Turn<'a>(&'a Turns);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *lock(&self.0.taken) -= 1;
        self.0.freed.notify_one();
    }
}

pub struct Link {
    state: Mutex<State>,
    /// Counts the changes of what a connection is made with.
    stamp: AtomicU64,
    broker: Box<dyn Broker>,
    /// Held over a sign-in, so that there is one at a time. Never taken by the UI thread.
    signing_in: Mutex<()>,
    conversations: Turns,
    keeper: Once,
    wake: (Mutex<bool>, Condvar),
    /// For the keeper thread.
    this: Weak<Link>,
}

/// The app's one dxFeed connection.
pub fn link() -> Arc<Link> {
    static LINK: OnceLock<Arc<Link>> = OnceLock::new();
    LINK.get_or_init(|| Link::with_broker(Box::new(Live)))
        .clone()
}

impl Link {
    fn with_broker(broker: Box<dyn Broker>) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            this: this.clone(),
            state: Mutex::default(),
            stamp: AtomicU64::new(0),
            broker,
            signing_in: Mutex::new(()),
            conversations: Turns::default(),
            keeper: Once::new(),
            wake: Default::default(),
        })
    }

    pub fn settings(&self) -> Settings {
        lock(&self.state).settings.clone()
    }

    /// Takes the saved choices into use. What was read over other ones is forgotten.
    pub fn configure(&self, settings: Settings) {
        let changed = {
            let mut state = lock(&self.state);
            let changed = state.settings != settings;
            state.settings = settings;
            // The tastytrade sign-in belongs to the credentials, not to these choices: its token
            // stays good, and a refused one keeps its wait.
            state.token = None;
            changed
        };
        if changed {
            self.changed();
        }
    }

    /// What was read or is being streamed over the old choices is thrown away.
    fn changed(&self) {
        cache::forget_source(DataSource::DxFeed);
        self.reopen_streams();
    }

    fn reopen_streams(&self) {
        self.stamp.fetch_add(1, Ordering::Release);
        live::restart(DataSource::DxFeed);
    }

    /// Keeps the account's token for the server it was typed for, and answers that host.
    pub fn save_token(&self, settings: &Settings, token: &str) -> Result<String, SecretStoreError> {
        let origin = settings
            .endpoint()
            .map(|endpoint| endpoint.host)
            .unwrap_or_default();
        DataSecrets::shared().save(SECRET_ID, &origin, token.trim())?;
        lock(&self.state).token = None;
        self.changed();
        Ok(origin)
    }

    /// Keeps the tastytrade credentials and signs in with them.
    pub fn save_tastytrade(&self, credentials: &Credentials) -> Result<(), SecretStoreError> {
        let secret = serde_json::json!({
            "client_secret": credentials.client_secret.0.trim(),
            "refresh_token": credentials.refresh_token.0.trim(),
        });
        DataSecrets::shared().save(TASTYTRADE_ID, tastytrade::HOST, &secret.to_string())?;
        {
            let mut state = lock(&self.state);
            state.tastytrade.forget();
            state.tastytrade.streams_waiting = true;
        }
        self.changed();
        self.sign_in_soon();
        Ok(())
    }

    /// Removes the tastytrade credentials from this computer.
    pub fn forget_tastytrade(&self) -> Result<(), SecretStoreError> {
        DataSecrets::shared().remove(TASTYTRADE_ID)?;
        lock(&self.state).tastytrade.forget();
        self.changed();
        Ok(())
    }

    /// How the tastytrade sign-in stands.
    pub fn sign_in(&self) -> SignIn {
        let state = lock(&self.state);
        let tastytrade = &state.tastytrade;
        match (&tastytrade.quote, tastytrade.failed) {
            _ if tastytrade.signing_in => SignIn::SigningIn,
            (_, Some((why, _))) => SignIn::Failed(why),
            (Some(_), None) => SignIn::SignedIn,
            (None, None) => SignIn::Idle,
        }
    }

    /// The held token's connection, while it lasts, and whether a new one is due.
    fn held_quote(&self) -> Option<(Connection, bool)> {
        let now = self.broker.now();
        let state = lock(&self.state);
        let held = state.tastytrade.quote.as_ref()?;
        (now < held.usable_until).then(|| (held.connection.clone(), now >= held.renew_at))
    }

    /// The held token's connection; a due one is renewed in the background.
    fn serve_held(&self) -> Option<Connection> {
        let (connection, due) = self.held_quote()?;
        if due {
            self.sign_in_soon();
        }
        Some(connection)
    }

    /// The quote token's connection, signing in for one when none lasts. Blocks.
    fn quote(&self) -> Result<Connection, Error> {
        if let Some(connection) = self.serve_held() {
            return Ok(connection);
        }
        let _one_at_a_time = lock(&self.signing_in);
        match self.held_quote() {
            Some((connection, _)) => Ok(connection),
            None => self.sign_in_now(),
        }
    }

    /// One sign-in, unless the last one failed too recently. The caller holds `signing_in`.
    fn sign_in_now(&self) -> Result<Connection, Error> {
        let login = {
            let mut state = lock(&self.state);
            let tastytrade = &mut state.tastytrade;
            if let Some((why, at)) = tastytrade.failed {
                let hold = match why {
                    SignInFailure::Rejected => RETRY_REFUSED,
                    _ => RETRY_UNREACHED,
                };
                if self
                    .broker
                    .now()
                    .duration_since(at)
                    .is_ok_and(|ago| ago < hold)
                {
                    return Err(error_of(why));
                }
            }
            tastytrade.signing_in = true;
            tastytrade.login
        };
        let answer = self
            .broker
            .credentials()
            .ok_or(SignInFailure::Unreadable)
            .and_then(|credentials| self.broker.quote_token(&credentials))
            .and_then(|quote| {
                let endpoint =
                    Endpoint::secure(&quote.url).map_err(|_| SignInFailure::Answered(200))?;
                let connection = Connection {
                    url: endpoint.url,
                    host: endpoint.host,
                    port: endpoint.port,
                    token: Some(quote.token),
                };
                Ok((connection, quote.lifetime))
            });
        let reopen = {
            let mut state = lock(&self.state);
            let tastytrade = &mut state.tastytrade;
            if tastytrade.login != login {
                return Err(Error::NotSetUp);
            }
            tastytrade.signing_in = false;
            match &answer {
                Ok((connection, lifetime)) => {
                    let older = tastytrade.quote.is_some();
                    let held = Held::new(connection.clone(), self.broker.now(), *lifetime);
                    tastytrade.quote = Some(held);
                    tastytrade.failed = None;
                    std::mem::take(&mut tastytrade.streams_waiting) || older
                }
                Err(why) => {
                    tastytrade.failed = Some((*why, self.broker.now()));
                    false
                }
            }
        };
        if reopen {
            self.reopen_streams();
        }
        answer.map(|(connection, _)| connection).map_err(error_of)
    }

    /// Has the keeper thread sign in, and keep the token fresh from then on.
    fn sign_in_soon(&self) {
        self.keeper.call_once(|| {
            let Some(link) = self.this.upgrade() else {
                return;
            };
            std::thread::spawn(move || {
                loop {
                    link.keep();
                    let (woken, wake) = &link.wake;
                    let guard = lock(woken);
                    let mut guard = wake
                        .wait_timeout_while(guard, KEEP, |woken| !*woken)
                        .map_or_else(|poisoned| poisoned.into_inner().0, |(guard, _)| guard);
                    *guard = false;
                }
            });
        });
        *lock(&self.wake.0) = true;
        self.wake.1.notify_all();
    }

    /// Signs in when a stream waits for a token, or the one held has come due.
    fn keep(&self) {
        let wanted = {
            let state = lock(&self.state);
            state.settings.enabled
                && state.settings.access == Access::Tastytrade
                && state.settings.is_ready()
                && (state.tastytrade.streams_waiting || state.tastytrade.quote.is_some())
        };
        if !wanted {
            return;
        }
        let _one_at_a_time = lock(&self.signing_in);
        if self.held_quote().is_none_or(|(_, due)| due) {
            let _ = self.sign_in_now();
        }
    }

    /// The saved choices, when a connection can be made with them.
    fn ready(&self) -> Result<Settings, Error> {
        let settings = self.settings();
        if !settings.enabled {
            return Err(Error::Off);
        }
        if !settings.is_ready() {
            return Err(Error::NotSetUp);
        }
        Ok(settings)
    }

    /// The demo's or the account's connection, from what was typed.
    fn typed(&self, settings: &Settings) -> Result<Connection, Error> {
        let endpoint = settings.endpoint().map_err(|_| Error::NotSetUp)?;
        let token = match settings.access {
            Access::Account => Some(self.token(&endpoint.host).ok_or(Error::NotSetUp)?),
            _ => None,
        };
        Ok(Connection {
            url: endpoint.url,
            host: endpoint.host,
            port: endpoint.port,
            token,
        })
    }

    fn token(&self, host: &str) -> Option<String> {
        if let Some(token) = lock(&self.state).token.clone() {
            return Some(token);
        }
        let token = DataSecrets::shared().read(SECRET_ID, host)?;
        lock(&self.state).token = Some(token.clone());
        Some(token)
    }
}

impl DxLink for Link {
    fn available(&self) -> bool {
        let state = lock(&self.state);
        state.settings.enabled && state.settings.is_ready()
    }

    fn stamp(&self) -> u64 {
        self.stamp.load(Ordering::Acquire)
    }

    fn connection(&self) -> Result<Connection, Error> {
        let settings = self.ready()?;
        match settings.access {
            Access::Tastytrade => self.quote(),
            Access::Demo | Access::Account => self.typed(&settings),
        }
    }

    fn connection_at_hand(&self) -> Result<Connection, Error> {
        let settings = self.ready()?;
        if settings.access != Access::Tastytrade {
            return self.typed(&settings);
        }
        if let Some(connection) = self.serve_held() {
            return Ok(connection);
        }
        lock(&self.state).tastytrade.streams_waiting = true;
        self.sign_in_soon();
        Err(Error::Unreachable)
    }

    fn converse(
        &self,
        session: &Session,
        deadline: Duration,
        hear: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error> {
        let _turn = (self.settings().access == Access::Tastytrade)
            .then(|| self.conversations.wait(TASTYTRADE_CONVERSATIONS));
        // Counted from the turn: waiting for one says nothing about the server.
        let until = Instant::now() + deadline;
        let (mut socket, route) = ws::connect(&session.url, &session.host, session.port)
            .map_err(|_| Error::Unreachable)?;
        ws::set_read_timeout(&mut socket, LOOK).map_err(|_| Error::Unreachable)?;
        let send = |socket: &mut tungstenite::WebSocket<_>, messages: &[String]| {
            messages.iter().try_for_each(|message| {
                socket
                    .send(Message::Text(message.as_str().into()))
                    .map_err(|_| Error::Unreachable)
            })
        };
        send(&mut socket, &session.subscribe)?;
        let mut held = session.after.as_ref();
        let mut health = ws::Health::new(session.max_data_silence, session.keepalive, route);
        let answered = loop {
            if Instant::now() >= until {
                break Err(Error::Silent);
            }
            match health.read(&mut socket) {
                Ok(Some(Message::Text(text))) => {
                    if let Some(gate) = held
                        && text.as_str().contains(gate.awaits)
                    {
                        send(&mut socket, &gate.then)?;
                        held = None;
                    }
                    if hear(text.as_str()) {
                        break Ok(());
                    }
                }
                Ok(Some(Message::Close(_))) | Err(_) => break Err(Error::Unreachable),
                Ok(_) => {}
            }
        };
        // Best effort: the answer is in hand.
        let _ = socket.close(None);
        let _ = socket.flush();
        answered
    }
}

impl Tastytrade {
    fn forget(&mut self) {
        *self = Self {
            login: self.login + 1,
            ..Self::default()
        };
    }
}

fn error_of(why: SignInFailure) -> Error {
    match why {
        SignInFailure::Rejected | SignInFailure::Unreadable => Error::Unauthorized,
        SignInFailure::Unreachable | SignInFailure::Answered(_) => Error::Unreachable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct Fake {
        asked: AtomicUsize,
        refuse: Mutex<bool>,
        down: Mutex<bool>,
        hours: AtomicU64,
    }

    impl Broker for Arc<Fake> {
        fn credentials(&self) -> Option<Credentials> {
            Some(Credentials::default())
        }

        fn quote_token(&self, _: &Credentials) -> Result<QuoteToken, SignInFailure> {
            let nth = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
            if *lock(&self.down) {
                return Err(SignInFailure::Answered(503));
            }
            if *lock(&self.refuse) {
                return Err(SignInFailure::Rejected);
            }
            Ok(QuoteToken {
                lifetime: Duration::from_secs(24 * 60 * 60),
                token: format!("token-{nth}"),
                url: "wss://feed.test/realtime".to_owned(),
            })
        }

        fn now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH
                + Duration::from_secs(self.hours.load(Ordering::SeqCst) * 60 * 60)
        }
    }

    fn signed_in(fake: &Arc<Fake>) -> Arc<Link> {
        let link = Link::with_broker(Box::new(Arc::clone(fake)));
        lock(&link.state).settings = Settings {
            enabled: true,
            access: Access::Tastytrade,
            tastytrade_saved: true,
            ..Settings::default()
        };
        link
    }

    #[test]
    fn a_quote_token_is_kept_until_it_comes_due() {
        let fake = Arc::new(Fake::default());
        let link = signed_in(&fake);
        let token = |link: &Link| link.connection().ok().and_then(|c| c.token);
        assert_eq!(token(&link).as_deref(), Some("token-1"));
        fake.hours.store(19, Ordering::SeqCst);
        assert_eq!(token(&link).as_deref(), Some("token-1"));
        let stamp = link.stamp();
        fake.hours.store(20, Ordering::SeqCst);
        link.keep();
        assert_eq!(token(&link).as_deref(), Some("token-2"));
        assert!(link.stamp() > stamp, "open streams move to the new token");
    }

    #[test]
    fn a_failed_renewal_keeps_the_token_while_it_lasts() {
        let fake = Arc::new(Fake::default());
        let link = signed_in(&fake);
        let token = |link: &Link| link.connection().ok().and_then(|c| c.token);
        assert_eq!(token(&link).as_deref(), Some("token-1"));
        *lock(&fake.down) = true;
        fake.hours.store(21, Ordering::SeqCst);
        assert_eq!(token(&link).as_deref(), Some("token-1"));
        // The renewal is the keeper's work.
        link.keep();
        assert_eq!(link.sign_in(), SignIn::Failed(SignInFailure::Answered(503)));
        fake.hours.store(23, Ordering::SeqCst);
        assert_eq!(token(&link).as_deref(), Some("token-1"));
        fake.hours.store(24, Ordering::SeqCst);
        assert_eq!(token(&link), None, "it has run out");
        *lock(&fake.down) = false;
        fake.hours.store(25, Ordering::SeqCst);
        assert!(token(&link).is_some());
    }

    #[test]
    fn turns_are_waited_for_and_given_back() {
        let turns = Arc::new(Turns::default());
        let (first, _second) = (turns.wait(2), turns.wait(2));
        let (sender, got) = std::sync::mpsc::channel();
        let waiting = Arc::clone(&turns);
        std::thread::spawn(move || {
            let _third = waiting.wait(2);
            let _ = sender.send(());
        });
        assert!(got.recv_timeout(Duration::from_millis(50)).is_err());
        drop(first);
        assert!(got.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn switching_dxfeed_off_and_on_does_not_retry_refused_credentials() {
        let fake = Arc::new(Fake::default());
        *lock(&fake.refuse) = true;
        let link = signed_in(&fake);
        assert!(link.connection().is_err());
        let on = link.settings();
        link.configure(Settings {
            enabled: false,
            ..on.clone()
        });
        link.configure(on);
        assert!(matches!(link.connection(), Err(Error::Unauthorized)));
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn refused_credentials_are_not_sent_again_and_again() {
        let fake = Arc::new(Fake::default());
        *lock(&fake.refuse) = true;
        let link = signed_in(&fake);
        for _ in 0..3 {
            assert!(matches!(link.connection(), Err(Error::Unauthorized)));
        }
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
        assert_eq!(link.sign_in(), SignIn::Failed(SignInFailure::Rejected));
        fake.hours.store(1, Ordering::SeqCst);
        assert!(link.connection().is_err());
        assert_eq!(fake.asked.load(Ordering::SeqCst), 2);
    }
}
