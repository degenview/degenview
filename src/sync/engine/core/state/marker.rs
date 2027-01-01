//! This Mac's upload of the marker that names the data in iCloud.

/// Where this upload's numbers start, in place of an outbox entry's: not a row, never a real
/// number. Each attempt takes the next one, so a late answer for an earlier attempt (from an
/// engine being replaced) is not taken for the answer to this one.
const MARKER_SEQ: i64 = 1 << 52;
/// How long a marker upload that failed for a reason of its own waits.
const MARKER_RETRY_MS: i64 = 30_000;

#[derive(Debug)]
pub struct Marker {
    /// The id this Mac wants to put in iCloud, while it has not been accepted.
    candidate: Option<String>,
    /// The number the attempt in flight went out under.
    in_flight: Option<i64>,
    last_attempt: i64,
    retry_ms: i64,
}

impl Default for Marker {
    fn default() -> Self {
        Self {
            candidate: None,
            in_flight: None,
            last_attempt: MARKER_SEQ,
            retry_ms: 0,
        }
    }
}

impl Marker {
    /// Whether an answer for `seq` is about a marker upload and not an outbox entry.
    pub fn owns(seq: i64) -> bool {
        seq >= MARKER_SEQ
    }

    pub fn may_upload(&self, now: i64) -> bool {
        self.in_flight.is_none() && now >= self.retry_ms
    }

    /// The id to upload: the same one at every attempt.
    pub fn candidate(&mut self, make: impl FnOnce() -> String) -> &str {
        self.candidate.get_or_insert_with(make)
    }

    /// An attempt goes out, under the number returned.
    pub fn stage(&mut self) -> i64 {
        self.last_attempt += 1;
        self.in_flight = Some(self.last_attempt);
        self.last_attempt
    }

    /// iCloud answered attempt `seq`. False when that is not the one waited for.
    pub fn answered(&mut self, seq: i64) -> bool {
        self.in_flight.take_if(|waited| *waited == seq).is_some()
    }

    /// iCloud took the candidate. `None` when another marker was found while it was on its way.
    pub fn accepted(&mut self) -> Option<String> {
        self.candidate.take()
    }

    /// There is a marker already, or whatever is uploaded next is new data.
    pub fn drop_candidate(&mut self) {
        self.candidate = None;
    }

    /// Waits for no answer any longer.
    pub fn forget(&mut self) {
        self.in_flight = None;
    }

    pub fn retry_later(&mut self, now: i64) {
        self.retry_ms = now + MARKER_RETRY_MS;
    }
}
