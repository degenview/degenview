//! What the indicator picker remembers, and the sections it is left on.

use crate::model::indicators::catalog::{EntryKey, Family};
use crate::model::pine::script::ScriptType;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Where a picker is shown. The two list different sections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PickerPlace {
    Chart,
    Editor,
}

/// One sidebar row that lists indicators. The one a picker was left on is saved under these names,
/// so a renamed variant is forgotten.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Section {
    Favorites,
    /// What was used last, newest first.
    Recents,
    MyScripts,
    /// The saved scripts of one type.
    Kind(ScriptType),
    /// Built-in indicators that draw on the price pane.
    Overlays,
    /// Built-in indicators with a pane of their own.
    Panes,
    Discover,
    All,
    Family(Family),
}

/// What the indicator picker asks of whoever keeps its settings. Favorites and recents are shared by
/// every chart tab and Pine Studio, so they are read where they are shown and a star is toggled in
/// the saved list, never in a copy. A saved script's star is the script's own and not here. What
/// cannot be read is as if never saved, and what cannot be saved is lost.
pub trait IndicatorPickerPrefs: Send + Sync {
    /// The section `place`'s picker was left on, if one was chosen there.
    fn section(&self, place: PickerPlace) -> Option<Section>;
    fn set_section(&self, place: PickerPlace, section: Section);
    /// The favorite built-in and bundled indicators, in the order they were starred. Read on every
    /// frame, so the list is the one of the last read while nothing changed.
    fn favorites(&self) -> Arc<Vec<EntryKey>>;
    /// Stars `key`, or takes its star away.
    fn toggle_favorite(&self, key: &EntryKey);
    /// What was added to a chart or opened in Pine Studio, newest first.
    fn recents(&self) -> Vec<EntryKey>;
}
