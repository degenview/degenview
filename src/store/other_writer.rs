//! A second connection writing, for tests of what a save does meanwhile.

use rusqlite::Connection;
use std::path::Path;

/// Runs `save` while another connection holds the write lock. That connection has run `sql` and
/// commits it 100 ms later, so what `save` reads before it has the lock does not show it yet.
pub(crate) fn while_another_writes<R>(path: &Path, sql: &str, save: impl FnOnce() -> R) -> R {
    let (path, sql) = (path.to_path_buf(), sql.to_owned());
    let (locked, wait) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let other = Connection::open(path).expect("second connection");
        other.execute_batch("BEGIN IMMEDIATE").expect("lock");
        other.execute_batch(&sql).expect("write");
        locked.send(()).expect("say so");
        std::thread::sleep(std::time::Duration::from_millis(100));
        other.execute_batch("COMMIT").expect("unlock");
    });
    wait.recv().expect("the lock is held");
    let result = save();
    writer.join().expect("writer");
    result
}

/// A database file of its own in a new folder.
pub(crate) fn database(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("degenview-{tag}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("dir");
    dir.join("degenview.sqlite")
}
