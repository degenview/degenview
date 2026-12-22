//! Persistence and mutation for the tab's watchlists. Lists live in the `watchlist`
//! document table; per-market flags live in `watchlist.flags` and per-list symbol display choices
//! live in `watchlist.symbolDisplay`.

use crate::model::watchlist::layout::{Flags, natural_cmp};
use crate::model::watchlist::text::ImportReport;
use crate::model::watchlist::{
    EntryId, ListStep, MAX_LISTS, Watchlist, WatchlistColumn, WatchlistError, WatchlistFlag,
    WatchlistInstrument, WatchlistSort, WatchlistSymbolDisplay,
};
use crate::store::{Document, SharedStore};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, InstrumentId};
use std::collections::HashMap;

const SYMBOL_DISPLAY_KEY: &str = "watchlist.symbolDisplay";
type SymbolDisplays = HashMap<String, WatchlistSymbolDisplay>;

impl Document for Watchlist {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

/// Where in a list a market goes.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum Place {
    /// At the end of the list, which is the end of its last section.
    #[default]
    End,
    /// Before the first section, with the markets that belong to none.
    Top,
    /// At the end of a section, named by its id or its title.
    Section(String),
}

/// Everything one [`WatchlistStore::edit_list`] may change, applied in this order: the list's
/// name, new sections, renamed sections, removals, moves, additions, deleted sections. Sections
/// are named by id or title (see [`Watchlist::resolve_section`]), so a section made by this
/// very change can be used by the moves and additions after it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ListChanges {
    pub rename: Option<String>,
    pub add_sections: Vec<String>,
    /// `(section, new title)`.
    pub rename_sections: Vec<(String, String)>,
    pub remove: Vec<InstrumentId>,
    pub moves: Vec<(InstrumentId, Place)>,
    pub add: Vec<(WatchlistInstrument, Place)>,
    /// Removes the header only: its markets join the section above, or the top.
    pub delete_sections: Vec<String>,
}

/// What [`WatchlistStore::edit_list`] did, market by market.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ListEdit {
    pub added: Vec<InstrumentId>,
    pub already_present: Vec<InstrumentId>,
    pub removed: Vec<InstrumentId>,
    /// Markets asked to be removed or moved that are not in the list.
    pub not_present: Vec<InstrumentId>,
    pub renamed: bool,
    pub moved: Vec<InstrumentId>,
    pub sections_added: Vec<String>,
    pub sections_renamed: Vec<String>,
    pub sections_deleted: Vec<String>,
    /// The ids of the headers that went.
    pub headers_deleted: Vec<EntryId>,
}

/// [`WatchlistStore::edit_list`] on one list.
fn apply_changes(list: &mut Watchlist, changes: &ListChanges) -> Result<ListEdit, WatchlistError> {
    let mut edit = ListEdit::default();
    if let Some(name) = &changes.rename {
        let name = Watchlist::validated(name)?;
        edit.renamed = list.name != name;
        list.name = name;
    }
    for title in &changes.add_sections {
        let section = list.add_section(title, None)?;
        edit.sections_added.push(section.title);
    }
    for (reference, title) in &changes.rename_sections {
        let section = list.resolve_section(reference)?;
        list.rename_section(section, title)?;
        edit.sections_renamed.push(Watchlist::validated(title)?);
    }
    for instrument in &changes.remove {
        if list.remove_instrument(instrument) {
            edit.removed.push(instrument.clone());
        } else {
            edit.not_present.push(instrument.clone());
        }
    }
    for (instrument, place) in &changes.moves {
        let Some(entry) = list.entry_for(instrument).map(|item| item.id) else {
            edit.not_present.push(instrument.clone());
            continue;
        };
        let section = match place {
            Place::Section(reference) => Some(list.resolve_section(reference)?),
            Place::Top | Place::End => None,
        };
        list.move_instrument(entry, section)?;
        edit.moved.push(instrument.clone());
    }
    for (item, place) in &changes.add {
        if list.contains(&item.instrument) {
            edit.already_present.push(item.instrument.clone());
            continue;
        }
        let instrument = item.instrument.clone();
        let entry = item.id;
        match place {
            Place::End => list.add(item.clone(), None)?,
            Place::Top => {
                list.add(item.clone(), None)?;
                list.move_instrument(entry, None)?;
            }
            Place::Section(reference) => {
                let section = list.resolve_section(reference)?;
                list.add(item.clone(), Some(section))?;
            }
        }
        edit.added.push(instrument);
    }
    for reference in &changes.delete_sections {
        let section = list.resolve_section(reference)?;
        list.delete_section(section)?;
        edit.headers_deleted.push(section);
        edit.sections_deleted.push(reference.trim().to_owned());
    }
    Ok(edit)
}

