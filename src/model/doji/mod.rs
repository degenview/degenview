//! What the user chose for Doji, the built-in assistant. Saved as the local `doji.prefs` setting: it
//! says what the assistant may do on this Mac, so it never syncs.

use degenview_doji::chat::Mode;
use serde::{Deserialize, Serialize};

/// The key of [`DojiPrefs`].
pub const PREFS_KEY: &str = "doji.prefs";
/// The key of the saved chats (`degenview_doji::history::History`, as its own JSON text).
pub const HISTORY_KEY: &str = "doji.history";

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DojiPrefs {
    /// What Doji may do: also change things (`Act`, until the user says otherwise) or look only.
    pub mode: Mode,
    /// The user has read what a question to Doji sends to the model, and who gets it.
    pub disclosed: bool,
    /// The same, for answers through Claude Code, which goes elsewhere.
    pub claude_disclosed: bool,
    /// Whose model answers.
    pub source: Source,
    /// The model Claude Code is asked for: an alias such as `sonnet` or `opus`, or empty for its own
    /// choice.
    pub claude_model: String,
}

/// Where Doji's answers come from.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// The provider and API key of Settings ▸ AI.
    #[default]
    Api,
    /// The user's own Claude Code, signed in with their subscription.
    ClaudeCode,
}

/// The key of [`WindowPrefs`].
pub const WINDOW_KEY: &str = "doji.window";

/// Where the assistant sits while it is open.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Dock {
    /// A card over the app that is dragged and resized; it can shrink to a small ball.
    #[default]
    Floating,
    /// A panel at the right edge of the window, beside the watchlist.
    Sidebar,
    /// A window of its own, which can be used beside other programs.
    Window,
}

/// The window of the assistant: whether it is open, where it sits and how big it is. Saved as
/// the local `doji.window` setting; a computer's screen is not another's.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowPrefs {
    pub open: bool,
    pub dock: Dock,
    /// The floating card is shrunk to a ball.
    pub minimized: bool,
    /// Where the ball was left, as shares `[x, y]` of the free room (see `x` and `y` below); until
    /// it is moved it sits in the lower right, clear of the price and time scales.
    pub ball: Option<[f32; 2]>,
    /// The width of the sidebar, in points.
    pub sidebar_width: f32,
    /// Where the window sits in the room left around it, 0 (left, top) to 1 (right, bottom): it
    /// keeps its place in the window when that is resized.
    pub x: f32,
    pub y: f32,
    /// Its size in points.
    pub width: f32,
    pub height: f32,
}

impl Default for WindowPrefs {
    fn default() -> Self {
        Self {
            open: false,
            dock: Dock::Floating,
            minimized: false,
            ball: None,
            sidebar_width: 360.0,
            x: 1.0,
            y: 1.0,
            width: 380.0,
            height: 560.0,
        }
    }
}
