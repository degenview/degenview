//! Alpaca's news socket, open while somebody watches a list it can add to.

use crate::service::notify::Notify;
use crate::service::stream::{Lease, Stream};
use degenview_market::alpaca::{news_of_message, news_refused};
use degenview_market_core::lock::lock;
use degenview_market_core::news::Article;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Where the socket leaves what it hears.
#[derive(Clone, Default)]
pub struct Inbox {
    stories: Arc<Mutex<Vec<Article>>>,
    refused: Arc<AtomicBool>,
}

impl Inbox {
    /// The stories heard since the last call.
    pub fn take(&self) -> Vec<Article> {
        std::mem::take(&mut lock(&self.stories))
    }

    /// Whether Alpaca turned the login away: asking again with it is no use.
    pub fn is_refused(&self) -> bool {
        self.refused.load(Ordering::Acquire)
    }
}

/// Opens the socket, filling `inbox` until `lease` lapses or the stream is dropped.
pub fn open(lease: Lease, repaint: Notify, inbox: Inbox) -> Stream {
    let stream = Stream::new(lease, repaint);
    stream.spawn(move |worker| {
        // Reads the saved login, which can block: on the stream's own thread.
        let Some(session) = crate::service::wiring::venues().alpaca.news_stream() else {
            inbox.refused.store(true, Ordering::Release);
            return;
        };
        worker.run(&session, |text| {
            if news_refused(text) {
                inbox.refused.store(true, Ordering::Release);
                return false;
            }
            let heard = news_of_message(text);
            if !heard.is_empty() {
                lock(&inbox.stories).extend(heard);
                worker.wake();
            }
            true
        });
    });
    stream
}
