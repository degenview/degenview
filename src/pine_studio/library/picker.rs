//! The indicator picker as Pine Studio shows it: the person's scripts, libraries included, then the
//! indicators bundled with the app. Choosing a script opens it; choosing a bundled indicator saves
//! a copy to edit and opens that. A card's right-click menu is what can be done to the script, and
//! the footer has New Script and the community link.
//!
//! The modal itself is `ui::indicator_picker`; see `docs/indicator-picker.md`.

use super::empty_library;
use super::script_actions::script_groups;
use crate::i18n::tr;
use crate::model::indicators::catalog::{self, CatalogEntry, Depth, EntryKey, Origin};
use crate::model::picker::indicator::PickerPlace;
use crate::model::pine::bundled::{self, BundledIndicator};
use crate::model::pine::script::{LocalScript, ScriptId, ScriptType};
use crate::pine_studio::commands::Cmd;
use crate::store::SharedStore;
use crate::ui::icons::{self, Icon};
use crate::ui::indicator_picker::{
    Activation, BUILT_IN, Host, IndicatorPicker, LIBRARY, Listing, Look, Section, SidebarGroup,
    Then, Wording, YOURS, family_sections,
};
use crate::ui::shortcut;
use crate::ui::{kit, theme};
use eframe::egui::{self, CursorIcon, Id, Rect, Response, Sense, Ui, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub(in crate::pine_studio) const COMMUNITY_URL: &str = "https://www.tradingview.com/scripts/";

/// The person's copy of a bundled indicator, if they have one they have not changed.
pub(in crate::pine_studio) fn copy_of<'a>(
    indicator: &BundledIndicator,
    scripts: &'a [LocalScript],
) -> Option<&'a LocalScript> {
    let source = indicator.source.trim_end();
    scripts
        .iter()
        .find(|script| script.source.trim_end() == source)
}

/// What the listing reads of a library, without its sources: when this is the same the listing
/// is, since a script's source changes only when it is saved, which moves its modified time.
fn signature(scripts: &[LocalScript]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for script in scripts {
        (
            &script.id,
            &script.name,
            script.script_type,
            script.is_favorite,
            script.modified_at_ms,
        )
            .hash(&mut hasher);
    }
    hasher.finish()
}

/// The listing for one state of the library, kept while the library does not change.
#[derive(Clone)]
struct Cached {
    signature: u64,
    entries: Arc<Vec<CatalogEntry>>,
    /// Bundled indicator id to the person's unchanged copy of it.
    copies: Arc<HashMap<&'static str, ScriptId>>,
}

impl Cached {
    fn of(scripts: &[LocalScript], signature: u64) -> Self {
        let mut newest: Vec<&LocalScript> = scripts.iter().collect();
        newest.sort_by_key(|script| std::cmp::Reverse(script.modified_at_ms));
        let newest: Vec<Arc<LocalScript>> = newest.into_iter().cloned().map(Arc::new).collect();
        // The person's own come first, so a search and Return open theirs. A native indicator has
        // no source to edit.
        let (mut entries, built_in): (Vec<_>, Vec<_>) = catalog::all(&newest)
            .into_iter()
            .partition(|entry| entry.origin == Origin::Script);
        entries.extend(
            built_in
                .into_iter()
                .filter(|entry| entry.origin == Origin::Bundled),
        );
        let copies = bundled::ALL
            .iter()
            .filter_map(|indicator| {
                copy_of(indicator, scripts).map(|copy| (indicator.id, copy.id.clone()))
            })
            .collect();
        Self {
            signature,
            entries: Arc::new(entries),
            copies: Arc::new(copies),
        }
    }
}

pub(in crate::pine_studio) struct Picker {
    view: IndicatorPicker,
    cached: Option<Cached>,
}

