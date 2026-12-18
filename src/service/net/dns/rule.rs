//! Which names are left to the system's DNS while DNS over HTTPS is on: those a public server
//! cannot know (this computer's and the local network's), and those the connection needs before it
//! can ask anything (the proxy's, the DNS server's own).

use super::DohConfig;
use super::config::server_host;
use crate::service::net::proxy::{
    Matcher, ProxyConfig, ProxyMode, Resolved, is_local, is_simple_name, split,
};

/// Endings only private networks use: `.home.arpa` is reserved for them (RFC 8375), `.internal` by
/// ICANN, and the rest are the ones routers and company networks have long used (RFC 6762,
/// appendix G).
const PRIVATE_SUFFIXES: [&str; 8] = [
    ".home.arpa",
    ".internal",
    ".lan",
    ".home",
    ".corp",
    ".intranet",
    ".private",
    ".localdomain",
];

/// The names the settings leave to the system, worked out once per change of them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SystemNames {
    /// The proxy's own name and the DNS server's.
    bootstrap: Vec<String>,
    /// The hosts that skip the proxy, and the DNS setting's own list.
    listed: Option<Matcher>,
}

impl SystemNames {
    pub(in crate::service::net) fn new(
        proxy: &ProxyConfig,
        resolved: Option<&Resolved>,
        doh: &DohConfig,
    ) -> Self {
        let bootstrap = resolved
            .map(|resolved| bare(&resolved.spec.host))
            .into_iter()
            .chain(server_host(&doh.endpoint).map(|host| bare(&host)))
            .collect();
        let mut list = split(&doh.system_names);
        match resolved {
            // The source's entries and the user's.
            Some(resolved) => list.extend(resolved.bypassed.iter().cloned()),
            // No proxy found right now, but the list says these hosts are the local network's.
            None if proxy.mode != ProxyMode::Off => list.extend(split(&proxy.no_proxy)),
            None => {}
        }
        Self {
            bootstrap,
            listed: Matcher::new(&list),
        }
    }

    pub fn contains(&self, host: &str) -> bool {
        let name = bare(host);
        is_local(&name)
            || is_simple_name(&name)
            || PRIVATE_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
            || self.bootstrap.contains(&name)
            || self
                .listed
                .as_ref()
                .is_some_and(|listed| listed.matches(&name))
    }
}

/// `host` in one spelling: lower case, no brackets, no final dot.
fn bare(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}
