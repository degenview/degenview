//! The disk cache of backtest history: the closed candles a backtest downloaded, kept one file per
//! series so a later run over the same period reads the disk instead of the network.
//!
//! # Where
//!
//! [`HistoryCache::app`] picks the folder: the `DEGENVIEW_BACKTEST_CACHE_DIR` environment variable
//! when it is set and not empty (the history is large: it can be kept off the system drive);
//! otherwise `backtest` in the app's cache folder (`paths::cache_dir()`, which `DEGENVIEW_CACHE_DIR`
//! moves). Inside it a series lives at `<source>/<symbol>/<timeframe>.bin` (`5m.bin`, `4h.bin`,
//! `1mo.bin` for a month so a minute and a month never share a file on a case-insensitive disk).
//! The symbol is escaped so it is always one plain folder name.
//!
//! # What a file says
//!
//! A file records the **covered range** `[from_ms, to_ms)` it was filled over and every record
//! whose time lies in it, oldest first. A covered range with no records in some part of it is
//! knowledge too: before a market's listing there is nothing, and a later request there is
//! answered from the file. Only what can no longer change is stored: a candle that has not closed
//! is left out, and the covered range stops at it.
//!
//! # Rules
//!
//! Only venues that page without limit are cached ([`crate::service::request_reach`] unbounded,
//! today Binance): a venue that silently answers only its newest candles would make a cut range
//! look whole. The user's own series and formulas are never cached.
//!
//! A request inside the covered range asks for no candles (the market's price step is still
//! looked up, at most once a day). Otherwise only the missing head and/or
//! tail are fetched and joined to the file; a request apart from the covered range is bridged to it
//! (the gap fetched too) when the gap and the request fit in what the request may fetch, and is
//! otherwise served by the provider alone, the file left as it is (one file covers one unbroken
//! range). Near now (within a day) a range is covered only up to the last candle the provider
//! returned, since a lagging provider may still publish the rest.
//! `refresh` ignores the file and replaces it with what the request fetched. A file that cannot be
//! read as this version's format (torn, of another version or another series) is ignored and
//! rewritten. An error of the disk never fails a request: the provider answers it, and the cache
//! reports `history cache unavailable: <error>` to whoever it was given ([`HistoryCache::reporting_to`]).
//! Writes go to a temporary file renamed over the old one, so a file is never seen half written.
//! Requests for one series take turns (a lock per file, across every cache of the process), so
//! markets loading at once never read a file while another replaces it, and the later request
//! reads what the first fetched.
//! Two processes (two app windows) extending the same file at once each write a whole file: the
//! last one renamed wins and keeps its coverage, the other's extra bars are fetched again later.
//! Temporary files left by a process that died are swept when the app's cache opens, once an hour
//! old.
//!
//! # Size
//!
//! A request the file covers reads only the records it needs: the header, a binary search of the
//! records' times and the slice between, not the whole file. The folder is kept under
//! [`MAX_CACHE_BYTES`]: after a write, the least recently used files (by modification time, which
//! a read refreshes) are deleted until it fits again. The file just written is never deleted.
//!
//! # Format (version 1, little-endian)
//!
//! ```text
//! magic "DVHC" | version u16 | record kind u8 | record size u16 | key length u16 | key (UTF-8)
//! | from_ms i64 | to_ms i64 | count u64 | count × record | FNV-1a 64 of every byte before it
//! ```
//!
//! The key (`binance|BTCUSDT.P|5m`) names the series, so a file reached by two names is never
//! read as the other. A candle is 56 bytes: `open_time`, `close_time` (i64), `open`, `high`, `low`,
//! `close`, `volume` (f64 bits).

use super::job::RangeFetch;
use crate::clock::now_ms;
use degenview_market::error::ProviderError;
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// Whether a source pages history without limit, so a fetch that came back short is complete.
pub type PagesWhole = Arc<dyn Fn(DataSource) -> bool + Send + Sync>;

/// How close to now a covered range must not trust an empty tail.
const LAG_MS: i64 = 24 * 3_600_000;

/// Overrides the folder of the backtest history cache.
pub const CACHE_DIR_ENV: &str = "DEGENVIEW_BACKTEST_CACHE_DIR";

