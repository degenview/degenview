//! RFC 8484 DNS-over-HTTPS for direct DegenView connections. The DoH server is bootstrapped with
//! the system resolver so resolving the server itself cannot recursively depend on DoH.

use crate::store::Store;
use degenview_market_core::lock::lock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DohConfig {
    pub enabled: bool,
    pub endpoint: String,
}

impl Default for DohConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "https://cloudflare-dns.com/dns-query".to_owned(),
        }
    }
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

    pub fn valid(&self) -> bool {
        if !self.enabled {
            return true;
        }
        let Ok(uri) = self.endpoint.trim().parse::<ureq::http::Uri>() else {
            return false;
        };
        uri.scheme_str() == Some("https")
            && uri.host().is_some_and(|host| !host.is_empty())
            && uri
                .authority()
                .is_some_and(|authority| !authority.as_str().contains('@'))
            && uri.query().is_none()
            && !self.endpoint.contains('#')
    }
}

#[derive(Clone)]
struct State {
    config: DohConfig,
    generation: u64,
    followed: Instant,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        config: DohConfig::default(),
        generation: 0,
        followed: Instant::now(),
    })
});

pub fn init(store: &Store) {
    apply(DohConfig::load(store));
}

pub fn apply(config: DohConfig) {
    let mut state = lock(&STATE);
    if state.config != config {
        state.config = config;
        state.generation = state.generation.wrapping_add(1);
    }
}

pub fn follow(store: &Store) -> bool {
    {
        let mut state = lock(&STATE);
        if state.followed.elapsed() < Duration::from_secs(2) {
            return false;
        }
        state.followed = Instant::now();
    }
    let saved = DohConfig::load(store);
    let changed = lock(&STATE).config != saved;
    if changed {
        apply(saved);
    }
    changed
}

#[derive(Clone)]
pub struct Snapshot {
    pub generation: u64,
    pub config: DohConfig,
}

pub fn snapshot() -> Snapshot {
    let state = lock(&STATE);
    Snapshot {
        generation: state.generation,
        config: state.config.clone(),
    }
}

/// The resolver installed on application HTTP agents. DoH failure is closed: an enabled provider
/// is never silently bypassed by leaking the lookup to the system resolver.
#[derive(Clone)]
pub struct NetworkResolver {
    config: DohConfig,
}

impl NetworkResolver {
    pub fn current() -> Self {
        Self {
            config: snapshot().config,
        }
    }
}

impl fmt::Debug for NetworkResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetworkResolver")
            .field("doh_enabled", &self.config.enabled)
            .finish()
    }
}

impl Resolver for NetworkResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        if !self.config.enabled {
            return DefaultResolver::default().resolve(uri, config, timeout);
        }
        if !self.config.valid() {
            return Err(ureq::Error::HostNotFound);
        }
        let host = uri
            .host()
            .ok_or_else(|| ureq::Error::BadUri(uri.to_string()))?;
        let port = uri
            .port_u16()
            .or_else(|| match uri.scheme_str() {
                Some("https") => Some(443),
                Some("http") => Some(80),
                _ => None,
            })
            .ok_or_else(|| ureq::Error::BadUri(uri.to_string()))?;

        if host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok()
            || is_local_name(host)
            || same_host(host, endpoint_host(&self.config.endpoint).as_deref())
        {
            return DefaultResolver::default().resolve(uri, config, timeout);
        }

        let addresses = resolve_name(&self.config.endpoint, host, timeout)?;
        let mut result = self.empty();
        for address in config
            .ip_family()
            .keep_wanted(addresses.into_iter().map(|ip| SocketAddr::new(ip, port)))
        {
            result.push(address);
            if result.len() == 16 {
                break;
            }
        }
        if result.is_empty() {
            Err(ureq::Error::HostNotFound)
        } else {
            Ok(result)
        }
    }
}

/// Resolves a socket host for WebSockets and proxy tunnels using the same setting as HTTP agents.
pub fn resolve_addresses(
    host: &str,
    port: u16,
    timeout: Duration,
) -> std::io::Result<Vec<SocketAddr>> {
    let config = snapshot().config;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(address) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(address, port)]);
    }
    if !config.enabled || is_local_name(host) {
        return (host, port)
            .to_socket_addrs()
            .map(|addresses| addresses.collect());
    }
    if !config.valid() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid DNS-over-HTTPS endpoint",
        ));
    }
    resolve_name(
        &config.endpoint,
        host,
        NextTimeout {
            after: ureq::unversioned::transport::time::Duration::Exact(timeout),
            reason: ureq::Timeout::Global,
            per_read: None,
            per_write: None,
        },
    )
    .map(|addresses| {
        addresses
            .into_iter()
            .map(|address| SocketAddr::new(address, port))
            .collect()
    })
    .map_err(|error| std::io::Error::other(error.to_string()))
}

fn same_host(host: &str, endpoint: Option<&str>) -> bool {
    endpoint.is_some_and(|endpoint| host.eq_ignore_ascii_case(endpoint))
}

fn is_local_name(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    !host.contains('.')
        || host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
        || host.to_ascii_lowercase().ends_with(".local")
}

