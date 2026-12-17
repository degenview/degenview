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
}