/// The most the cache folder holds: past it, the least recently used files go.
pub const MAX_CACHE_BYTES: u64 = 4 << 30;

/// How old a temporary file must be before the app's cache deletes it as left behind.
const STALE_TEMPORARY: std::time::Duration = std::time::Duration::from_secs(3_600);

/// How a warning about the cache starts: `history cache unavailable: <error>`.
pub const CACHE_UNAVAILABLE: &str = "history cache unavailable";

const MAGIC: &[u8; 4] = b"DVHC";
const VERSION: u16 = 1;

/// A record a cache file holds: keyed by its time, of a fixed encoded size.
pub trait CachedRecord: Sized + Clone + Send + Sync + 'static {
    /// Tells the record types apart in a file's header.
    const KIND: u8;
    /// Bytes of one encoded record.
    const SIZE: usize;
    /// The time the record is kept and ordered by (a candle's open).
    fn time_ms(&self) -> i64;
    /// Appends exactly [`Self::SIZE`] bytes.
    fn encode(&self, out: &mut Vec<u8>);
    /// Reads a record back from exactly [`Self::SIZE`] bytes.
    fn decode(bytes: &[u8]) -> Self;
}

fn i64_at(bytes: &[u8], at: usize) -> i64 {
    i64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

fn f64_at(bytes: &[u8], at: usize) -> f64 {
    f64::from_bits(u64::from_le_bytes(
        bytes[at..at + 8].try_into().expect("8 bytes"),
    ))
}

impl CachedRecord for Kline {
    const KIND: u8 = 1;
    const SIZE: usize = 56;

    fn time_ms(&self) -> i64 {
        self.open_time
    }

    fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.open_time.to_le_bytes());
        out.extend_from_slice(&self.close_time.to_le_bytes());
        for value in [self.open, self.high, self.low, self.close, self.volume] {
            out.extend_from_slice(&value.to_bits().to_le_bytes());
        }
    }

    fn decode(bytes: &[u8]) -> Self {
        Kline {
            open_time: i64_at(bytes, 0),
            close_time: i64_at(bytes, 8),
            open: f64_at(bytes, 16),
            high: f64_at(bytes, 24),
            low: f64_at(bytes, 32),
            close: f64_at(bytes, 40),
            volume: f64_at(bytes, 48),
        }
    }
}

/// Records over the range `[from_ms, to_ms)` that is known in full: every record of the series
/// whose time lies in it, oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Covered<R> {
    pub from_ms: i64,
    pub to_ms: i64,
    pub records: Vec<R>,
}

impl<R: CachedRecord> Covered<R> {
    fn covers(&self, start_ms: i64, end_ms: i64) -> bool {
        self.from_ms <= start_ms && end_ms <= self.to_ms
    }

    /// The records whose time lies in `[start_ms, end_ms)`.
    fn between(&self, start_ms: i64, end_ms: i64) -> Vec<R> {
        let first = self
            .records
            .partition_point(|record| record.time_ms() < start_ms);
        let end = self
            .records
            .partition_point(|record| record.time_ms() < end_ms);
        self.records[first..end.max(first)].to_vec()
    }
}

/// Where a cache's errors go: the job's warnings, a log.
pub type CacheWarn = Arc<dyn Fn(String) + Send + Sync>;

/// The folder of the backtest history cache, and who hears of its errors.
#[derive(Clone)]
pub struct HistoryCache {
    dir: PathBuf,
    warn: Option<CacheWarn>,
    pages_whole: PagesWhole,
    /// [`MAX_CACHE_BYTES`], smaller in tests.
    max_bytes: u64,
}

/// One series' file and the key its header must carry.
pub struct SeriesFile {
    pub path: PathBuf,
    key: String,
}

