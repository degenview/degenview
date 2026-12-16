//! Where the TradingView desktop app keeps its data on each platform, and the cache inside it.

use super::cache;
use std::path::{Path, PathBuf};

/// The folders of the environment the search starts from.
#[derive(Clone, Debug, Default)]
pub struct Environment {
    pub home: Option<PathBuf>,
    /// Windows' `%APPDATA%`.
    pub roaming: Option<PathBuf>,
    /// Windows' `%LOCALAPPDATA%`.
    pub local: Option<PathBuf>,
}

impl Environment {
    pub fn current() -> Self {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        Self {
            home: var("HOME"),
            roaming: var("APPDATA"),
            local: var("LOCALAPPDATA"),
        }
    }
}

/// The data folders there could be, whether or not they exist.
fn candidates(environment: &Environment) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if cfg!(target_os = "macos") {
        if let Some(home) = &environment.home {
            found.push(home.join("Library/Application Support/TradingView"));
            // The App Store build is sandboxed.
            found.push(home.join(
                "Library/Containers/com.tradingview.tradingviewapp.desktop/Data/Library/\
                 Application Support/TradingView",
            ));
        }
    } else if cfg!(windows) {
        // The packaged (MSIX) app, whose folder ends in a publisher hash.
        if let Some(local) = &environment.local
            && let Ok(packages) = std::fs::read_dir(local.join("Packages"))
        {
            found.extend(
                packages
                    .flatten()
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with("TradingView.Desktop_")
                    })
                    .map(|entry| entry.path().join("LocalCache/Roaming/TradingView")),
            );
        }
        if let Some(roaming) = &environment.roaming {
            found.push(roaming.join("TradingView"));
        }
    } else if let Some(home) = &environment.home {
        found.push(home.join("snap/tradingview/current/.config/TradingView"));
        found.push(home.join(".config/TradingView"));
        found.push(home.join(".var/app/com.tradingview.tradingview/config/TradingView"));
    }
    found
}

/// The cache inside `folder`: the folder itself, or where the app puts it.
pub fn cache_in(folder: &Path) -> Option<PathBuf> {
    ["Cache/Cache_Data", "Cache_Data", "Cache", ""]
        .iter()
        .map(|inside| {
            if inside.is_empty() {
                folder.to_owned()
            } else {
                folder.join(inside)
            }
        })
        .find(|dir| cache::is_cache(dir))
}

/// Whether the system asks the person before an app may open `folder`: macOS guards the
/// container of a sandboxed app.
fn guarded(folder: &Path) -> bool {
    cfg!(target_os = "macos") && folder.to_string_lossy().contains("/Library/Containers/")
}

/// The data folders that hold a cache here. Looks into each: only for an import the person asked
/// for.
pub fn data_folders(environment: &Environment) -> Vec<PathBuf> {
    candidates(environment)
        .into_iter()
        .filter(|folder| cache_in(folder).is_some())
        .collect()
}

/// Whether the TradingView desktop app has a data folder on this computer, and nothing more.
///
/// This is the only thing the app may ask of TradingView's folder without having been told to
/// import: one metadata check per candidate path (`Path::is_dir`). No file is opened, no folder
/// is listed, the cache is never looked into. Antivirus software treats a program that reads a
/// browser's or an Electron app's cache at launch, unasked, as a credential stealer, and rightly
/// so: what is read is what the person asked for, when they asked (`scan`, from a click on the
/// import). Never widen this to `cache_in`, `data_folders` or anything that lists or opens
/// files.
///
/// A folder the system guards with a question of its own (macOS: the App Store build's
/// container) is not even checked. The one listing left is on Windows, which has to find the
/// packaged app's folder by the publisher hash in its name: it names the entries of
/// `%LOCALAPPDATA%\Packages`, never anything inside TradingView's.
pub fn installed(environment: &Environment) -> bool {
    candidates(environment)
        .into_iter()
        .any(|folder| !guarded(&folder) && folder.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::tradingview::cache::testing::{self, Fake, Scratch};

    #[test]
    fn the_cache_is_found_from_the_data_folder_or_itself() {
        let temp = Scratch::new();
        let inner = temp.path().join("Cache/Cache_Data");
        testing::simple(&inner, &[Fake::ok("https://x.com/", "")]);
        assert_eq!(cache_in(temp.path()), Some(inner.clone()));
        assert_eq!(cache_in(&inner), Some(inner));
        assert_eq!(cache_in(&temp.path().join("nothing")), None);
    }

    #[test]
    fn an_empty_environment_has_no_folders() {
        assert!(data_folders(&Environment::default()).is_empty());
    }

    /// A home (or `APPDATA`) under `temp`, and the first data folder the platform has candidates for.
    fn environment(temp: &Scratch) -> Environment {
        Environment {
            home: Some(temp.path().to_owned()),
            roaming: Some(temp.path().to_owned()),
            local: Some(temp.path().to_owned()),
        }
    }

    #[test]
    fn the_app_is_installed_when_its_data_folder_exists_whatever_is_in_it() {
        let temp = Scratch::new();
        let environment = environment(&temp);
        assert!(!installed(&environment), "no folder, no app");
        assert!(!installed(&Environment::default()));

        // An empty folder, with no cache in it at all.
        let folder = candidates(&environment)[0].clone();
        std::fs::create_dir_all(&folder).unwrap();
        assert!(installed(&environment));
        assert!(
            data_folders(&environment).is_empty(),
            "nothing to read there"
        );

        // A cache of garbage that could not be read as one.
        let cache = folder.join("Cache/Cache_Data");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("index"), b"not a cache").unwrap();
        std::fs::write(cache.join("0123456789abcdef_0"), b"\0\0garbage").unwrap();
        assert!(installed(&environment));
    }

    #[test]
    fn a_plain_file_is_not_a_data_folder() {
        let temp = Scratch::new();
        let environment = environment(&temp);
        let folder = candidates(&environment)[0].clone();
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        std::fs::write(&folder, b"x").unwrap();
        assert!(!installed(&environment));
    }

    /// The proof that nothing inside is opened or listed: a folder that cannot be entered at all is
    /// still there.
    #[cfg(unix)]
    #[test]
    fn the_app_is_installed_even_when_nothing_in_its_folder_can_be_opened() {
        use std::os::unix::fs::PermissionsExt;
        let temp = Scratch::new();
        let environment = environment(&temp);
        let folder = candidates(&environment)[0].clone();
        let cache = folder.join("Cache/Cache_Data");
        testing::simple(&cache, &[Fake::ok("https://x.com/", "")]);
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o000)).unwrap();
        let answer = installed(&environment);
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(answer);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_sandboxed_apps_container_is_not_looked_at_unasked() {
        let temp = Scratch::new();
        let environment = environment(&temp);
        let folders = candidates(&environment);
        let container = folders.iter().find(|folder| guarded(folder)).unwrap();
        std::fs::create_dir_all(container).unwrap();
        assert!(!installed(&environment), "only the container is there");
        std::fs::create_dir_all(&folders[0]).unwrap();
        assert!(installed(&environment));
    }
}
