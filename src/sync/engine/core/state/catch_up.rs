//! A catch-up from scratch in progress.

use std::collections::HashSet;

#[derive(Debug, Default)]
pub struct CatchUp {
    /// While catching up (an expired checkpoint, or a Mac that has been away for months): the
    /// names iCloud is known to hold, listed by a fetch or saved by this Mac. iCloud does not
    /// replay deletions to a device that old, so whatever it no longer lists was deleted while
    /// this Mac was away.
    listed: Option<HashSet<String>>,
    /// How many requests for a fetch from the start (see `Store::refetch_owed`) the running
    /// engine is fetching for; zero when it is not.
    serving: u64,
}

impl CatchUp {
    pub fn start_listing(&mut self) {
        self.listed = Some(HashSet::new());
    }

    /// iCloud holds this record.
    pub fn list(&mut self, name: &str) {
        if let Some(listed) = self.listed.as_mut() {
            listed.insert(name.to_string());
        }
    }

    /// There is nothing left to compare with.
    pub fn abandon(&mut self) {
        self.listed = None;
    }

    /// The listing is complete: the names, if there was one.
    pub fn take_listed(&mut self) -> Option<HashSet<String>> {
        self.listed.take()
    }

    /// The engine that starts now fetches for this many requests.
    pub fn serve(&mut self, owed: u64) {
        self.serving = owed;
    }

    /// How many requests the running engine fetches for, if any.
    pub fn serving(&self) -> Option<u64> {
        (self.serving > 0).then_some(self.serving)
    }

    /// Whether more is owed than the running engine fetches for.
    pub fn falls_short_of(&self, owed: u64) -> bool {
        owed > self.serving
    }

    /// What was owed is back.
    pub fn served(&mut self) {
        self.serving = 0;
    }
}
