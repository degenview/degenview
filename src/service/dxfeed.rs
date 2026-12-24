//! dxFeed's connection, as the market engine's [`DxLink`]: what Settings saved, the account's
//! token from the password storage, and one WebSocket conversation at a time.

use crate::model::dxfeed::Settings;
use crate::service::cache;
use crate::service::keychain::data_secrets::DataSecrets;
use crate::service::live;
use crate::service::net::ws;
use crate::service::webhook::delivery::SecretStoreError;
use degenview_market::ports::dxlink::{Connection, DxLink, Error};
use degenview_market::venue::socket::Session;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tungstenite::Message;

/// The name the token is kept under.
const SECRET_ID: &str = "dxfeed";

/// How often a conversation looks at its deadline while the server is quiet.
const LOOK: Duration = Duration::from_millis(200);

#[derive(Default)]
struct State {
    settings: Settings,
    /// The token once read, so that the password storage is asked only when something needs it.
    token: Option<String>,
}

#[derive(Default)]
pub struct Link {
    state: Mutex<State>,
    /// Counts the changes of what a connection is made with.
    stamp: AtomicU64,
}

/// The app's one dxFeed connection.
pub fn link() -> Arc<Link> {
    static LINK: OnceLock<Arc<Link>> = OnceLock::new();
    LINK.get_or_init(Arc::default).clone()
}

impl Link {
    pub fn settings(&self) -> Settings {
        lock(&self.state).settings.clone()
    }

    /// Takes the saved choices into use. What was read over other ones is forgotten.
    pub fn configure(&self, settings: Settings) {
        let changed = {
            let mut state = lock(&self.state);
            let changed = state.settings != settings;
            state.settings = settings;
            state.token = None;
            changed
        };
        if changed {
            self.changed();
        }
    }

    /// What was read or is being streamed over the old choices is thrown away.
    fn changed(&self) {
        self.stamp.fetch_add(1, Ordering::Release);
        cache::forget_source(DataSource::DxFeed);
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
        let settings = self.settings();
        if !settings.enabled {
            return Err(Error::Off);
        }
        if !settings.is_ready() {
            return Err(Error::NotSetUp);
        }
        let endpoint = settings.endpoint().map_err(|_| Error::NotSetUp)?;
        let token = match settings.account {
            true => Some(self.token(&endpoint.host).ok_or(Error::NotSetUp)?),
            false => None,
        };
        Ok(Connection {
            url: endpoint.url,
            host: endpoint.host,
            port: endpoint.port,
            token,
        })
    }

    fn converse(
        &self,
        session: &Session,
        deadline: Duration,
        hear: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error> {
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