impl HistoryCache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            warn: None,
            pages_whole: Arc::new(|source| {
                crate::service::request_reach(source) == Some(usize::MAX)
            }),
            max_bytes: MAX_CACHE_BYTES,
        }
    }

    /// The cache, holding at most `bytes` (tests).
    #[cfg(test)]
    pub fn capped_at(self, bytes: u64) -> Self {
        Self {
            max_bytes: bytes,
            ..self
        }
    }

    /// The app's cache: see the module's documentation for the folder it picks. `None` when no
    /// folder can be named (no environment to find one in).
    pub fn app() -> Option<Self> {
        let cache = app_dir_from(std::env::var_os(CACHE_DIR_ENV), crate::paths::cache_dir())
            .map(Self::new)?;
        sweep_temporary(&cache.dir, STALE_TEMPORARY);
        Some(cache)
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The cache, taking `pages_whole` to say which sources it may cache (tests' fakes).
    #[cfg(test)]
    pub fn paging_whole_by(self, pages_whole: PagesWhole) -> Self {
        Self {
            pages_whole,
            ..self
        }
    }

    /// Whether the series of `source` may be kept: a venue that pages without limit, not the
    /// user's own data or a formula.
    fn keeps(&self, source: DataSource) -> bool {
        !matches!(source, DataSource::Custom | DataSource::Formula) && (self.pages_whole)(source)
    }

    /// The cache, telling `warn` of its errors.
    pub fn reporting_to(self, warn: CacheWarn) -> Self {
        Self {
            warn: Some(warn),
            ..self
        }
    }

    fn warn(&self, error: &io::Error) {
        if let Some(warn) = &self.warn {
            warn(format!("{CACHE_UNAVAILABLE}: {error}"));
        }
    }

    /// The file of the series `name` (a timeframe's file name) of `symbol`.
    pub fn series(&self, source: DataSource, symbol: &str, name: &str) -> SeriesFile {
        let source_name = serde_json::to_value(source)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("{source:?}").to_lowercase());
        SeriesFile {
            path: self
                .dir
                .join(&source_name)
                .join(safe_name(symbol))
                .join(format!("{name}.bin")),
            key: format!("{source_name}|{symbol}|{name}"),
        }
    }

    fn candles(&self, source: DataSource, symbol: &str, timeframe: Timeframe) -> SeriesFile {
        self.series(source, symbol, &timeframe_name(timeframe))
    }

    #[cfg(test)]
    pub fn candles_path(&self, source: DataSource, symbol: &str, timeframe: Timeframe) -> PathBuf {
        self.candles(source, symbol, timeframe).path
    }

    /// What the file of a candle series holds; `None` when there is none, or none this version
    /// can read.
    #[cfg(test)]
    pub fn read_candles(
        &self,
        source: DataSource,
        symbol: &str,
        timeframe: Timeframe,
    ) -> io::Result<Option<Covered<Kline>>> {
        read(&self.candles(source, symbol, timeframe))
    }

    /// Serves `[start_ms, end_ms)` of a series from its file, fetching only what the file lacks.
    /// `horizon_ms` is how far coverage can reach now (later records may still change): a request
    /// past it is covered up to it. `fetch(start, end)` asks the provider and says what range it
    /// covered; `reach_ms` is the longest range one fetch may span, past which a gap between the
    /// request and the file is not bridged. Records are those in `[start_ms, end_ms)` of what is now
    /// known, oldest first.
    #[allow(clippy::too_many_arguments)]
    pub fn serve<R: CachedRecord, E>(
        &self,
        file: &SeriesFile,
        start_ms: i64,
        end_ms: i64,
        horizon_ms: i64,
        reach_ms: i64,
        refresh: bool,
        fetch: &mut dyn FnMut(i64, i64) -> Result<Covered<R>, E>,
    ) -> Result<Vec<R>, E> {
        let wanted_end = end_ms.min(horizon_ms);
        if wanted_end <= start_ms {
            // Nothing of it can be kept yet.
            return fetch(start_ms, end_ms).map(|covered| covered.records);
        }
        let turn = file_lock(&file.path);
        let _turn = lock(&turn);
        if !refresh {
            match read_covered(file, start_ms, wanted_end, end_ms) {
                Ok(Some(records)) => return Ok(records),
                Ok(None) => {}
                Err(error) => self.warn(&error),
            }
        }
        let stored = if refresh {
            None
        } else {
            read(file).unwrap_or_else(|error| {
                self.warn(&error);
                None
            })
        };
        let joined = match stored {
            Some(stored) if stored.covers(start_ms, wanted_end) => {
                return Ok(stored.between(start_ms, end_ms));
            }
            Some(stored) => {
                // The span a fetch joining the request to the file would cover.
                let bridge = end_ms.max(stored.to_ms) - start_ms.min(stored.from_ms);
                let touches = stored.from_ms <= wanted_end && start_ms <= stored.to_ms;
                if touches || bridge <= reach_ms {
                    extend(stored, start_ms, end_ms, wanted_end, fetch)?
                } else {
                    // Too far from the file to join: the provider answers, the file stays.
                    return fetch(start_ms, end_ms).map(|covered| covered.records);
                }
            }
            None => Joined::Whole(fetch(start_ms, end_ms)?),
        };
        let known = match joined {
            Joined::Whole(known) => {
                match write(file, &known) {
                    Ok(()) => {
                        if let Err(error) = evict(&self.dir, self.max_bytes, &file.path) {
                            self.warn(&error);
                        }
                    }
                    Err(error) => self.warn(&error),
                }
                known
            }
            Joined::Apart(answer) => answer,
        };
        Ok(known.between(start_ms, end_ms))
    }
}

