//! The boundary between the pure sync core and CloudKit. The core sends `TransportCommand`s and
//! reacts to `TransportEvent`s; nothing else about CloudKit is visible to it. The real transport
//! is the Swift `CKSyncEngine` bridge; tests use `MockCloud`.

#[cfg(test)]
pub mod mock;
pub mod native;

use super::record::{RecordName, SyncRecord};
use crate::store::sync::CloudVersion;
use std::sync::Arc;

/// What went wrong with a cloud operation, as the core needs to react to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Network,
    AccountUnavailable,
    Quota,
    RateLimited,
    ZoneNotFound,
    /// The record changed in the cloud since this Mac last saw it.
    ServerRecordChanged,
    /// The record this save was based on no longer exists in the cloud.
    UnknownItem,
    /// The saved fetch position is too old; start over from scratch.
    ChangeTokenExpired,
    TooLarge,
    /// Not saved only because another record of the same batch failed.
    BatchFailed,
    Permission,
    /// This Mac could not read or write its own sync data (a full disk, a damaged database). Never
    /// sent by the cloud: the core raises it when a database write fails.
    Storage,
    Unknown,
}

/// Whether a cloud error's message is CloudKit refusing a record type that has not been deployed
/// from the Development environment to Production, which a release build meets before the schema
/// is deployed. CloudKit reports it with no code of its own, so this boundary reads its words once
/// and the rest of the app asks here.
pub fn schema_not_deployed(message: &str) -> bool {
    message.contains("in production schema")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountStatus {
    Available { user_hash: String },
    NoAccount,
    Restricted,
    CouldNotDetermine,
    TemporarilyUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountChange {
    SignIn { user_hash: String },
    SignOut,
    Switch { user_hash: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneEvent {
    /// The user deleted DegenView's iCloud data (or the zone) elsewhere.
    Deleted,
    Purged,
    /// iCloud lost its encryption keys; every record must be uploaded again.
    EncryptedDataReset,
}

/// A record as the cloud returned it. The name and entity type are still strings because a newer
/// app may have written kinds this version has never heard of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRecord {
    pub name: String,
    pub schema_version: u32,
    pub revision: u64,
    pub origin_device: String,
    pub modified_ms: i64,
    /// When iCloud saved this version, by its own clock.
    pub server_modified_ms: Option<i64>,
    pub payload: Vec<u8>,
    /// CloudKit's encoded system fields (change tag), needed to save over this version.
    pub system_fields: Vec<u8>,
}

impl RawRecord {
    /// `Err` when the name is not one this version understands, or the payload is a damaged
    /// deflated one. A deflated payload is unpacked here, so nothing after this sees the difference.
    pub fn into_record(self) -> Result<(SyncRecord, Vec<u8>), Box<RawRecord>> {
        match (
            RecordName::parse(&self.name),
            super::record::from_wire(self.payload.clone()),
        ) {
            (Some(name), Some(payload)) => Ok((
                SyncRecord {
                    name,
                    schema_version: self.schema_version,
                    revision: self.revision,
                    origin_device: self.origin_device,
                    modified_ms: self.modified_ms,
                    server_modified_ms: self.server_modified_ms,
                    payload,
                },
                self.system_fields,
            )),
            _ => Err(Box::new(self)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagedOp {
    Save {
        record: SyncRecord,
        system_fields: Option<Vec<u8>>,
    },
    Delete,
}

/// One outbox entry handed to the engine. `outbox_seq` comes back in the result so only the
/// exact entry that was sent is cleared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedChange {
    pub outbox_seq: i64,
    pub name: RecordName,
    pub op: StagedOp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportCommand {
    Start {
        zone: String,
        engine_state: Option<Vec<u8>>,
    },
    AccountCheck,
    EnsureZone,
    /// Replaces any earlier staging of the same record. `account_hash` is the account this
    /// database is bound to; the bridge drops the stage if a different account is signed in.
    Stage {
        account_hash: String,
        changes: Vec<StagedChange>,
    },
    Send,
    /// Answered by `FetchComplete` or `FetchFailed` with the same id.
    Fetch {
        id: u64,
    },
    DeleteZone,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentSaved {
    pub outbox_seq: i64,
    pub name: String,
    pub system_fields: Vec<u8>,
    /// When iCloud saved it, by its own clock.
    pub server_modified_ms: Option<i64>,
}

impl SentSaved {
    pub fn version(&self) -> CloudVersion<'_> {
        CloudVersion {
            system_fields: &self.system_fields,
            server_modified_ms: self.server_modified_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentDeleted {
    pub outbox_seq: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendFailure {
    pub outbox_seq: i64,
    pub name: String,
    pub kind: ErrorKind,
    pub retry_after_s: Option<u64>,
    pub message: String,
    /// The cloud's current version, for `ServerRecordChanged`.
    pub server_record: Option<RawRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportEvent {
    Ready,
    Account(AccountStatus),
    AccountChange(AccountChange),
    Fetched {
        records: Vec<RawRecord>,
        /// Names of records deleted in the cloud.
        deletions: Vec<String>,
    },
    /// The engine's opaque checkpoint. Persisted only after the fetched changes it covers have
    /// been applied locally.
    State(Vec<u8>),
    Sent {
        saved: Vec<SentSaved>,
        deleted: Vec<SentDeleted>,
        failed: Vec<SendFailure>,
    },
    Zone(ZoneEvent),
    /// A fetch succeeded: everything iCloud holds newer than the checkpoint has been delivered.
    /// Never sent for a failed fetch, whose results may be partial: an `Error` follows instead.
    /// What a catch-up from scratch does not list by now is deleted here, and queued deletes go.
    FetchComplete {
        /// The `Fetch` command this answers.
        id: u64,
    },
    /// The zone this Mac asked to delete is gone (confirmation of `DeleteZone`).
    ZoneDeleted,
    Network {
        available: bool,
    },
    Error {
        kind: ErrorKind,
        message: String,
    },
    /// A fetch failed. Nothing it was meant to bring can be counted on, and no `FetchComplete`
    /// follows.
    FetchFailed {
        id: u64,
        kind: ErrorKind,
        message: String,
    },
    /// The engine could not carry out a send at all, so no per-record result will follow for what
    /// was staged. (A send that runs reports each record in `Sent`.)
    SendFailed {
        kind: ErrorKind,
        message: String,
    },
}

/// Implemented by the Swift bridge and by the test cloud. Must not block.
pub trait SyncTransport {
    fn send(&mut self, command: TransportCommand);
    /// When iCloud saved the version these system fields tag, by its own clock.
    fn server_modified(&self, system_fields: &[u8]) -> Option<i64>;
}

impl SyncTransport for Box<dyn SyncTransport + Send> {
    fn send(&mut self, command: TransportCommand) {
        (**self).send(command);
    }

    fn server_modified(&self, system_fields: &[u8]) -> Option<i64> {
        (**self).server_modified(system_fields)
    }
}

/// How the worker hears from the native bridge.
pub type EventSink = Arc<dyn Fn(TransportEvent) + Send + Sync>;

/// Creates the connection to iCloud. The real one wraps CloudKit; builds without it give none.
pub trait TransportFactory: Send + Sync {
    /// `Production` or `Development`, or why iCloud cannot work in this build as signed.
    fn environment(&self) -> Result<String, String>;
    fn create(&self, events: EventSink) -> Box<dyn SyncTransport + Send>;
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_production_schema_error_is_recognised() {
        assert!(super::schema_not_deployed(
            "Error saving record <CKRecordID: 0x1; recordName=watchlist.1> to server: Cannot create new type DegenViewSyncRecord in production schema"
        ));
        assert!(!super::schema_not_deployed(
            "The network connection was lost"
        ));
    }
}