/// What [`WatchlistStore::edit_list`] would do to `list`, without doing it: what a question about
/// the change names.
pub fn preview_edit(list: &Watchlist, changes: &ListChanges) -> Result<ListEdit, WatchlistError> {
    apply_changes(&mut list.clone(), changes)
}

pub struct WatchlistStore {
    store: SharedStore,
    lists: Vec<Watchlist>,
    flags: Flags,
    symbol_displays: SymbolDisplays,
    /// What is stored could not be read: nothing is written over it, and the sidebar says so in
    /// place of the lists.
    load_failed: bool,
    /// Why the last save failed, until it is dismissed. A failed load is not one.
    save_error: Option<String>,
}

/// The sidebar explains a failed load in words of its own; the database's are for whoever looks
/// into it.
fn log_load_error(error: &dyn std::fmt::Display) {
    eprintln!("DegenView: could not load the watchlists: {error}");
}

fn apply_symbol_displays(lists: &mut [Watchlist], displays: &SymbolDisplays) {
    for list in lists {
        list.display.symbol_display = displays
            .get(&list.id.to_string())
            .copied()
            .unwrap_or_default();
    }
}

/// Flags saved under a spelling `InstrumentId::key` no longer uses (`BINANCE:BTC`) move to the
/// market's key; a flag already on that key wins. Returns whether any moved.
fn respell_flags(flags: Flags) -> (Flags, bool) {
    let mut respelled = Flags::new();
    let mut moved = false;
    let mut later = Vec::new();
    for (key, flag) in flags {
        match InstrumentId::rekey(&key) {
            Some(current) if current != key => {
                moved = true;
                later.push((current, flag));
            }
            _ => {
                respelled.insert(key, flag);
            }
        }
    }
    for (key, flag) in later {
        respelled.entry(key).or_insert(flag);
    }
    (respelled, moved)
}

impl WatchlistStore {
    pub fn new(store: SharedStore) -> Self {
        let (mut lists, flags, symbol_displays, load_error) = {
            let store = lock(&store);
            let loaded = store.documents_strict::<Watchlist>("watchlist");
            let loaded_flags = store.setting_strict::<Flags>("watchlist.flags");
            let loaded_displays = store.setting_strict::<SymbolDisplays>(SYMBOL_DISPLAY_KEY);
            let error = loaded
                .as_ref()
                .err()
                .map(ToString::to_string)
                .or_else(|| loaded_flags.as_ref().err().map(ToString::to_string))
                .or_else(|| loaded_displays.as_ref().err().map(ToString::to_string));
            (
                loaded.unwrap_or_default(),
                loaded_flags.unwrap_or_default().unwrap_or_default(),
                loaded_displays.unwrap_or_default().unwrap_or_default(),
                error,
            )
        };
        if let Some(error) = &load_error {
            log_load_error(error);
        }
        let had_favorites = lists.iter().any(|list| list.is_favorites);
        if !had_favorites {
            let mut favorites = Watchlist::new("Favorites");
            favorites.is_favorites = true;
            lists.push(favorites);
        }
        apply_symbol_displays(&mut lists, &symbol_displays);
        let (flags, flags_respelled) = respell_flags(flags);
        let mut this = Self {
            store,
            lists,
            flags,
            symbol_displays,
            load_failed: load_error.is_some(),
            save_error: None,
        };
        if !this.load_failed {
            let repaired = this.repair();
            if !had_favorites || repaired {
                this.persist();
            }
            if flags_respelled {
                this.persist_flags();
            }
        }
        this
    }

    pub fn lists(&self) -> &[Watchlist] {
        &self.lists
    }

    pub fn flags(&self) -> &Flags {
        &self.flags
    }

