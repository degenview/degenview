//! The lines venues note about failures nobody was waiting on
//! (`degenview_market::ports::diagnostics`), appended to `market.log` in the data directory and
//! written to stderr. A log that grows past [`MAX_BYTES`] becomes `market.log.1`, replacing the
//! one before. Tests write no file.

use degenview_market::ports::diagnostics::Diagnostics;
use degenview_market_core::DataSource;
use degenview_market_core::calendar::iso8601;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

pub const FILE_NAME: &str = "market.log";
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Default)]
pub struct LogFile {
    /// One line at a time, so a rotation never splits one.
    writing: Mutex<()>,
}

impl Diagnostics for LogFile {
    fn note(&self, source: DataSource, line: &str) {
        let line = format!(
            "{} {}: {line}",
            iso8601(crate::clock::now_ms()),
            source.watchlist_slug()
        );
        eprintln!("{line}");
        let _writing = degenview_market_core::lock::lock(&self.writing);
        if cfg!(test) {
            return;
        }
        if let Some(dir) = crate::paths::data_dir() {
            // A log that cannot be written has nowhere to say so.
            let _ = append(&dir.join(FILE_NAME), &line, MAX_BYTES);
        }
    }
}

fn append(path: &Path, line: &str, max_bytes: u64) -> std::io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|file| file.len() >= max_bytes) {
        std::fs::rename(path, path.with_extension("log.1"))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_appended_and_a_full_log_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("degenview-market-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        append(&path, "one", 8).unwrap();
        append(&path, "two", 8).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        append(&path, "three", 8).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three\n");
        assert_eq!(
            std::fs::read_to_string(dir.join("market.log.1")).unwrap(),
            "one\ntwo\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
