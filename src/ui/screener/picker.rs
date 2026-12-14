//! The indicator picker as the Screener shows it: choosing an indicator or a saved script makes it
//! the screen's script. Strategies and libraries are listed but cannot be chosen.

use super::ScreenerTab;
use crate::i18n::tr;
use crate::model::indicators::catalog::{self, CatalogEntry, Depth, EntryKey, Origin};
use crate::model::pine::bundled;
use crate::model::pine::script::ScriptType;
use crate::ui::indicator_picker::{
    Activation, Host, LIBRARY, Listing, Look, SidebarGroup, Then, Wording, YOURS, family_sections,
};
use crate::ui::pine::script_catalog;
use eframe::egui;

impl ScreenerTab {
    pub(super) fn open_picker(&mut self) {
        let current = EntryKey::of_script_id(self.host.script_id());
        self.picker.open_with(Some(current));
    }

    pub(super) fn show_picker(&mut self, ctx: &egui::Context) {
        if !self.picker.is_open() {
            return;
        }
        let scripts = script_catalog::scripts(ctx);
        // A native indicator is drawn by the chart and has no script to run.
        let entries: Vec<CatalogEntry> = catalog::all(&scripts)
            .into_iter()
            .filter(|entry| entry.origin != Origin::Native)
            .collect();
        let mut host = PickerHost {
            current: self.host.script_id().to_owned(),
            chosen: None,
        };
        let listing = Listing {
            entries: &entries,
            revision: 0,
        };
        self.picker.show(ctx, listing, &mut host);
        if let Some(id) = host.chosen {
            self.host.choose_script(&id);
            self.selected = None;
            self.editing = None;
        }
    }
}

struct PickerHost {
    current: String,
    chosen: Option<String>,
}

/// The id a screen keeps for an entry: a bundled indicator's `builtin:…`, a saved script's own.
fn script_id(entry: &CatalogEntry) -> Option<String> {
    match &entry.key {
        EntryKey::Native(_) => None,
        EntryKey::Bundled(id) => Some(format!("{}{id}", bundled::SCRIPT_ID_PREFIX)),
        EntryKey::Script(id) => Some(id.clone()),
    }
}

impl Host for PickerHost {
    fn wording(&self, total: usize) -> Wording {
        Wording {
            title: tr!("Screen with an indicator"),
            search_prompt: tr!(
                "Search {total} indicators, concepts or aliases",
                total = total
            ),
            all_title: tr!("All indicators"),
            return_hint: tr!("Use"),
            shift_return_hint: None,
            depth: Depth::Names,
        }
    }

    fn sidebar(&self) -> Vec<SidebarGroup> {
        vec![
            SidebarGroup::of(tr!("Yours"), YOURS),
            SidebarGroup::of(tr!("Library"), LIBRARY),
            SidebarGroup::of(tr!("Families"), family_sections()),
        ]
    }

    fn no_match(&self, query: &str) -> String {
        tr!("No indicators match “{query}”.", query = query)
    }

    fn look(&self, entry: &CatalogEntry) -> Look {
        let blocked = match entry.script.as_ref().map(|script| script.script_type) {
            Some(ScriptType::Strategy) => {
                Some(tr!("A strategy places orders: it has nothing to screen."))
            }
            Some(ScriptType::Library) => Some(tr!("A library draws nothing.")),
            _ => None,
        };
        Look {
            badge: (script_id(entry).as_deref() == Some(self.current.as_str()))
                .then(|| tr!("In use")),
            blocked,
            button: tr!("Screen with this"),
        }
    }

    fn activate(&mut self, entry: &CatalogEntry, _how: Activation) -> Then {
        match script_id(entry) {
            Some(id) => {
                self.chosen = Some(id);
                Then::Close
            }
            None => Then::Stay,
        }
    }

    fn set_script_favorite(&mut self, ctx: &egui::Context, id: &str, favorite: bool) {
        script_catalog::set_favorite(ctx, id, favorite);
    }
}
