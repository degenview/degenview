//! Storage whose clones share it until one of them is written to.

use std::hash::Hash;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use super::fast_hash::FastMap;

/// Storage that can be [`Shared`].
pub trait Storage: Clone {
    /// A copy for the holder that is about to write to it.
    fn copy_to_write(&self) -> Self {
        self.clone()
    }
}

impl<T: Clone> Storage for Vec<T> {
    /// With room to grow by a little. A plain clone has none, so a list that takes one element a bar
    /// would be moved to twice its size on every bar, and each bar's snapshot would keep that much.
    fn copy_to_write(&self) -> Self {
        // Three times as fast as extending an empty list that has the room.
        let mut copy = self.clone();
        copy.reserve_exact(self.len() / 16 + 4);
        copy
    }
}

impl<K: Clone + Eq + Hash, V: Clone> Storage for FastMap<K, V> {}

/// What a collection holds. A clone costs nothing: the storage is copied the first time a holder
/// writes to it while another still has it, so a past value a script never changes is never copied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    /// Whether neither was written to since one was cloned from the other.
    pub fn is_shared_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Whether a write copies the storage first, as another holder has it too.
    pub fn is_shared(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self(Arc::new(value))
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Storage> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        if self.is_shared() {
            self.0 = Arc::new(self.0.copy_to_write());
        }
        // Only a holder can make another, and the last one is borrowed here.
        Arc::get_mut(&mut self.0).expect("one holder")
    }
}

#[cfg(test)]
mod tests {
    use super::Shared;

    #[test]
    fn a_write_is_seen_by_the_holder_that_wrote_alone() {
        let mut live = Shared::from(vec![1, 2]);
        let kept = live.clone();
        assert!(live.is_shared_with(&kept) && live.is_shared());
        live.push(3);
        assert!(!live.is_shared_with(&kept) && !live.is_shared());
        assert_eq!(
            (live.as_slice(), kept.as_slice()),
            (&[1, 2, 3][..], &[1, 2][..])
        );
        // Nobody else has it any more: it is written in place.
        let place = live.as_ptr();
        live[0] = 9;
        assert_eq!(live.as_ptr(), place);
    }

    #[test]
    fn a_list_that_grows_after_each_clone_is_copied_once_a_clone() {
        let mut live = Shared::from(Vec::new());
        let mut kept = Vec::new();
        for value in 0..1_000 {
            live.push(value);
            kept.push(live.clone());
        }
        let held: usize = kept.iter().map(|list| list.len()).sum();
        let room: usize = kept.iter().map(|list| list.capacity()).sum();
        assert!(room < held + held / 8, "room for {room}, {held} held");
    }
}
