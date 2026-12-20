//! Asking the DNS server over HTTPS: both address families at once, answers and failures kept for
//! a while, and one question in flight per name however many connections want it.

use super::config::{DohConfig, PRESETS, server_host};
use super::wire::{self, A, AAAA, Records};
use crate::service::net::agent;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Condvar, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};
use ureq::config::Config;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

/// The longest one lookup may take.
pub(super) const LOOKUP_LIMIT: Duration = Duration::from_secs(8);
/// How long the other family may still take once one has answered.
const SECOND_ANSWER: Duration = Duration::from_secs(1);
/// The longest an answer is kept, however long its TTL says.
const MAX_KEPT: u32 = 3600;
/// How long an answer with one family missing is kept, and a name the server says does not exist.
const PARTIAL_KEPT: Duration = Duration::from_secs(30);
const UNKNOWN_KEPT: Duration = Duration::from_secs(30);
/// How long a server that failed is left alone before the same name is asked for again.
const FAILURE_KEPT: Duration = Duration::from_secs(3);
const MAX_CACHED_NAMES: usize = 1024;
/// The name asked for to try a server.
const PROBE_NAME: &str = "example.com";

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DnsError {
    #[error("the name does not exist")]
    NotFound,
    #[error("the name cannot be looked up")]
    InvalidName,
    #[error("the DNS server URL is not usable")]
    BadServer,
    #[error("the DNS server could not be reached: {0}")]
    Unreachable(String),
    #[error("the DNS server answered with HTTP status {0}")]
    Status(u16),
    #[error("the DNS server did not answer in time")]
    TimedOut,
    #[error("the DNS server refused the question (code {0})")]
    Refused(u8),
    #[error("the DNS server's answer could not be read")]
    Malformed,
}

/// The server's DNS message, and the seconds an HTTP cache on the way had already held it.
pub(super) struct Reply {
    pub message: Vec<u8>,
    pub age: u32,
}

/// Sends one DNS message and returns the server's.
pub(super) trait Exchange: Send + Sync + 'static {
    fn exchange(&self, message: &[u8], timeout: Duration) -> Result<Reply, DnsError>;
}

/// The DNS server over HTTPS.
struct Https {
    agent: ureq::Agent,
    url: String,
}

impl Https {
    /// The client for `url`, which goes through the proxy unless it skips the server.
    fn new(url: &str) -> Result<Self, DnsError> {
        server_host(url).ok_or(DnsError::BadServer)?;
        Ok(Self {
            agent: agent::for_dns_server(url, Bootstrap),
            url: url.to_owned(),
        })
    }

    /// The one client in use, rebuilt when the network settings change (`generation`, read before
    /// building, so a change made meanwhile rebuilds it again).
    fn shared(url: &str, generation: u64) -> Result<Arc<Self>, DnsError> {
        static SHARED: Mutex<Option<(u64, Arc<Https>)>> = Mutex::new(None);
        if let Some((built_for, https)) = lock(&SHARED).as_ref()
            && *built_for == generation
            && https.url == url
        {
            return Ok(Arc::clone(https));
        }
        // Built outside the lock: it may read the system's proxy.
        let https = Arc::new(Self::new(url)?);
        *lock(&SHARED) = Some((generation, Arc::clone(&https)));
        Ok(https)
    }
}

impl Exchange for Https {
    fn exchange(&self, message: &[u8], timeout: Duration) -> Result<Reply, DnsError> {
        const KIND: &str = "application/dns-message";
        let failure = |error: ureq::Error| match error {
            ureq::Error::Timeout(_) => DnsError::TimedOut,
            error => DnsError::Unreachable(error.to_string()),
        };
        let response = self
            .agent
            .post(&self.url)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("accept", KIND)
            .header("content-type", KIND)
            .send(message)
            .map_err(failure)?;
        if response.status().as_u16() != 200 {
            return Err(DnsError::Status(response.status().as_u16()));
        }
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .unwrap_or_default();
        if !content_type.trim().eq_ignore_ascii_case(KIND) {
            return Err(DnsError::Malformed);
        }
        let age = response
            .headers()
            .get("age")
            .and_then(|value| value.to_str().ok())
            .map_or(0, age_seconds);
        let message = response
            .into_body()
            .with_config()
            .limit(65_535)
            .read_to_vec()
            .map_err(failure)?;
        Ok(Reply { message, age })
    }
}