    /// Takes the lists and flags from the store again, discarding what is held in memory. Used
    /// after another process or iCloud Sync wrote them: this store otherwise writes back from its
    /// own copy and would undo that change on the next edit.
    pub fn reload(&mut self) {
        let (loaded, loaded_flags, loaded_displays) = {
            let store = lock(&self.store);
            (
                store.documents_strict::<Watchlist>("watchlist"),
                store.setting_strict::<Flags>("watchlist.flags"),
                store.setting_strict::<SymbolDisplays>(SYMBOL_DISPLAY_KEY),
            )
        };
        let error = loaded
            .as_ref()
            .err()
            .map(ToString::to_string)
            .or_else(|| loaded_flags.as_ref().err().map(ToString::to_string))
            .or_else(|| loaded_displays.as_ref().err().map(ToString::to_string));
        if let Some(error) = error {
            // Keep what is in memory and refuse writes, as at startup.
            log_load_error(&error);
            self.load_failed = true;
            return;
        }
        let mut lists = loaded.unwrap_or_default();
        // Read under today's keys but not written back: a device on an older build respells
        // them again as it takes them from sync, and the two would rewrite each other for as
        // long as both run. The next change to a flag, or the next start, saves these.
        let (flags, _) = respell_flags(loaded_flags.unwrap_or_default().unwrap_or_default());
        let symbol_displays = loaded_displays.unwrap_or_default().unwrap_or_default();
        self.flags = flags;
        self.symbol_displays = symbol_displays;
        self.load_failed = false;
        self.save_error = None;
        let had_favorites = lists.iter().any(|list| list.is_favorites);
        if !had_favorites {
            let mut favorites = Watchlist::new("Favorites");
            favorites.is_favorites = true;
            lists.push(favorites);
        }
        apply_symbol_displays(&mut lists, &self.symbol_displays);
        self.lists = lists;
        let repaired = self.repair();
        if !had_favorites || repaired {
            self.persist();
        }
    }

    /// Puts stored lists right where they can be without losing anything the user chose: a
    /// second Favorites list becomes an ordinary one, rows saved when `BTC` and `BTCUSDT`
    /// were two markets are one now (the first stays), and a repeated row id gets a new one.
    /// Returns whether anything changed.
    fn repair(&mut self) -> bool {
        let mut any = false;
        let mut seen_favorites = false;
        for list in &mut self.lists {
            if list.is_favorites {
                if seen_favorites {
                    list.is_favorites = false;
                    any = true;
                }
                seen_favorites = true;
            }
            any |= list.repair();
        }
        any
    }

    pub fn load_failed(&self) -> bool {
        self.load_failed
    }

    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    pub fn clear_save_error(&mut self) {
        self.save_error = None;
    }

    fn persist(&mut self) -> bool {
        if self.load_failed {
            return false;
        }
        let store = lock(&self.store);
        match store.replace_documents("watchlist", &self.lists) {
            Ok(()) => true,
            Err(error) => {
                self.save_error = Some(format!("Could not save watchlists: {error}"));
                match store.documents_strict::<Watchlist>("watchlist") {
                    Ok(mut lists) => {
                        if !lists.iter().any(|list| list.is_favorites) {
                            let mut favorites = Watchlist::new("Favorites");
                            favorites.is_favorites = true;
                            lists.push(favorites);
                        }
                        apply_symbol_displays(&mut lists, &self.symbol_displays);
                        self.lists = lists;
                    }
                    Err(error) => {
                        log_load_error(&error);
                        self.load_failed = true;
                    }
                }
                false
            }
        }
    }

    fn persist_flags(&mut self) {
        if self.load_failed {
            return;
        }
        let store = lock(&self.store);
        if let Err(error) = store.set_setting("watchlist.flags", &self.flags) {
            self.save_error = Some(format!("Could not save watchlist flags: {error}"));
            match store.setting_strict::<Flags>("watchlist.flags") {
                Ok(flags) => self.flags = flags.unwrap_or_default(),
                Err(error) => {
                    log_load_error(&error);
                    self.load_failed = true;
                }
            }
        }
    }

