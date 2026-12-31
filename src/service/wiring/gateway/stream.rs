//! The socket `ibapi` speaks to the program over. Its own waits for the program by the socket's
//! time-out, which on Windows loses data and overwrites memory (`service::net::timed`).

use crate::service::net::proxy;
use crate::service::net::timed::TimedStream;
use ibapi::client::blocking::BlockingStream;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How long the program may take to accept a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

/// One handle to the connection: the client reads by one, writes by another and ends the
/// connection by a third. They share one socket; [`TimedStream::read_within`] says why.
pub(super) struct ProgramStream(Arc<Shared>);

struct Shared {
    stream: TimedStream,
    /// How long a read waits, in nanoseconds; the client sets it for every handle at once.
    read_wait: AtomicU64,
}

impl ProgramStream {
    /// Connects to `address` (`host:port`), directly: the program runs on this computer or near it.
    pub fn open(address: &str) -> io::Result<Self> {
        let (host, port) = address
            .rsplit_once(':')
            .and_then(|(host, port)| Some((host, port.parse().ok()?)))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a host and a port"))?;
        let stream = proxy::dial_directly(host, port, CONNECT_TIMEOUT)?;
        // As the client sets it on a socket it opens itself.
        stream.set_nodelay(true)?;
        Ok(Self(Arc::new(Shared {
            stream,
            read_wait: AtomicU64::new(u64::MAX),
        })))
    }
}

impl Read for ProgramStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let wait = Duration::from_nanos(self.0.read_wait.load(Ordering::Relaxed));
        self.0.stream.read_within(buffer, wait)
    }
}

impl Write for ProgramStream {
    /// Waits for as long as the connection lasts. A request given up halfway would leave the program
    /// reading the next one as its rest.
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.stream.write_within(buffer, Duration::MAX)
    }

    /// Nothing is held back: what is written is the system's at once.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl BlockingStream for ProgramStream {
    fn try_clone(&self) -> io::Result<Self> {
        Ok(Self(Arc::clone(&self.0)))
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        let wait = timeout.map_or(u64::MAX, |timeout| {
            u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX)
        });
        self.0.read_wait.store(wait, Ordering::Relaxed);
        Ok(())
    }

    fn shutdown(&self) -> io::Result<()> {
        self.0.stream.shutdown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;

    /// The app's end of a connection on loopback, and the program's.
    fn connected() -> (ProgramStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let near = ProgramStream::open(&listener.local_addr().unwrap().to_string()).unwrap();
        (near, listener.accept().unwrap().0)
    }

    /// What `ibapi` asks of a stream: a read that waits its time is idle, on every handle.
    #[test]
    fn a_time_out_holds_for_every_handle_and_loses_nothing() {
        let (near, mut program) = connected();
        let mut reader = near.try_clone().unwrap();
        near.set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let mut buffer = [0; 16];
        let started = Instant::now();
        let error = reader.read(&mut buffer).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(started.elapsed() >= Duration::from_millis(50));

        near.set_read_timeout(None).unwrap();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            program.write_all(b"tick").unwrap();
            program
        });
        assert_eq!(reader.read(&mut buffer).unwrap(), 4);
        assert_eq!(&buffer[..4], b"tick");
        drop(sender.join().unwrap());
    }

    /// The program stops reading for longer than a read would wait, then reads on: the request
    /// arrives whole.
    #[test]
    fn a_write_does_not_give_up_when_a_read_would() {
        // Windows takes a single write of any size, so many are needed to fill its buffers.
        const BLOCK: usize = 1 << 20;
        const BLOCKS: usize = 64;
        let (near, mut program) = connected();
        near.set_read_timeout(Some(Duration::from_millis(1)))
            .unwrap();
        let mut writer = near.try_clone().unwrap();
        let writing = std::thread::spawn(move || {
            let block = vec![7; BLOCK];
            (0..BLOCKS).try_for_each(|_| writer.write_all(&block))
        });
        std::thread::sleep(Duration::from_millis(600));
        assert!(!writing.is_finished(), "nothing had to wait");
        let mut received = vec![0; BLOCK * BLOCKS];
        program.read_exact(&mut received).unwrap();
        assert!(received.iter().all(|byte| *byte == 7));
        writing.join().unwrap().unwrap();
    }

    /// With a copy of the socket for each handle, Windows fails some of these, and the client's
    /// thread reads on for as long as the program sends. It takes many connections to show.
    #[test]
    fn every_handle_can_end_its_connection() {
        for connection in 0..200 {
            let (reader, mut program) = connected();
            let writer = reader.try_clone().unwrap();
            let closer = reader.try_clone().unwrap();
            if let Err(error) = closer.shutdown() {
                panic!("connection {connection}: {error}");
            }
            assert_eq!(program.read(&mut [0; 16]).unwrap(), 0, "still open");
            drop(writer);
        }
    }

    #[test]
    fn an_address_without_a_port_is_refused() {
        for address in ["127.0.0.1", "tws:", "tws:port"] {
            let error = ProgramStream::open(address).err().unwrap();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{address}");
        }
    }
}
