//! The window the user last had, kept across launches so the app opens where they left it.
//!
//! One frame is kept: grouping of tabs into windows is not persisted (a launch restores every tab
//! into one window), so the window to remember is the one the user last worked in. Its position is
//! trusted only while the displays are the ones it was saved under; otherwise the size and mode are
//! kept and the window is centered on the main screen, since a position from another arrangement
//! may now lie off every screen.

use crate::model::tab::window_frames::Layout;
use serde::{Deserialize, Serialize};

/// The `setting` key the frame is stored under. Device-local: it names this Mac's displays.
pub const KEY: &str = "window.frame";

/// How a window is shown. Minimized is not here: a window is never remembered as minimized.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    #[default]
    Normal,
    Maximized,
    Fullscreen,
    /// Full screen entered from a maximized window, which leaving it goes back to.
    FullscreenOverMaximized,
}

impl WindowMode {
    /// Whether the window is maximized, on screen or beneath full screen.
    pub fn is_maximized(self) -> bool {
        matches!(self, Self::Maximized | Self::FullscreenOverMaximized)
    }

    pub fn is_fullscreen(self) -> bool {
        matches!(self, Self::Fullscreen | Self::FullscreenOverMaximized)
    }

    /// This mode for a window that was last maximized before it: only full screen keeps what is
    /// beneath it.
    pub fn over_maximized(self) -> Self {
        match self {
            Self::Fullscreen => Self::FullscreenOverMaximized,
            other => other,
        }
    }
}

/// What a window reports about how it is shown.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WindowState {
    #[default]
    Normal,
    Minimized,
    Maximized,
    Fullscreen,
}

impl WindowState {
    /// The mode to remember, or `None` while minimized (that says nothing about what the user
    /// chose).
    pub fn mode(self) -> Option<WindowMode> {
        match self {
            Self::Normal => Some(WindowMode::Normal),
            Self::Maximized => Some(WindowMode::Maximized),
            Self::Fullscreen => Some(WindowMode::Fullscreen),
            Self::Minimized => None,
        }
    }
}

/// A saved side below this is garbage, not a window. The tab's own minimum is not applied here:
/// it depends on the tab the window opens on (a Pine Studio is smaller than a chart), so the
/// window's `min_inner_size` raises a size that is too small.
const SANE_SIDE: f32 = 200.0;

/// A window's last ordinary frame and mode. `position` and `size` are those of the window when it
/// was neither maximized, fullscreen nor minimized: the frame it returns to when the mode is left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct SavedWindow {
    /// The outer rect's top-left, in points. Missing where the platform hides it (Wayland).
    pub position: Option<[f32; 2]>,
    /// The content's size, in points.
    pub size: [f32; 2],
    pub mode: WindowMode,
    /// The displays the position belongs to. Empty where the platform cannot say.
    pub screens: Layout,
}

/// [`SavedWindow`] as written. What is beneath full screen is a field of its own: an older
/// version drops a field it does not know, but the whole frame over a mode it does not know.
#[derive(Serialize, Deserialize)]
struct Stored {
    position: Option<[f32; 2]>,
    size: [f32; 2],
    mode: WindowMode,
    #[serde(default)]
    over_maximized: bool,
    screens: Layout,
}

impl From<Stored> for SavedWindow {
    fn from(stored: Stored) -> Self {
        Self {
            position: stored.position,
            size: stored.size,
            mode: if stored.over_maximized {
                stored.mode.over_maximized()
            } else {
                stored.mode
            },
            screens: stored.screens,
        }
    }
}

impl From<SavedWindow> for Stored {
    fn from(saved: SavedWindow) -> Self {
        let over_maximized = saved.mode == WindowMode::FullscreenOverMaximized;
        Self {
            position: saved.position,
            size: saved.size,
            mode: if over_maximized {
                WindowMode::Fullscreen
            } else {
                saved.mode
            },
            over_maximized,
            screens: saved.screens,
        }
    }
}

/// Where and how a launch opens its first window.
#[derive(Clone, Debug, PartialEq)]
pub struct Restored {
    pub position: Option<[f32; 2]>,
    pub size: [f32; 2],
    pub mode: WindowMode,
}