    fn persist_symbol_displays(&mut self) -> bool {
        if self.load_failed {
            return false;
        }
        let store = lock(&self.store);
        match store.set_setting(SYMBOL_DISPLAY_KEY, &self.symbol_displays) {
            Ok(()) => true,
            Err(error) => {
                self.save_error = Some(format!("Could not save watchlist display: {error}"));
                match store.setting_strict::<SymbolDisplays>(SYMBOL_DISPLAY_KEY) {
                    Ok(displays) => {
                        self.symbol_displays = displays.unwrap_or_default();
                        apply_symbol_displays(&mut self.lists, &self.symbol_displays);
                    }
                    Err(error) => {
                        log_load_error(&error);
                        self.load_failed = true;
                    }
                }
                false
            }
        }
    }

    /// The Favorites list id (always present after construction).
    pub fn favorites(&self) -> EntryId {
        self.lists
            .iter()
            .find(|list| list.is_favorites)
            .map(|list| list.id)
            .unwrap_or_else(|| self.lists[0].id)
    }

    /// Runs `change` on a copy of one list; when it differs from the stored list, keeps it
    /// (stamping `updated_at_ms` for `edit`s of content) and saves. A change that fails
    /// leaves the lists as they were, and one that changes nothing writes nothing. Returns
    /// whether the list changed.
    fn modify(
        &mut self,
        id: EntryId,
        edit: bool,
        change: impl FnOnce(&mut Watchlist) -> Result<(), WatchlistError>,
    ) -> Result<bool, WatchlistError> {
        if self.load_failed {
            return Err(WatchlistError::PersistenceUnavailable);
        }
        let index = self
            .lists
            .iter()
            .position(|list| list.id == id)
            .ok_or(WatchlistError::NotFound)?;
        let mut candidate = self.lists[index].clone();
        change(&mut candidate)?;
        if candidate == self.lists[index] {
            return Ok(false);
        }
        if edit {
            candidate.touch();
        }
        self.lists[index] = candidate;
        if self.persist() {
            Ok(true)
        } else {
            Err(WatchlistError::SaveFailed)
        }
    }

    // MARK: Lists

    pub fn create_list(
        &mut self,
        name: &str,
        with: Option<WatchlistInstrument>,
    ) -> Result<EntryId, WatchlistError> {
        let mut list = Watchlist::new(name);
        if let Some(item) = with {
            // A market already refused (a card, say) still gets its list.
            let _ = list.add(item, None);
        }
        self.insert(list)
    }

    /// Keeps lists built elsewhere (an import) under their own names, saved together. One whose
    /// name no list may have, or that there is no room for, fails alone; a save that fails, fails
    /// all of them.
    pub fn add_lists(&mut self, lists: Vec<Watchlist>) -> Vec<Result<EntryId, WatchlistError>> {
        let mut answers: Vec<_> = lists.into_iter().map(|list| self.append(list)).collect();
        if answers.iter().any(Result::is_ok) && !self.persist() {
            for answer in answers.iter_mut().filter(|answer| answer.is_ok()) {
                *answer = Err(WatchlistError::SaveFailed);
            }
        }
        answers
    }

    /// Adds one new list and saves it.
    fn insert(&mut self, list: Watchlist) -> Result<EntryId, WatchlistError> {
        let id = self.append(list)?;
        if self.persist() {
            Ok(id)
        } else {
            Err(WatchlistError::SaveFailed)
        }
    }

    /// The one way a list gets in: there is room for it and its name may be a list's. Not yet
    /// saved.
    fn append(&mut self, mut list: Watchlist) -> Result<EntryId, WatchlistError> {
        if self.load_failed {
            return Err(WatchlistError::PersistenceUnavailable);
        }
        if self.lists.len() >= MAX_LISTS {
            return Err(WatchlistError::TooManyLists);
        }
        list.name = Watchlist::validated(&list.name)?;
        let id = list.id;
        self.lists.push(list);
        Ok(id)
    }

    pub fn rename_list(&mut self, id: EntryId, name: &str) -> Result<bool, WatchlistError> {
        let name = Watchlist::validated(name)?;
        self.modify(id, true, |list| {
            list.name = name;
            Ok(())
        })
    }

    pub fn duplicate_list(&mut self, id: EntryId, name: &str) -> Result<EntryId, WatchlistError> {
        let copy = self
            .lists
            .iter()
            .find(|list| list.id == id)
            .map(|list| list.duplicated(name))
            .ok_or(WatchlistError::NotFound)?;
        let display = copy.display.symbol_display;
        let new_id = self.insert(copy)?;
        if display != WatchlistSymbolDisplay::default() {
            self.symbol_displays.insert(new_id.to_string(), display);
            let _ = self.persist_symbol_displays();
        }
        Ok(new_id)
    }

