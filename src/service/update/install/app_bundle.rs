//! The macOS (and, for tests, Unix) strategy: replace the running `.app` bundle.
//!
//! Shared types and checks live in the parent module.
use super::{
    Progress, STAGING_NAME, Stage, forwarded_env, is_writable, keep_only_copy, swap_paths, verify,
};
use crate::i18n::tr;
use crate::service::update::check::{Release, ReleaseAsset};
use crate::service::update::{archive, code_signature, download, tag_signature};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const APP_NAME: &str = "DegenView.app";
/// How long the relaunch helper waits for this process to exit before giving up.
const RELAUNCH_WAIT_TICKS: u32 = 300;

/// A downloaded, verified update waiting for the user's restart.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Prepared {
    app: PathBuf,
    staging: PathBuf,
    new_app: PathBuf,
}

#[cfg(test)]
impl Prepared {
    /// A stand-in for tests of code that only passes a `Prepared` along.
    pub(crate) fn for_test() -> Self {
        Self {
            app: PathBuf::from("/Applications/DegenView.app"),
            staging: PathBuf::from("/Applications/.DegenView-update"),
            new_app: PathBuf::from("/Applications/.DegenView-update/new/DegenView.app"),
        }
    }
}

/// The `.app` bundle this process runs from, when it can be replaced in place.
pub fn install_target() -> Result<PathBuf, String> {
    if !cfg!(target_os = "macos") {
        // See `sandbox::flatpak_update_note`.
        return Err(if crate::service::system::sandbox::is_flatpak() {
            crate::service::system::sandbox::flatpak_update_note()
        } else {
            tr!("Automatic updates are not available on this platform.")
        }
        .to_owned());
    }
    let exe = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .map_err(|error| error.to_string())?;
    let app = bundle_for_executable(&exe)
        .ok_or_else(|| tr!("DegenView is not running from an app bundle.").to_owned())?;
    if app
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err(tr!("Move DegenView to the Applications folder first.").to_owned());
    }
    let parent = app.parent().ok_or(tr!("The app has no parent folder."))?;
    if !is_writable(parent) {
        return Err(not_writable_message(&app, parent));
    }
    // An update must be signed by the team that signed this app; without one there is nothing to
    // compare against.
    code_signature::team_id(&app)?;
    Ok(app)
}

/// Why an app in a read-only folder cannot update. The common case is running it straight from the
/// disk image it was downloaded in, which the user fixes by dragging it to Applications.
fn not_writable_message(app: &Path, parent: &Path) -> String {
    if app.starts_with("/Volumes") {
        return tr!("Drag DegenView from the disk image to the Applications folder first.")
            .to_owned();
    }
    tr!("{folder} is not writable.", folder = parent.display())
}

/// `/…/DegenView.app` for `/…/DegenView.app/Contents/MacOS/DegenView`.
fn bundle_for_executable(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app";
    is_bundle.then(|| app.to_path_buf())
}

/// Blocking: checks the release tag's signature, then downloads, verifies and unpacks the
/// release's zip next to `app`, whose Developer ID Team ID the new bundle must be signed with. Nothing is replaced yet, and nothing is downloaded for a tag that
/// is not signed by a pinned key.
pub fn prepare(
    app: &Path,
    release: &Release,
    progress: &dyn Fn(Progress),
) -> Result<Prepared, String> {
    let asset = release
        .asset
        .as_ref()
        .ok_or(tr!("This release has no download for this computer."))?;
    progress(Progress::new(Stage::Verifying));
    tag_signature::verify_release_tag(&release.tag).map_err(|error| error.to_string())?;
    let team_id = code_signature::team_id(app)?;
    let parent = app.parent().ok_or(tr!("The app has no parent folder."))?;
    let staging = parent.join(STAGING_NAME);
    keep_only_copy(&staging, app)?;
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir(&staging).map_err(|error| {
        tr!(
            "Could not create {name}: {error}",
            name = STAGING_NAME,
            error = error
        )
    })?;
    prepare_in(&staging, app, asset, &team_id, progress).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&staging);
    })
}