impl SavedWindow {
    fn is_sound(&self) -> bool {
        self.position
            .iter()
            .flatten()
            .chain(&self.size)
            .all(|value| value.is_finite())
            && self.size.iter().all(|side| *side >= SANE_SIDE)
    }

    /// The first window for a launch on `screens`, whose main screen's usable area is `area`
    /// (`[x, y, width, height]`, top-left origin). `None` when what was saved cannot be used.
    pub fn restore(&self, screens: &Layout, area: Option<[f32; 4]>) -> Option<Restored> {
        if !self.is_sound() {
            return None;
        }
        let same_displays = !screens.is_empty() && *screens == self.screens;
        // On the displays it was saved on the window fits where it was, on whichever display that
        // was: no limit from the main one. On others it is brought within the main display's
        // usable area and centered, since the old position may lie off every screen.
        let (size, position) = if same_displays {
            (self.size, self.position)
        } else {
            let size = area.map_or(self.size, |[_, _, width, height]| {
                [self.size[0].min(width), self.size[1].min(height)]
            });
            let position = area.map(|[x, y, width, height]| {
                [x + (width - size[0]) / 2.0, y + (height - size[1]) / 2.0]
            });
            (size, position)
        };
        Some(Restored {
            position,
            size,
            mode: self.mode,
        })
    }

