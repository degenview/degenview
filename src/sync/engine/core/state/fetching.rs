//! Which fetch is out, which answers still count, and what a finished one vouches for.

/// A fetch that has not reported back after this long is asked for again.
const FETCH_STUCK_MS: i64 = 60_000;

/// The fetch in flight.
#[derive(Debug)]
struct Running {
    /// When it was asked for, so one that never reports back cannot block every later fetch.
    asked_ms: i64,
    /// It is a background poll: the status does not flicker to "Syncing…" for it.
    quiet: bool,
}

/// The oldest fetch not yet answered. Neither it nor a later one can tell this Mac anything about
/// what was queued after it was asked for.
#[derive(Debug)]
struct Mark {
    fetch: u64,
    /// The queue position when it was asked for.
    queue: i64,
}

#[derive(Debug)]
pub struct Fetching {
    /// The id the next fetch is asked under, and the oldest one whose answer still counts.
    next: u64,
    first_counted: u64,
    running: Option<Running>,
    mark: Option<Mark>,
    /// `Mark::queue` of the last fetch that ran to the end, and of the last one whose changes are
    /// all applied. Deletes queued up to the latter may be sent.
    fetched_through: i64,
    applied_through: i64,
    /// A fetch ran to the end since the checkpoint was last dropped.
    completed: bool,
    /// A checkpoint was reached, or a fetch ran to the end, with nothing fetched left to apply,
    /// since this Mac last started from nothing. It only says what to show: not that everything in
    /// iCloud was read, so nothing may be deleted on its word.
    settled: bool,
}

impl Default for Fetching {
    fn default() -> Self {
        Self {
            next: 1,
            first_counted: 1,
            running: None,
            mark: None,
            fetched_through: 0,
            applied_through: 0,
            completed: false,
            settled: false,
        }
    }
}

impl Fetching {
    /// A fetch is wanted. When someone is waiting on it, one already running is no longer a quiet
    /// one.
    pub fn want(&mut self, quiet: bool) {
        if let Some(running) = self.running.as_mut() {
            running.quiet &= quiet;
        }
    }

    /// Whether another may be asked for: none is out, or the one that is has been lost.
    pub fn may_ask(&self, now: i64) -> bool {
        self.running
            .as_ref()
            .is_none_or(|running| now - running.asked_ms > FETCH_STUCK_MS)
    }

    /// Notes a fetch asked for now, with the queue at `queue`, and returns its id.
    pub fn ask(&mut self, quiet: bool, now: i64, queue: i64) -> u64 {
        let id = self.next;
        self.next += 1;
        // An earlier fetch that never answered keeps its older, safer mark.
        self.mark.get_or_insert(Mark { fetch: id, queue });
        self.running = Some(Running {
            asked_ms: now,
            quiet,
        });
        id
    }

    /// The id the next fetch will have.
    pub fn next_id(&self) -> u64 {
        self.next
    }

    /// Fetch `id` failed. False when its answer no longer counts.
    pub fn failed(&mut self, id: u64) -> bool {
        if id < self.first_counted {
            return false;
        }
        self.running = None;
        true
    }

    /// Fetch `id` ran to the end. False when its answer no longer counts: the end of a fetch asked
    /// of a replaced engine or for another account says nothing about what this one has listed.
    pub fn finished(&mut self, id: u64) -> bool {
        if id < self.first_counted {
            return false;
        }
        // Only this ends a fetch: results and state updates arrive while it is still running.
        self.running = None;
        self.completed = true;
        // A late answer to a fetch asked before the marked one vouches for nothing queued since.
        if let Some(mark) = self.mark.take_if(|mark| id >= mark.fetch) {
            self.fetched_through = mark.queue;
        }
        true
    }

    /// No answer to anything asked of the engine before now counts.
    pub fn forget(&mut self) {
        self.first_counted = self.next;
        self.running = None;
        self.mark = None;
        self.fetched_through = 0;
        self.applied_through = 0;
    }

    /// An engine starts, and has fetched nothing yet.
    pub fn engine_starts(&mut self) {
        self.completed = false;
    }

    /// The checkpoint is dropped: everything is fetched anew.
    pub fn start_over(&mut self) {
        self.completed = false;
        self.settled = false;
    }

    /// Everything fetched so far is applied. Caught up if a fetch finished, whether or not the
    /// engine had a new checkpoint to report.
    pub fn all_applied(&mut self) {
        if self.completed {
            self.settled = true;
        }
        self.applied_through = self.fetched_through;
    }

    /// The engine reported a position and everything up to it is applied.
    pub fn reached_checkpoint(&mut self) {
        self.settled = true;
    }

    pub fn completed(&self) -> bool {
        self.completed
    }

    pub fn settled(&self) -> bool {
        self.settled
    }

    /// Whether a fetch has been asked for that no answer has covered yet.
    pub fn unanswered(&self) -> bool {
        self.mark.is_some()
    }

    /// Whether a fetch the user would notice is running.
    pub fn visible(&self) -> bool {
        self.running.as_ref().is_some_and(|running| !running.quiet)
    }

    /// Whether a fetch asked for after queue entry `seq` has ended.
    pub fn has_fetched_since(&self, seq: i64) -> bool {
        seq <= self.fetched_through
    }

    /// Whether a fetch asked for after queue entry `seq` has ended and is applied.
    pub fn has_applied_since(&self, seq: i64) -> bool {
        seq <= self.applied_through
    }
}
