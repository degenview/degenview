//! The price alerts' sounds wait here for one player thread, which plays them one after another.
//!
//! Several alerts firing in one tick must not play over each other: on Windows a new `PlaySoundW`
//! call stops the one playing, and on every platform a pile of overlapping repeats is noise, not a
//! signal. A request identical to one still waiting (the same sound, the same count) is dropped,
//! so a burst of alerts that chose the same sound is heard once, not five times over.

use super::AlertSound;
use degenview_market_core::lock::lock;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

/// One sound to play, `count` times in a row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Request {
    pub sound: AlertSound,
    pub count: u8,
}

/// The line of requests and the thread that works through it.
pub(super) struct Queue {
    sender: Sender<Request>,
    /// What has been sent and not yet taken by the player, to recognise a repeat of it.
    waiting: Arc<Mutex<Vec<Request>>>,
}

impl Queue {
    /// Starts the player thread, which calls `play` for each request until it returns, one at a
    /// time. A thread that cannot be started leaves a queue that plays nothing.
    pub fn start(play: impl Fn(Request) + Send + 'static) -> Self {
        let (sender, receiver) = channel::<Request>();
        let waiting = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&waiting);
        let _ = std::thread::Builder::new()
            .name("alert-sound".into())
            .spawn(move || {
                for request in receiver {
                    {
                        let mut waiting = lock(&shared);
                        if let Some(at) = waiting.iter().position(|other| *other == request) {
                            waiting.remove(at);
                        }
                    }
                    play(request);
                }
            });
        Self { sender, waiting }
    }

    /// Queues `request` behind the others; returns false when an identical one is already
    /// waiting, or when nothing is there to play it.
    pub fn enqueue(&self, request: Request) -> bool {
        let mut waiting = lock(&self.waiting);
        if waiting.contains(&request) {
            return false;
        }
        waiting.push(request);
        if self.sender.send(request).is_err() {
            waiting.pop();
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn request(sound: AlertSound, count: u8) -> Request {
        Request { sound, count }
    }

    /// Requests are played one at a time in the order they came, and one that is the same as a
    /// request still waiting is dropped (while one that is playing does not count as waiting).
    #[test]
    fn sounds_play_one_at_a_time_in_order_and_a_waiting_repeat_is_dropped() {
        let (started, started_rx) = channel();
        let (release, release_rx) = channel::<()>();
        let played = Arc::new(Mutex::new(Vec::new()));
        let playing = Arc::new(AtomicUsize::new(0));
        let overlapped = Arc::new(AtomicBool::new(false));
        let queue = Queue::start({
            let (played, playing, overlapped) = (
                Arc::clone(&played),
                Arc::clone(&playing),
                Arc::clone(&overlapped),
            );
            move |request| {
                if playing.fetch_add(1, Ordering::SeqCst) != 0 {
                    overlapped.store(true, Ordering::SeqCst);
                }
                lock(&played).push(request);
                let _ = started.send(());
                // Held here, "playing", until the test lets it finish.
                let _ = release_rx.recv();
                playing.fetch_sub(1, Ordering::SeqCst);
            }
        });

        let bell = request(AlertSound::Bell, 2);
        let tick = request(AlertSound::Tick, 1);
        let chime = request(AlertSound::Chime, 3);
        assert!(queue.enqueue(bell));
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the first request starts");
        assert!(queue.enqueue(tick));
        assert!(!queue.enqueue(tick), "the same request, waiting: dropped");
        assert!(queue.enqueue(chime));
        assert!(queue.enqueue(bell), "the bell is playing, not waiting");

        for _ in 0..3 {
            release.send(()).unwrap();
            started_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("the next request starts after the last one ends");
        }
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while playing.load(Ordering::SeqCst) != 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*lock(&played), vec![bell, tick, chime, bell]);
        assert!(!overlapped.load(Ordering::SeqCst), "never two at once");
    }
}