impl Picker {
    /// `studio` tells this picker's widgets from another window's.
    pub fn new(store: SharedStore, studio: u64) -> Self {
        Self {
            view: IndicatorPicker::new(
                store,
                PickerPlace::Editor,
                Id::unique(("script_picker", studio)),
            ),
            cached: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.view.is_open()
    }

    /// Shows the picker where it was left, with the script in the editor picked out if it is
    /// listed there.
    pub fn open(&mut self, open_id: Option<&str>) {
        self.cached = None;
        self.view
            .open_with(open_id.map(|id| EntryKey::Script(id.to_owned())));
    }

    pub fn close(&mut self) {
        self.view.close();
    }

    #[cfg(test)]
    pub fn open_section(&mut self, section: Section) {
        self.cached = None;
        self.view.open_on(section);
    }

    fn listing(&mut self, scripts: &[LocalScript]) -> Cached {
        let signature = signature(scripts);
        match &self.cached {
            Some(cached) if cached.signature == signature => cached.clone(),
            _ => self.cached.insert(Cached::of(scripts, signature)).clone(),
        }
    }

    /// Shows the picker while it is open. `open_id` is the script in the editor.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        scripts: &[LocalScript],
        open_id: Option<&str>,
        cmds: &mut Vec<Cmd>,
    ) {
        if !self.view.is_open() {
            return;
        }
        let cached = self.listing(scripts);
        let mut host = EditorHost {
            copies: &cached.copies,
            open_id,
            has_scripts: !scripts.is_empty(),
            cmds,
        };
        let listing = Listing {
            entries: &cached.entries,
            revision: cached.signature,
            loading: false,
        };
        self.view.show(ctx, listing, &mut host);
    }
}

struct EditorHost<'a> {
    copies: &'a HashMap<&'static str, ScriptId>,
    open_id: Option<&'a str>,
    has_scripts: bool,
    cmds: &'a mut Vec<Cmd>,
}

impl EditorHost<'_> {
    /// The script an entry opens as things stand: itself, or the person's copy of it.
    fn script_of<'a>(&'a self, entry: &'a CatalogEntry) -> Option<&'a str> {
        match &entry.key {
            EntryKey::Script(id) => Some(id),
            EntryKey::Bundled(id) => self.copies.get(id).map(String::as_str),
            EntryKey::Native(_) => None,
        }
    }
}

impl Host for EditorHost<'_> {
    fn wording(&self, total: usize) -> Wording {
        Wording {
            title: tr!("Scripts"),
            search_prompt: tr!("Search {total} scripts, names and code", total = total),
            all_title: tr!("All scripts"),
            return_hint: tr!("Open"),
            shift_return_hint: None,
            depth: Depth::Sources,
        }
    }

    fn sidebar(&self) -> Vec<SidebarGroup> {
        let kinds = [
            ScriptType::Indicator,
            ScriptType::Strategy,
            ScriptType::Library,
        ];
        vec![
            SidebarGroup::of(
                tr!("Yours"),
                YOURS.into_iter().chain(kinds.map(Section::Kind)),
            ),
            SidebarGroup::of(tr!("Built-in"), BUILT_IN),
            SidebarGroup::of(tr!("Library"), LIBRARY),
            SidebarGroup::of(tr!("Families"), family_sections()),
        ]
    }

    fn no_match(&self, query: &str) -> String {
        tr!(
            "No script's name or code contains “{query}”.",
            query = query
        )
    }

    fn look(&self, entry: &CatalogEntry) -> Look {
        let script = self.script_of(entry);
        let button = match (&entry.key, script) {
            (EntryKey::Bundled(_), Some(_)) => tr!("Open your copy"),
            (EntryKey::Bundled(_), None) => tr!("Edit a copy"),
            _ => tr!("Open"),
        };
        Look {
            badge: (script.is_some() && script == self.open_id).then(|| tr!("In editor")),
            blocked: None,
            button,
        }
    }

    fn activate(&mut self, entry: &CatalogEntry, _how: Activation) -> Then {
        match &entry.key {
            EntryKey::Script(id) => self.cmds.push(Cmd::Select(id.clone())),
            EntryKey::Bundled(id) => {
                if let Some(indicator) = bundled::find(id) {
                    self.cmds.push(Cmd::OpenBundled(indicator));
                }
            }
            EntryKey::Native(_) => return Then::Stay,
        }
        Then::Close
    }

    fn set_script_favorite(&mut self, _ctx: &egui::Context, id: &str, _favorite: bool) {
        self.cmds.push(Cmd::ToggleFavorite(id.to_owned()));
    }

    fn card_menu(&mut self, ui: &mut Ui, card: &Response, entry: &CatalogEntry) -> Then {
        let Some(script) = &entry.script else {
            return Then::Stay;
        };
        let show_in = crate::platform::show_in_file_manager();
        let groups = script_groups(script.script_type, script.is_favorite, show_in);
        let rows: Vec<(&str, Option<&str>)> = groups
            .iter()
            .flatten()
            .map(|row| (row.label, None))
            .collect();
        let mut then = Then::Stay;
        kit::fitted_context_menu(ui, card, &rows, |ui| {
            for (index, group) in groups.iter().enumerate() {
                if index > 0 {
                    kit::menu_separator(ui);
                }
                for row in group {
                    if kit::menu_item(ui, row.icon, row.label, true, row.destructive) {
                        self.cmds.push(row.action.command(&script.id));
                        // The rest take the person elsewhere (a sheet, another script).
                        if !row.action.stays_in_list() {
                            then = Then::Close;
                        }
                        ui.close();
                    }
                }
            }
        });
        then
    }

    fn footer(&mut self, ui: &mut Ui) -> Then {
        let mut then = Then::Stay;
        let new = kit::push_button(ui, Some(Icon::Plus), tr!("New Script"), true)
            .on_hover_text(shortcut::NEW_SCRIPT.hint(tr!("Create a new script")));
        if new.clicked() {
            self.cmds.push(Cmd::NewScript);
            then = Then::Close;
        }
        ui.add_space(4.0);
        community_link(ui);
        ui.add_space(12.0);
        then
    }

    fn empty(&mut self, ui: &mut Ui, section: Section) -> bool {
        if self.has_scripts || !matches!(section, Section::MyScripts | Section::Kind(_)) {
            return false;
        }
        empty_library::short(ui, self.cmds);
        true
    }
}