/// The lock of one series' file, shared by every [`HistoryCache`] of the process. A lock no
/// request holds is let go when the next one is handed out.
fn file_lock(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
        LazyLock::new(Default::default);
    let mut locks = lock(&LOCKS);
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    Arc::clone(locks.entry(path.to_path_buf()).or_default())
}

/// What joining a request to the file came to.
enum Joined<R> {
    /// One unbroken range: the file's new contents.
    Whole(Covered<R>),
    /// What came back could not be joined to the file: it answers the request, and the file stays.
    Apart(Covered<R>),
}

/// `stored` grown by what `[start_ms, wanted_end)` lacks of it: its head (from `start_ms`) and its
/// tail (to `end_ms`), a gap between them and the request fetched with them. When what came back
/// leaves a hole, the request alone is fetched and kept apart from the file.
fn extend<R: CachedRecord, E>(
    mut stored: Covered<R>,
    start_ms: i64,
    end_ms: i64,
    wanted_end: i64,
    fetch: &mut dyn FnMut(i64, i64) -> Result<Covered<R>, E>,
) -> Result<Joined<R>, E> {
    if start_ms < stored.from_ms {
        let head = fetch(start_ms, stored.from_ms)?;
        if head.to_ms < stored.from_ms {
            return fetch(start_ms, end_ms).map(Joined::Apart);
        }
        let mut records = head.records;
        records.retain(|record| record.time_ms() < stored.from_ms);
        records.append(&mut stored.records);
        stored.records = records;
        stored.from_ms = head.from_ms.min(stored.from_ms);
    }
    if stored.to_ms < wanted_end {
        let tail = fetch(stored.to_ms, end_ms)?;
        if tail.from_ms > stored.to_ms {
            // The provider cut the tail short of the stored range: it answers, the file stays.
            return Ok(Joined::Apart(tail));
        }
        let to_ms = stored.to_ms;
        stored
            .records
            .extend(tail.records.into_iter().filter(|r| r.time_ms() >= to_ms));
        stored.to_ms = stored.to_ms.max(tail.to_ms);
    }
    Ok(Joined::Whole(stored))
}

/// The folder [`HistoryCache::app`] picks, from what it reads of the machine.
pub fn app_dir_from(
    env: Option<std::ffi::OsString>,
    cache_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(dir) = env.filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    cache_dir.map(|dir| dir.join("backtest"))
}

/// A timeframe as a file name that no other timeframe's equals, case ignored: `5m`, `4h`, `1d`,
/// `1w`, `1mo`, `1y`.
fn timeframe_name(timeframe: Timeframe) -> String {
    let text = timeframe.to_string();
    let (count, unit) = text.split_at(text.len() - 1);
    let unit = match unit {
        "M" => "mo",
        "Y" => "y",
        "D" => "d",
        "W" => "w",
        other => other,
    };
    format!("{count}{unit}")
}

