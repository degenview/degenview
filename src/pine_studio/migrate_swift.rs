//! Bringing the Swift app's scripts across on first use, from the folder it left.

use std::path::PathBuf;

/// Where the Swift app keeps its data, to bring it across on first use.
fn swift_data_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support/DegenView"))
}

pub(super) fn swift_scripts_dir() -> Option<PathBuf> {
    swift_data_dir().map(|dir| dir.join("Scripts"))
}