fn endpoint_host(endpoint: &str) -> Option<String> {
    endpoint
        .trim()
        .parse::<ureq::http::Uri>()
        .ok()?
        .host()
        .map(str::to_owned)
}

static IDS: AtomicU16 = AtomicU16::new(1);
const MAX_CACHED_NAMES: usize = 1024;
static CACHE: LazyLock<Mutex<HashMap<(String, String), CacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static DOH_AGENT: LazyLock<Mutex<Option<CachedAgent>>> = LazyLock::new(|| Mutex::new(None));

struct CachedAgent {
    endpoint: String,
    proxy_generation: u64,
    agent: ureq::Agent,
}

struct CacheEntry {
    expires: Instant,
    addresses: Vec<IpAddr>,
}

fn resolve_name(
    endpoint: &str,
    host: &str,
    timeout: NextTimeout,
) -> Result<Vec<IpAddr>, ureq::Error> {
    let endpoint = endpoint.trim();
    let key = (endpoint.to_owned(), host.to_ascii_lowercase());
    if let Some(found) = lock(&CACHE)
        .get(&key)
        .filter(|entry| entry.expires > Instant::now())
        .map(|entry| entry.addresses.clone())
    {
        return Ok(found);
    }

    let mut addresses = Vec::new();
    let mut ttl = u32::MAX;
    let deadline = Instant::now() + (*timeout.after).min(Duration::from_secs(10));
    for kind in [1u16, 28u16] {
        let (found, answer_ttl) =
            resolve_type(endpoint, host, kind, deadline, &mut HashMap::new(), 0)?;
        if !found.is_empty() {
            ttl = ttl.min(answer_ttl);
        }
        addresses.extend(found);
    }
    addresses.dedup();
    if addresses.is_empty() {
        return Err(ureq::Error::HostNotFound);
    }
    let now = Instant::now();
    let mut cache = lock(&CACHE);
    cache.retain(|_, entry| entry.expires > now);
    if cache.len() >= MAX_CACHED_NAMES {
        cache.clear();
    }
    cache.insert(
        key,
        CacheEntry {
            expires: now + Duration::from_secs(ttl.clamp(1, 3600) as u64),
            addresses: addresses.clone(),
        },
    );
    Ok(addresses)
}

fn resolve_type(
    endpoint: &str,
    host: &str,
    kind: u16,
    deadline: Instant,
    visited: &mut HashMap<String, ()>,
    depth: usize,
) -> Result<(Vec<IpAddr>, u32), ureq::Error> {
    let key = host.to_ascii_lowercase();
    if depth > 8 || visited.insert(key, ()).is_some() {
        return Err(ureq::Error::HostNotFound);
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(ureq::Error::Timeout(ureq::Timeout::Resolve));
    }
    let (id, message) = make_query(host, kind).map_err(ureq::Error::Io)?;
    let response = query(endpoint, &message, remaining)?;
    let (addresses, cname, ttl) = parse_answer(&response, id, host, kind)?;
    if !addresses.is_empty() {
        return Ok((addresses, ttl));
    }
    if let Some(cname) = cname {
        let (addresses, next_ttl) =
            resolve_type(endpoint, &cname, kind, deadline, visited, depth + 1)?;
        return Ok((addresses, ttl.min(next_ttl)));
    }
    Ok((Vec::new(), ttl))
}

fn query(endpoint: &str, message: &[u8], timeout: Duration) -> Result<Vec<u8>, ureq::Error> {
    let request = doh_agent(endpoint)
        .post(endpoint)
        .config()
        .timeout_global(Some(timeout))
        .build();
    let response = request
        .header("accept", "application/dns-message")
        .header("content-type", "application/dns-message")
        .send(message)?;
    if response.status().as_u16() != 200
        || !response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/dns-message"))
            })
    {
        return Err(ureq::Error::HostNotFound);
    }
    response
        .into_body()
        .with_config()
        .limit(65_535)
        .read_to_vec()
}

/// Reuses a resolver connection pool and rebuilds it when the proxy route changes. This client
/// deliberately keeps ureq's system resolver: the DoH server and proxy are bootstrap hosts.
fn doh_agent(endpoint: &str) -> ureq::Agent {
    use crate::service::net::proxy;

    proxy::refresh_if_stale();
    let proxy_generation = proxy::snapshot().generation;
    let endpoint = endpoint.trim();
    let mut cached = lock(&DOH_AGENT);
    if let Some(cached) = cached
        .as_ref()
        .filter(|cached| cached.endpoint == endpoint && cached.proxy_generation == proxy_generation)
    {
        return cached.agent.clone();
    }
    let config = proxy::config_builder_for(endpoint)
        .max_redirects(0)
        .http_status_as_error(false)
        .https_only(true)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    *cached = Some(CachedAgent {
        endpoint: endpoint.to_owned(),
        proxy_generation: proxy::snapshot().generation,
        agent: agent.clone(),
    });
    agent
}