/// The value of an `Age` header (RFC 9111, 5.1): seconds, and one too large to count is simply
/// very old. Anything else says nothing.
pub(super) fn age_seconds(value: &str) -> u32 {
    let value = value.trim();
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return 0;
    }
    value.parse().unwrap_or(u32::MAX)
}

/// How the DNS server's own name is looked up: a preset's addresses are built in, anything else
/// is the system's to resolve, as is the proxy on the way there.
#[derive(Debug)]
pub(in crate::service::net) struct Bootstrap;

impl Resolver for Bootstrap {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let preset = uri.host().and_then(|host| {
            PRESETS
                .iter()
                .find(|preset| server_host(preset.url).is_some_and(|own| own == host))
        });
        let Some(preset) = preset else {
            return DefaultResolver::default().resolve(uri, config, timeout);
        };
        let port = uri.port_u16().unwrap_or(443);
        super::socket_addresses(self, config, preset.addresses(), port)
    }
}

/// What a lookup found, and for how long it holds.
#[derive(Clone)]
struct Outcome {
    result: Result<Vec<IpAddr>, DnsError>,
    kept: Duration,
}

#[derive(Default)]
struct Flight {
    outcome: Mutex<Option<Outcome>>,
    landed: Condvar,
}

#[derive(Default)]
struct Cache {
    /// The network settings the entries were found under; they go with a change.
    generation: u64,
    entries: HashMap<String, (Instant, Outcome)>,
    flights: HashMap<String, Arc<Flight>>,
}

/// The answers found so far and the questions in flight.
#[derive(Default)]
pub(super) struct Lookups {
    cache: Mutex<Cache>,
}

static LOOKUPS: LazyLock<Lookups> = LazyLock::new(Lookups::default);

/// The addresses of `name`, from the server at `url`. Blocks.
pub(super) fn lookup(
    url: &str,
    generation: u64,
    name: &str,
    timeout: Duration,
) -> Result<Vec<IpAddr>, DnsError> {
    let https = Https::shared(url, generation)?;
    LOOKUPS.lookup(generation, name, timeout, https)
}

/// Asks the server of `config` for a known name, past every cache: how long it took, or why it
/// cannot be used. Blocks.
pub fn probe(config: &DohConfig) -> Result<Duration, DnsError> {
    try_server(Arc::new(Https::new(config.endpoint.trim())?))
}

/// A server passes when a lookup, made as every connection's is, finds an address.
pub(super) fn try_server(server: Arc<dyn Exchange>) -> Result<Duration, DnsError> {
    let started = Instant::now();
    ask(PROBE_NAME, LOOKUP_LIMIT, server).result?;
    Ok(started.elapsed())
}

impl Lookups {
    pub(super) fn lookup(
        &self,
        generation: u64,
        name: &str,
        timeout: Duration,
        server: Arc<dyn Exchange>,
    ) -> Result<Vec<IpAddr>, DnsError> {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        let (flight, leads) = {
            let mut cache = lock(&self.cache);
            if cache.generation != generation {
                *cache = Cache {
                    generation,
                    ..Cache::default()
                };
            }
            if let Some((until, outcome)) = cache.entries.get(&name)
                && *until > Instant::now()
            {
                return outcome.result.clone();
            }
            match cache.flights.get(&name) {
                Some(flight) => (Arc::clone(flight), false),
                None => {
                    let flight = Arc::new(Flight::default());
                    cache.flights.insert(name.clone(), Arc::clone(&flight));
                    (flight, true)
                }
            }
        };
        if !leads {
            let (outcome, _) = flight
                .landed
                .wait_timeout_while(lock(&flight.outcome), timeout, |outcome| outcome.is_none())
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            return outcome
                .as_ref()
                .map_or(Err(DnsError::TimedOut), |outcome| outcome.result.clone());
        }
        // An answer's life is counted from before it was asked for, never from later.
        let asked = Instant::now();
        let outcome = ask(&name, timeout, server);
        {
            let mut cache = lock(&self.cache);
            // A change of settings meanwhile emptied the cache: the answer belongs to the old ones.
            if cache.generation == generation {
                cache.flights.remove(&name);
                let now = Instant::now();
                cache.entries.retain(|_, (until, _)| *until > now);
                if cache.entries.len() >= MAX_CACHED_NAMES {
                    cache.entries.clear();
                }
                // Nothing left to live: those who waited get it, the next one asks again.
                if !outcome.kept.is_zero() {
                    cache
                        .entries
                        .insert(name, (asked + outcome.kept, outcome.clone()));
                }
            }
        }
        *lock(&flight.outcome) = Some(outcome.clone());
        flight.landed.notify_all();
        outcome.result
    }
}

