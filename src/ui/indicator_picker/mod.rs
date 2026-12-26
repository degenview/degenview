//! The indicator picker: a large modal with a sidebar of sections, a search field, a grid of cards
//! with a small generated chart each, and a detail panel. The chart toolbar and Pine Studio both
//! show it; what an entry can do in each is the [`Host`]'s business.
//!
//! The list comes from `model::indicators::catalog`; see `docs/indicator-picker.md`.

mod card;
mod detail;
mod footer;
mod grid;
mod host;
mod preview;
mod sections;
mod sidebar;

pub use host::{Activation, Host, Listing, Look, SidebarGroup, SidebarItem, Then, Wording};
pub use sections::{BUILT_IN, LIBRARY, Section, YOURS};

use crate::model::indicators::catalog::{CatalogEntry, Depth, EntryKey, Family};
use crate::store::SharedStore;
use crate::store::indicator_picker::PickerPlace;
use crate::ui::kit::{self, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Key, Modifiers, Rect, Stroke, Ui, pos2, vec2};
use preview::Previews;
use sections::{Block, Lists};
use std::sync::Arc;

const SIZE: egui::Vec2 = vec2(1040.0, 680.0);
/// The modal does not shrink below this while the window has room for it.
const MIN_SIZE: egui::Vec2 = vec2(620.0, 440.0);
const HEADER: f32 = 56.0;
const FOOTER: f32 = 44.0;
const SIDEBAR: f32 = 224.0;
const DETAIL: f32 = 304.0;
/// The detail panel is dropped below this window width, so the grid keeps room.
const DETAIL_MIN_WIDTH: f32 = 900.0;
const CARD_HEIGHT: f32 = 196.0;
const PREVIEW_HEIGHT: f32 = 128.0;
const GAP: f32 = 12.0;
/// The search field asks for focus this many frames: the first only measures the modal.
const FOCUS_FRAMES: u8 = 3;

/// The family sections of the sidebar, which every host lists.
pub fn family_sections() -> impl Iterator<Item = Section> {
    Family::ALL.into_iter().map(Section::Family)
}

/// The section a picker opens on before one was chosen there: charts are for finding an indicator,
/// Pine Studio for opening a script of one's own.
fn first_section(place: PickerPlace) -> Section {
    match place {
        PickerPlace::Chart => Section::Discover,
        PickerPlace::Editor => Section::MyScripts,
    }
}

/// A keystroke the picker takes, read once per frame before anything is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Keys {
    down: bool,
    up: bool,
    left: bool,
    right: bool,
    enter: bool,
    shift_enter: bool,
    favorite: bool,
}

/// What was clicked while the modal was drawn, applied once it is.
#[derive(Default)]
struct Asked {
    section: Option<Section>,
    favorite: Option<EntryKey>,
    chosen: Option<(EntryKey, Activation)>,
    sidebar_action: bool,
    close: bool,
}

pub struct IndicatorPicker {
    open: bool,
    /// Tells this picker's widgets from another's: several windows share one `Context`.
    salt: Id,
    store: SharedStore,
    /// Which saved section is this picker's.
    place: PickerPlace,
    query: String,
    section: Section,
    selected: Option<EntryKey>,
    /// What was used last, as it was when the picker opened: cards do not move under the pointer
    /// while Shift-Return adds one after another.
    recents: Vec<EntryKey>,
    shuffle: u64,
    focus_frames: u8,
    scroll_to_selected: bool,
    previews: Previews,
    /// A search that read script sources, kept until the query or the listing changes.
    searched: Option<Searched>,
}

/// A search's blocks under the query and listing revision it ran for.
type Searched = ((String, u64), Arc<Vec<Block>>);

