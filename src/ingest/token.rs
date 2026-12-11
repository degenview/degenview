//! A source's token: shown once when made, kept only as its SHA-256.

use crate::model::encoding::{hex, sha256_hex};
use subtle::ConstantTimeEq;

const PREFIX: &str = "dvpush_";

/// A new token and what is kept of it.
pub fn generate() -> Result<(String, String), getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let token = format!("{PREFIX}{}", hex(&bytes));
    let verifier = verifier(&token);
    Ok((token, verifier))
}

pub fn verifier(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

/// Whether two verifiers are the same, in time that does not depend on where they differ.
pub fn matches(given: &str, kept: &str) -> bool {
    given.as_bytes().ct_eq(kept.as_bytes()).into()
}
