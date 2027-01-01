//! What the core remembers, one type per concern. Each owns its fields and the ways they may
//! change, holds no store and no transport, and decides nothing outside itself: `SyncCore` reads
//! them, does the writes and sends the commands, and tells them what happened.

mod catch_up;
mod errors;
mod fetching;
mod incoming;
mod marker;
mod sending;
mod session;
mod zone;

pub use catch_up::CatchUp;
pub use errors::Errors;
pub use fetching::Fetching;
pub use incoming::Incoming;
pub use marker::Marker;
pub use sending::{InFlight, Sending};
pub use session::{Account, Session};
pub use zone::{CloudZone, ZoneCheck};
