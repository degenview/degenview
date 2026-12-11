//! The DNS messages RFC 8484 carries (RFC 1035): one question out, the addresses back. Pure.

use super::DnsError;
use std::net::IpAddr;

pub(super) const A: u16 = 1;
pub(super) const AAAA: u16 = 28;
const CNAME: u16 = 5;
const CLASS_IN: u16 = 1;
/// The longest a name may be (RFC 1035, 2.3.4).
const MAX_NAME: usize = 255;

/// The addresses of one answer, and for how many seconds they hold.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Records {
    pub addresses: Vec<IpAddr>,
    pub ttl: u32,
}

/// A recursive query for `name`. The ID is 0, as RFC 8484 asks: HTTPS already pairs the answer
/// with its question.
pub(super) fn query(name: &str, kind: u16) -> Result<Vec<u8>, DnsError> {
    let name = name.trim_end_matches('.');
    if name.len() > MAX_NAME - 2 {
        return Err(DnsError::InvalidName);
    }
    let mut packet = vec![0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        let length = u8::try_from(label.len())
            .ok()
            .filter(|length| (1..=63).contains(length) && label.is_ascii())
            .ok_or(DnsError::InvalidName)?;
        packet.push(length);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&kind.to_be_bytes());
    packet.extend_from_slice(&CLASS_IN.to_be_bytes());
    Ok(packet)
}

/// Reads the answer to `query(name, kind)`. A recursive server answers with the whole chain of
/// aliases and the addresses it ends in: the chain is followed from the name asked about, and only
/// the addresses of the name it ends at are taken. A record about any other name says nothing about
/// this one. No address at all is an answer too (the name exists without that kind).
pub(super) fn answer(packet: &[u8], name: &str, kind: u16) -> Result<Records, DnsError> {
    let header = packet.get(..12).ok_or(DnsError::Malformed)?;
    // A response, and not a truncated one.
    if header[2] & 0x80 == 0 || header[2] & 0x02 != 0 {
        return Err(DnsError::Malformed);
    }
    match header[3] & 0x0F {
        0 => {}
        3 => return Err(DnsError::NotFound),
        code => return Err(DnsError::Refused(code)),
    }
    if number(header, 4) != Some(1) {
        return Err(DnsError::Malformed);
    }
    let count = number(header, 6).ok_or(DnsError::Malformed)?;
    let mut at = 12;
    let question = read_name(packet, &mut at).ok_or(DnsError::Malformed)?;
    if !question.eq_ignore_ascii_case(name.trim_end_matches('.'))
        || number(packet, at) != Some(kind)
        || number(packet, at + 2) != Some(CLASS_IN)
    {
        return Err(DnsError::Malformed);
    }
    at += 4;
    let answers = (0..count)
        .map(|_| read_record(packet, &mut at))
        .collect::<Option<Vec<_>>>()
        .ok_or(DnsError::Malformed)?;
    addresses_of(packet, question, &answers, kind).ok_or(DnsError::Malformed)
}

/// One record of the answer section.
struct Record<'a> {
    owner: String,
    kind: u16,
    class: u16,
    ttl: u32,
    /// Where the data starts in the packet: a name in it may point back from there.
    start: usize,
    data: &'a [u8],
}

impl Record<'_> {
    fn is(&self, kind: u16, owner: &str) -> bool {
        self.class == CLASS_IN && self.kind == kind && self.owner.eq_ignore_ascii_case(owner)
    }
}

fn read_record<'a>(packet: &'a [u8], at: &mut usize) -> Option<Record<'a>> {
    let owner = read_name(packet, at)?;
    let fixed = packet.get(*at..*at + 10)?;
    let kind = number(fixed, 0)?;
    let class = number(fixed, 2)?;
    let ttl = u32::from_be_bytes(fixed[4..8].try_into().ok()?);
    let length = usize::from(number(fixed, 8)?);
    *at += 10;
    let start = *at;
    let data = packet.get(start..start + length)?;
    *at += length;
    Some(Record {
        owner,
        kind,
        class,
        // A TTL with the top bit set counts as none (RFC 2181, 8).
        ttl: if ttl > i32::MAX as u32 { 0 } else { ttl },
        start,
        data,
    })
}

/// The addresses of the kind `wanted` that `name`'s aliases end in, held for the shortest TTL on
/// the way. `None` for aliases that go round in a circle or cannot be read.
fn addresses_of(packet: &[u8], name: String, answers: &[Record], wanted: u16) -> Option<Records> {
    let mut owner = name;
    let mut ttl = u32::MAX;
    // A chain cannot be longer than the records it is made of.
    let mut left = answers.len();
    while let Some(alias) = answers.iter().find(|record| record.is(CNAME, &owner)) {
        left = left.checked_sub(1)?;
        ttl = ttl.min(alias.ttl);
        let mut at = alias.start;
        owner = read_name(packet, &mut at)?;
        if at != alias.start + alias.data.len() {
            return None;
        }
    }
    let mut addresses = Vec::new();
    for record in answers.iter().filter(|record| record.is(wanted, &owner)) {
        ttl = ttl.min(record.ttl);
        addresses.push(if wanted == A {
            IpAddr::from(<[u8; 4]>::try_from(record.data).ok()?)
        } else {
            IpAddr::from(<[u8; 16]>::try_from(record.data).ok()?)
        });
    }
    Some(Records { addresses, ttl })
}

fn number(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

/// The name at `at`, which is moved past it. A compression pointer may only lead further back than
/// the one before it, so the walk ends whatever the server sent.
fn read_name(packet: &[u8], at: &mut usize) -> Option<String> {
    let mut name = String::new();
    let mut cursor = *at;
    let mut limit = None;
    loop {
        let length = usize::from(*packet.get(cursor)?);
        if length & 0xC0 == 0xC0 {
            let target = (length & 0x3F) << 8 | usize::from(*packet.get(cursor + 1)?);
            if target >= limit.unwrap_or(cursor) {
                return None;
            }
            if limit.is_none() {
                *at = cursor + 2;
            }
            limit = Some(target);
            cursor = target;
            continue;
        }
        if length & 0xC0 != 0 {
            return None;
        }
        cursor += 1;
        if length == 0 {
            if limit.is_none() {
                *at = cursor;
            }
            return Some(name);
        }
        let label = std::str::from_utf8(packet.get(cursor..cursor + length)?).ok()?;
        if name.len() + length + 1 > MAX_NAME {
            return None;
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(label);
        cursor += length;
    }
}
