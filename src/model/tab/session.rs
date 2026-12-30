//! Durable chart and special-tab session state.

use crate::model::drawings::{market::MarketDrawings, synced::SyncedDrawing};
use crate::model::tab::link::LinkColor;
use crate::model::watchlist::EntryId;
use crate::model::{ChartSyncSettings, LayoutSnapshot, PersistedChart};
use degenview_chart_core::grid::ChartColumn;
use degenview_market_core::Timeframe;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PersistedWorkspace {
    pub id: u64,
    pub timeframe: Timeframe,
    pub watchlist_visible: bool,
    /// Tabs saved before this preference was persisted showed the detail card.
    #[serde(default = "default_shows_detail")]
    pub watchlist_shows_detail: bool,
    /// The sidebar shows its list as a heatmap.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub watchlist_heatmap: bool,
    /// The list this tab's sidebar shows. Device-local; missing or deleted lists use Favorites.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watchlist_selected_list: Option<EntryId>,
    pub charts: Vec<PersistedChart>,
    pub columns: Vec<ChartColumn>,
    pub focused: Option<u64>,
    /// The id the tab's next chart or column gets. Saved because a removed chart's id is gone from
    /// `charts` but not from what refers to it. Rows from before this field have 0.
    #[serde(default)]
    pub next_id: u64,
    /// Which parts of horizontal navigation the charts share. Rows from before linked charts
    /// have none and open linked, the default.
    #[serde(default)]
    pub sync: ChartSyncSettings,
    /// The saved layout this tab has open, so a restart shows its name again instead of
    /// "Unnamed". Rows from before this field, and tabs on no layout, have none.
    #[serde(default)]
    pub active_view: Option<u64>,
    /// A title the user gave this tab, shown in place of the symbol and price. Device-local:
    /// the `tab` table never syncs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    /// The Tab Linking colour this tab is tagged with. Device-local like the title: the `tab`
    /// table never syncs. A colour this build does not know reads as not linked.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "LinkColor::lenient"
    )]
    pub link: Option<LinkColor>,
    /// What the tab last saved or opened, written only while it holds edits that are not saved,
    /// so a restart does not count them as saved. Device-local like the title.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "UnsavedBase::lenient"
    )]
    pub unsaved: Option<UnsavedBase>,
    /// What an unnamed tab shares "within the layout": there is no layout to hold it until the
    /// first save. Device-local like the title.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "lenient_shared"
    )]
    pub shared: Vec<SyncedDrawing>,
    /// The user chose "New layout" on an empty tab, so the next asset stays unnamed
    /// instead of reopening the last saved layout.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub start_blank: bool,
}

/// A row this build cannot read costs that drawing, not the tab.
fn lenient_shared<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SyncedDrawing>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .filter_map(|value| serde_json::from_value::<SyncedDrawing>(value).ok())
        .filter(SyncedDrawing::is_sound)
        .collect())
}

/// The saved state a tab's unsaved edits started from. Each part is absent when the tab has no
/// unsaved edit of that kind.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct UnsavedBase {
    /// The layout fingerprint as last saved or opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutSnapshot>,
    /// Each chart's drawings as last saved or opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawings: Option<BTreeMap<u64, MarketDrawings>>,
}

impl UnsavedBase {
    /// A base this build cannot read costs the unsaved mark, not the tab.
    fn lenient<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Self>, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).ok())
    }
}

fn default_shows_detail() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PersistedSpecialTabKind {
    Portfolio,
    Pine,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct PersistedSpecialTab {
    pub(crate) id: u64,
    pub(crate) kind: PersistedSpecialTabKind,
}

/// Untagged keeps every existing chart-tab row byte-compatible. Special tabs have a required
/// `kind`, so they cannot be mistaken for the older `PersistedWorkspace` shape.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum PersistedTab {
    Chart(Box<PersistedWorkspace>),
    Special(PersistedSpecialTab),
    /// Last, so a row this version reads never lands here.
    Unknown(UnknownTab),
}

/// A row another (newer) DegenView version wrote that this one cannot read. Kept verbatim, so
/// that version still finds it, instead of failing every save.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct UnknownTab {
    pub(crate) id: u64,
    #[serde(flatten)]
    pub(crate) rest: serde_json::Map<String, serde_json::Value>,
}

impl PersistedTab {
    pub(crate) fn id(&self) -> u64 {
        match self {
            Self::Chart(workspace) => workspace.id,
            Self::Special(tab) => tab.id,
            Self::Unknown(tab) => tab.id,
        }
    }

    pub(crate) fn workspace(&self) -> Option<&PersistedWorkspace> {
        match self {
            Self::Chart(workspace) => Some(workspace),
            _ => None,
        }
    }
}