fn prepare_in(
    staging: &Path,
    app: &Path,
    asset: &ReleaseAsset,
    team_id: &str,
    progress: &dyn Fn(Progress),
) -> Result<Prepared, String> {
    progress(Progress::new(Stage::Downloading));
    // One report per percent: the callback takes a lock and wakes the UI.
    let reported = std::cell::Cell::new(u64::MAX);
    let bytes = download::get(&asset.url, asset.size, &|received| {
        let percent = received.saturating_mul(100) / asset.size.max(1);
        if reported.replace(percent) != percent {
            progress(Progress::downloading(received, asset.size));
        }
    })
    .map_err(|error| error.to_string())?;
    verify(&bytes, asset)?;

    progress(Progress::new(Stage::Unpacking));
    archive::precheck(&bytes)?;
    let zip = staging.join("update.zip");
    std::fs::write(&zip, &bytes)
        .map_err(|error| tr!("Could not save the download: {error}", error = error))?;
    drop(bytes);
    let extracted = staging.join("new");
    archive::extract(&zip, &extracted)?;
    let _ = std::fs::remove_file(&zip);
    let new_app = extracted.join(APP_NAME);
    archive::check_bundle(&new_app)?;
    code_signature::verify_bundle(&new_app, &new_app.join(archive::HELPER_APP), team_id)?;
    Ok(Prepared {
        app: app.to_path_buf(),
        staging: staging.to_path_buf(),
        new_app,
    })
}

/// Swaps the prepared bundle in. Nothing is started: the app is still running and may yet decide
/// not to quit (an unsaved-script question); `relaunch` runs once exit is certain.
pub fn apply(prepared: &Prepared) -> Result<(), String> {
    swap(prepared)
}

/// Starts the helper that reopens the app once this process has exited. Call it when exit is
/// certain: the helper starts the new app only after this process is gone, and does not start it at
/// all if this process is still there when its wait runs out.
pub fn relaunch(prepared: &Prepared) -> Result<(), String> {
    spawn_relaunch(Relaunch::Bundle(&prepared.app)).map_err(|error| {
        // Without the helper nobody would reopen the app; the new bundle is in place regardless.
        tr!(
            "Updated, but could not restart: {error}. Reopen DegenView.",
            error = error
        )
    })
}

/// Starts the helper that reopens the running app once this process has exited, for a change that
/// only applies at startup. Call it when exit is certain, as for `relaunch`.
pub fn relaunch_running_app() -> Result<(), String> {
    let exe = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .map_err(|error| error.to_string())?;
    let bundle = bundle_for_executable(&exe);
    let target = match &bundle {
        Some(app) => Relaunch::Bundle(app),
        None => Relaunch::Executable(&exe),
    };
    spawn_relaunch(target).map_err(|error| error.to_string())
}

fn swap(prepared: &Prepared) -> Result<(), String> {
    let old = prepared.staging.join("old").join(APP_NAME);
    std::fs::create_dir_all(old.parent().expect("old has a parent"))
        .map_err(|error| error.to_string())?;
    swap_paths(&prepared.app, &prepared.new_app, &old, &|from, to| {
        std::fs::rename(from, to)
    })
}

/// Environment the relaunched app gets: `open` otherwise starts it clean, which would drop a dev
/// run's data/cache directories. Only names that are safe to show in a process listing belong
/// here; credentials (`DEGENVIEW_ALPACA_*`, `DEGENVIEW_CMC_API_KEY`, …) must never be added: the
/// relaunched app reads them from the Keychain again.
const FORWARDED_ENV: &[&str] = &[
    "HOME",
    "DEGENVIEW_CACHE_DIR",
    "DEGENVIEW_NO_KEYCHAIN",
    "DEGENVIEW_NO_NOTIFICATIONS",
];

/// What the helper needs itself (it runs `sh`, `kill`, `sleep`, `open`).
const HELPER_ENV: &[&str] = &["HOME", "PATH", "USER", "TMPDIR"];

