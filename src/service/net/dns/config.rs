//! The DNS-over-HTTPS setting, the servers offered by name, and what makes a typed one usable.

use crate::service::net::proxy::{BypassError, check_hosts, split};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// A server offered by name. Its addresses are built in, so reaching it never asks the system's
/// DNS, which may be the very thing that is blocked or watched.
///
/// Only servers that answer over HTTP/1.1 belong here: the app's HTTP client speaks nothing newer
/// (Quad9, which wants HTTP/2, refuses it).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    pub url: &'static str,
    addresses: [&'static str; 4],
}

impl Preset {
    pub(super) fn addresses(&self) -> impl Iterator<Item = IpAddr> {
        self.addresses.iter().filter_map(|text| text.parse().ok())
    }
}

pub const PRESETS: [Preset; 3] = [
    Preset {
        name: "Cloudflare",
        url: "https://cloudflare-dns.com/dns-query",
        addresses: [
            "1.1.1.1",
            "1.0.0.1",
            "2606:4700:4700::1111",
            "2606:4700:4700::1001",
        ],
    },
    Preset {
        name: "Google",
        url: "https://dns.google/dns-query",
        addresses: [
            "8.8.8.8",
            "8.8.4.4",
            "2001:4860:4860::8888",
            "2001:4860:4860::8844",
        ],
    },
    Preset {
        name: "OpenDNS",
        url: "https://doh.opendns.com/dns-query",
        addresses: [
            "208.67.222.222",
            "208.67.220.220",
            "2620:119:35::35",
            "2620:119:53::53",
        ],
    },
];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DohConfig {
    pub enabled: bool,
    /// The server's RFC 8484 URL.
    pub endpoint: String,
    /// Hosts the system's DNS looks up all the same, written as the no-proxy list is.
    pub system_names: String,
}

impl Default for DohConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: PRESETS[0].url.to_owned(),
            system_names: String::new(),
        }
    }
}

/// Why a setting cannot be saved.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DohError {
    #[error("no DNS server URL")]
    MissingServer,
    #[error("the DNS server URL is not an HTTPS URL without credentials or a query")]
    BadServer,
    #[error(transparent)]
    SystemNames(#[from] BypassError),
}

impl DohConfig {
    pub const KEY: &'static str = "net.doh";

    pub fn load(store: &Store) -> Self {
        store.setting(Self::KEY).unwrap_or_default()
    }

    pub fn save(&self, store: &Store) -> Result<(), String> {
        store
            .set_setting(Self::KEY, self)
            .map_err(|error| error.to_string())
    }

    /// Whether this can be saved and used. Off needs nothing: its fields are hidden.
    pub fn validate(&self) -> Result<(), DohError> {
        if !self.enabled {
            return Ok(());
        }
        if self.endpoint.trim().is_empty() {
            return Err(DohError::MissingServer);
        }
        if server_host(&self.endpoint).is_none() {
            return Err(DohError::BadServer);
        }
        check_hosts(&split(&self.system_names))?;
        Ok(())
    }

    /// The preset the server's URL belongs to; `None` for one typed by hand.
    pub fn preset(&self) -> Option<&'static Preset> {
        PRESETS
            .iter()
            .find(|preset| preset.url == self.endpoint.trim())
    }
}

/// The host of a usable server URL (an IPv6 address keeps its brackets): HTTPS, with no user name,
/// query or fragment. `None` otherwise.
pub(in crate::service::net) fn server_host(url: &str) -> Option<String> {
    let url = url.trim();
    let uri = url.parse::<ureq::http::Uri>().ok()?;
    let usable = uri.scheme_str() == Some("https")
        && uri
            .authority()
            .is_some_and(|authority| !authority.as_str().contains('@'))
        && uri.query().is_none()
        && !url.contains('#');
    usable
        .then(|| uri.host().filter(|host| !host.is_empty()))
        .flatten()
        .map(str::to_ascii_lowercase)
}