/// `symbol` as one folder name: letters, digits, `-`, `_` and an inner `.` stay; anything else
/// (separators, a drive's colon, a leading, trailing or doubled dot) becomes `%XX`.
fn safe_name(symbol: &str) -> String {
    let bytes = symbol.as_bytes();
    let mut name = String::with_capacity(symbol.len());
    for (index, &byte) in bytes.iter().enumerate() {
        let dot_ok = byte == b'.'
            && index > 0
            && index + 1 < bytes.len()
            && bytes[index - 1] != b'.'
            && bytes[index + 1] != b'.';
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || dot_ok {
            name.push(byte as char);
        } else {
            name.push_str(&format!("%{byte:02X}"));
        }
    }
    if name.is_empty() {
        name.push_str("%00");
    }
    name
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The file's contents; `None` when it is missing or not a file of this version and series.
fn read<R: CachedRecord>(file: &SeriesFile) -> io::Result<Option<Covered<R>>> {
    let bytes = match std::fs::read(&file.path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(decode(&bytes, &file.key))
}

fn decode<R: CachedRecord>(bytes: &[u8], key: &str) -> Option<Covered<R>> {
    let body_len = bytes.len().checked_sub(8)?;
    let (body, sum) = bytes.split_at(body_len);
    if fnv1a(body) != u64::from_le_bytes(sum.try_into().ok()?) {
        return None;
    }
    let mut at: usize = 0;
    let mut take = |count: usize| {
        let part = body.get(at..at.checked_add(count)?)?;
        at += count;
        Some(part)
    };
    let u16_of = |part: &[u8]| u16::from_le_bytes([part[0], part[1]]);
    if take(4)? != MAGIC
        || u16_of(take(2)?) != VERSION
        || take(1)?[0] != R::KIND
        || usize::from(u16_of(take(2)?)) != R::SIZE
    {
        return None;
    }
    let key_len = usize::from(u16_of(take(2)?));
    if take(key_len)? != key.as_bytes() {
        return None;
    }
    let from_ms = i64_at(take(8)?, 0);
    let to_ms = i64_at(take(8)?, 0);
    let count = usize::try_from(u64::from_le_bytes(take(8)?.try_into().ok()?)).ok()?;
    let data = take(count.checked_mul(R::SIZE)?)?;
    if take(1).is_some() || from_ms > to_ms {
        return None;
    }
    let records: Vec<R> = data.chunks_exact(R::SIZE).map(R::decode).collect();
    let ordered = records
        .windows(2)
        .all(|pair| pair[0].time_ms() < pair[1].time_ms());
    let inside = records
        .first()
        .is_none_or(|first| first.time_ms() >= from_ms)
        && records.last().is_none_or(|last| last.time_ms() < to_ms);
    (ordered && inside).then_some(Covered {
        from_ms,
        to_ms,
        records,
    })
}

/// The records in `[start_ms, end_ms)` when the file covers `[start_ms, wanted_end)`, read
/// without the rest of the file: its header, a binary search of the records' times and the slice
/// between. `None` when the file is missing, is not one of this version and series (its length
/// must match its count), or does not cover the request. The checksum, which needs every byte, is
/// checked when the whole file is read to be extended. A read marks the file as recently used.
fn read_covered<R: CachedRecord>(
    file: &SeriesFile,
    start_ms: i64,
    wanted_end: i64,
    end_ms: i64,
) -> io::Result<Option<Vec<R>>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut handle = match std::fs::File::open(&file.path) {
        Ok(handle) => handle,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let length = handle.metadata()?.len();
    let header_len = 4 + 2 + 1 + 2 + 2 + file.key.len() + 8 + 8 + 8;
    let mut header = vec![0; header_len];
    if handle.read_exact(&mut header).is_err() {
        return Ok(None);
    }
    let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
    if &header[..4] != MAGIC
        || u16_at(4) != VERSION
        || header[6] != R::KIND
        || usize::from(u16_at(7)) != R::SIZE
        || usize::from(u16_at(9)) != file.key.len()
        || &header[11..11 + file.key.len()] != file.key.as_bytes()
    {
        return Ok(None);
    }
    let at = 11 + file.key.len();
    let (from_ms, to_ms) = (i64_at(&header, at), i64_at(&header, at + 8));
    let count = u64::from_le_bytes(header[at + 16..at + 24].try_into().expect("8 bytes"));
    let expected = (header_len as u64)
        .checked_add(count.saturating_mul(R::SIZE as u64))
        .and_then(|bytes| bytes.checked_add(8));
    if expected != Some(length) || !(from_ms <= start_ms && wanted_end <= to_ms) {
        return Ok(None);
    }
    let mut record_at = |index: u64| -> io::Result<R> {
        let mut bytes = vec![0; R::SIZE];
        handle.seek(SeekFrom::Start(header_len as u64 + index * R::SIZE as u64))?;
        handle.read_exact(&mut bytes)?;
        Ok(R::decode(&bytes))
    };
    // The first record at or after `time`.
    let mut first_at = |time: i64| -> io::Result<u64> {
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = low + (high - low) / 2;
            if record_at(middle)?.time_ms() < time {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low)
    };
    let (first, end) = (first_at(start_ms)?, first_at(end_ms)?);
    let mut bytes = vec![0; ((end.max(first) - first) as usize) * R::SIZE];
    handle.seek(SeekFrom::Start(header_len as u64 + first * R::SIZE as u64))?;
    handle.read_exact(&mut bytes)?;
    let records: Vec<R> = bytes.chunks_exact(R::SIZE).map(R::decode).collect();
    let sound = records
        .windows(2)
        .all(|pair| pair[0].time_ms() < pair[1].time_ms())
        && records
            .iter()
            .all(|record| (from_ms..to_ms).contains(&record.time_ms()));
    if !sound {
        return Ok(None);
    }
    drop(handle);
    touch(&file.path);
    Ok(Some(records))
}

/// Marks a file as just used, for [`evict`]. A failure only makes it look older.
fn touch(path: &Path) {
    if let Ok(handle) = std::fs::File::options().write(true).open(path) {
        let _ = handle.set_modified(std::time::SystemTime::now());
    }
}

/// Every file under `dir` (recursively) with its size and modification time.
fn files_under(
    dir: &Path,
    found: &mut Vec<(PathBuf, u64, std::time::SystemTime)>,
) -> io::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_dir() {
            files_under(&entry.path(), found)?;
        } else if meta.is_file() {
            found.push((
                entry.path(),
                meta.len(),
                meta.modified().unwrap_or(std::time::UNIX_EPOCH),
            ));
        }
    }
    Ok(())
}

