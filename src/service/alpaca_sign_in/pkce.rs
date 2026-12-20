//! The proof that the answer of Alpaca's sign-in reaches the app that asked for it.
//!
//! The app makes a random `verifier`, tells the auth service only its SHA-256 (the `challenge`),
//! and shows the verifier when it collects the token. The grant that comes back through the
//! browser is useless to anything that did not see the verifier. `state` ties the answer to this
//! very attempt. The alphabets and lengths are the auth service's (`degenview/auth`, README).

use sha2::{Digest, Sha256};

/// The unpadded base64url of `bytes`.
pub(super) fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk.iter().enumerate().fold(0u32, |group, (at, byte)| {
            group | u32::from(*byte) << (16 - 8 * at)
        });
        // A chunk of n bytes makes n + 1 characters.
        for at in 0..=chunk.len() {
            text.push(ALPHABET[(group >> (18 - 6 * at) & 63) as usize] as char);
        }
    }
    text
}

/// One sign-in attempt's secrets.
pub(super) struct Proof {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl Proof {
    /// Fresh from the operating system's randomness.
    pub fn new() -> Result<Self, getrandom::Error> {
        let mut verifier = [0u8; 32];
        let mut state = [0u8; 16];
        getrandom::fill(&mut verifier)?;
        getrandom::fill(&mut state)?;
        Ok(Self::from_bytes(&verifier, &state))
    }

    /// 32 random bytes make a 43-character verifier, the shortest RFC 7636 allows.
    pub fn from_bytes(verifier: &[u8; 32], state: &[u8; 16]) -> Self {
        let verifier = base64url(verifier);
        Self {
            challenge: base64url(&Sha256::digest(verifier.as_bytes())),
            verifier,
            state: base64url(state),
        }
    }
}