    /// The state to keep after seeing a window in `state` with `frame` (position, size): its
    /// ordinary frame is replaced only while it is shown normally, and nothing changes while it
    /// is minimized.
    pub fn observe(
        previous: Option<&Self>,
        state: WindowState,
        frame: (Option<[f32; 2]>, [f32; 2]),
        screens: &Layout,
    ) -> Option<Self> {
        let mode = state.mode()?;
        match (mode, previous) {
            (WindowMode::Normal, _) => Some(Self {
                position: frame.0,
                size: frame.1,
                mode,
                screens: screens.clone(),
            }),
            // Maximized or fullscreen: the frame to come back to is the last ordinary one. With
            // none (the launch opened this way), the window's own frame stands in for it.
            (_, Some(previous)) => Some(Self {
                mode,
                ..previous.clone()
            }),
            (_, None) => Some(Self {
                position: frame.0,
                size: frame.1,
                mode,
                screens: screens.clone(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screens() -> Layout {
        vec![[0, 0, 1512, 982]]
    }

    fn saved() -> SavedWindow {
        SavedWindow {
            position: Some([120.0, 80.0]),
            size: [1300.0, 800.0],
            mode: WindowMode::Normal,
            screens: screens(),
        }
    }

    const AREA: Option<[f32; 4]> = Some([0.0, 38.0, 1512.0, 944.0]);

    #[test]
    fn the_same_displays_put_the_window_where_it_was() {
        let restored = saved().restore(&screens(), AREA).expect("usable");
        assert_eq!(restored.position, Some([120.0, 80.0]));
        assert_eq!(restored.size, [1300.0, 800.0]);
        assert_eq!(restored.mode, WindowMode::Normal);
    }

    #[test]
    fn other_displays_center_the_window_on_the_main_screen() {
        let now = vec![[0, 0, 1280, 800]];
        let restored = saved()
            .restore(&now, Some([0.0, 25.0, 1280.0, 775.0]))
            .expect("usable");
        // Bigger than the screen's usable area: shrunk to it, then centered.
        assert_eq!(restored.size, [1280.0, 775.0]);
        assert_eq!(restored.position, Some([0.0, 25.0]));
    }

    #[test]
    fn where_the_platform_cannot_say_only_size_and_mode_return() {
        let blind = SavedWindow {
            screens: Vec::new(),
            ..saved()
        };
        let restored = blind.restore(&Vec::new(), None).expect("usable");
        assert_eq!(restored.position, None);
        assert_eq!(restored.size, [1300.0, 800.0]);
    }

    #[test]
    fn a_window_whose_position_is_hidden_keeps_its_size_and_mode() {
        let wayland = SavedWindow::observe(
            None,
            WindowState::Normal,
            (None, [1300.0, 800.0]),
            &Vec::new(),
        )
        .expect("normal");
        assert_eq!(wayland.position, None);
        let restored = wayland.restore(&Vec::new(), None).expect("usable");
        assert_eq!(restored.position, None);
        assert_eq!(restored.size, [1300.0, 800.0]);
    }

    #[test]
    fn on_the_same_displays_the_size_is_not_limited_to_the_main_one() {
        // Saved on a large external display: bigger than the main display's usable area.
        let big = SavedWindow {
            position: Some([2600.0, 40.0]),
            size: [2200.0, 1200.0],
            screens: screens(),
            ..saved()
        };
        let restored = big.restore(&screens(), AREA).expect("usable");
        assert_eq!(restored.size, [2200.0, 1200.0]);
        assert_eq!(restored.position, Some([2600.0, 40.0]));
    }

    #[test]
    fn a_small_size_is_kept_for_the_tab_to_raise_to_its_own_minimum() {
        let pine = SavedWindow {
            size: [700.0, 500.0],
            ..saved()
        };
        let restored = pine.restore(&screens(), AREA).expect("usable");
        assert_eq!(restored.size, [700.0, 500.0]);
    }

    #[test]
    fn garbage_is_not_restored() {
        for bad in [
            SavedWindow {
                size: [f32::NAN, 800.0],
                ..saved()
            },
            SavedWindow {
                position: Some([f32::INFINITY, 0.0]),
                ..saved()
            },
            SavedWindow {
                size: [0.0, 800.0],
                ..saved()
            },
            SavedWindow {
                size: [20.0, 20.0],
                ..saved()
            },
        ] {
            assert_eq!(bad.restore(&screens(), AREA), None);
        }
    }

    #[test]
    fn a_fullscreen_window_remembers_the_frame_it_leaves_to() {
        let normal = SavedWindow::observe(
            None,
            WindowState::Normal,
            (Some([120.0, 80.0]), [1300.0, 800.0]),
            &screens(),
        )
        .expect("normal");
        let full = SavedWindow::observe(
            Some(&normal),
            WindowState::Fullscreen,
            (Some([0.0, 0.0]), [1512.0, 982.0]),
            &screens(),
        )
        .expect("fullscreen");
        assert_eq!(full.mode, WindowMode::Fullscreen);
        assert_eq!(full.position, Some([120.0, 80.0]));
        assert_eq!(full.size, [1300.0, 800.0]);
    }

    #[test]
    fn leaving_a_mode_takes_the_new_frame() {
        let full = SavedWindow {
            mode: WindowMode::Maximized,
            ..saved()
        };
        let back = SavedWindow::observe(
            Some(&full),
            WindowState::Normal,
            (Some([10.0, 20.0]), [1000.0, 700.0]),
            &screens(),
        )
        .expect("normal");
        assert_eq!(back.mode, WindowMode::Normal);
        assert_eq!(back.size, [1000.0, 700.0]);
    }

    #[test]
    fn a_minimized_window_changes_nothing() {
        let kept = saved();
        assert_eq!(
            SavedWindow::observe(
                Some(&kept),
                WindowState::Minimized,
                (Some([0.0, 0.0]), [10.0, 10.0]),
                &screens()
            ),
            None
        );
    }

    #[test]
    fn a_launch_that_opens_maximized_keeps_its_own_frame_as_the_one_to_return_to() {
        let seen = SavedWindow::observe(
            None,
            WindowState::Maximized,
            (Some([0.0, 38.0]), [1512.0, 944.0]),
            &screens(),
        )
        .expect("maximized");
        assert_eq!(seen.mode, WindowMode::Maximized);
        assert_eq!(seen.size, [1512.0, 944.0]);
    }

    #[test]
    fn it_round_trips_through_json() {
        let json = serde_json::to_string(&saved()).expect("encode");
        assert_eq!(
            serde_json::from_str::<SavedWindow>(&json).expect("decode"),
            saved()
        );
        // Full screen is written as a mode every version reads.
        let over = SavedWindow {
            mode: WindowMode::FullscreenOverMaximized,
            ..saved()
        };
        let json = serde_json::to_value(&over).expect("encode");
        assert_eq!(json["mode"], "fullscreen");
        assert_eq!(
            serde_json::from_value::<SavedWindow>(json).expect("decode"),
            over
        );
    }
}
