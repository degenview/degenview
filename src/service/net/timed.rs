//! A TCP connection whose reads and writes give up after a while, for the threads that own a
//! socket and still have to look up now and then.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

/// The most one poll waits; a longer wait tries the socket and polls again. Windows leaves a poll
/// waiting when another thread ends the connection ([`TimedStream::shutdown`]).
const LONGEST_POLL: Duration = Duration::from_millis(250);
/// The rest after a poll that reported a socket ready which was not.
const FALSE_ALARM_PAUSE: Duration = Duration::from_millis(1);

/// A connected socket that waits at most so long for a read or a write, then answers
/// [`io::ErrorKind::WouldBlock`]: the kind after which `tungstenite` and `rustls` carry on where
/// they were. Nothing is lost, so the caller may simply read again.
///
/// The wait is not the socket's own time-out (`TcpStream::set_read_timeout`), after which Windows
/// calls a connection indeterminate and wants it closed ([Microsoft]). Seen on Windows 10: when
/// bytes arrive just as a receive runs out of time, they can be taken off the connection although
/// the receive fails (with `WSA_IO_PENDING`, error 997), and its outcome is written to the caller's
/// stack after the call has returned. That leaves a hole in the stream and a corrupted stack. So
/// the socket never blocks, and the waiting is done by polling it.
///
/// [Microsoft]: https://learn.microsoft.com/windows/win32/winsock/sol-socket-socket-options
#[derive(Debug)]
pub struct TimedStream {
    stream: TcpStream,
    read_wait: Duration,
    write_wait: Duration,
}

impl TimedStream {
    /// `stream`, waiting at most `wait` for each read and each write.
    pub fn new(stream: TcpStream, wait: Duration) -> io::Result<Self> {
        let wait = some_time(wait)?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            read_wait: wait,
            write_wait: wait,
        })
    }

    pub fn set_read_wait(&mut self, wait: Duration) -> io::Result<()> {
        self.read_wait = some_time(wait)?;
        Ok(())
    }

    pub fn set_write_wait(&mut self, wait: Duration) -> io::Result<()> {
        self.write_wait = some_time(wait)?;
        Ok(())
    }

    /// Sends what is written at once, however little it is, instead of gathering it.
    pub fn set_nodelay(&self, nodelay: bool) -> io::Result<()> {
        self.stream.set_nodelay(nodelay)
    }

    /// Reads, waiting at most `wait`. For a connection that threads share, one reading while
    /// another writes; they are to share the stream itself, not copies of its socket. Windows can
    /// take a copy made right after `TcpStream::connect_timeout` for one that is not connected, for
    /// good: it reads and writes, but [`shutdown`](Self::shutdown) fails (`WSAENOTCONN`).
    pub fn read_within(&self, buffer: &mut [u8], wait: Duration) -> io::Result<usize> {
        self.when_ready(PollFlags::IN, some_time(wait)?, |mut stream| {
            stream.read(buffer)
        })
    }

    /// Writes, waiting at most `wait`; see [`read_within`](Self::read_within).
    pub fn write_within(&self, buffer: &[u8], wait: Duration) -> io::Result<usize> {
        self.when_ready(PollFlags::OUT, some_time(wait)?, |mut stream| {
            stream.write(buffer)
        })
    }

    /// Ends the connection for every thread that shares it: a read or a write that is waiting
    /// returns within [`LONGEST_POLL`].
    pub fn shutdown(&self) -> io::Result<()> {
        self.stream.shutdown(Shutdown::Both)
    }

    /// The socket itself, which never blocks, for a caller with an event loop of its own.
    pub fn into_nonblocking(self) -> TcpStream {
        self.stream
    }

    /// The socket itself, which blocks for as long as it takes, for a caller that does its own
    /// waiting.
    pub fn into_blocking(self) -> io::Result<TcpStream> {
        self.stream.set_nonblocking(false)?;
        Ok(self.stream)
    }

    /// The outcome of `attempt`, made again whenever the socket reports `readiness` until it no
    /// longer would block or `wait` is over.
    fn when_ready<T>(
        &self,
        readiness: PollFlags,
        wait: Duration,
        mut attempt: impl FnMut(&TcpStream) -> io::Result<T>,
    ) -> io::Result<T> {
        let started = Instant::now();
        let mut reported_ready = false;
        loop {
            match attempt(&self.stream) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                outcome => return outcome,
            }
            let left = wait.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if reported_ready {
                // Reported for something `attempt` cannot use, such as urgent data or the far end
                // having stopped sending while we wait to write. It is reported again at once.
                std::thread::sleep(left.min(FALSE_ALARM_PAUSE));
            }
            let most = Timespec::try_from(left.min(LONGEST_POLL)).map_err(io::Error::other)?;
            reported_ready = match poll(&mut [PollFd::new(&self.stream, readiness)], Some(&most)) {
                Ok(ready) => ready > 0,
                Err(Errno::INTR) => false,
                Err(error) => return Err(error.into()),
            };
        }
    }
}

