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
    /// What Doji may do: look only (`Ask`, until the user says otherwise) or also change things.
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

/// The window of the assistant: whether it is open, where it floats and how big it is. Saved as
/// the local `doji.window` setting; a Mac's screen is not another's.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowPrefs {
    pub open: bool,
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
            x: 1.0,
            y: 1.0,
            width: 380.0,
            height: 560.0,
        }
    }
}
