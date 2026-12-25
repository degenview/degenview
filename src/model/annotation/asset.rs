//! A picture as an Image drawing keeps it: stored once by the hash of its bytes, and sent as one
//! synced record. The stored shape and its validation live here. Creating a picture from a
//! user's file happens in `service::annotation::ingest`.

use super::image_content::is_asset_id;
use crate::model::encoding::{base64_decode, sha256_hex};
use image::{ImageFormat, ImageReader};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

/// A picture as it is stored and as it syncs.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StoredAsset {
    /// The hash of the picture's bytes, in lower-case hex.
    pub id: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    /// The bytes, base64.
    pub data: String,
}

/// The most a kept picture may be, in bytes. Base64 in a synced record makes it a third larger,
/// which must still fit the 900 kB a record may carry.
pub const MAX_STORED_BYTES: usize = 600_000;
/// The most side a stored picture may have: what ingest makes is far below it, and a record from
/// another Mac is held to it too.
const MAX_STORED_SIDE: u32 = 4_096;

/// The format a picture's first bytes say it is, if it is one this accepts.
pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else {
        None
    }
}

/// What a kept picture is, read from its bytes: its type and its size. `None` when the bytes are
/// not a PNG or a JPEG.
pub fn describe(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    let format = sniff(bytes)?;
    let (width, height) = ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .ok()?;
    let mime = match format {
        ImageFormat::Png => "image/png",
        _ => "image/jpeg",
    };
    Some((mime, width, height))
}

/// A stored picture's bytes, only when they are what it says: a PNG or a JPEG of the type and size
/// it declares, within the limits, and hashing to its own name. Anything else (damage, a record
/// from a stranger) gives `None`.
pub fn verified_bytes(asset: &StoredAsset) -> Option<Vec<u8>> {
    if !is_asset_id(&asset.id) {
        return None;
    }
    if asset.data.len() > MAX_STORED_BYTES.div_ceil(3) * 4 + 8 {
        return None;
    }
    let bytes = base64_decode(&asset.data)?;
    if bytes.is_empty() || bytes.len() > MAX_STORED_BYTES {
        return None;
    }
    if sha256_hex(&bytes) != asset.id {
        return None;
    }
    let (mime, width, height) = describe(&bytes)?;
    let sane = (1..=MAX_STORED_SIDE).contains(&width) && (1..=MAX_STORED_SIDE).contains(&height);
    (mime == asset.mime && width == asset.width && height == asset.height && sane).then_some(bytes)
}
