//! Shinny HTTP auth for Settings test and `TqSdkMd::authenticate`.

use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::ports::http;
use degenview_market_core::DataSource;
use serde::Deserialize;
use std::time::Duration;

const AUTH_URL: &str =
    "https://auth.shinnytech.com/auth/realms/shinnytech/protocol/openid-connect/token";
const NS_URL: &str = "https://api.shinnytech.com/ns?stock=false&backtest=false";
const DEFAULT_MD_URL: &str = "wss://free-openmd.shinnytech.com/t/md/front/mobile";
const CLIENT_ID: &str = "shinny_tq";
const CLIENT_SECRET: &str = "be30b9f4-6862-488a-99ad-21bde0400081";
pub const USER_AGENT: &str = "tqsdk-python 3.8.1";

#[derive(Deserialize)]
struct AuthResponse {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
}

#[derive(Deserialize)]
struct NsResponse {
    #[serde(default)]
    mdurl: String,
}

fn form_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn transport(message: impl Into<String>) -> ProviderError {
    ProviderError::new(
        DataSource::TqSdk,
        ErrorKind::Transport(http::Error::Network(message.into())),
    )
}

pub fn request_token(username: &str, password: &str) -> Result<(String, u64), ProviderError> {
    let body = format!(
        "grant_type=password&client_id={}&client_secret={}&username={}&password={}",
        form_encode(CLIENT_ID),
        form_encode(CLIENT_SECRET),
        form_encode(username),
        form_encode(password),
    );
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .build(),
    );
    let response = agent
        .post(AUTH_URL)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("User-Agent", USER_AGENT)
        .send(&body)
        .map_err(|error| transport(error.to_string()))?;
    if !(200..300).contains(&response.status().as_u16()) {
        return Err(ProviderError::new(DataSource::TqSdk, ErrorKind::Unauthorized));
    }
    let body = response
        .into_body()
        .read_to_string()
        .map_err(|error| {
            ProviderError::new(DataSource::TqSdk, ErrorKind::Malformed(error.to_string()))
        })?;
    let auth: AuthResponse = serde_json::from_str(&body).map_err(|error| {
        ProviderError::new(DataSource::TqSdk, ErrorKind::Malformed(error.to_string()))
    })?;
    Ok((auth.access_token, auth.expires_in.max(60)))
}

pub fn resolve_md_url(access_token: &str) -> String {
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_global(Some(Duration::from_secs(8)))
            .build(),
    );
    agent
        .get(NS_URL)
        .header("Authorization", &format!("Bearer {access_token}"))
        .header("User-Agent", USER_AGENT)
        .call()
        .ok()
        .and_then(|response| {
            response
                .into_body()
                .read_to_string()
                .ok()
                .and_then(|body| serde_json::from_str::<NsResponse>(&body).ok())
        })
        .map(|ns| ns.mdurl)
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| DEFAULT_MD_URL.to_owned())
}

pub fn authenticate_session(
    username: &str,
    password: &str,
) -> Result<(String, String, u64), ProviderError> {
    let (token, expires) = request_token(username, password)?;
    let md_url = resolve_md_url(&token);
    Ok((token, md_url, expires))
}

pub fn test_connection(username: &str, password: &str) -> Result<(), ProviderError> {
    let _ = request_token(username.trim(), password.trim())?;
    Ok(())
}