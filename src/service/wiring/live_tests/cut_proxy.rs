//! What the live tests of a broken connection need: a proxy that breaks it, and a process where
//! pointing the app at that proxy reaches no other test.

#![cfg(test)]

use crate::service::net::apply_proxy_for_test;
use crate::service::net::proxy::{ProxyConfig, ProxyMode};
use degenview_market_core::lock::lock;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Set in the process started for one test, to that test's name.
const ALONE: &str = "DEGENVIEW_TEST_ALONE";

/// How long one address of a target may take: the app waits 8 s for the whole tunnel.
const DIAL: Duration = Duration::from_secs(2);

/// Runs `body`, the test `name` of the module `module`, in a process that runs nothing else. The
/// proxy setting is the whole process's: changed beside other tests, they would all go through
/// the proxy.
pub(super) fn alone(module: &str, name: &str, body: impl FnOnce()) {
    if std::env::var(ALONE).is_ok_and(|running| running == name) {
        return body();
    }
    // The test harness names a test by its path inside the crate.
    let (_, module) = module.split_once("::").expect("a module of a crate");
    let output = Command::new(std::env::current_exe().expect("this test binary"))
        .args([&format!("{module}::{name}"), "--exact"])
        .args(["--ignored", "--nocapture"])
        .env(ALONE, name)
        .output()
        .expect("the test's own process");
    let said = String::from_utf8_lossy(&output.stdout);
    println!("{said}{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{name} failed in its own process");
    // A name that matches no test succeeds too.
    assert!(said.contains("1 passed"), "{name} did not run");
}

/// Points the app at a proxy that closes the newest open tunnel through it `every` so often. For
/// a test that runs [`alone`].
pub(super) fn connect_through_a_cutting_proxy(every: Duration) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let tunnels: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
    let open = Arc::clone(&tunnels);
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let open = Arc::clone(&open);
            std::thread::spawn(move || {
                // A tunnel that could not be opened is a connection closed: the feed dials again.
                let _ = tunnel(client, &open);
            });
        }
    });
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(every);
            if let Some(newest) = lock(&tunnels).pop() {
                let _ = newest.shutdown(Shutdown::Both);
            }
        }
    });
    apply_proxy_for_test(
        ProxyConfig {
            mode: ProxyMode::Manual,
            host: "127.0.0.1".to_owned(),
            port: Some(port),
            ..ProxyConfig::default()
        },
        None,
    );
}

/// Serves one `CONNECT` until either side closes; it is among `open` meanwhile.
fn tunnel(mut client: TcpStream, open: &Mutex<Vec<TcpStream>>) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        client.read_exact(&mut byte)?;
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let target = head
        .strip_prefix("CONNECT ")
        .and_then(|rest| rest.split(' ').next())
        .ok_or(std::io::ErrorKind::InvalidData)?;
    let server = target
        .to_socket_addrs()?
        .find_map(|address| TcpStream::connect_timeout(&address, DIAL).ok())
        .ok_or(std::io::ErrorKind::HostUnreachable)?;
    client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
    let address = client.peer_addr()?;
    lock(open).push(client.try_clone()?);
    let (from_client, to_server) = (client.try_clone()?, server.try_clone()?);
    let upstream = std::thread::spawn(move || pipe(from_client, to_server));
    pipe(server, client);
    let _ = upstream.join();
    lock(open).retain(|held| held.peer_addr().is_ok_and(|held| held != address));
    Ok(())
}

/// Copies until one side closes, then closes both.
fn pipe(mut from: TcpStream, mut to: TcpStream) {
    let _ = std::io::copy(&mut from, &mut to);
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}
