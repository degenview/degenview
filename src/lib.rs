#[cfg(test)]
mod alloc_count;
mod app;
mod build_info;
mod clock;
mod crash_report;
mod format;
mod graphics;
mod host;
mod i18n;
#[cfg(test)]
mod layout_tests;
mod mcp;
mod model;
mod native_bridge;
mod paths;
mod pine;
mod pine_studio;
mod platform;
mod safe_area;
mod service;
mod store;
mod sync;
mod trading;
mod ui;
mod workspace;

use app::DegenViewApp;
use eframe::egui;

pub use crash_report::{install_panic_hook, note as note_startup};
pub use sync::transport::native::{CloudKitFactory, NativeApi};
pub use sync::transport::{EventSink, TransportFactory};

pub fn run_gui() -> Result<(), Box<dyn std::error::Error>> {
    run_gui_with(None)
}

/// The activity Android launched the process for: eframe cannot build its event loop without it.
/// Every other platform has nothing to hand over.
#[cfg(target_os = "android")]
pub type AndroidAppHandle = android_activity::AndroidApp;
#[cfg(not(target_os = "android"))]
pub type AndroidAppHandle = std::convert::Infallible;

/// The `android_main` entry point: the platform starts the app here, handing it the activity the
/// process was launched for. `android-activity` looks the symbol up by name, so it is unmangled;
/// edition 2024 requires the attribute to say it is unsafe.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    install_panic_hook(|message| eprintln!("DegenView stopped unexpectedly: {message}"));
    // Before the database opens: `paths::data_dir` asks the activity for the app's files folder.
    paths::set_android_app(app.clone());
    if let Err(error) = run_gui_inner(None, Some(app)) {
        note_startup(&format!("failed: {error}"));
        eprintln!("DegenView failed to start: {error}");
    }
}

/// Runs the app. `sync` connects iCloud Sync to CloudKit; builds without it pass `None` and the
/// feature stays out of Settings.
pub fn run_gui_with(
    sync: Option<std::sync::Arc<dyn TransportFactory>>,
) -> Result<(), Box<dyn std::error::Error>> {
    run_gui_inner(sync, None)
}

