//! Which graphics backends the app starts with, and what happens when a start dies there.
//!
//! The app used to leave the choice to egui-wgpu's default, which probes Vulkan, DirectX 12 and GL
//! alike. A driver (or a layer an overlay injects) that faults during that probe kills the process
//! without a panic, a log line or a window, and the next launch does the same. So the choice is
//! ours, per platform (`ladder::LADDER`), and it heals itself:
//!
//! - `record` is the memory of past starts, a pure state machine; `session` holds it for this
//!   launch and `persist` keeps it in `graphics.json` between launches.
//! - `start` runs the whole start. A try that fails cleanly before the renderer exists (no adapter,
//!   no surface) moves on to the next rung at once; a try that never returns (a crash, a hang) is
//!   seen by the next launch, which skips that rung for this build.
//! - `presentation` decides when a start counts as working: frames that reached the screen.
//! - A start can also succeed on a software renderer while the GPU sits behind another backend. A
//!   rung with `gpu_elsewhere` refuses that (`Outcome::SoftwareOnly`) until the other one was tried.
//!   Nothing that look finds, or does not find, is remembered; only its crash is.
//!
//! `WGPU_BACKEND` still wins and bypasses all of it (nothing is read or written), so a reporter can
//! try each backend by hand. Deleting `graphics.json` starts the list over.

mod ladder;
mod persist;
pub mod prefs;
mod presentation;
mod record;
mod session;

use std::sync::OnceLock;

use eframe::egui;
use eframe::egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetup};
use eframe::wgpu::{AdapterInfo, Backends, DeviceType};

use crate::crash_report::note;
use prefs::GraphicsPrefs;
use presentation::Milestone;
use record::{Attempt, Choice};
use session::Session;

/// Surface prefs for this launch; set once before `start` so every try uses them.
static SURFACE: OnceLock<SurfaceConfig> = OnceLock::new();

/// The backends one try may use, and the line `startup.log` gets about the choice.
pub struct Selection {
    backends: Backends,
    note: String,
    /// The try's identity; none when `WGPU_BACKEND` chose, since nothing is remembered then.
    attempt: Option<Attempt>,
    needs_gpu: bool,
}

impl Selection {
    fn from_env(backends: Backends) -> Self {
        Self {
            backends,
            note: format!("graphics backends: {backends:?} (WGPU_BACKEND)"),
            attempt: None,
            needs_gpu: false,
        }
    }

    fn from_choice(choice: Choice<'_>) -> Self {
        Self {
            backends: choice.rung.backends,
            note: choice.note(),
            needs_gpu: choice.needs_gpu,
            attempt: Some(choice.attempt),
        }
    }

    /// `config` with the instance limited to the chosen backends, and the surface set from the
    /// prefs loaded for this launch (Settings ▸ Graphics). Power preference and device limits
    /// stay as eframe set them.
    pub fn configure(&self, mut config: WgpuConfiguration) -> WgpuConfiguration {
        config.surface = *SURFACE
            .get()
            .unwrap_or(&GraphicsPrefs::default().surface_config());
        if let WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup {
            setup.instance_descriptor.backends = self.backends;
        }
        config
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    /// Whether this try must be given up if the adapter wgpu picked is software. wgpu ranks software
    /// adapters last, so picking one means these backends have no GPU.
    pub fn needs_gpu(&self) -> bool {
        self.needs_gpu
    }
}

/// An adapter that draws on the CPU. Windows' own is also recognised by name, because OpenGL on top
/// of it does not say it is software.
pub fn is_software(adapter: &AdapterInfo) -> bool {
    adapter.device_type == DeviceType::Cpu || adapter.name.contains("Microsoft Basic Render Driver")
}

/// How one try at starting the renderer and the app ended.
pub enum Outcome<T, E> {
    /// The app ran and finished.
    Started(T),
    /// It failed before the renderer was ready (no adapter, no surface): the next backend may work.
    NoRenderer(E),
    /// The renderer is software and the try needed a GPU (`Selection::needs_gpu`): given up before
    /// the app was built.
    SoftwareOnly(E),
    /// It failed with the renderer ready: another backend would not help.
    Failed(E),
}

/// Where this launch's backends come from.
enum Source {
    /// `WGPU_BACKEND` chose them: nothing is remembered, nothing is retried.
    Environment(Backends),
    /// The ladder, and what earlier starts taught it.
    Remembered(Box<Session>),
}

impl Source {
    fn choose(preferred: Option<Backends>) -> Self {
        if let Some(backends) = Backends::from_env() {
            return Self::Environment(backends);
        }
        Self::Remembered(Box::new(Session::open(
            crate::paths::data_dir(),
            ladder::preferring(preferred),
            crate::build_info::BUILD_ID,
            session::new_launch_id(),
        )))
    }