    /// Deletes a list; Favorites never deletes (`Ok(false)`).
    pub fn delete_list(&mut self, id: EntryId) -> Result<bool, WatchlistError> {
        if self.load_failed {
            return Err(WatchlistError::PersistenceUnavailable);
        }
        let list = self
            .lists
            .iter()
            .find(|list| list.id == id)
            .ok_or(WatchlistError::NotFound)?;
        if list.is_favorites {
            return Ok(false);
        }
        self.lists.retain(|list| list.id != id);
        if self.persist() {
            if self.symbol_displays.remove(&id.to_string()).is_some() {
                let _ = self.persist_symbol_displays();
            }
            Ok(true)
        } else {
            Err(WatchlistError::SaveFailed)
        }
    }

    /// Moves a list one place up or down among the others. `Ok(false)` where it is already at that
    /// end.
    pub fn move_list(&mut self, id: EntryId, step: ListStep) -> Result<bool, WatchlistError> {
        let from = self
            .lists
            .iter()
            .position(|list| list.id == id)
            .ok_or(WatchlistError::NotFound)?;
        let to = match step {
            ListStep::Up => from.checked_sub(1),
            ListStep::Down => Some(from + 1).filter(|to| *to < self.lists.len()),
        };
        let Some(to) = to else {
            return Ok(false);
        };
        self.reorder(|lists| lists.swap(from, to))
    }

    /// Puts the lists in the order of their names, as symbols are sorted; Favorites leads them.
    pub fn sort_lists(&mut self) -> Result<bool, WatchlistError> {
        self.reorder(|lists| {
            lists.sort_by(|a, b| {
                b.is_favorites
                    .cmp(&a.is_favorites)
                    .then_with(|| natural_cmp(&a.name, &b.name))
            });
        })
    }

    /// Applies `change`, which only puts the lists in another order, and saves. The order is the
    /// rows' own on this device: no list is edited by it. Returns whether anything moved.
    fn reorder(&mut self, change: impl FnOnce(&mut [Watchlist])) -> Result<bool, WatchlistError> {
        if self.load_failed {
            return Err(WatchlistError::PersistenceUnavailable);
        }
        let ids = |lists: &[Watchlist]| lists.iter().map(|list| list.id).collect::<Vec<_>>();
        let before = ids(&self.lists);
        change(&mut self.lists);
        if ids(&self.lists) == before {
            return Ok(false);
        }
        if self.persist() {
            Ok(true)
        } else {
            Err(WatchlistError::SaveFailed)
        }
    }

    // MARK: Contents

