//! How host names become addresses. Every connection the app makes asks here: the HTTP agents
//! through [`AppResolver`], the sockets of the live feeds and proxy tunnels through [`resolve`].
//! The system's DNS answers unless DNS over HTTPS (RFC 8484) is on; then its server answers for
//! every name but those [`SystemNames`] and the hosts file keep for the system, and a failure is a
//! failure: nothing falls back to the system, which would tell it what was asked.
//!
//! A host reached through a proxy is not looked up at all: the proxy does that.

mod client;
mod config;
mod hosts;
mod rule;
#[cfg(test)]
mod tests;
mod wire;

pub use client::{DnsError, probe};
pub use config::{DohConfig, DohError, PRESETS};
pub use rule::SystemNames;

use crate::service::net::current;
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;
use ureq::config::Config;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

/// The addresses of `host` (a name, or an address with or without brackets) for a socket to
/// `port`. Blocks.
pub(in crate::service::net) fn resolve(
    host: &str,
    port: u16,
    timeout: Duration,
) -> io::Result<Vec<SocketAddr>> {
    match over_https_addresses(host, port, timeout) {
        Some(answer) => answer,
        None => {
            let host = host.trim_start_matches('[').trim_end_matches(']');
            Ok((host, port).to_socket_addrs()?.collect())
        }
    }
}

/// The DNS server's addresses for `host`, for a socket to `port`; `None` when the system is to be
/// asked (DNS over HTTPS is off, or the name is one the server never answers for). A failure is an
/// error and is never turned into a question to the system.
pub(in crate::service::net) fn over_https_addresses(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Option<io::Result<Vec<SocketAddr>>> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let answer = over_https(host, timeout)?;
    Some(
        answer
            .map(|addresses| {
                addresses
                    .into_iter()
                    .map(|address| SocketAddr::new(address, port))
                    .collect()
            })
            .map_err(|error| match error {
                DnsError::NotFound => io::Error::new(io::ErrorKind::NotFound, error),
                DnsError::TimedOut => io::Error::new(io::ErrorKind::TimedOut, error),
                error => io::Error::other(error),
            }),
    )
}

/// The DNS server's answer for `host`; `None` when the system is to be asked, or nobody.
fn over_https(host: &str, timeout: Duration) -> Option<Result<Vec<IpAddr>, DnsError>> {
    let dns = current::dns()?;
    let address = host.trim_start_matches('[').trim_end_matches(']');
    if address.parse::<IpAddr>().is_ok() || dns.system_names.contains(host) || hosts::lists(host) {
        return None;
    }
    Some(client::lookup(
        &dns.endpoint,
        dns.generation,
        host,
        timeout.min(client::LOOKUP_LIMIT),
    ))
}

/// The resolver of every HTTP agent that does not talk to the DNS server itself.
#[derive(Debug)]
pub(in crate::service::net) struct AppResolver;

impl Resolver for AppResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let answer = uri
            .host()
            .and_then(|host| over_https(host, (*timeout.after).min(client::LOOKUP_LIMIT)));
        let Some(answer) = answer else {
            return DefaultResolver::default().resolve(uri, config, timeout);
        };
        let addresses = answer.map_err(|error| match error {
            DnsError::NotFound => ureq::Error::HostNotFound,
            DnsError::TimedOut => ureq::Error::Timeout(ureq::Timeout::Resolve),
            error => ureq::Error::Io(io::Error::other(error)),
        })?;
        let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
            Some("http") => 80,
            _ => 443,
        });
        socket_addresses(self, config, addresses.into_iter(), port)
    }
}

/// How many addresses `ureq`'s list holds.
const MAX_ADDRESSES: usize = 16;

/// `addresses` as `ureq` wants them: only the families the agent connects with, and no more than
/// it holds.
fn socket_addresses(
    resolver: &impl Resolver,
    config: &Config,
    addresses: impl Iterator<Item = IpAddr>,
    port: u16,
) -> Result<ResolvedSocketAddrs, ureq::Error> {
    let mut result = resolver.empty();
    let family = config.ip_family();
    let wanted = family.keep_wanted(addresses.map(|address| SocketAddr::new(address, port)));
    for address in wanted.take(MAX_ADDRESSES) {
        result.push(address);
    }
    if result.is_empty() {
        Err(ureq::Error::HostNotFound)
    } else {
        Ok(result)
    }
}