    fn select(&self) -> Selection {
        match self {
            Self::Environment(backends) => Selection::from_env(*backends),
            Self::Remembered(session) => Selection::from_choice(session.select()),
        }
    }

    /// The try's rung came up without a GPU. Whether there is somewhere else to look.
    fn pass_over(&self, selection: &Selection) -> bool {
        match (self, &selection.attempt) {
            (Self::Remembered(session), Some(attempt)) => {
                session.pass_over(attempt);
                true
            }
            _ => false,
        }
    }

    /// The try's rung did not start. Whether another rung is left to try. A search for a GPU that
    /// finds no adapter is not counted or remembered: the next launch looks again.
    fn fail(&self, selection: &Selection, failures: &mut usize) -> bool {
        match (self, &selection.attempt) {
            (Self::Remembered(session), Some(attempt)) => {
                if session.is_search(attempt) {
                    session.pass_over(attempt);
                    return true;
                }
                session.fail(attempt);
                *failures += 1;
                *failures < session.rungs()
            }
            _ => false,
        }
    }

    /// The try's renderer was ready: its rung works.
    fn confirm(&self, selection: &Selection) {
        if let (Self::Remembered(session), Some(attempt)) = (self, &selection.attempt) {
            session.confirm(attempt);
        }
    }
}

/// This launch's source, chosen on the first start.
static SOURCE: OnceLock<Source> = OnceLock::new();

/// Runs `run` with the backends for this start, and again with the next rung while it fails before
/// the renderer is ready or finds no GPU where one is still being looked for. `prefs` sets the
/// surface for every try, and a non-automatic backend choice is tried first (unless `WGPU_BACKEND`
/// is set, which still wins). It heals like any rung:
/// one that did not start on this build is skipped, so a choice the GPU cannot honour never keeps
/// the app from opening.
pub fn start<T, E>(
    prefs: GraphicsPrefs,
    run: impl FnMut(&Selection) -> Outcome<T, E>,
) -> Result<T, E> {
    let _ = SURFACE.set(prefs.surface_config());
    let preferred = prefs.backend.backends();
    drive(SOURCE.get_or_init(|| Source::choose(preferred)), run)
}

/// Applies `prefs` to the live wgpu surface on the next paint of every window.
pub fn apply_surface(frame: &mut eframe::Frame, prefs: GraphicsPrefs) {
    let wanted = prefs.surface_config();
    if frame.wgpu_surface_config() != Some(wanted) {
        frame.set_wgpu_surface_config(wanted);
    }
}

/// Called by every window while it builds its UI: logs the first frames to `startup.log`, and tells
/// the session its start works once frames have really reached the screen.
pub fn observe_frame(ctx: &egui::Context) {
    presentation::observe(ctx, |milestone| match milestone {
        Milestone::Drawn => note("first tab window drawn"),
        Milestone::Presented => note("first frame presented"),
        Milestone::Healthy => {
            if let Some(Source::Remembered(session)) = SOURCE.get() {
                session.confirm_current();
            }
        }
    });
}

fn drive<T, E>(source: &Source, mut run: impl FnMut(&Selection) -> Outcome<T, E>) -> Result<T, E> {
    let mut failures = 0;
    loop {
        let selection = source.select();
        match run(&selection) {
            Outcome::NoRenderer(error) => {
                if !source.fail(&selection, &mut failures) {
                    return Err(error);
                }
            }
            Outcome::SoftwareOnly(error) => {
                if !source.pass_over(&selection) {
                    return Err(error);
                }
            }
            // The renderer was ready: the rung works, whatever else went wrong.
            Outcome::Started(value) => {
                source.confirm(&selection);
                return Ok(value);
            }
            Outcome::Failed(error) => {
                source.confirm(&selection);
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ladder::Rung;

    const TWO: &[Rung] = &[
        Rung {
            name: "first",
            backends: Backends::DX12,
            gpu_elsewhere: None,
        },
        Rung {
            name: "second",
            backends: Backends::GL,
            gpu_elsewhere: None,
        },
    ];

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dv-drive-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn remembered(dir: &std::path::Path, launch: &str) -> Source {
        Source::Remembered(Box::new(session(dir, launch)))
    }

    fn session(dir: &std::path::Path, launch: &str) -> Session {
        Session::open(Some(dir.to_owned()), TWO, "build", launch.to_owned())
    }

    /// Drives `source` with a closure that answers from `outcomes`, and says which backends it saw.
    fn driven(
        source: &Source,
        outcomes: Vec<Outcome<&'static str, &'static str>>,
    ) -> (Result<&'static str, &'static str>, Vec<Backends>) {
        let mut outcomes = outcomes.into_iter();
        let mut seen = Vec::new();
        let result = drive(source, |selection| {
            seen.push(selection.backends);
            outcomes.next().expect("no more tries than answers")
        });
        (result, seen)
    }

    #[test]
    fn a_start_without_a_renderer_tries_the_next_rung_at_once() {
        let dir = scratch("no-renderer");
        let source = remembered(&dir, "one");
        let (result, seen) = driven(
            &source,
            vec![Outcome::NoRenderer("no adapter"), Outcome::Started("ran")],
        );
        assert_eq!(result, Ok("ran"));
        assert_eq!(seen, [Backends::DX12, Backends::GL]);
        let remembered = persist::load(&dir);
        assert_eq!(remembered.failed, ["first"]);
        assert_eq!(remembered.attempting, None, "the working rung is confirmed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_fallback_does_not_need_the_file_to_be_writable() {
        let dir = scratch("unwritable");
        std::fs::create_dir_all(dir.join("graphics.json")).unwrap();
        let source = remembered(&dir, "one");
        let (result, seen) = driven(
            &source,
            vec![Outcome::NoRenderer("no adapter"), Outcome::Started("ran")],
        );
        assert_eq!(result, Ok("ran"));
        assert_eq!(seen, [Backends::DX12, Backends::GL]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn when_every_rung_has_no_renderer_the_last_error_is_returned() {
        let dir = scratch("none-works");
        let source = remembered(&dir, "one");
        let (result, seen) = driven(
            &source,
            vec![
                Outcome::NoRenderer("first error"),
                Outcome::NoRenderer("second error"),
            ],
        );
        assert_eq!(result, Err("second error"));
        assert_eq!(seen.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failure_with_the_renderer_ready_is_not_retried_and_keeps_the_rung() {
        let dir = scratch("failed-ready");
        let source = remembered(&dir, "one");
        let (result, seen) = driven(&source, vec![Outcome::Failed("app error")]);
        assert_eq!(result, Err("app error"));
        assert_eq!(seen, [Backends::DX12]);
        assert_eq!(persist::load(&dir).attempting, None);
        assert_eq!(session(&dir, "two").select().rung.name, "first");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_environment_choice_is_tried_once_and_touches_no_memory() {
        let (result, seen) = driven(
            &Source::Environment(Backends::VULKAN),
            vec![Outcome::NoRenderer("no adapter")],
        );
        assert_eq!(result, Err("no adapter"));
        assert_eq!(seen, [Backends::VULKAN]);
    }

    /// The Windows ladder's shape: the first two search each other for a GPU, the last is the
    /// resort for a machine where nothing else starts.
    const WINDOWS: &[Rung] = &[
        Rung {
            name: "dx12",
            backends: Backends::DX12,
            gpu_elsewhere: Some("gl"),
        },
        Rung {
            name: "gl",
            backends: Backends::GL,
            gpu_elsewhere: Some("dx12"),
        },
        Rung {
            name: "vulkan",
            backends: Backends::VULKAN,
            gpu_elsewhere: None,
        },
    ];

    /// One launch on a machine where `gpus` have a GPU, `software` come up without one and the rest
    /// do not start. Returns the rungs tried and, on success, the one the app runs on.
    fn launch(
        dir: &std::path::Path,
        name: &str,
        gpus: Backends,
        software: Backends,
    ) -> (Vec<Backends>, Option<Backends>) {
        let source = Source::Remembered(Box::new(Session::open(
            Some(dir.to_owned()),
            WINDOWS,
            "build",
            name.to_owned(),
        )));
        let mut seen = Vec::new();
        let result = drive(&source, |selection| {
            let backends = selection.backends;
            seen.push(backends);
            if gpus.contains(backends) {
                Outcome::Started(backends)
            } else if !software.contains(backends) {
                Outcome::NoRenderer(())
            } else if selection.needs_gpu() {
                Outcome::SoftwareOnly(())
            } else {
                Outcome::Started(backends)
            }
        });
        (seen, result.ok())
    }

    #[test]
    fn a_software_renderer_gives_way_to_a_gpu_on_the_other_backend_every_launch() {
        let dir = scratch("gpu-on-gl");
        for name in ["one", "two"] {
            let (seen, ran) = launch(&dir, name, Backends::GL, Backends::DX12);
            assert_eq!(seen, [Backends::DX12, Backends::GL]);
            assert_eq!(ran, Some(Backends::GL));
            let remembered = persist::load(&dir);
            assert!(remembered.failed.is_empty(), "software is not a failure");
            assert_eq!(remembered.attempting, None);
        }
        // A driver that brings DirectX 12 back is used at once.
        let (seen, _) = launch(&dir, "three", Backends::DX12, Backends::empty());
        assert_eq!(seen, [Backends::DX12]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_gpu_anywhere_the_software_renderer_is_used_and_vulkan_left_alone() {
        let dir = scratch("no-gpu");
        let (seen, ran) = launch(&dir, "one", Backends::empty(), Backends::DX12);
        assert_eq!(seen, [Backends::DX12, Backends::GL, Backends::DX12]);
        assert_eq!(ran, Some(Backends::DX12));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_gpu_that_appears_after_a_search_found_none_is_used() {
        let dir = scratch("gpu-appears");
        let (seen, ran) = launch(&dir, "one", Backends::empty(), Backends::DX12);
        assert_eq!(seen, [Backends::DX12, Backends::GL, Backends::DX12]);
        assert_eq!(ran, Some(Backends::DX12));
        assert!(
            persist::load(&dir).failed.is_empty(),
            "a search that finds nothing is not remembered"
        );
        // A driver was installed, or the remote session ended.
        let (seen, ran) = launch(&dir, "two", Backends::GL, Backends::DX12);
        assert_eq!(seen, [Backends::DX12, Backends::GL]);
        assert_eq!(ran, Some(Backends::GL));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_search_that_crashes_is_remembered_and_not_repeated() {
        let dir = scratch("search-crashes");
        let open = |name: &str| Session::open(Some(dir.clone()), WINDOWS, "build", name.to_owned());
        let first = open("one");
        let software = first.select();
        first.pass_over(&software.attempt);
        // The process dies in the GL driver: no answer.
        assert_eq!(first.select().rung.name, "gl");
        let next = open("two").select();
        assert_eq!((next.rung.name, next.needs_gpu), ("dx12", false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn software_on_both_backends_goes_back_to_the_first() {
        let dir = scratch("software-twice");
        let both = Backends::DX12.union(Backends::GL);
        let (seen, ran) = launch(&dir, "one", Backends::empty(), both);
        assert_eq!(seen, [Backends::DX12, Backends::GL, Backends::DX12]);
        assert_eq!(ran, Some(Backends::DX12));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_software_renderer_that_then_fails_still_leaves_the_last_resort() {
        let dir = scratch("flaky-software");
        let source = Source::Remembered(Box::new(Session::open(
            Some(dir.clone()),
            WINDOWS,
            "build",
            "one".to_owned(),
        )));
        let (result, seen) = driven(
            &source,
            vec![
                Outcome::SoftwareOnly("software"),
                Outcome::NoRenderer("no gl"),
                Outcome::NoRenderer("dx12 gone"),
                Outcome::NoRenderer("still no gl"),
                Outcome::Started("ran"),
            ],
        );
        assert_eq!(result, Ok("ran"));
        assert_eq!(
            seen,
            [
                Backends::DX12,
                Backends::GL,
                Backends::DX12,
                Backends::GL,
                Backends::VULKAN
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn software_adapters_are_told_by_type_or_by_windows_name() {
        let info = |name: &str, device_type| {
            let mut info = AdapterInfo::new(device_type, eframe::wgpu::Backend::Gl);
            info.name = name.to_owned();
            info
        };
        assert!(is_software(&info("llvmpipe", DeviceType::Cpu)));
        assert!(is_software(&info(
            "D3D12 (Microsoft Basic Render Driver)",
            DeviceType::Other
        )));
        assert!(!is_software(&info(
            "Intel(R) HD Graphics 4600",
            DeviceType::IntegratedGpu
        )));
    }

    #[test]
    fn the_selection_limits_the_instance_and_applies_the_surface_prefs() {
        let _ = SURFACE.set(GraphicsPrefs::default().surface_config());
        let selection = Selection::from_env(Backends::DX12);
        let base = eframe::NativeOptions::default().wgpu_options;
        let configured = selection.configure(base);
        match &configured.wgpu_setup {
            WgpuSetup::CreateNew(setup) => {
                assert_eq!(setup.instance_descriptor.backends, Backends::DX12);
            }
            _ => panic!("the default setup creates its own instance"),
        }
        assert_eq!(
            configured.surface,
            GraphicsPrefs::default().surface_config()
        );
    }
}