/// The detached helper: waits for `pid` to exit (at most `ticks` × 0.2 s), then runs `launch`, but
/// only when `pid` is really gone: a process that outlives the wait (a hung shutdown, a quit that
/// was called off) is left alone rather than given a second instance on the same database.
#[cfg(unix)]
fn helper_command(ticks: u32, pid: u32, launch: &[OsString]) -> std::process::Command {
    let script = format!(
        "pid=$1; shift; i=0; \
         while kill -0 \"$pid\" 2>/dev/null && [ $i -lt {ticks} ]; do sleep 0.2; i=$((i+1)); done; \
         if kill -0 \"$pid\" 2>/dev/null; then exit 0; fi; \
         exec \"$@\""
    );
    let mut command = std::process::Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(script)
        .arg("sh")
        .arg(pid.to_string())
        .args(launch);
    command
}

/// What the relaunch helper starts.
enum Relaunch<'a> {
    /// An app bundle, reopened with `open -n`.
    Bundle(&'a Path),
    /// A bare executable (a build run from a terminal, not from a bundle).
    Executable(&'a Path),
}

/// The helper that reopens `target`. Its arguments are visible to every user on the Mac, and so
/// are only `forwarded` names; its own environment is cleared down to `helper_env`.
#[cfg(unix)]
fn relaunch_command(
    target: Relaunch,
    pid: u32,
    forwarded: &[(OsString, OsString)],
    helper_env: Vec<(OsString, OsString)>,
) -> std::process::Command {
    let assignments = forwarded.iter().map(|(name, value)| {
        let mut assignment = name.clone();
        assignment.push("=");
        assignment.push(value);
        assignment
    });
    let mut launch: Vec<OsString> = Vec::new();
    match target {
        Relaunch::Bundle(app) => {
            launch.extend(["/usr/bin/open".into(), "-n".into()]);
            for assignment in assignments {
                launch.extend(["--env".into(), assignment]);
            }
            launch.push(app.into());
        }
        Relaunch::Executable(exe) => {
            launch.push("/usr/bin/env".into());
            launch.extend(assignments);
            launch.push(exe.into());
        }
    }
    let mut command = helper_command(RELAUNCH_WAIT_TICKS, pid, &launch);
    command.env_clear().envs(helper_env);
    command
}

#[cfg(unix)]
fn spawn_relaunch(target: Relaunch) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    relaunch_command(
        target,
        std::process::id(),
        &forwarded_env(std::env::vars_os(), FORWARDED_ENV),
        forwarded_env(std::env::vars_os(), HELPER_ENV),
    )
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .process_group(0)
    .spawn()
    .map(drop)
}

#[cfg(not(unix))]
fn spawn_relaunch(_: Relaunch) -> std::io::Result<()> {
    Err(std::io::Error::other("unsupported platform"))
}