    pub fn add_to_list(
        &mut self,
        list: EntryId,
        item: WatchlistInstrument,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| list.add(item, None))
    }

    pub fn remove_from_list(
        &mut self,
        list: EntryId,
        instrument: &InstrumentId,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| {
            list.remove_instrument(instrument)
                .then_some(())
                .ok_or(WatchlistError::NotFound)
        })
    }

    /// Applies `changes` to one list in one copy and one save: a refusal (a bad name, an unknown
    /// section, a full list) leaves the list as it was. A market already in the list, or one to
    /// remove or move that is not, is reported and skipped rather than refused. Returns what was
    /// done and whether the list changed.
    pub fn edit_list(
        &mut self,
        id: EntryId,
        changes: ListChanges,
    ) -> Result<(ListEdit, bool), WatchlistError> {
        let mut edit = ListEdit::default();
        let changed = self.modify(id, true, |list| {
            edit = apply_changes(list, &changes)?;
            Ok(())
        })?;
        Ok((edit, changed))
    }

    /// Shows the stocks every list holds under their ticker alone as their company
    /// (`Watchlist::resolve_companies`). Held in memory only: nothing is saved, no list is
    /// touched, so another Mac's sync never sees an edit it could weigh against a removal. A
    /// reload forgets it and the next call finds it again.
    pub fn resolve_companies(&mut self, company: &dyn Fn(&InstrumentId) -> Option<String>) {
        for list in &mut self.lists {
            list.resolve_companies(company);
        }
    }

    pub fn remove_entry(&mut self, list: EntryId, entry: EntryId) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| list.remove_entry(entry))
    }

    pub fn move_entries(
        &mut self,
        list: EntryId,
        ids: &[EntryId],
        before: Option<EntryId>,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| list.move_entries(ids, before))
    }

    pub fn move_instruments(
        &mut self,
        list: EntryId,
        ids: &[EntryId],
        section: Option<EntryId>,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| list.move_instruments(ids, section))
    }

    // MARK: Sections

    pub fn add_section(&mut self, list: EntryId, title: &str) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| list.add_section(title, None).map(|_| ()))
    }

    pub fn rename_section(
        &mut self,
        list: EntryId,
        section: EntryId,
        title: &str,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| list.rename_section(section, title))
    }

    pub fn delete_section(
        &mut self,
        list: EntryId,
        section: EntryId,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, true, |list| list.delete_section(section))
    }

    /// How a section is shown, not what the list holds, so it does not count as an edit.
    pub fn set_section_collapsed(
        &mut self,
        list: EntryId,
        section: EntryId,
        collapsed: bool,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, false, |list| {
            list.set_section_collapsed(section, collapsed)
        })
    }

    // MARK: Display

    pub fn set_sort(&mut self, list: EntryId, sort: WatchlistSort) -> Result<bool, WatchlistError> {
        self.modify(list, false, |list| {
            list.display.sort = sort;
            Ok(())
        })
    }

    pub fn set_column(
        &mut self,
        list: EntryId,
        column: WatchlistColumn,
        visible: bool,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, false, |list| {
            list.display.set_column(column, visible);
            Ok(())
        })
    }

    pub fn set_shows_description(
        &mut self,
        list: EntryId,
        shows: bool,
    ) -> Result<bool, WatchlistError> {
        self.modify(list, false, |list| {
            list.display.shows_description = shows;
            Ok(())
        })
    }

    pub fn set_shows_chart(&mut self, list: EntryId, shows: bool) -> Result<bool, WatchlistError> {
        self.modify(list, false, |list| {
            list.display.shows_chart = shows;
            Ok(())
        })
    }

    pub fn set_symbol_display(
        &mut self,
        list: EntryId,
        display: WatchlistSymbolDisplay,
    ) -> Result<bool, WatchlistError> {
        if self.load_failed {
            return Err(WatchlistError::PersistenceUnavailable);
        }
        let index = self
            .lists
            .iter()
            .position(|candidate| candidate.id == list)
            .ok_or(WatchlistError::NotFound)?;
        if self.lists[index].display.symbol_display == display {
            return Ok(false);
        }
        self.lists[index].display.symbol_display = display;
        let key = list.to_string();
        if display == WatchlistSymbolDisplay::default() {
            self.symbol_displays.remove(&key);
        } else {
            self.symbol_displays.insert(key, display);
        }
        if self.persist_symbol_displays() {
            Ok(true)
        } else {
            Err(WatchlistError::SaveFailed)
        }
    }

    // MARK: Flags

    pub fn set_flag(&mut self, instrument: &InstrumentId, flag: Option<WatchlistFlag>) {
        if self.load_failed {
            return;
        }
        let key = instrument.key();
        if self.flags.get(&key) == flag.as_ref() {
            return;
        }
        match flag {
            Some(flag) => {
                self.flags.insert(key, flag);
            }
            None => {
                self.flags.remove(&key);
            }
        }
        self.persist_flags();
    }

    // MARK: Import / export

    /// Imports `text` into a list. The list is replaced only when the whole import worked.
    /// `us_stocks` serves the lines that name a US exchange.
    pub fn import_into(
        &mut self,
        list: EntryId,
        text: &str,
        us_stocks: DataSource,
    ) -> Result<ImportReport, WatchlistError> {
        let parsed = crate::model::watchlist::text::parse(text, us_stocks);
        let mut report = None;
        self.modify(list, true, |target| {
            report = Some(crate::model::watchlist::text::import_into(target, &parsed)?);
            Ok(())
        })?;
        Ok(report.unwrap_or_default())
    }

    pub fn export(&self, list: EntryId) -> Option<String> {
        self.lists
            .iter()
            .find(|target| target.id == list)
            .map(crate::model::watchlist::text::export)
    }
}

#[cfg(test)]
mod tests;
