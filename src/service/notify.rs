//! How a background job tells the frame loop that it has something to draw.
//!
//! The service layer draws nothing and knows no windowing toolkit: a job that ends, or a socket
//! that receives, calls the [`Notify`] it was given, which the host made to ask egui for a frame.

use std::sync::Arc;

/// A call that wakes the frame loop, from any thread. Cheap to clone.
#[derive(Clone)]
pub struct Notify(Arc<dyn Fn() + Send + Sync>);

impl Notify {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(wake))
    }

    pub fn notify(&self) {
        (self.0)();
    }
}

#[cfg(test)]
pub(crate) mod counting {
    use super::Notify;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A [`Notify`] and the number of times it has been called.
    pub(crate) fn counter() -> (Notify, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let notify = Notify::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        (notify, calls)
    }
}