/// "Community scripts" with a leading arrow glyph; opens the TradingView scripts page.
fn community_link(ui: &mut Ui) {
    let color = theme::text_secondary();
    let label = kit::galley(
        ui,
        tr!("Community scripts"),
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        color,
        f32::INFINITY,
    );
    let (rect, response) =
        ui.allocate_exact_size(vec2(label.size().x + 14.0, 24.0), Sense::click());
    let response = response.on_hover_text(tr!("Browse community scripts on TradingView"));
    let color = if response.hovered() {
        theme::text_primary()
    } else {
        color
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.min.x + 5.0, rect.center().y), Vec2::splat(10.0)),
        Icon::ArrowUpRightSquare,
        color,
    );
    ui.painter().galley(
        pos2(rect.min.x + 14.0, rect.center().y - label.size().y / 2.0),
        label,
        color,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(COMMUNITY_URL));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::pine::script_catalog::sample;

    fn script(id: &str, name: &str, modified: i64) -> LocalScript {
        LocalScript {
            modified_at_ms: modified,
            ..sample(id, name, ScriptType::Indicator)
        }
    }

    #[test]
    fn your_scripts_come_newest_first_then_the_bundled_ones_and_no_native() {
        let scripts = [
            script("a", "Older", 1),
            script("b", "Newer", 2),
            LocalScript {
                script_type: ScriptType::Library,
                ..script("c", "Helpers", 0)
            },
        ];
        let listed = Cached::of(&scripts, 0).entries;
        let titles: Vec<&str> = listed.iter().map(|entry| entry.title.as_str()).collect();
        assert_eq!(titles[..3], ["Newer", "Older", "Helpers"]);
        assert_eq!(listed.len(), 3 + bundled::ALL.len());
        assert!(listed.iter().all(|entry| entry.origin != Origin::Native));
    }

    #[test]
    fn a_search_finds_your_script_before_the_bundled_one_of_the_same_name() {
        let scripts = [script("a", "RSI Zones", 1)];
        let listed = Cached::of(&scripts, 0).entries;
        let found = catalog::search(&listed, "rsi", Depth::Sources);
        assert_eq!(found[0].title, "RSI Zones");
    }

    #[test]
    fn only_an_unchanged_copy_counts_as_a_copy() {
        let rsi = bundled::find("rsi").unwrap();
        let mut scripts = vec![LocalScript {
            source: rsi.source.to_owned(),
            ..script("a", "My RSI", 1)
        }];
        assert_eq!(copy_of(rsi, &scripts).map(|s| s.id.as_str()), Some("a"));
        assert_eq!(
            Cached::of(&scripts, 0)
                .copies
                .get("rsi")
                .map(String::as_str),
            Some("a")
        );
        scripts[0].source.push_str("plot(close)\n");
        assert!(copy_of(rsi, &scripts).is_none());
    }

    #[test]
    fn the_listing_is_made_again_only_when_the_library_changes() {
        let store = Arc::new(std::sync::Mutex::new(
            crate::store::Store::open_in_memory().expect("open"),
        ));
        let mut picker = Picker::new(store, 1);
        let mut scripts = vec![script("a", "Alpha", 1)];
        let first = picker.listing(&scripts).entries;
        assert!(Arc::ptr_eq(&first, &picker.listing(&scripts).entries));
        // A script saved with other text has a newer modified time; a rename or a star counts too.
        scripts[0].is_favorite = true;
        assert!(!Arc::ptr_eq(&first, &picker.listing(&scripts).entries));
    }
}
