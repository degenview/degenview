//! What went wrong and whether the user should hear of it.

use crate::sync::engine::outbox::is_transient;
use crate::sync::transport::ErrorKind;

/// Uploads that failed in a row with no recognised cause, or fetches that failed in a row with any,
/// after which the page says so.
const UNEXPLAINED_FAILURES: u32 = 3;

#[derive(Debug)]
struct Failure {
    kind: ErrorKind,
    message: String,
    /// What this Mac could not do, when its own database refused it. Only that same operation
    /// working again takes the message back.
    operation: Option<&'static str>,
}

#[derive(Debug)]
struct FetchFailure {
    kind: ErrorKind,
    message: String,
    /// How many fetches have failed in a row, this one included.
    in_a_row: u32,
}

/// The latest error of an upload or of the database, and apart from it that of the fetches: an
/// upload that succeeds says nothing about fetching.
#[derive(Debug, Default)]
pub struct Errors {
    latest: Option<Failure>,
    /// Uploads in a row that failed for no reason the engine recognises. A few are noise; a run of
    /// them is something the user should be told about.
    unexplained_uploads: u32,
    /// Why the latest fetch failed. A fetch that succeeds forgets it.
    fetch: Option<FetchFailure>,
}

impl Errors {
    /// A database write or read this session needed failed.
    pub fn store_failed(&mut self, what: &'static str, error: &impl std::fmt::Display) {
        self.latest = Some(Failure {
            kind: ErrorKind::Storage,
            message: format!("Could not {what}: {error}"),
            operation: Some(what),
        });
    }

    /// The operation that failed as `what` worked again. Only its own message goes: another
    /// operation's failure, or an unrelated upload error, is still true.
    pub fn store_works(&mut self, what: &'static str) {
        if self
            .latest
            .as_ref()
            .is_some_and(|failure| failure.operation == Some(what))
        {
            self.latest = None;
        }
    }

    /// Something to tell about, whatever was told before.
    pub fn tell(&mut self, kind: ErrorKind, message: String) {
        self.latest = Some(Failure {
            kind,
            message,
            operation: None,
        });
    }

    /// The engine's own error. Its "failed to send changes" follows the record's real reason; keep
    /// the reason.
    pub fn engine_failed(&mut self, kind: ErrorKind, message: String) {
        let has_reason = kind == ErrorKind::Unknown
            && self.unexplained_uploads > 0
            && self
                .latest
                .as_ref()
                .is_some_and(|failure| failure.kind == ErrorKind::Unknown);
        if !has_reason {
            self.tell(kind, message);
        }
    }

    pub fn upload_failed(&mut self, kind: ErrorKind, message: String) {
        self.tell(kind, message);
        self.unexplained_uploads = if kind == ErrorKind::Unknown {
            self.unexplained_uploads + 1
        } else {
            0
        };
    }

    /// An upload went through; a database problem noted elsewhere is still true.
    pub fn upload_landed(&mut self) {
        self.unexplained_uploads = 0;
        self.latest
            .take_if(|failure| failure.kind != ErrorKind::Storage);
    }

    pub fn network_is_back(&mut self) {
        self.latest
            .take_if(|failure| failure.kind == ErrorKind::Network);
    }

    pub fn fetch_failed(&mut self, kind: ErrorKind, message: String) {
        let before = self.fetch.as_ref().map_or(0, |failure| failure.in_a_row);
        self.fetch = Some(FetchFailure {
            kind,
            message,
            in_a_row: before.saturating_add(1),
        });
    }

    pub fn forget_fetch_failures(&mut self) {
        self.fetch = None;
    }

    /// The latest upload or fetch did not reach iCloud.
    pub fn lost_network(&self) -> bool {
        let latest = self.latest.as_ref().map(|failure| failure.kind);
        let fetch = self.fetch.as_ref().map(|failure| failure.kind);
        [latest, fetch].contains(&Some(ErrorKind::Network))
    }

    /// The error worth showing: one that cannot pass by itself, or one that has not passed after
    /// several tries. An upload's comes before a fetch's.
    pub fn failing(&self) -> Option<(ErrorKind, &str)> {
        let upload = self.latest.as_ref().filter(|failure| {
            !is_transient(failure.kind)
                || (failure.kind == ErrorKind::Unknown
                    && self.unexplained_uploads >= UNEXPLAINED_FAILURES)
        });
        if let Some(failure) = upload {
            return Some((failure.kind, &failure.message));
        }
        self.fetch
            .as_ref()
            .filter(|failure| {
                failure.kind != ErrorKind::Network
                    && (!is_transient(failure.kind) || failure.in_a_row >= UNEXPLAINED_FAILURES)
            })
            .map(|failure| (failure.kind, failure.message.as_str()))
    }

    /// What to write beside the status: the error worth showing, or else the latest.
    pub fn message(&self) -> Option<&str> {
        self.failing()
            .map(|(_, message)| message)
            .or_else(|| self.latest.as_ref().map(|failure| failure.message.as_str()))
    }
}