/// The body both entry points share. `android_app` is the activity Android launched the process
/// for; every other platform passes `None` and its type cannot be constructed.
fn run_gui_inner(
    sync: Option<std::sync::Arc<dyn TransportFactory>>,
    android_app: Option<AndroidAppHandle>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Read only inside the `cfg(target_os = "android")` block that builds the viewport below;
    // naming it here keeps the desktop build free of an unused-variable warning, which a release
    // build turns into an error.
    #[cfg(not(target_os = "android"))]
    let _ = &android_app;
    crash_report::begin_startup_log();
    // Started by an update on Windows or Linux: let the process it replaces exit before the database
    // opens, and do not open it at all if that process never does (two instances on one store).
    service::update::install::wait_for_predecessor()?;
    crash_report::note("opening the database");
    let store = store::open_default()?;
    crash_report::note("database open");
    // Before the first window is built: which layout to draw. The two need opposite root viewports
    // (the desktop's is a hidden coordinator, the phone's is the whole screen), so this is read
    // here, once, and a change reaches it at the next start.
    let ui_mode = degenview_market_core::lock::lock(&store)
        .setting::<model::ui_mode::UiMode>(model::ui_mode::KEY)
        .unwrap_or_default()
        .resolved();
    crash_report::note(&format!("layout: {ui_mode:?}"));
    // Before the first request: every agent and live feed follows the saved network settings.
    service::net::init(&degenview_market_core::lock::lock(&store));
    // Before the first window draws: every label is looked up in this language.
    host::language::init(&degenview_market_core::lock::lock(&store));
    // Register the system time-zone offset provider and load the saved chart time zone.
    model::timezone::set_system_offset_provider(service::system::timezone::local_utc_offset_secs);
    model::timezone::set_active_timezone(
        degenview_market_core::lock::lock(&store).chart_timezone(),
    );
    // Before the first chart draws: how every chart writes dates and times.
    model::chart::moment_format::set_active(
        degenview_market_core::lock::lock(&store).moment_format(),
    );
    // Before the first watchlist price is shown: what a crypto or forex market's change is measured from.
    model::watchlist::daily_change::set_active(
        degenview_market_core::lock::lock(&store).daily_change(),
    );
    // A database copied from another Mac becomes this Mac's own before anything reads its ids.
    host::sync::adopt_this_mac(&store);
    // A finished update leaves the previous app in a hidden folder until the new one has started.
    service::work_queue::submit(service::update::install::cleanup_stale);
    service::work_queue::submit(service::update::install::sync_installed_version);
    // macOS rounds and insets the square art itself (`inset_macos_icon`); elsewhere the file is
    // drawn as it is, so it comes with its corners (`tools/round-icon.py`).
    #[cfg(target_os = "macos")]
    let icon = inset_macos_icon(eframe::icon_data::from_png_bytes(include_bytes!(
        "../assets/brand/DegenView-512.png"
    ))?);
    #[cfg(not(target_os = "macos"))]
    let icon = ui::window::chrome::app_icon();
    let graphics_prefs = host::settings::graphics::load(&degenview_market_core::lock::lock(&store));
    graphics::start(graphics_prefs, |graphics| {
        // The window is built afresh for each try: `run_native` takes its options and the app's
        // constructor by value, and a try that fails before the renderer exists never calls it.
        // Before the renderer starts: a driver that crashes while it is probed leaves no other trace.
        crash_report::note(graphics.note());
        let options = eframe::NativeOptions {
            wgpu_options: graphics.configure(eframe::NativeOptions::default().wgpu_options),
            // Android starts the app from `android_main`, and eframe refuses to build its event loop
            // without the handle to the activity.
            #[cfg(target_os = "android")]
            android_app: android_app.clone(),
            viewport: {
                // The surface is shared by every window, and eframe reads whether it may be
                // transparent from this first one (`ui::window::corners`).
                let base = egui::ViewportBuilder::default()
                    .with_title("DegenView")
                    .with_app_id(ui::window::chrome::APP_ID)
                    .with_transparent(ui::window::chrome::rounded_corners())
                    .with_icon(icon.clone());
                match ui_mode {
                    // The phone layout draws the page and its two tabs in the root: it is the only
                    // window there is, so it is the whole screen and it shows. It is *not* asked
                    // for as fullscreen: a fullscreen window hides the status bar and the gesture
                    // bar, and then neither can be pulled down — the very space the layout keeps
                    // clear through `safe_area` would be gone. A normal visible window fills the
                    // screen on Android anyway, under both bars.
                    model::ui_mode::UiMode::Phone => base.with_visible(true),
                    // The root is only the coordinator and never shows: `degenview-eframe` leaves a
                    // window the app built hidden hidden (Wayland cannot hide one, so there it never
                    // presents it either).
                    _ => base
                        .with_inner_size([1.0, 1.0])
                        .with_position([-10_000.0, -10_000.0])
                        .with_visible(false),
                }
            },
            ..Default::default()
        };

        crash_report::note("creating the window and graphics");
        let renderer_ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready = renderer_ready.clone();
        let needs_gpu = graphics.needs_gpu();
        let no_gpu = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let refused = no_gpu.clone();
        let (store, sync) = (store.clone(), sync.clone());
        let result = eframe::run_native(
            "DegenView",
            options,
            Box::new(move |creation| {
                // Which adapter and backend was chosen is the first thing to ask about a start that
                // shows nothing (a driver that hangs or crashes ends the log here).
                crash_report::note(&match &creation.wgpu_render_state {
                    Some(state) => format!("graphics ready: {:?}", state.adapter.get_info()),
                    None => "graphics ready".to_owned(),
                });
                let software = creation
                    .wgpu_render_state
                    .as_ref()
                    .is_some_and(|state| graphics::is_software(&state.adapter.get_info()));
                if needs_gpu && software {
                    refused.store(true, std::sync::atomic::Ordering::Relaxed);
                    return Err("only a software renderer on these backends".into());
                }
                ready.store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(Box::new(DegenViewApp::new(creation, store, sync)))
            }),
        );
        match result {
            Ok(()) => graphics::Outcome::Started(()),
            Err(error) if no_gpu.load(std::sync::atomic::Ordering::Relaxed) => {
                crash_report::note("software renderer only; looking for a GPU");
                graphics::Outcome::SoftwareOnly(error.into())
            }
            Err(error) if renderer_ready.load(std::sync::atomic::Ordering::Relaxed) => {
                graphics::Outcome::Failed(error.into())
            }
            Err(error) => {
                crash_report::note(&format!("no renderer on these backends: {error}"));
                graphics::Outcome::NoRenderer(error.into())
            }
        }
    })
}

pub fn run_alert_agent() -> Result<(), Box<dyn std::error::Error>> {
    host::alert::runtime::run_alert_agent()
}

/// Fraction of the canvas the icon art fills. AppKit draws `applicationIconImage` as-is, so the
/// standard macOS margin (824pt squircle in a 1024pt canvas) must be baked in.
#[cfg(target_os = "macos")]
const MACOS_ICON_ART_FRACTION: f32 = 824.0 / 1024.0;

/// Scales the art into the standard macOS icon grid: rounded corners plus transparent margin.
#[cfg(target_os = "macos")]
fn inset_macos_icon(icon: egui::IconData) -> egui::IconData {
    let width = icon.width as usize;
    let height = icon.height as usize;
    if width == 0 || height == 0 || icon.rgba.len() != width * height * 4 {
        return icon;
    }

    let art_width = ((width as f32 * MACOS_ICON_ART_FRACTION).round() as usize).clamp(1, width);
    let art_height = ((height as f32 * MACOS_ICON_ART_FRACTION).round() as usize).clamp(1, height);
    let mut art = egui::IconData {
        rgba: resample_rgba(&icon.rgba, width, height, art_width, art_height),
        width: art_width as u32,
        height: art_height as u32,
    };
    round_macos_icon_corners(&mut art);

    let left = (width - art_width) / 2;
    let top = (height - art_height) / 2;
    let mut rgba = vec![0u8; width * height * 4];
    for y in 0..art_height {
        let src = y * art_width * 4;
        let dst = ((top + y) * width + left) * 4;
        rgba[dst..dst + art_width * 4].copy_from_slice(&art.rgba[src..src + art_width * 4]);
    }
    egui::IconData {
        rgba,
        width: icon.width,
        height: icon.height,
    }
}

