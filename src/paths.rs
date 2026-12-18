//! Where the app keeps its files: the user-data folder (the database, scripts, backups, logs) and
//! the cache folder for regenerable network data. Every layer asks here, so no module needs the
//! store to find a path.

use std::path::PathBuf;

const APP_DIR: &str = "es.nico.degenview";

/// The app's data directory: `~/Library/Application Support` on macOS, `%APPDATA%` on Windows,
/// `$XDG_DATA_HOME` (or `~/.local/share`) elsewhere, and the app's own files folder on Android,
/// where no environment variable names one.
pub fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        return android_dir().map(|base| base.join(APP_DIR));
    }
    #[cfg(not(target_os = "android"))]
    {
        let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let base = if cfg!(target_os = "macos") {
            PathBuf::from(env("HOME")?).join("Library/Application Support")
        } else if cfg!(windows) {
            PathBuf::from(env("APPDATA").or_else(|| env("LOCALAPPDATA"))?)
        } else {
            match env("XDG_DATA_HOME") {
                Some(dir) => PathBuf::from(dir),
                None => PathBuf::from(env("HOME")?).join(".local/share"),
            }
        };
        Some(base.join(APP_DIR))
    }
}

/// Android's own folder for the app's files: `Context.getFilesDir()`, which `android-activity`
/// exposes as `internal_data_path`. There is no `HOME` to fall back on, so a failure here is the
/// app having no writable place at all.
///
/// The handle is stored once by `android_main` before the store opens; a call before that (or from
/// a test) has no app to ask and answers `None`, as every platform does without its folder.
#[cfg(target_os = "android")]
fn android_dir() -> Option<PathBuf> {
    android_app()?.internal_data_path()
}

/// The running activity, for every thread that needs its folders.
///
/// A `static`, not a `thread_local`: `AndroidApp` is only ever created on the main thread, and a
/// thread-local answers `None` everywhere else. The MCP server's tools run on tokio's blocking pool
/// (`mcp::pine::tools` calls `spawn_blocking`), so a thread-local made the script library look
/// missing — `ScriptStore::default_location` asks `data_dir`, which asked here, on a worker thread
/// that had never been told about the activity.
#[cfg(target_os = "android")]
static APP: std::sync::Mutex<Option<android_activity::AndroidApp>> = std::sync::Mutex::new(None);

/// Remembers the running `AndroidApp` so [`data_dir`] can find the app's files folder.
#[cfg(target_os = "android")]
pub fn set_android_app(app: android_activity::AndroidApp) {
    if let Ok(mut slot) = APP.lock() {
        *slot = Some(app);
    }
}

/// The running `AndroidApp`, for the other things only Android can answer: the window's content
/// rectangle (`safe_area`), the size of the surface, and the phone's clipboard.
///
/// `None` before `android_main` stored it, and gone with the activity once it is destroyed. A
/// poisoned lock answers `None` rather than panicking: the caller treats it as the app not being
/// there yet, which is the same thing it does on the first frames.
#[cfg(target_os = "android")]
pub fn android_app() -> Option<android_activity::AndroidApp> {
    APP.lock().ok().and_then(|slot| slot.clone())
}

/// Overrides `cache_dir` (dev runs and manual verification against a scratch directory).
pub const CACHE_DIR_ENV: &str = "DEGENVIEW_CACHE_DIR";

/// Where regenerable network data lives (icons, lookups, FX rates) — separate from `data_dir`
/// because the OS may reclaim it and the user may clear it: `~/Library/Caches` on macOS,
/// `%LOCALAPPDATA%` on Windows, `$XDG_CACHE_HOME` (or `~/.cache`) elsewhere, and the app's cache
/// folder on Android, where the system is free to empty it.
pub fn cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        if let Some(dir) = std::env::var_os(CACHE_DIR_ENV).filter(|value| !value.is_empty()) {
            return Some(PathBuf::from(dir));
        }
        return android_dir().map(|base| base.join(APP_DIR).join("cache"));
    }
    #[cfg(not(target_os = "android"))]
    {
        cache_dir_from(
            &|name| std::env::var_os(name),
            cfg!(target_os = "macos"),
            cfg!(windows),
        )
    }
}

/// The cache folder from the environment alone, for the platforms that have one to name.
///
/// Android has no such variable: it asks the activity for its folder (`android_dir`), so this is
/// only built where [`cache_dir`] takes this path, and in the tests that check the platform rules.
#[cfg(any(not(target_os = "android"), test))]
fn cache_dir_from(
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    macos: bool,
    windows: bool,
) -> Option<PathBuf> {
    let env = |name: &str| env(name).filter(|value| !value.is_empty());
    if let Some(dir) = env(CACHE_DIR_ENV) {
        return Some(PathBuf::from(dir));
    }
    Some(if macos {
        PathBuf::from(env("HOME")?)
            .join("Library/Caches")
            .join(APP_DIR)
    } else if windows {
        PathBuf::from(env("LOCALAPPDATA").or_else(|| env("APPDATA"))?)
            .join(APP_DIR)
            .join("Cache")
    } else {
        match env("XDG_CACHE_HOME") {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(env("HOME")?).join(".cache"),
        }
        .join(APP_DIR)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of<'a>(
        pairs: &'a [(&'a str, &'a str)],
    ) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| std::ffi::OsString::from(value))
        }
    }

    #[test]
    fn the_cache_dir_follows_each_platforms_convention() {
        let mac = cache_dir_from(&env_of(&[("HOME", "/Users/a")]), true, false);
        assert_eq!(
            mac,
            Some(PathBuf::from("/Users/a/Library/Caches/es.nico.degenview"))
        );
        let windows = cache_dir_from(
            &env_of(&[("LOCALAPPDATA", "C:\\L"), ("APPDATA", "C:\\R")]),
            false,
            true,
        );
        assert_eq!(
            windows,
            Some(
                PathBuf::from("C:\\L")
                    .join("es.nico.degenview")
                    .join("Cache")
            )
        );
        let xdg = cache_dir_from(
            &env_of(&[("XDG_CACHE_HOME", "/x"), ("HOME", "/home/a")]),
            false,
            false,
        );
        assert_eq!(xdg, Some(PathBuf::from("/x/es.nico.degenview")));
        let home = cache_dir_from(&env_of(&[("HOME", "/home/a")]), false, false);
        assert_eq!(
            home,
            Some(PathBuf::from("/home/a/.cache/es.nico.degenview"))
        );
        assert_eq!(cache_dir_from(&env_of(&[]), false, false), None);
    }

    #[test]
    fn the_cache_dir_can_be_overridden_and_an_empty_value_is_ignored() {
        let over = cache_dir_from(
            &env_of(&[(CACHE_DIR_ENV, "/scratch"), ("HOME", "/Users/a")]),
            true,
            false,
        );
        assert_eq!(over, Some(PathBuf::from("/scratch")));
        let empty = cache_dir_from(
            &env_of(&[(CACHE_DIR_ENV, ""), ("HOME", "/h")]),
            false,
            false,
        );
        assert_eq!(empty, Some(PathBuf::from("/h/.cache/es.nico.degenview")));
    }
}