/// Asks for both families at once. One answering is enough: the other gets a moment more and is
/// then done without.
fn ask(name: &str, timeout: Duration, server: Arc<dyn Exchange>) -> Outcome {
    let deadline = Instant::now() + timeout;
    let (sender, receiver) = mpsc::channel();
    for kind in [A, AAAA] {
        let (sender, server, name) = (sender.clone(), Arc::clone(&server), name.to_owned());
        std::thread::spawn(move || {
            let records = wire::query(&name, kind)
                .and_then(|message| server.exchange(&message, timeout))
                .and_then(|reply| {
                    let mut records = wire::answer(&reply.message, &name, kind)?;
                    records.ttl = records.ttl.saturating_sub(reply.age);
                    Ok(records)
                });
            // Nobody waits any more when the other family was enough.
            let _ = sender.send((kind, records));
        });
    }
    let mut answers: Vec<(u16, Result<Records, DnsError>)> = Vec::new();
    let mut until = deadline;
    while answers.len() < 2 {
        let wait = until.saturating_duration_since(Instant::now());
        let Ok(answer) = receiver.recv_timeout(wait) else {
            break;
        };
        if answer
            .1
            .as_ref()
            .is_ok_and(|records| !records.addresses.is_empty())
        {
            until = deadline.min(Instant::now() + SECOND_ANSWER);
        }
        answers.push(answer);
    }
    combine(answers)
}

fn combine(mut answers: Vec<(u16, Result<Records, DnsError>)>) -> Outcome {
    // IPv4 first: where it is missing a connection fails at once, where IPv6 is broken it hangs.
    answers.sort_by_key(|(kind, _)| *kind);
    let complete = answers.len() == 2 && answers.iter().all(|(_, records)| records.is_ok());
    let mut families = Vec::new();
    let mut ttl = u32::MAX;
    let mut failure = None;
    for (_, records) in answers {
        match records {
            Ok(records) if !records.addresses.is_empty() => {
                ttl = ttl.min(records.ttl);
                families.push(records.addresses);
            }
            Ok(_) => {}
            Err(error) => failure = Some(error),
        }
    }
    if families.is_empty() {
        let error = match failure {
            Some(error) => error,
            None if complete => DnsError::NotFound,
            None => DnsError::TimedOut,
        };
        let kept = if error == DnsError::NotFound {
            UNKNOWN_KEPT
        } else {
            FAILURE_KEPT
        };
        return Outcome {
            result: Err(error),
            kept,
        };
    }
    let mut kept = Duration::from_secs(ttl.min(MAX_KEPT).into());
    if !complete {
        kept = kept.min(PARTIAL_KEPT);
    }
    Outcome {
        result: Ok(interleave(families)),
        kept,
    }
}

/// One address of each family in turn, so a socket that tries only the first few tries both.
fn interleave(families: Vec<Vec<IpAddr>>) -> Vec<IpAddr> {
    let longest = families.iter().map(Vec::len).max().unwrap_or(0);
    (0..longest)
        .flat_map(|index| families.iter().filter_map(move |family| family.get(index)))
        .copied()
        .collect()
}
