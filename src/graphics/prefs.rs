//! Graphics preferences: how frames reach the screen, and which wgpu backend a start prefers.
//!
//! Saved locally as `graphics.prefs` by `host::settings::graphics` (this machine's GPU and display,
//! not something to sync).
//! The surface fields apply on the next paint; a backend choice needs a restart.

use super::ladder::Rung;
use eframe::egui_wgpu::SurfaceConfig;
use eframe::wgpu::{Backends, PresentMode};
use serde::{Deserialize, Serialize};

/// How presents wait on the display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DisplaySync {
    /// Wait for the refresh (`Fifo`). No tearing, and what the app has always done.
    #[default]
    Vsync,
    /// Prefer no wait (`Immediate`, then `Mailbox`, then `Fifo`). The mouse can feel snappier on a
    /// setup whose presents block; may tear, and any animation that asks for a repaint every frame
    /// then runs without a pace, so it uses more power.
    Off,
}

impl DisplaySync {
    /// Whether the VSync switch is on.
    pub fn vsync_on(self) -> bool {
        matches!(self, Self::Vsync)
    }

    pub fn from_vsync(on: bool) -> Self {
        if on { Self::Vsync } else { Self::Off }
    }

    /// Always an `Auto` mode: wgpu falls back to one the surface supports, where a fixed
    /// `Immediate` would be a validation error on a surface that has none.
    fn present_mode(self) -> PresentMode {
        match self {
            Self::Vsync => PresentMode::AutoVsync,
            Self::Off => PresentMode::AutoNoVsync,
        }
    }
}

/// How many frames the GPU may queue ahead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FrameQueue {
    /// One frame in flight: least input lag.
    One,
    /// Two frames: higher throughput, more lag (egui-wgpu's default, and the app's).
    #[default]
    Two,
}

impl FrameQueue {
    pub const ALL: [Self; 2] = [Self::One, Self::Two];

    fn latency(self) -> u32 {
        match self {
            Self::One => 1,
            Self::Two => 2,
        }
    }
}

/// Which wgpu backends a start should try first. Changing this needs a restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackendChoice {
    /// The platform ladder (`dx12` → `gl` → `vulkan` on Windows, and so on).
    #[default]
    Automatic,
    #[serde(rename = "dx12")]
    Dx12,
    OpenGl,
    Vulkan,
    Metal,
}

impl BackendChoice {
    /// Choices this build can start with: Automatic, and each API the platform's ladder has a rung
    /// for. A platform with one rung (macOS: Metal) has nothing to choose, so only Automatic.
    pub fn selectable() -> Vec<Self> {
        Self::selectable_in(super::ladder::LADDER)
    }

    fn selectable_in(ladder: &[Rung]) -> Vec<Self> {
        let mut choices = vec![Self::Automatic];
        if ladder.len() > 1 {
            choices.extend(
                [Self::Dx12, Self::OpenGl, Self::Vulkan, Self::Metal]
                    .into_iter()
                    .filter(|choice| {
                        let offered = choice.backends();
                        ladder.iter().any(|rung| Some(rung.backends) == offered)
                    }),
            );
        }
        choices
    }

    /// The wgpu backends to force, or `None` to keep the ladder.
    pub fn backends(self) -> Option<Backends> {
        match self {
            Self::Automatic => None,
            Self::Dx12 => Some(Backends::DX12),
            Self::OpenGl => Some(Backends::GL),
            Self::Vulkan => Some(Backends::VULKAN),
            Self::Metal => Some(Backends::METAL),
        }
    }
}

/// What Settings ▸ Graphics edits and what a start applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GraphicsPrefs {
    pub display_sync: DisplaySync,
    pub frame_queue: FrameQueue,
    pub backend: BackendChoice,
}

impl GraphicsPrefs {
    /// The egui-wgpu surface config these prefs ask for.
    pub fn surface_config(self) -> SurfaceConfig {
        SurfaceConfig {
            present_mode: self.display_sync.present_mode(),
            desired_maximum_frame_latency: Some(self.frame_queue.latency()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_what_the_app_always_did() {
        let surface = GraphicsPrefs::default().surface_config();
        assert_eq!(surface, eframe::egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT);
        assert_eq!(GraphicsPrefs::default().backend, BackendChoice::Automatic);
    }

    #[test]
    fn vsync_off_asks_for_an_automatic_mode_that_the_surface_can_fall_back_from() {
        let prefs = GraphicsPrefs {
            display_sync: DisplaySync::from_vsync(false),
            frame_queue: FrameQueue::One,
            ..GraphicsPrefs::default()
        };
        let surface = prefs.surface_config();
        assert_eq!(surface.present_mode, PresentMode::AutoNoVsync);
        assert_eq!(surface.desired_maximum_frame_latency, Some(1));
        assert!(DisplaySync::from_vsync(true).vsync_on());
    }

    #[test]
    fn the_choices_are_the_ladders_rungs_and_one_rung_leaves_nothing_to_choose() {
        let rung = |backends| Rung {
            name: "any",
            backends,
            gpu_elsewhere: None,
        };
        assert_eq!(
            BackendChoice::selectable_in(&[rung(Backends::METAL)]),
            [BackendChoice::Automatic]
        );
        assert_eq!(
            BackendChoice::selectable_in(&[
                rung(Backends::VULKAN.union(Backends::GL)),
                rung(Backends::GL),
                rung(Backends::VULKAN),
            ]),
            [
                BackendChoice::Automatic,
                BackendChoice::OpenGl,
                BackendChoice::Vulkan
            ]
        );
        // Whatever this platform offers can be put first on its own ladder.
        for choice in BackendChoice::selectable().iter().skip(1) {
            assert!(
                super::super::ladder::LADDER
                    .iter()
                    .any(|rung| Some(rung.backends) == choice.backends())
            );
        }
    }

    #[test]
    fn every_selectable_backend_forces_one_backend_and_automatic_none() {
        for choice in BackendChoice::selectable() {
            assert_eq!(
                choice.backends().is_none(),
                choice == BackendChoice::Automatic
            );
        }
    }

    #[test]
    fn round_trips_through_json() {
        let prefs = GraphicsPrefs {
            display_sync: DisplaySync::Off,
            frame_queue: FrameQueue::One,
            backend: BackendChoice::OpenGl,
        };
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(serde_json::from_str::<GraphicsPrefs>(&json).unwrap(), prefs);
    }
}