/// Deletes the least recently used series files under `dir` until they hold at most `max_bytes`,
/// sparing `keep` (the file just written).
fn evict(dir: &Path, max_bytes: u64, keep: &Path) -> io::Result<()> {
    let mut files = Vec::new();
    files_under(dir, &mut files)?;
    files.retain(|(path, _, _)| path.extension().is_some_and(|extension| extension == "bin"));
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, size, _) in files {
        if total <= max_bytes {
            break;
        }
        if path == keep {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => total = total.saturating_sub(size),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Deletes the temporary files under `dir` older than `age`: left by a write that never finished.
/// Errors are ignored; the next sweep tries again.
fn sweep_temporary(dir: &Path, age: std::time::Duration) {
    let mut files = Vec::new();
    let _ = files_under(dir, &mut files);
    let now = std::time::SystemTime::now();
    for (path, _, modified) in files {
        let temporary = path.extension().is_some_and(|extension| extension == "tmp");
        let stale = now.duration_since(modified).is_ok_and(|old| old >= age);
        if temporary && stale {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn encode<R: CachedRecord>(covered: &Covered<R>, key: &str) -> io::Result<Vec<u8>> {
    let key_len = u16::try_from(key.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "series name too long"))?;
    let mut bytes = Vec::with_capacity(64 + key.len() + covered.records.len() * R::SIZE);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.push(R::KIND);
    bytes.extend_from_slice(&(R::SIZE as u16).to_le_bytes());
    bytes.extend_from_slice(&key_len.to_le_bytes());
    bytes.extend_from_slice(key.as_bytes());
    bytes.extend_from_slice(&covered.from_ms.to_le_bytes());
    bytes.extend_from_slice(&covered.to_ms.to_le_bytes());
    bytes.extend_from_slice(&(covered.records.len() as u64).to_le_bytes());
    for record in &covered.records {
        record.encode(&mut bytes);
    }
    let sum = fnv1a(&bytes);
    bytes.extend_from_slice(&sum.to_le_bytes());
    Ok(bytes)
}

/// Replaces the file with `covered`: written beside it, then renamed over it.
fn write<R: CachedRecord>(file: &SeriesFile, covered: &Covered<R>) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let bytes = encode(covered, &file.key)?;
    let parent = file
        .path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    std::fs::create_dir_all(parent)?;
    let temp = file.path.with_extension(format!(
        "bin.{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&temp, &bytes)
        .and_then(|()| std::fs::rename(&temp, &file.path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })
}

/// `inner` behind the disk cache: candles a request finds in the cache are read from disk, the
/// rest fetched by `inner` and stored. `refresh` fetches every request whole and replaces the
/// file. Closed candles only are served from this fetch: the job drops a forming one anyway.
pub fn cached_range_fetch(cache: HistoryCache, inner: RangeFetch, refresh: bool) -> RangeFetch {
    cached_range_fetch_at(cache, inner, refresh, Arc::new(now_ms))
}

/// [`cached_range_fetch`] with the clock that says which candles have closed.
pub fn cached_range_fetch_at(
    cache: HistoryCache,
    inner: RangeFetch,
    refresh: bool,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
) -> RangeFetch {
    Arc::new(move |source, symbol, timeframe, start_ms, end_ms, max| {
        if max == 0 || !cache.keeps(source) {
            return inner(source, symbol, timeframe, start_ms, end_ms, max);
        }
        // The run counts prices in the market's step, which candles off the disk do not bring.
        crate::service::load_price_step(&VenueSymbol::new(source, symbol));
        let now = clock();
        let step = timeframe.nominal_ms();
        let reach = i64::try_from(max).unwrap_or(i64::MAX).saturating_mul(step);
        let file = cache.candles(source, symbol, timeframe);
        let mut fetch = |start: i64, end: i64| -> Result<Covered<Kline>, ProviderError> {
            let bars = inner(source, symbol, timeframe, start, end, max)?;
            Ok(closed_candles(bars, start, end, max, step, now))
        };
        let mut bars = cache.serve(
            &file,
            start_ms,
            end_ms,
            now - step + 1,
            reach,
            refresh,
            &mut fetch,
        )?;
        let excess = bars.len().saturating_sub(max);
        bars.drain(..excess);
        Ok(bars)
    })
}

/// What a fetch of `[start, end)` that returned `bars` (the newest `max` of them) says is known:
/// its closed candles, over the range up to the first that has not closed. A fetch that returned
/// `max` bars starting after `start` may have been cut, so it covers from its first bar. A range
/// ending within a day of now covers only up to the last candle returned: a lagging provider may
/// not have published the rest yet.
fn closed_candles(
    mut bars: Vec<Kline>,
    start: i64,
    end: i64,
    max: usize,
    step: i64,
    now: i64,
) -> Covered<Kline> {
    bars.retain(|bar| bar.open_time >= start && bar.open_time < end);
    bars.sort_by_key(|bar| bar.open_time);
    bars.dedup_by_key(|bar| bar.open_time);
    let cut = bars.len() >= max && bars.first().is_some_and(|bar| bar.open_time > start);
    let from_ms = if cut { bars[0].open_time } else { start };
    let forming = bars
        .iter()
        .find(|bar| bar.open_time + step > now || bar.close_time > now)
        .map(|bar| bar.open_time);
    let to_ms = match forming {
        Some(open) => open,
        None if now - end < LAG_MS => bars
            .last()
            .map_or(from_ms, |bar| bar.open_time + step)
            .min(end.min(now - step + 1)),
        None => end.min(now - step + 1),
    }
    .max(from_ms);
    bars.retain(|bar| bar.open_time < to_ms);
    Covered {
        from_ms,
        to_ms,
        records: bars,
    }
}

#[cfg(test)]
mod tests;