impl IndicatorPicker {
    pub fn new(store: SharedStore, place: PickerPlace, salt: Id) -> Self {
        Self {
            open: false,
            salt,
            store,
            place,
            query: String::new(),
            section: first_section(place),
            selected: None,
            recents: Vec::new(),
            shuffle: 1,
            focus_frames: 0,
            scroll_to_selected: false,
            previews: Previews::default(),
            searched: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Shows the picker on the section it was left on in this place, here or in another tab.
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.focus_frames = 0;
        self.selected = None;
        self.searched = None;
        let (recents, section) = self
            .store
            .lock()
            .map(|store| (store.recent_indicators(), store.picker_section(self.place)))
            .unwrap_or_default();
        self.recents = recents;
        self.section = section.unwrap_or_else(|| first_section(self.place));
    }

    /// [`Self::open`], with `selected` picked out and in view if the section lists it.
    pub fn open_with(&mut self, selected: Option<EntryKey>) {
        self.open();
        self.scroll_to_selected = selected.is_some();
        self.selected = selected;
    }

    #[cfg(test)]
    pub fn open_on(&mut self, section: Section) {
        self.open();
        self.section = section;
    }

    /// A sidebar row was clicked: it is where the picker opens next time.
    fn choose_section(&mut self, section: Section) {
        self.section = section;
        self.query.clear();
        self.selected = None;
        if let Ok(store) = self.store.lock() {
            let _ = store.set_picker_section(self.place, &section);
        }
    }

    pub fn search_id(&self) -> Id {
        self.salt.with("search")
    }

    fn lists(&self, entries: &[CatalogEntry]) -> Lists {
        let starred = self
            .store
            .lock()
            .map(|store| store.indicator_favorites_cached())
            .unwrap_or_default();
        let scripts = entries
            .iter()
            .filter(|entry| entry.script.as_ref().is_some_and(|s| s.is_favorite))
            .map(|entry| entry.key.clone());
        Lists {
            favorites: starred.iter().cloned().chain(scripts).collect(),
            recents: self.recents.clone(),
        }
    }

    /// The favorited entries of `all`, in catalog order (built-ins in stored order, then
    /// scripts). Read-only: no store write, no modal state change.
    pub fn favorite_entries<'a>(&self, all: &'a [CatalogEntry]) -> Vec<&'a CatalogEntry> {
        let lists = self.lists(all);
        all.iter()
            .filter(move |entry| lists.favorites.contains(&entry.key))
            .collect()
    }

    fn toggle_favorite(&mut self, ctx: &egui::Context, entry: &CatalogEntry, host: &mut dyn Host) {
        match &entry.key {
            EntryKey::Script(id) => {
                let starred = entry.script.as_ref().is_some_and(|s| s.is_favorite);
                host.set_script_favorite(ctx, id, !starred);
            }
            key => {
                if let Ok(store) = self.store.lock() {
                    let _ = store.toggle_indicator_favorite(key);
                }
            }
        }
        // The panels were drawn before the star moved.
        ctx.request_repaint();
    }

    fn blocks(&mut self, listing: &Listing<'_>, lists: &Lists, depth: Depth) -> Arc<Vec<Block>> {
        if self.query.trim().is_empty() {
            let blocks = sections::blocks(self.section, listing.entries, lists, self.shuffle);
            return Arc::new(blocks);
        }
        let key = (self.query.clone(), listing.revision);
        if depth == Depth::Sources
            && let Some((cached, blocks)) = &self.searched
            && *cached == key
        {
            return Arc::clone(blocks);
        }
        let blocks = Arc::new(sections::search_blocks(listing.entries, &self.query, depth));
        if depth == Depth::Sources {
            self.searched = Some((key, Arc::clone(&blocks)));
        }
        blocks
    }

    /// Shows the modal while it is open.
    pub fn show(&mut self, ctx: &egui::Context, listing: Listing<'_>, host: &mut dyn Host) {
        if !self.open {
            return;
        }
        let all = listing.entries;
        let lists = self.lists(all);
        let wording = host.wording(all.len());
        let searching = !self.query.trim().is_empty();
        let blocks = self.blocks(&listing, &lists, wording.depth);

        let search_id = self.search_id();
        let search_focused = ctx.memory(|memory| memory.has_focus(search_id));
        let keys = read_keys(ctx, search_focused, self.query.is_empty());

        let screen = ctx.content_rect().size();
        let size = SIZE
            .min(screen - vec2(32.0, 32.0))
            .max(MIN_SIZE)
            .min(screen - vec2(16.0, 16.0));
        // A click changes the selection or the section after the panels were drawn for this
        // frame; without another frame they would show the old state until the next input.
        let state_before = (self.selected.clone(), self.section);
        let mut asked = Asked::default();
        let mut query_changed = false;

        let modal_id = crate::ui::kit::sheet::window_id(ctx, self.salt.with("modal"));
        let response = egui::Modal::new(modal_id)
            .backdrop_color(Color32::from_black_alpha(110))
            .frame(
                egui::Frame::new()
                    .fill(theme::floating())
                    .corner_radius(12.0)
                    .stroke(Stroke::new(1.0, theme::ink(22)))
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 40,
                        spread: 0,
                        color: Color32::from_black_alpha(130),
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                let origin = ui.min_rect().min;
                let full = Rect::from_min_size(origin, size);
                self.header(ui, full, &wording, &mut query_changed);
                let body = Rect::from_min_max(
                    pos2(full.left(), full.top() + HEADER),
                    pos2(full.right(), full.bottom() - FOOTER),
                );
                let detail_width = if size.x >= DETAIL_MIN_WIDTH {
                    DETAIL
                } else {
                    0.0
                };
                let sidebar_rect =
                    Rect::from_min_max(body.min, pos2(body.left() + SIDEBAR, body.bottom()));
                let detail =
                    Rect::from_min_max(pos2(body.right() - detail_width, body.top()), body.max);
                let grid = Rect::from_min_max(
                    pos2(sidebar_rect.right(), body.top()),
                    pos2(detail.left(), body.bottom()),
                );

                sidebar::Sidebar {
                    salt: self.salt,
                    groups: host.sidebar(),
                    all,
                    lists: &lists,
                    all_title: wording.all_title,
                    current: (!searching).then_some(self.section),
                }
                .show(ui, sidebar_rect, &mut asked);
                let flat = sections::flatten(&blocks);
                let selected = self.resolve_selection(&flat, &keys, grid.width());
                let shown = grid::Shown {
                    blocks: &blocks,
                    flat: &flat,
                    selected,
                    favorites: &lists.favorites,
                };
                self.grid(ui, grid, &shown, host, &mut asked);
                if detail_width > 0.0 {
                    let entry = selected
                        .and_then(|index| flat.get(index))
                        .map(|entry| (*entry, lists.favorites.contains(&entry.key)));
                    self.detail(ui, detail, entry, host, &mut asked);
                }
                footer::show(ui, full, &wording, flat.len(), host, &mut asked);
                let hairline = Stroke::new(1.0, theme::separator());
                let painter = ui.painter();
                painter.hline(full.x_range(), full.top() + HEADER, hairline);
                painter.hline(full.x_range(), full.bottom() - FOOTER, hairline);
                painter.vline(sidebar_rect.right(), body.y_range(), hairline);
                if detail_width > 0.0 {
                    painter.vline(detail.left(), body.y_range(), hairline);
                }
                selected.and_then(|index| flat.get(index).map(|entry| entry.key.clone()))
            });

        // Escape or a click on the backdrop closes it, unless a card's menu is up: those are the
        // menu's then.
        if !response.any_popup_open && response.should_close() {
            asked.close = true;
        }
        // Nothing under the picker may act on the same Escape (the editor's find bar).
        ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        // A key acts on what was selected when the frame was drawn.
        if let Some(key) = response.inner {
            if keys.favorite {
                asked.favorite = Some(key.clone());
            }
            if keys.shift_enter {
                asked.chosen = Some((key, Activation::ShiftReturn));
            } else if keys.enter {
                asked.chosen = Some((key, Activation::Return));
            }
        }
        if let Some(section) = asked.section {
            self.choose_section(section);
        }
        if query_changed {
            self.selected = None;
        }
        let find = |key: &EntryKey| all.iter().find(|entry| entry.key == *key);
        if let Some(entry) = asked.favorite.as_ref().and_then(find) {
            self.toggle_favorite(ctx, entry, host);
        }
        if let Some((key, how)) = &asked.chosen
            && let Some(entry) = find(key)
            && host.look(entry).blocked.is_none()
            && host.activate(entry, *how) == Then::Close
        {
            asked.close = true;
        }
        if asked.sidebar_action && host.sidebar_action() == Then::Close {
            asked.close = true;
        }
        if asked.close {
            self.open = false;
            // The frame that follows is the one without the modal.
            ctx.request_repaint();
        }
        if state_before != (self.selected.clone(), self.section) {
            ctx.request_repaint();
        }
    }

    /// Moves the selection for this frame's keys and returns the selected index in `flat`.
    fn resolve_selection(
        &mut self,
        flat: &[&CatalogEntry],
        keys: &Keys,
        grid_width: f32,
    ) -> Option<usize> {
        if flat.is_empty() {
            return None;
        }
        let columns = columns_for(grid_width);
        let current = self
            .selected
            .as_ref()
            .and_then(|key| flat.iter().position(|entry| &entry.key == key))
            .unwrap_or(0);
        let last = flat.len() - 1;
        let mut next = current;
        if keys.down {
            next = (current + columns).min(last);
        }
        if keys.up {
            next = current.saturating_sub(columns);
        }
        if keys.right {
            next = (current + 1).min(last);
        }
        if keys.left {
            next = current.saturating_sub(1);
        }
        if next != current {
            self.scroll_to_selected = true;
        }
        self.selected = Some(flat[next].key.clone());
        Some(next)
    }

    fn header(&mut self, ui: &mut Ui, full: Rect, wording: &Wording, query_changed: &mut bool) {
        let bar = Rect::from_min_size(full.min, vec2(full.width(), HEADER));
        let title = kit::galley(
            ui,
            wording.title,
            size::TITLE2,
            SEMIBOLD,
            theme::text_primary(),
            150.0,
        );
        ui.painter().galley(
            pos2(bar.left() + 24.0, bar.center().y - title.size().y / 2.0),
            title,
            theme::text_primary(),
        );
        let field = Rect::from_min_max(
            pos2(bar.left() + SIDEBAR, bar.top() + 12.0),
            pos2(bar.right() - 24.0, bar.bottom() - 12.0),
        );
        let mut field_ui = ui.new_child(egui::UiBuilder::new().max_rect(field));
        let before = self.query.clone();
        let search_id = self.search_id();
        let response = kit::search_field(
            &mut field_ui,
            search_id,
            &mut self.query,
            &wording.search_prompt,
            field.width(),
        );
        if self.focus_frames < FOCUS_FRAMES {
            self.focus_frames += 1;
            response.request_focus();
        }
        *query_changed = before != self.query;
    }
}

/// The keys the picker takes this frame. Arrows and Return are consumed before the search field
/// is drawn so it does not move its caret for them; Left/Right stay with the field while it holds
/// text, and `F` only counts when nothing is being typed.
fn read_keys(ctx: &egui::Context, search_focused: bool, query_empty: bool) -> Keys {
    ctx.input_mut(|input| {
        let arrows_sideways = !search_focused || query_empty;
        Keys {
            down: input.consume_key(Modifiers::NONE, Key::ArrowDown),
            up: input.consume_key(Modifiers::NONE, Key::ArrowUp),
            left: arrows_sideways && input.consume_key(Modifiers::NONE, Key::ArrowLeft),
            right: arrows_sideways && input.consume_key(Modifiers::NONE, Key::ArrowRight),
            shift_enter: input.consume_key(Modifiers::SHIFT, Key::Enter),
            enter: input.consume_key(Modifiers::NONE, Key::Enter),
            favorite: !search_focused && input.consume_key(Modifiers::NONE, Key::F),
        }
    })
}

/// Cards per row for a grid area `width` wide.
fn columns_for(width: f32) -> usize {
    if width >= 600.0 {
        3
    } else if width >= 360.0 {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests;