/// Refuses no time at all, as a socket does: a caller that reads in a loop would never rest.
fn some_time(wait: Duration) -> io::Result<Duration> {
    if wait.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a wait of no time",
        ));
    }
    Ok(wait)
}

impl Read for TimedStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.read_within(buffer, self.read_wait)
    }
}

impl Write for TimedStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.write_within(buffer, self.write_wait)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Both ends of a connection on loopback, the first waiting at most `wait`.
    fn timed_pair(wait: Duration) -> (TimedStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let far = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        far.set_nodelay(true).unwrap();
        let near = TimedStream::new(listener.accept().unwrap().0, wait).unwrap();
        (near, far)
    }

    /// Sends four bytes a moment from now, and hands the far end back so it stays open.
    fn send_soon(mut far: TcpStream) -> std::thread::JoinHandle<TcpStream> {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            far.write_all(b"tick").unwrap();
            far
        })
    }

    #[test]
    fn a_read_that_runs_out_of_time_leaves_the_stream_whole() {
        let (mut near, mut far) = timed_pair(Duration::from_millis(50));
        let mut buffer = [0_u8; 16];
        let started = Instant::now();
        let error = near.read(&mut buffer).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(started.elapsed() >= Duration::from_millis(50));

        near.set_read_wait(Duration::from_secs(5)).unwrap();
        far.write_all(b"tick").unwrap();
        assert_eq!(near.read(&mut buffer).unwrap(), 4);
        assert_eq!(&buffer[..4], b"tick");
        drop(far);
        assert_eq!(near.read(&mut buffer).unwrap(), 0, "the end of the stream");
    }

    #[test]
    fn a_read_returns_as_soon_as_something_arrives() {
        let (mut near, far) = timed_pair(Duration::from_secs(30));
        let sender = send_soon(far);
        let started = Instant::now();
        assert_eq!(near.read(&mut [0; 16]).unwrap(), 4);
        assert!(started.elapsed() < Duration::from_secs(10));
        drop(sender.join().unwrap());
    }

    /// A feed that looks up often still gives a slow network time to take what it sends.
    #[test]
    fn a_write_nobody_reads_runs_out_of_its_own_time() {
        let (mut near, _far) = timed_pair(Duration::from_millis(200));
        near.set_read_wait(Duration::from_millis(1)).unwrap();
        let block = vec![0_u8; 1 << 20];
        let (error, waited) = (0..1000)
            .find_map(|_| {
                let started = Instant::now();
                let error = near.write(&block).err()?;
                Some((error, started.elapsed()))
            })
            .expect("the buffers between the two fill up");
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(waited >= Duration::from_millis(200), "{waited:?}");
    }

    #[test]
    fn a_wait_may_be_very_long_but_not_zero() {
        let (mut near, far) = timed_pair(Duration::from_secs(5));
        for refused in [
            near.set_read_wait(Duration::ZERO),
            near.set_write_wait(Duration::ZERO),
            near.read_within(&mut [0; 16], Duration::ZERO).map(drop),
            near.write_within(&[0; 16], Duration::ZERO).map(drop),
        ] {
            assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        }

        near.set_read_wait(Duration::MAX).unwrap();
        let sender = send_soon(far);
        assert_eq!(near.read(&mut [0; 16]).unwrap(), 4);
        drop(sender.join().unwrap());
    }

    /// The far end has stopped sending, which some systems report to a poll for writing over and
    /// over although nothing can be written.
    #[test]
    fn waiting_for_a_socket_wrongly_reported_ready_does_not_spin() {
        const WAIT: Duration = Duration::from_millis(200);
        let (near, far) = timed_pair(WAIT);
        far.shutdown(std::net::Shutdown::Write).unwrap();
        let attempts = std::cell::Cell::new(0);
        let error = near
            .when_ready(PollFlags::OUT, WAIT, |_| -> io::Result<()> {
                attempts.set(attempts.get() + 1);
                Err(io::ErrorKind::WouldBlock.into())
            })
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(attempts.get() <= 1000, "{} attempts", attempts.get());
    }

    /// Runs `wait` on a thread, ends the connection from this one, and says how long `wait` went on
    /// after that.
    fn ended_after<T: Send>(
        near: &TimedStream,
        wait: impl FnOnce(&TimedStream) -> T + Send,
    ) -> (T, Duration) {
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| (wait(near), Instant::now()));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!waiting.is_finished(), "it did not wait");
            let ended = Instant::now();
            near.shutdown().unwrap();
            let (outcome, returned) = waiting.join().unwrap();
            (outcome, returned.duration_since(ended))
        })
    }

    #[test]
    fn ending_the_connection_ends_a_read_that_waits() {
        let (near, _far) = timed_pair(Duration::from_millis(1));
        let (outcome, took) =
            ended_after(&near, |near| near.read_within(&mut [0; 16], Duration::MAX));
        assert!(!matches!(outcome, Ok(1..)), "{outcome:?}");
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn ending_the_connection_ends_a_write_that_waits() {
        let (near, _far) = timed_pair(Duration::from_millis(1));
        let (outcome, took) = ended_after(&near, |near| {
            let block = vec![0_u8; 1 << 20];
            (0..1000).find_map(|_| near.write_within(&block, Duration::MAX).err())
        });
        assert!(outcome.is_some(), "it went on writing");
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn the_socket_is_handed_on_the_way_the_next_owner_waits() {
        let (near, _far) = timed_pair(Duration::from_secs(30));
        let started = Instant::now();
        let error = near.into_nonblocking().read(&mut [0; 16]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(started.elapsed() < Duration::from_secs(10));

        let (near, far) = timed_pair(Duration::from_millis(1));
        let mut near = near.into_blocking().unwrap();
        let sender = send_soon(far);
        assert_eq!(near.read(&mut [0; 16]).unwrap(), 4);
        drop(sender.join().unwrap());
    }

    /// Many connections whose far end sends on the clock tick on which the near end's read runs
    /// out of time. With the socket's own time-out, Windows loses some of what is sent and crashes
    /// the process.
    #[test]
    #[ignore = "a race: twelve seconds with four hundred threads"]
    fn nothing_is_lost_when_data_arrives_as_a_read_runs_out_of_time() {
        const WAIT: Duration = Duration::from_millis(5);
        let until = Instant::now() + Duration::from_secs(12);
        let readers: Vec<_> = (0..200_u32)
            .map(|seed| {
                let (mut near, mut far) = timed_pair(WAIT);
                std::thread::spawn(move || {
                    let sender = std::thread::spawn(move || {
                        // The same kind of wait as the reader's, so both wake together.
                        let (mut clock, _quiet) = timed_pair(WAIT);
                        let mut next = 0_u64;
                        while Instant::now() < until {
                            let _ = clock.read(&mut [0]);
                            for _ in 0..(next as u32 ^ seed).wrapping_mul(0x9E37_79B9) % 400 {
                                std::hint::spin_loop();
                            }
                            far.write_all(&next.to_le_bytes()).unwrap();
                            next += 1;
                        }
                        next
                    });
                    let mut received = Vec::new();
                    let mut buffer = [0_u8; 4096];
                    loop {
                        match near.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(length) => received.extend_from_slice(&buffer[..length]),
                            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                            Err(error) => panic!("{error}"),
                        }
                    }
                    let sent = sender.join().unwrap();
                    let expected: Vec<u8> = (0..sent).flat_map(u64::to_le_bytes).collect();
                    assert!(
                        received == expected,
                        "{sent} messages sent, not all received"
                    );
                })
            })
            .collect();
        let lost = readers
            .into_iter()
            .map(std::thread::JoinHandle::join)
            .filter(Result::is_err)
            .count();
        assert_eq!(lost, 0, "connections that lost data or failed");
    }
}
