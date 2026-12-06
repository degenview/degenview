//! Cached Shinny login handed to the app's DIFF gateway.

use super::TqSdk;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::tqsdk_md::TqSdkSession;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Session {
    pub access_token: String,
    pub md_url: String,
}

#[derive(Clone)]
struct TokenEntry {
    username: String,
    password: String,
    session: Session,
    expires_at: Instant,
}

#[derive(Default)]
pub struct AuthCache {
    token: Mutex<Option<TokenEntry>>,
}

impl AuthCache {
    pub fn clear(&self) {
        *lock(&self.token) = None;
    }
}

impl TqSdk {
    pub fn test_connection(&self, username: &str, password: &str) -> Result<(), ProviderError> {
        let username = username.trim();
        let password = password.trim();
        if username.is_empty() || password.is_empty() {
            return Err(ProviderError::new(DataSource::TqSdk, ErrorKind::MissingKey));
        }
        let _ = self
            .md
            .authenticate(username, password)?;
        Ok(())
    }

    pub(crate) fn session(&self) -> Result<Session, ProviderError> {
        let (username, password) = self
            .credentials
            .tqsdk()
            .ok_or_else(|| ProviderError::new(DataSource::TqSdk, ErrorKind::MissingKey))?;
        {
            let cached = lock(&self.auth.token);
            if let Some(entry) = cached.as_ref()
                && entry.username == username
                && entry.password == password
                && Instant::now() < entry.expires_at
            {
                return Ok(entry.session.clone());
            }
        }
        let TqSdkSession {
            access_token,
            md_url,
            expires_in_secs,
        } = self.md.authenticate(&username, &password)?;
        let ttl = Duration::from_secs(expires_in_secs.saturating_sub(60).max(60));
        let session = Session {
            access_token,
            md_url,
        };
        *lock(&self.auth.token) = Some(TokenEntry {
            username,
            password,
            session: session.clone(),
            expires_at: Instant::now() + ttl,
        });
        Ok(session)
    }
}