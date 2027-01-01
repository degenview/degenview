//! This Mac's own deletion of the data in iCloud, and the doubt an upload that found no zone raises.

/// A requested deletion of all data in iCloud: asked for, then confirmed or refused.
#[derive(Debug, Default)]
enum Deletion {
    #[default]
    Idle,
    Requested,
    /// It did not happen, and why.
    Failed(String),
    Confirmed {
        /// What an error had said of it before iCloud reported the data gone after all.
        failed_before: Option<String>,
    },
}

/// What a fetch that ended says about an upload that found no zone.
#[derive(Debug, PartialEq, Eq)]
pub enum ZoneCheck {
    /// No upload missed the zone.
    NotNeeded,
    /// It was asked for after the refusal: whatever iCloud had to say has been heard.
    Due,
    /// It was asked for before the refusal and proves nothing.
    TooEarly,
}

#[derive(Debug, Default)]
pub struct CloudZone {
    deletion: Deletion,
    /// An upload found no zone: judged when the first fetch asked from then on has ended.
    check_from: Option<u64>,
}

impl CloudZone {
    pub fn request_deletion(&mut self) {
        self.deletion = Deletion::Requested;
    }

    /// Something went wrong. A deletion still waiting for its answer did not happen.
    pub fn deletion_failed(&mut self, why: String) {
        if self.deleting() {
            self.deletion = Deletion::Failed(why);
        }
    }

    /// iCloud says the data is gone. That answers a deletion this Mac asked for; without one
    /// nothing is confirmed, because a confirmed deletion takes this Mac off its account.
    pub fn deletion_confirmed(&mut self) {
        let failed_before = match std::mem::take(&mut self.deletion) {
            Deletion::Idle => return,
            Deletion::Requested => None,
            Deletion::Failed(why) => Some(why),
            Deletion::Confirmed { failed_before } => failed_before,
        };
        self.deletion = Deletion::Confirmed { failed_before };
    }

    pub fn forget_deletion(&mut self) {
        self.deletion = Deletion::Idle;
    }

    /// This Mac asked for the deletion, whatever came of it.
    pub fn deletion_asked(&self) -> bool {
        !matches!(self.deletion, Deletion::Idle)
    }

    /// Asked for, and iCloud has not answered yet.
    pub fn deleting(&self) -> bool {
        matches!(self.deletion, Deletion::Requested)
    }

    pub fn deleted(&self) -> bool {
        matches!(self.deletion, Deletion::Confirmed { .. })
    }

    /// Why the last requested deletion failed.
    pub fn deletion_error(&self) -> Option<&str> {
        match &self.deletion {
            Deletion::Failed(why) => Some(why),
            Deletion::Confirmed { failed_before } => failed_before.as_deref(),
            Deletion::Idle | Deletion::Requested => None,
        }
    }

    /// An upload found no zone; `next_fetch` is the first fetch that can tell why.
    pub fn check_after(&mut self, next_fetch: u64) {
        self.check_from.get_or_insert(next_fetch);
    }

    /// There is nothing left to find out: the zone is there, or known to be gone, or nothing asked
    /// before now counts.
    pub fn forget_check(&mut self) {
        self.check_from = None;
    }

    /// Fetch `id` ended. A check that is due is over with this answer.
    pub fn fetch_ended(&mut self, id: u64) -> ZoneCheck {
        match self.check_from {
            None => ZoneCheck::NotNeeded,
            Some(from) if id >= from => {
                self.check_from = None;
                ZoneCheck::Due
            }
            Some(_) => ZoneCheck::TooEarly,
        }
    }
}
