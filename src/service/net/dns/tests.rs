use super::client::{Exchange, Lookups, Reply, age_seconds, try_server};
use super::config::server_host;
use super::wire::{self, A, AAAA, Records};
use super::*;
use crate::service::net::current::apply_doh;
use crate::service::net::proxy::{AppliedProxy, ProxyConfig, ProxyMode};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;
use ureq::unversioned::transport::time::Duration as UreqDuration;

const V4: [u8; 4] = [192, 0, 2, 1];
const V6: [u8; 16] = [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

/// The answer to `query` with `records` as `(type, ttl, data)`, each owned by the question's name
/// (a pointer to byte 12).
fn reply(query: &[u8], rcode: u8, records: &[(u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut packet = query.to_vec();
    packet[2] |= 0x80;
    packet[3] = 0x80 | rcode;
    packet[7] = records.len() as u8;
    for (kind, ttl, data) in records {
        packet.extend_from_slice(&[0xC0, 12]);
        packet.extend_from_slice(&kind.to_be_bytes());
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&ttl.to_be_bytes());
        packet.extend_from_slice(&(data.len() as u16).to_be_bytes());
        packet.extend_from_slice(data);
    }
    packet
}

fn read(packet: &[u8], kind: u16) -> Result<Records, DnsError> {
    wire::answer(packet, "example.com", kind)
}

#[test]
fn a_query_asks_one_recursive_question_with_id_zero() {
    let packet = wire::query("Example.com.", AAAA).unwrap();
    assert_eq!(
        packet,
        b"\0\0\x01\0\0\x01\0\0\0\0\0\0\x07Example\x03com\0\0\x1c\0\x01"
    );
    for bad in [
        "",
        "a..b",
        "ünicode.example",
        &"x".repeat(64),
        &"a.".repeat(200),
    ] {
        assert_eq!(wire::query(bad, A), Err(DnsError::InvalidName), "{bad}");
    }
}

/// A reply to `query` whose records each name their own owner, as `(owner, type, ttl, data)`.
fn reply_about(query: &[u8], records: &[(&str, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut packet = reply(query, 0, &[]);
    packet[7] = records.len() as u8;
    for (owner, kind, ttl, data) in records {
        packet.extend_from_slice(&name(owner));
        packet.extend_from_slice(&kind.to_be_bytes());
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet.extend_from_slice(&ttl.to_be_bytes());
        packet.extend_from_slice(&(data.len() as u16).to_be_bytes());
        packet.extend_from_slice(data);
    }
    packet
}

/// `text` as a DNS message writes a name.
fn name(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for label in text.split('.') {
        bytes.push(label.len() as u8);
        bytes.extend_from_slice(label.as_bytes());
    }
    bytes.push(0);
    bytes
}

const CNAME: u16 = 5;

#[test]
fn an_answer_gives_the_addresses_at_the_end_of_the_aliases_and_the_shortest_ttl() {
    let query = wire::query("example.com", A).unwrap();
    // Out of order, and in another case: the chain is what links them.
    let packet = reply_about(
        &query,
        &[
            ("edge.example.net", A, 300, V4.to_vec()),
            ("CDN.example.com", CNAME, 60, name("edge.example.net")),
            ("example.com", CNAME, 120, name("cdn.example.com")),
            // Another family in the same answer is not what was asked for.
            ("edge.example.net", AAAA, 1, V6.to_vec()),
        ],
    );
    assert_eq!(
        read(&packet, A),
        Ok(Records {
            addresses: vec![Ipv4Addr::from(V4).into()],
            ttl: 60,
        })
    );
    // A compressed alias, as servers write them: "cdn" before the question's name.
    let compressed = reply(&query, 0, &[(CNAME, 60, b"\x03cdn\xc0\x0c".to_vec())]);
    assert!(read(&compressed, A).unwrap().addresses.is_empty());
}

#[test]
fn an_address_of_another_name_is_not_an_address_of_the_one_asked_about() {
    let query = wire::query("example.com", A).unwrap();
    let stranger = ("attacker.example", A, 300, vec![203, 0, 113, 9]);
    let alone = reply_about(&query, std::slice::from_ref(&stranger));
    assert!(read(&alone, A).unwrap().addresses.is_empty());
    // Nor beside the right one, nor a record at the start of an alias chain.
    let mixed = reply_about(
        &query,
        &[
            stranger.clone(),
            ("example.com", CNAME, 60, name("cdn.example.com")),
            ("example.com", A, 60, vec![203, 0, 113, 8]),
            ("cdn.example.com", A, 60, V4.to_vec()),
        ],
    );
    assert_eq!(
        read(&mixed, A).unwrap().addresses,
        vec![IpAddr::from(Ipv4Addr::from(V4))]
    );
}

#[test]
fn aliases_that_go_round_in_a_circle_are_refused() {
    let query = wire::query("example.com", A).unwrap();
    for records in [
        vec![("example.com", CNAME, 60, name("example.com"))],
        vec![
            ("example.com", CNAME, 60, name("a.example")),
            ("a.example", CNAME, 60, name("example.com")),
        ],
    ] {
        assert_eq!(
            read(&reply_about(&query, &records), A),
            Err(DnsError::Malformed)
        );
    }
    // A TTL with the top bit set counts as none.
    let huge = reply(&query, 0, &[(A, u32::MAX, V4.to_vec())]);
    assert_eq!(read(&huge, A).unwrap().ttl, 0);
}

#[test]
fn what_the_server_says_went_wrong_is_told_apart() {
    let query = wire::query("example.com", A).unwrap();
    assert_eq!(read(&reply(&query, 3, &[]), A), Err(DnsError::NotFound));
    assert_eq!(read(&reply(&query, 2, &[]), A), Err(DnsError::Refused(2)));
    assert!(
        read(&reply(&query, 0, &[]), A)
            .unwrap()
            .addresses
            .is_empty()
    );
}

#[test]
fn a_broken_or_hostile_answer_is_refused() {
    let query = wire::query("example.com", A).unwrap();
    let good = reply(&query, 0, &[(A, 60, V4.to_vec())]);
    // Cut anywhere, it is refused rather than read past the end.
    for length in 0..good.len() {
        assert_eq!(
            read(&good[..length], A),
            Err(DnsError::Malformed),
            "{length}"
        );
    }
    let broken = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut packet = good.clone();
        change(&mut packet);
        read(&packet, A)
    };
    let malformed = Err(DnsError::Malformed);
    // A query, a truncated reply, another question's answer, a wrong address length.
    assert_eq!(broken(&|packet| packet[2] &= 0x7F), malformed);
    assert_eq!(broken(&|packet| packet[2] |= 0x02), malformed);
    assert_eq!(broken(&|packet| packet[13] = b'z'), malformed);
    let short = reply(&query, 0, &[(A, 60, vec![1, 2])]);
    assert_eq!(read(&short, A), malformed);
    // A name that points at itself, forward, or round in a circle ends the reading.
    let owner = query.len();
    for pointer in [owner as u8, owner as u8 + 8] {
        assert_eq!(broken(&|packet| packet[owner + 1] = pointer), malformed);
    }
}

#[test]
fn a_name_longer_than_dns_allows_is_refused_however_it_is_built() {
    let query = wire::query("example.com", A).unwrap();
    // An alias of 5 labels of 63 bytes.
    let mut alias = Vec::new();
    for _ in 0..5 {
        alias.push(63);
        alias.extend_from_slice(&[b'a'; 63]);
    }
    alias.push(0);
    // Its owner is read as a name, so put the long name where an owner goes.
    let mut packet = reply(&query, 0, &[]);
    packet[7] = 1;
    packet.extend_from_slice(&alias);
    packet.extend_from_slice(&[0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4]);
    assert_eq!(read(&packet, A), Err(DnsError::Malformed));
}

/// A server that answers each family as told, counting what it is asked.
struct Server {
    v4: Option<Vec<u8>>,
    v6: Option<Vec<u8>>,
    /// The records' TTL, and the `Age` the answer arrives with.
    ttl: u32,
    age: u32,
    asked: AtomicUsize,
    /// Held back until released, to have questions in flight.
    held: Option<Arc<(Mutex<bool>, Condvar)>>,
}

impl Server {
    fn new(v4: Option<&[u8]>, v6: Option<&[u8]>) -> Arc<Self> {
        Arc::new(Self::answering(v4, v6))
    }

    fn answering(v4: Option<&[u8]>, v6: Option<&[u8]>) -> Self {
        Self {
            v4: v4.map(<[u8]>::to_vec),
            v6: v6.map(<[u8]>::to_vec),
            ttl: 300,
            age: 0,
            asked: AtomicUsize::new(0),
            held: None,
        }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl Exchange for Server {
    fn exchange(&self, message: &[u8], _: Duration) -> Result<Reply, DnsError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let Some(held) = &self.held {
            let (open, released) = &**held;
            let mut open = open.lock().unwrap();
            while !*open {
                open = released.wait(open).unwrap();
            }
        }
        let kind = u16::from_be_bytes([message[message.len() - 4], message[message.len() - 3]]);
        let data = if kind == A { &self.v4 } else { &self.v6 };
        let data = data.as_ref().ok_or(DnsError::Status(500))?;
        // An empty one is a family the name does not have.
        let records = [(kind, self.ttl, data.clone())];
        let records = if data.is_empty() {
            &records[..0]
        } else {
            &records[..]
        };
        Ok(Reply {
            message: reply(message, 0, records),
            age: self.age,
        })
    }
}

const WAIT: Duration = Duration::from_secs(5);

fn v4() -> IpAddr {
    Ipv4Addr::from(V4).into()
}

#[test]
fn both_families_are_asked_for_and_the_answer_is_kept() {
    let lookups = Lookups::default();
    let server = Server::new(Some(&V4), Some(&V6));
    let found = lookups.lookup(1, "Example.COM", WAIT, server.clone());
    assert_eq!(found, Ok(vec![v4(), Ipv6Addr::from(V6).into()]));
    assert_eq!(server.asked(), 2);
    assert_eq!(
        lookups.lookup(1, "example.com.", WAIT, server.clone()),
        found
    );
    assert_eq!(server.asked(), 2, "kept");
    // New network settings forget what the old ones answered.
    assert_eq!(
        lookups.lookup(2, "example.com", WAIT, server.clone()),
        found
    );
    assert_eq!(server.asked(), 4);
}

#[test]
fn one_family_failing_does_not_lose_the_other() {
    let lookups = Lookups::default();
    let server = Server::new(Some(&V4), None);
    assert_eq!(
        lookups.lookup(1, "example.com", WAIT, server),
        Ok(vec![v4()])
    );
}

#[test]
fn a_failing_server_is_not_asked_again_at_once() {
    let lookups = Lookups::default();
    let server = Server::new(None, None);
    for _ in 0..3 {
        assert_eq!(
            lookups.lookup(1, "example.com", WAIT, server.clone()),
            Err(DnsError::Status(500))
        );
    }
    assert_eq!(server.asked(), 2);
}

#[test]
fn connections_wanting_one_name_share_one_question() {
    let lookups = Arc::new(Lookups::default());
    let held = Arc::new((Mutex::new(false), Condvar::new()));
    let server = Arc::new(Server {
        held: Some(Arc::clone(&held)),
        ..Server::answering(Some(&V4), Some(&V6))
    });
    let ask = || {
        let (lookups, server) = (Arc::clone(&lookups), Arc::clone(&server));
        std::thread::spawn(move || lookups.lookup(1, "example.com", WAIT, server))
    };
    let first = ask();
    let started = Instant::now();
    while server.asked() < 2 && started.elapsed() < WAIT {
        std::thread::yield_now();
    }
    let others: Vec<_> = (0..4).map(|_| ask()).collect();
    *held.0.lock().unwrap() = true;
    held.1.notify_all();
    let expected = first.join().unwrap();
    assert!(expected.is_ok());
    for other in others {
        assert_eq!(other.join().unwrap(), expected);
    }
    assert_eq!(server.asked(), 2);
}

#[test]
fn an_answer_with_no_life_left_is_used_once_and_not_kept() {
    // No TTL at all, one that an HTTP cache has used up, and one it has outlived.
    for (ttl, age) in [(0, 0), (60, 60), (60, 600)] {
        let lookups = Lookups::default();
        let server = Arc::new(Server {
            ttl,
            age,
            ..Server::answering(Some(&V4), Some(&V6))
        });
        for asked in [2, 4] {
            assert!(
                lookups
                    .lookup(1, "example.com", WAIT, server.clone())
                    .is_ok()
            );
            assert_eq!(server.asked(), asked, "ttl {ttl}, age {age}");
        }
    }
    // Some life left: kept.
    let lookups = Lookups::default();
    let server = Arc::new(Server {
        ttl: 60,
        age: 30,
        ..Server::answering(Some(&V4), Some(&V6))
    });
    for _ in 0..2 {
        assert!(
            lookups
                .lookup(1, "example.com", WAIT, server.clone())
                .is_ok()
        );
    }
    assert_eq!(server.asked(), 2);
}

#[test]
fn an_age_header_is_read_as_seconds() {
    assert_eq!(age_seconds(" 250 "), 250);
    assert_eq!(age_seconds("99999999999999999999"), u32::MAX);
    for nonsense in ["", "-1", "+5", "1.5", "soon"] {
        assert_eq!(age_seconds(nonsense), 0, "{nonsense}");
    }
}

#[test]
fn a_server_passes_its_check_only_when_a_lookup_finds_an_address() {
    let none: &[u8] = &[];
    assert_eq!(
        try_server(Server::new(Some(none), Some(none))),
        Err(DnsError::NotFound)
    );
    assert_eq!(
        try_server(Server::new(Some(none), None)),
        Err(DnsError::Status(500))
    );
    // One family is enough, as it is for a connection.
    assert!(try_server(Server::new(Some(none), Some(&V6))).is_ok());
    assert!(try_server(Server::new(Some(&V4), None)).is_ok());
}

fn doh(system_names: &str) -> DohConfig {
    DohConfig {
        enabled: true,
        system_names: system_names.to_owned(),
        ..DohConfig::default()
    }
}

#[test]
fn local_names_the_servers_own_and_listed_hosts_are_the_systems() {
    let proxy = ProxyConfig {
        no_proxy: "skip.example, *.wild.test, *".to_owned(),
        ..ProxyConfig::default()
    };
    let names = SystemNames::new(&proxy, None, &doh("corp.example.com"));
    for system in [
        "localhost",
        "app.localhost",
        "printer.local",
        "nas",
        "nas.lan",
        "db.internal",
        "router.home.arpa",
        "wiki.corp",
        "cloudflare-dns.com",
        "Corp.Example.COM.",
        "git.corp.example.com",
        "skip.example",
        "a.skip.example",
        "a.wild.test",
    ] {
        assert!(names.contains(system), "{system}");
    }
    // A bare `*` skips the proxy for everything; it does not turn the DNS setting off.
    for public in ["example.com", "api.binance.com", "lan.example.com"] {
        assert!(!names.contains(public), "{public}");
    }
    // With the proxy off its list says nothing.
    let off = ProxyConfig {
        mode: ProxyMode::Off,
        ..proxy
    };
    assert!(!SystemNames::new(&off, None, &doh("")).contains("skip.example"));
}

#[test]
fn the_proxys_own_name_is_the_systems_to_look_up() {
    let proxy = ProxyConfig {
        mode: ProxyMode::Manual,
        host: "proxy.corp.example".to_owned(),
        port: Some(3128),
        ..ProxyConfig::default()
    };
    let resolved = crate::service::net::proxy::resolve(&proxy, None, &|_| None, &|| None).unwrap();
    let names = SystemNames::new(&proxy, Some(&resolved), &doh(""));
    assert!(names.contains("proxy.corp.example"));
    assert!(!names.contains("other.corp.example"));
}

#[test]
fn the_hosts_file_names_are_read() {
    let names = hosts::parse(
        b"127.0.0.1 localhost\n# 10.0.0.1 commented.example\n10.0.0.2\tDev.Example api.example # x\n",
    );
    assert!(names.contains("dev.example") && names.contains("api.example"));
    assert!(!names.contains("commented.example") && !names.contains("10.0.0.2"));
}

#[test]
fn a_hosts_file_in_another_encoding_is_still_read() {
    // "B\u{fc}ro" as a Windows editor saves it, and the mark some put before UTF-8.
    let names = hosts::parse(b"\xef\xbb\xbf# B\xfcro\r\n10.0.0.5 nas.example # K\xfcche\r\n");
    assert!(names.contains("nas.example"));
}

#[test]
fn only_a_plain_https_url_is_a_server() {
    assert_eq!(
        server_host(" https://DNS.example/dns-query "),
        Some("dns.example".to_owned())
    );
    assert_eq!(
        server_host("https://[2001:db8::1]:8443/q"),
        Some("[2001:db8::1]".to_owned())
    );
    for bad in [
        "",
        "dns.example",
        "http://dns.example/dns-query",
        "https://user:pw@dns.example/",
        "https://dns.example/?token=1",
        "https://dns.example/#x",
        "https:///dns-query",
    ] {
        assert_eq!(server_host(bad), None, "{bad}");
        let config = DohConfig {
            endpoint: bad.to_owned(),
            ..doh("")
        };
        assert!(config.validate().is_err(), "{bad}");
        // Off hides the fields, so nothing in them is checked.
        let off = DohConfig {
            enabled: false,
            ..config
        };
        assert_eq!(off.validate(), Ok(()), "{bad}");
    }
    assert!(doh("10.0.0.0/8").validate().is_err());
}

#[test]
fn every_preset_is_usable_and_reached_without_the_systems_dns() {
    assert!(!DohConfig::default().enabled);
    assert_eq!(DohConfig::default().preset(), Some(&PRESETS[0]));
    let config = ureq::config::Config::default();
    for preset in &PRESETS {
        assert!(server_host(preset.url).is_some(), "{}", preset.name);
        assert_eq!(preset.addresses().count(), 4, "{}", preset.name);
        let timeout = NextTimeout {
            after: UreqDuration::NotHappening,
            reason: ureq::Timeout::Global,
            ..NextTimeout::default()
        };
        let found = client::Bootstrap
            .resolve(&preset.url.parse().unwrap(), &config, timeout)
            .unwrap();
        assert!(found.iter().all(|address| address.port() == 443));
        assert!(preset.addresses().any(|address| address == found[0].ip()));
    }
}

#[test]
fn a_setting_saved_without_the_list_still_reads() {
    let config: DohConfig =
        serde_json::from_str(r#"{"enabled":true,"endpoint":"https://dns.google/dns-query"}"#)
            .unwrap();
    assert!(config.enabled && config.system_names.is_empty());
}

/// Puts DNS over HTTPS on, with a server nothing answers at, for one test.
struct BrokenServer(#[allow(dead_code)] AppliedProxy);

impl BrokenServer {
    fn new() -> Self {
        let applied = AppliedProxy::new(ProxyConfig {
            mode: ProxyMode::Off,
            ..ProxyConfig::default()
        });
        apply_doh(DohConfig {
            endpoint: "https://127.0.0.1:1/dns-query".to_owned(),
            ..doh("")
        });
        Self(applied)
    }
}

impl Drop for BrokenServer {
    fn drop(&mut self) {
        apply_doh(DohConfig::default());
    }
}

#[test]
fn a_server_that_fails_is_never_replaced_by_the_systems_dns() {
    let _broken = BrokenServer::new();
    let error = resolve("public.example.com", 443, WAIT).unwrap_err();
    assert!(
        error.to_string().contains("could not be reached"),
        "{error}"
    );
    // What the server could not know anyway is still found, as are addresses.
    assert!(resolve("localhost", 443, WAIT).is_ok());
    assert_eq!(
        resolve("[::1]", 8, WAIT).unwrap(),
        vec![SocketAddr::new(Ipv6Addr::LOCALHOST.into(), 8)]
    );
}

/// Run with `cargo test -p degenview --lib service::net::dns -- --ignored`.
#[test]
#[ignore = "talks to the public DNS servers"]
fn every_preset_answers_and_a_request_goes_through_it() {
    let _applied = AppliedProxy::new(ProxyConfig {
        mode: ProxyMode::Off,
        ..ProxyConfig::default()
    });
    for preset in &PRESETS {
        let config = DohConfig {
            endpoint: preset.url.to_owned(),
            ..doh("")
        };
        let took = probe(&config).unwrap_or_else(|error| panic!("{}: {error}", preset.name));
        apply_doh(config);
        let addresses = resolve("api.binance.com", 443, WAIT).unwrap();
        let url = "https://api.binance.com/api/v3/ping";
        let status = crate::service::net::agent::for_url(url, |config| config)
            .get(url)
            .call()
            .unwrap_or_else(|error| panic!("{}: {error}", preset.name))
            .status();
        println!("{}: probe {took:?}, {addresses:?}, {status}", preset.name);
        assert_eq!(status.as_u16(), 200);
        assert_eq!(
            resolve("no-such-name.degenview.invalid", 443, WAIT)
                .unwrap_err()
                .to_string(),
            DnsError::NotFound.to_string()
        );
    }
    apply_doh(DohConfig::default());
}