/// Box-filter resample (area average) — adequate for the one-off icon downscale.
#[cfg(target_os = "macos")]
fn resample_rgba(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 4];
    for dy in 0..dh {
        let y0 = dy * sh / dh;
        let y1 = ((dy + 1) * sh / dh).max(y0 + 1).min(sh);
        for dx in 0..dw {
            let x0 = dx * sw / dw;
            let x1 = ((dx + 1) * sw / dw).max(x0 + 1).min(sw);
            let mut sum = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &src[(y * sw + x) * 4..(y * sw + x) * 4 + 4];
                    // Premultiply so transparent pixels do not bleed colour.
                    let a = p[3] as u32;
                    sum[0] += p[0] as u32 * a;
                    sum[1] += p[1] as u32 * a;
                    sum[2] += p[2] as u32 * a;
                    sum[3] += a;
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (dy * dw + dx) * 4;
            for c in 0..3 {
                out[o + c] = sum[c].checked_div(sum[3]).unwrap_or(0) as u8;
            }
            out[o + 3] = (sum[3] / count) as u8;
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn round_macos_icon_corners(icon: &mut egui::IconData) {
    let width = icon.width as usize;
    let height = icon.height as usize;
    if width == 0 || height == 0 || icon.rgba.len() != width * height * 4 {
        return;
    }

    let half_width = width as f32 / 2.0;
    let half_height = height as f32 / 2.0;
    let radius = (width.min(height) as f32 * 0.223)
        .min(half_width)
        .min(half_height);
    for y in 0..height {
        let qy = ((y as f32 + 0.5) - half_height).abs() - (half_height - radius);
        for x in 0..width {
            let qx = ((x as f32 + 0.5) - half_width).abs() - (half_width - radius);
            let outside_x = qx.max(0.0);
            let outside_y = qy.max(0.0);
            let distance = outside_x.hypot(outside_y) + qx.max(qy).min(0.0) - radius;
            let coverage = (0.5 - distance).clamp(0.0, 1.0);
            let alpha = &mut icon.rgba[(y * width + x) * 4 + 3];
            *alpha = (*alpha as f32 * coverage).round() as u8;
        }
    }
}

/// The window icon off macOS, the Flatpak's and the tarball's: the square master with its corners
/// in the alpha channel (`tools/round-icon.py`), since nothing there rounds it.
#[cfg(test)]
mod rounded_icon_tests {
    #[test]
    fn the_rounded_icon_has_clear_corners_and_a_solid_middle() {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!(
            "../assets/brand/DegenView-512-rounded.png"
        ))
        .unwrap();
        let (w, h) = (icon.width as usize, icon.height as usize);
        assert_eq!((w, h), (512, 512));
        let alpha = |x: usize, y: usize| icon.rgba[(y * w + x) * 4 + 3];
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_eq!(alpha(x, y), 0, "corner ({x}, {y})");
        }
        // The edges' midpoints and the art itself are untouched; the radius is 22.3% of the side.
        for (x, y) in [(w / 2, 0), (0, h / 2), (w / 2, h / 2), (w - 1, h / 2)] {
            assert_eq!(alpha(x, y), 255, "({x}, {y})");
        }
        let radius = (w as f32 * 0.223) as usize;
        assert_eq!(
            alpha(radius + 4, 0),
            255,
            "the straight edge starts at the radius"
        );
        assert!(
            alpha(radius / 4, radius / 4) < 255,
            "the arc cuts the corner"
        );
    }
}

#[cfg(all(test, target_os = "macos"))]
mod icon_tests {
    use super::*;

    #[test]
    fn dock_icon_keeps_standard_margin_and_rounded_corners() {
        let icon =
            eframe::icon_data::from_png_bytes(include_bytes!("../assets/brand/DegenView-512.png"))
                .unwrap();
        let (w, h) = (icon.width as usize, icon.height as usize);
        let icon = inset_macos_icon(icon);
        assert_eq!((icon.width as usize, icon.height as usize), (w, h));
        let alpha = |x: usize, y: usize| icon.rgba[(y * w + x) * 4 + 3];
        let margin = ((w as f32 * (1.0 - MACOS_ICON_ART_FRACTION)) / 2.0).round() as usize;

        assert_eq!(alpha(w / 2, margin - 2), 0, "margin must be transparent");
        assert_eq!(alpha(w / 2, margin + 2), 255, "art starts after the margin");
        assert_eq!(alpha(w / 2, h / 2), 255);
        assert_eq!(alpha(margin + 1, margin + 1), 0, "art corner is rounded");
        assert_eq!(alpha(0, 0), 0);
    }
}
