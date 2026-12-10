//! The names in the system's hosts file. A DNS server knows nothing of them, so the system looks
//! them up. Read on the worker about to connect, again when the file changed.

use degenview_market_core::lock::lock;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// How often the file's date is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Cached {
    looked: Option<Instant>,
    modified: Option<SystemTime>,
    names: HashSet<String>,
}

static CACHED: LazyLock<Mutex<Cached>> = LazyLock::new(Mutex::default);

fn path() -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        PathBuf::from(root).join(r"System32\drivers\etc\hosts")
    } else {
        PathBuf::from("/etc/hosts")
    }
}

/// Whether the hosts file names `host`.
pub(super) fn lists(host: &str) -> bool {
    let mut cached = lock(&CACHED);
    if cached.looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
        cached.looked = Some(Instant::now());
        let path = path();
        let modified = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok();
        if modified != cached.modified {
            cached.modified = modified;
            cached.names = std::fs::read_to_string(&path)
                .map(|text| parse(&text))
                .unwrap_or_default();
        }
    }
    cached
        .names
        .contains(&host.trim_end_matches('.').to_ascii_lowercase())
}

/// Each line is an address followed by its names; `#` starts a comment.
pub(super) fn parse(text: &str) -> HashSet<String> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or_default())
        .flat_map(|line| line.split_whitespace().skip(1))
        .map(str::to_ascii_lowercase)
        .collect()
}
