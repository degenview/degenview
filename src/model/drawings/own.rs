//! The ids of a chart's own drawings, the ones it does not share.
//!
//! An id names the drawing's record in iCloud, `layoutdrawing.<layout>.<chart>.<id>`, so it is
//! drawn at random, as shared drawings' and groups' ids are. A Mac that counted up from the
//! drawings it holds would give the next one the id another Mac gives its own, or that of one
//! deleted before, and the two would be one record.

use super::synced::FIRST_ID;

/// Above what builds that counted from 1 ever reached.
const START: u64 = 1 << 24;
/// Well below [`FIRST_ID`], where shared drawings begin: a chart takes a few ids in a row, and
/// an older build goes on counting from the highest it sees.
const END: u64 = FIRST_ID - (1 << 30);

/// The first of the ids the next own drawing, or the next few made at once, take.
pub fn new_id() -> u64 {
    let mut bytes = [0; 8];
    // Without a random source the clock still tells two drawings of one Mac apart.
    if getrandom::fill(&mut bytes).is_err() {
        bytes = crate::model::watchlist::new_id().to_le_bytes();
    }
    START + u64::from_le_bytes(bytes) % (END - START)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_ids_are_apart_and_stay_a_charts_own() {
        let ids: std::collections::HashSet<u64> = (0..1_000).map(|_| new_id()).collect();
        assert!(ids.len() > 990, "{} of 1000", ids.len());
        assert!(ids.iter().all(|id| (START..END).contains(id)));
    }
}
