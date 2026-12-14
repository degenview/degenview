use super::{Error, files};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, Tag, aead::AeadInPlace};
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::path::Path;
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"DGVBACK\0";
const VERSION: u8 = 1;
const HEADER: usize = 37;
const TAG: usize = 16;
const ITERATIONS: u32 = 600_000;
pub(crate) const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_BODY_BYTES: usize = MAX_FILE_BYTES - HEADER - TAG;
pub(crate) type Passphrase = Zeroizing<String>;

pub(crate) fn read<T: DeserializeOwned>(path: &Path, passphrase: &Passphrase) -> Result<T, Error> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(Error::Format);
    }
    if metadata.len() > MAX_FILE_BYTES as u64 {
        return Err(Error::TooLarge);
    }
    open(std::fs::File::open(path)?, passphrase)
}

fn open<T: DeserializeOwned>(mut input: impl Read, passphrase: &Passphrase) -> Result<T, Error> {
    let mut header = [0; HEADER];
    input.read_exact(&mut header).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            Error::Format
        } else {
            Error::Io(error)
        }
    })?;
    if &header[..8] != MAGIC {
        return Err(Error::Format);
    }
    if header[8] != VERSION {
        return Err(Error::Version);
    }
    let mut body = Zeroizing::new(Vec::new());
    input
        .take((MAX_BODY_BYTES + TAG + 1) as u64)
        .read_to_end(&mut body)?;
    if body.len() > MAX_BODY_BYTES + TAG {
        return Err(Error::TooLarge);
    }
    let length = body.len().checked_sub(TAG).ok_or(Error::Authentication)?;
    let (ciphertext, tag) = body.split_at_mut(length);
    key(&header, passphrase)
        .decrypt_in_place_detached(nonce(&header), &header, ciphertext, Tag::from_slice(tag))
        .map_err(|_| Error::Authentication)?;
    check_json(ciphertext)?;
    serde_json::from_slice(ciphertext).map_err(|_| Error::Content)
}

pub(crate) fn write<T: Serialize>(
    path: &Path,
    payload: &T,
    passphrase: &Passphrase,
) -> Result<(), Error> {
    let mut header = [0; HEADER];
    header[..8].copy_from_slice(MAGIC);
    header[8] = VERSION;
    getrandom::fill(&mut header[9..]).map_err(|_| Error::Random)?;
    let body = seal(&header, payload, passphrase)?;
    files::publish(path, |file| {
        file.write_all(&header)?;
        file.write_all(&body)
    })
}

fn seal<T: Serialize>(
    header: &[u8; HEADER],
    payload: &T,
    passphrase: &Passphrase,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut body = Bounded(Zeroizing::new(Vec::new()));
    serde_json::to_writer(&mut body, payload).map_err(|error| {
        if error.is_io() {
            Error::TooLarge
        } else {
            Error::Content
        }
    })?;
    check_json(&body.0)?;
    let tag = key(header, passphrase)
        .encrypt_in_place_detached(nonce(header), header, body.0.as_mut_slice())
        .map_err(|_| Error::Content)?;
    body.0.extend_from_slice(tag.as_slice());
    Ok(body.0)
}

fn key(header: &[u8; HEADER], passphrase: &Passphrase) -> Aes256Gcm {
    let mut bytes = Zeroizing::new([0; 32]);
    pbkdf2::pbkdf2_hmac::<pbkdf2::sha2::Sha256>(
        passphrase.as_bytes(),
        &header[9..25],
        ITERATIONS,
        bytes.as_mut(),
    );
    Aes256Gcm::new((&*bytes).into())
}

fn nonce(header: &[u8; HEADER]) -> &Nonce<aes_gcm::aead::consts::U12> {
    Nonce::from_slice(&header[25..])
}

struct Bounded(Zeroizing<Vec<u8>>);

impl Write for Bounded {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > MAX_BODY_BYTES - self.0.len() {
            return Err(io::Error::other("backup size limit"));
        }
        // Wipe the previous allocation before growing a buffer containing plaintext.
        if self.0.capacity() - self.0.len() < data.len() {
            let needed = self.0.len() + data.len();
            let capacity = needed
                .max(self.0.capacity().saturating_mul(2))
                .min(MAX_BODY_BYTES);
            let mut next = Zeroizing::new(Vec::with_capacity(capacity));
            next.extend_from_slice(&self.0);
            self.0 = next;
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A linear preflight before allocating typed collections. Serde checks the syntax afterwards.
fn check_json(body: &[u8]) -> Result<(), Error> {
    const MAX_STRING: usize = 4 * 1024 * 1024;
    const MAX_ITEMS: usize = 500_000;
    const MAX_DEPTH: usize = 64;

    let mut depth = 0usize;
    let mut items = 0usize;
    let mut quoted_at = None;
    let mut escaped = false;
    for (offset, &byte) in body.iter().enumerate() {
        if let Some(start) = quoted_at {
            if offset - start > MAX_STRING {
                return Err(Error::TooLarge);
            }
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted_at = None;
            }
            continue;
        }
        match byte {
            b'"' => quoted_at = Some(offset),
            b'{' | b'[' => {
                depth += 1;
                items += 1;
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' => items += 1,
            _ => {}
        }
        if depth > MAX_DEPTH || items > MAX_ITEMS {
            return Err(Error::TooLarge);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