/// Run once the app has started: removes the staging folder (and the previous bundle in it) a
/// finished or abandoned update left next to the app.
pub fn cleanup_stale() {
    let Ok(exe) = std::env::current_exe().and_then(|exe| exe.canonicalize()) else {
        return;
    };
    if let Some(parent) = bundle_for_executable(&exe)
        .as_deref()
        .and_then(Path::parent)
    {
        let _ = std::fs::remove_dir_all(parent.join(STAGING_NAME));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::scratch;
    use super::*;
    use crate::service::update::archive::testing::fake_app;
    use std::fs;

    /// The helper script, executed for real: it starts the launcher only when the process it waits
    /// for is gone, and leaves the app alone when that process outlives the wait.
    #[cfg(unix)]
    #[test]
    fn the_helper_launches_only_once_the_old_process_is_gone() {
        let root = scratch("helper");
        let marker = root.join("launched");
        let run = |pid: u32| {
            let launch = ["/usr/bin/touch".into(), marker.clone().into_os_string()];
            helper_command(2, pid, &launch).status().unwrap()
        };
        // Alive past the wait (2 ticks, 0.4 s): the helper gives up without launching anything.
        let mut alive = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .unwrap();
        assert!(run(alive.id()).success());
        assert!(
            !marker.exists(),
            "launched beside a process that was still running"
        );
        let _ = alive.kill();
        let _ = alive.wait();
        // Gone: it launches.
        assert!(run(alive.id()).success());
        assert!(marker.exists(), "did not launch after the process exited");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_app_run_from_the_disk_image_is_told_to_move_to_applications() {
        let on_image = Path::new("/Volumes/DegenView/DegenView.app");
        let message = not_writable_message(on_image, on_image.parent().unwrap());
        assert!(message.contains("Applications"), "{message}");
        let elsewhere = Path::new("/opt/apps/DegenView.app");
        assert_eq!(
            not_writable_message(elsewhere, elsewhere.parent().unwrap()),
            "/opt/apps is not writable."
        );
    }

    #[test]
    fn the_bundle_is_found_from_its_executable() {
        assert_eq!(
            bundle_for_executable(Path::new(
                "/Applications/DegenView.app/Contents/MacOS/DegenView"
            )),
            Some(PathBuf::from("/Applications/DegenView.app"))
        );
        assert_eq!(
            bundle_for_executable(Path::new("/repo/target/release/degenview")),
            None
        );
        assert_eq!(
            bundle_for_executable(Path::new("/x/Tools/Contents/MacOS/degenview")),
            None
        );
    }

    #[test]
    fn the_swap_installs_the_new_bundle_and_keeps_the_old_one() {
        let root = scratch("swap");
        let app = fake_app(&root, "old");
        let staging = root.join(STAGING_NAME);
        let new_dir = staging.join("new");
        fs::create_dir_all(&new_dir).unwrap();
        let new_app = fake_app(&new_dir, "new");
        let prepared = Prepared {
            app: app.clone(),
            staging: staging.clone(),
            new_app,
        };
        swap(&prepared).unwrap();
        assert_eq!(
            fs::read_to_string(app.join("Contents/MacOS/DegenView")).unwrap(),
            "new"
        );
        assert_eq!(
            fs::read_to_string(
                staging
                    .join("old")
                    .join(APP_NAME)
                    .join("Contents/MacOS/DegenView")
            )
            .unwrap(),
            "old"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_swap_puts_the_old_bundle_back() {
        let root = scratch("rollback");
        let app = fake_app(&root, "old");
        let staging = root.join(STAGING_NAME);
        fs::create_dir_all(&staging).unwrap();
        let prepared = Prepared {
            app: app.clone(),
            staging,
            new_app: root.join("missing.app"),
        };
        assert!(swap(&prepared).is_err());
        assert_eq!(
            fs::read_to_string(app.join("Contents/MacOS/DegenView")).unwrap(),
            "old"
        );
        let _ = fs::remove_dir_all(root);
    }

    /// Hits GitHub: `cargo test -- --ignored the_latest_release_downloads_and_unpacks`.
    #[test]
    #[ignore = "downloads the latest release"]
    #[cfg(target_os = "macos")]
    fn the_latest_release_downloads_and_unpacks() {
        use crate::service::update::check::{Channel, UpdateOutcome, check};
        let UpdateOutcome::Available(release) = check("0.0.1", Channel::Stable, None) else {
            panic!("no release found");
        };
        if let Some(reason) = release.manual_only {
            // Releases published before immutability was on (v0.1.2 and older) stay manual.
            eprintln!("skipped: the latest release is not installable: {reason}");
            return;
        }
        assert!(
            release.asset.is_some(),
            "a macOS asset for this architecture"
        );
        // The download must be signed by the installed app's team, so this needs a signed install.
        let installed = Path::new("/Applications/DegenView.app");
        let Ok(team_id) = code_signature::team_id(installed) else {
            eprintln!("skipped: no Developer ID signed DegenView in /Applications");
            return;
        };
        let root = scratch("live");
        let app = fake_app(&root, "old");
        let staging = root.join(STAGING_NAME);
        fs::create_dir(&staging).unwrap();
        let asset = release.asset.as_ref().unwrap();
        let prepared = prepare_in(&staging, &app, asset, &team_id, &|_| {}).unwrap();
        assert!(archive::check_bundle(&prepared.new_app).is_ok());
        swap(&prepared).unwrap();
        assert_ne!(
            fs::read(app.join("Contents/MacOS/DegenView")).unwrap(),
            b"old"
        );
        let _ = fs::remove_dir_all(root);
    }

    fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    }

    #[test]
    fn credentials_are_never_forwarded() {
        let vars = env(&[
            ("HOME", "/Users/me"),
            ("DEGENVIEW_CACHE_DIR", "/tmp/cache"),
            ("DEGENVIEW_NO_KEYCHAIN", "1"),
            ("DEGENVIEW_NO_NOTIFICATIONS", "1"),
            ("DEGENVIEW_ALPACA_KEY_ID", "canary-id"),
            ("DEGENVIEW_ALPACA_SECRET_KEY", "canary-secret"),
            ("DEGENVIEW_CMC_API_KEY", "canary-cmc"),
            ("DEGENVIEW_CODESIGN_IDENTITY", "canary-identity"),
            ("AWS_SECRET_ACCESS_KEY", "canary-aws"),
        ]);
        let forwarded = forwarded_env(vars.clone().into_iter(), FORWARDED_ENV);
        let names: Vec<_> = forwarded
            .iter()
            .map(|(name, _)| name.to_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "HOME",
                "DEGENVIEW_CACHE_DIR",
                "DEGENVIEW_NO_KEYCHAIN",
                "DEGENVIEW_NO_NOTIFICATIONS"
            ]
        );
        let helper = forwarded_env(vars.into_iter(), HELPER_ENV);
        assert_eq!(helper, env(&[("HOME", "/Users/me")]));
    }

    #[cfg(unix)]
    #[test]
    fn the_helpers_command_line_and_environment_carry_no_secrets() {
        let vars = env(&[
            ("HOME", "/Users/me"),
            ("DEGENVIEW_CACHE_DIR", "/tmp/cache"),
            ("DEGENVIEW_ALPACA_SECRET_KEY", "canary-secret"),
            ("DEGENVIEW_CMC_API_KEY", "canary-cmc"),
        ]);
        let command = relaunch_command(
            Relaunch::Bundle(Path::new("/Applications/DegenView.app")),
            4242,
            &forwarded_env(vars.clone().into_iter(), FORWARDED_ENV),
            forwarded_env(vars.into_iter(), HELPER_ENV),
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let line = args.join(" ");
        assert!(!line.contains("canary"), "{line}");
        assert!(line.contains("--env HOME=/Users/me"), "{line}");
        assert!(
            line.contains("--env DEGENVIEW_CACHE_DIR=/tmp/cache"),
            "{line}"
        );
        assert!(line.ends_with("/Applications/DegenView.app"), "{line}");
        let envs: Vec<_> = command.get_envs().collect();
        assert!(envs.iter().all(|(name, _)| *name == "HOME"), "{envs:?}");
    }

    /// A build run from a terminal has no bundle for `open`: the helper starts the executable, with
    /// the names that are safe to pass, through `env`.
    #[cfg(unix)]
    #[test]
    fn a_bare_executable_is_started_through_env_with_the_forwarded_names() {
        let forwarded = env(&[("HOME", "/Users/me"), ("DEGENVIEW_CACHE_DIR", "/tmp/cache")]);
        let command = relaunch_command(
            Relaunch::Executable(Path::new("/repo/target/release/degenview")),
            4242,
            &forwarded,
            Vec::new(),
        );
        let line = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            line.ends_with(
                "/usr/bin/env HOME=/Users/me DEGENVIEW_CACHE_DIR=/tmp/cache /repo/target/release/degenview"
            ),
            "{line}"
        );
        assert!(!line.contains("open"), "{line}");
    }

    /// Refused before anything is asked of GitHub or written to disk.
    #[test]
    fn a_release_without_a_download_is_refused_in_these_words() {
        let app = Path::new("/nonexistent/DegenView.app");
        let error = prepare(app, &super::super::tests::release_without_asset(), &|_| {
            panic!("nothing starts")
        })
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "This release has no download for this computer."
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_running_test_binary_is_not_in_a_bundle() {
        assert_eq!(
            install_target().unwrap_err().to_string(),
            "DegenView is not running from an app bundle."
        );
    }
}
