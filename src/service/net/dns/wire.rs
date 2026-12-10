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
/// aliases and the addresses it ends in, so every address of the kind asked for is the name's; no
/// address at all is an answer too (the name exists without that kind).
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
    let mut records = Records {
        addresses: Vec::new(),
        ttl: u32::MAX,
    };
    for _ in 0..count {
        read_record(packet, &mut at, kind, &mut records).ok_or(DnsError::Malformed)?;
    }
    Ok(records)
}

fn read_record(packet: &[u8], at: &mut usize, wanted: u16, records: &mut Records) -> Option<()> {
    read_name(packet, at)?;
    let fixed = packet.get(*at..*at + 10)?;
    let kind = number(fixed, 0)?;
    let class = number(fixed, 2)?;
    let ttl = u32::from_be_bytes(fixed[4..8].try_into().ok()?);
    let length = usize::from(number(fixed, 8)?);
    *at += 10;
    let data = packet.get(*at..*at + length)?;
    *at += length;
    if class != CLASS_IN || (kind != wanted && kind != CNAME) {
        return Some(());
    }
    records.ttl = records.ttl.min(ttl);
    match kind {
        A => records
            .addresses
            .push(IpAddr::from(<[u8; 4]>::try_from(data).ok()?)),
        AAAA => records
            .addresses
            .push(IpAddr::from(<[u8; 16]>::try_from(data).ok()?)),
        _ => {}
    }
    Some(())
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