fn make_query(host: &str, kind: u16) -> std::io::Result<(u16, Vec<u8>)> {
    let mut packet = Vec::with_capacity(host.len() + 18);
    let id = IDS.fetch_add(1, Ordering::Relaxed);
    packet.extend_from_slice(&id.to_be_bytes());
    packet.extend_from_slice(&0x0100u16.to_be_bytes());
    packet.extend_from_slice(&1u16.to_be_bytes());
    packet.extend_from_slice(&[0; 6]);
    let name = host.trim_end_matches('.');
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 || !label.is_ascii() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid DNS name",
            ));
        }
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&kind.to_be_bytes());
    packet.extend_from_slice(&1u16.to_be_bytes());
    if packet.len() > 512 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "DNS query too long",
        ));
    }
    Ok((id, packet))
}

fn parse_answer(
    packet: &[u8],
    expected_id: u16,
    expected_host: &str,
    expected_kind: u16,
) -> Result<(Vec<IpAddr>, Option<String>, u32), ureq::Error> {
    if packet.len() < 12
        || u16::from_be_bytes([packet[0], packet[1]]) != expected_id
        || packet[2] & 0x80 == 0
        || packet[2] & 0x02 != 0
    {
        return Err(ureq::Error::HostNotFound);
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    if flags & 0x000f != 0 {
        return Err(ureq::Error::HostNotFound);
    }
    let questions = u16::from_be_bytes([packet[4], packet[5]]) as usize;
    if questions != 1 {
        return Err(ureq::Error::HostNotFound);
    }
    let answers = u16::from_be_bytes([packet[6], packet[7]]) as usize;
    let mut at = 12;
    let question = read_name(packet, &mut at)?;
    if !question.eq_ignore_ascii_case(expected_host.trim_end_matches('.')) || at + 4 > packet.len()
    {
        return Err(ureq::Error::HostNotFound);
    }
    if u16::from_be_bytes([packet[at], packet[at + 1]]) != expected_kind
        || u16::from_be_bytes([packet[at + 2], packet[at + 3]]) != 1
    {
        return Err(ureq::Error::HostNotFound);
    }
    at += 4;
    let mut addresses = Vec::new();
    let mut cname = None;
    let mut ttl = u32::MAX;
    for _ in 0..answers {
        read_name(packet, &mut at)?;
        if at + 10 > packet.len() {
            return Err(ureq::Error::HostNotFound);
        }
        let kind = u16::from_be_bytes([packet[at], packet[at + 1]]);
        let class = u16::from_be_bytes([packet[at + 2], packet[at + 3]]);
        let record_ttl = u32::from_be_bytes(
            packet[at + 4..at + 8]
                .try_into()
                .map_err(|_| ureq::Error::HostNotFound)?,
        );
        let length = u16::from_be_bytes([packet[at + 8], packet[at + 9]]) as usize;
        at += 10;
        let end = at
            .checked_add(length)
            .filter(|end| *end <= packet.len())
            .ok_or(ureq::Error::HostNotFound)?;
        if class == 1 && kind == expected_kind {
            match (kind, length) {
                (1, 4) => addresses.push(IpAddr::from(
                    <[u8; 4]>::try_from(&packet[at..end]).map_err(|_| ureq::Error::HostNotFound)?,
                )),
                (28, 16) => addresses.push(IpAddr::from(
                    <[u8; 16]>::try_from(&packet[at..end])
                        .map_err(|_| ureq::Error::HostNotFound)?,
                )),
                _ => {}
            }
            ttl = ttl.min(record_ttl);
        } else if class == 1 && kind == 5 {
            let mut name_at = at;
            let target = read_name(packet, &mut name_at)?;
            if name_at > end {
                return Err(ureq::Error::HostNotFound);
            }
            cname = Some(target);
            ttl = ttl.min(record_ttl);
        }
        at = end;
    }
    Ok((addresses, cname, ttl))
}

fn read_name(packet: &[u8], at: &mut usize) -> Result<String, ureq::Error> {
    let mut labels = Vec::new();
    let mut cursor = *at;
    let mut jumped = false;
    let mut jumps = 0usize;
    loop {
        let length = *packet.get(cursor).ok_or(ureq::Error::HostNotFound)?;
        if length & 0xc0 == 0xc0 {
            let low = *packet.get(cursor + 1).ok_or(ureq::Error::HostNotFound)?;
            let target = (((length & 0x3f) as usize) << 8) | low as usize;
            if target >= packet.len() || jumps >= packet.len() {
                return Err(ureq::Error::HostNotFound);
            }
            if !jumped {
                *at = cursor + 2;
            }
            cursor = target;
            jumped = true;
            jumps += 1;
            continue;
        }
        if length & 0xc0 != 0 {
            return Err(ureq::Error::HostNotFound);
        }
        cursor += 1;
        if length == 0 {
            if !jumped {
                *at = cursor;
            }
            return Ok(labels.join("."));
        }
        let end = cursor
            .checked_add(length as usize)
            .filter(|end| *end <= packet.len())
            .ok_or(ureq::Error::HostNotFound)?;
        labels.push(
            std::str::from_utf8(&packet[cursor..end])
                .map_err(|_| ureq::Error::HostNotFound)?
                .to_owned(),
        );
        cursor = end;
    }
}
