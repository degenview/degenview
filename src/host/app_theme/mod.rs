//! The app's themes, shared by every window and by Settings: the custom themes, the theme worn in
//! each appearance, and the appearance itself (System, Light or Dark).
//!
//! As the editor's themes' host does ([`crate::host::editor_theme`]), a change takes effect at
//! once ([`theme::wear`]) and is saved a moment after the last one, so dragging a colour writes the
//! database once. Nothing here touches the store while a window is drawing.

use crate::clock::now_ms;
use crate::host::editor_theme::{SAVE_DELAY, file_stem};
use crate::i18n::tr;
use crate::model::app_theme::codec;
use crate::model::app_theme::{
    AppBuiltIn, AppColor, AppThemeBook, AppThemeRef, AppThemeSlots, CustomTheme,
};
use crate::model::editor_theme::{Rgba, ThemeError, ThemeId, new_user_id};
use crate::service::editor_theme::files;
use crate::service::work_queue::{self, Pending};
use crate::store::Store;
use crate::store::app_theme::Loaded;
use crate::ui::theme::{self, AppTheme, THEME_KEY};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A theme file being chosen and read: its text, `None` when the person cancels.
pub type FileRead = Pending<Result<Option<String>, String>>;
/// A theme file being saved: where it went, `None` when the person cancels.
pub type FileSave = Pending<Result<Option<PathBuf>, String>>;

/// What Settings draws.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub mode: AppTheme,
    /// The theme worn in a light appearance and in a dark one.
    pub light: AppThemeRef,
    pub dark: AppThemeRef,
    pub customs: Vec<CustomTheme>,
    pub unwritable: Option<String>,
    pub notice: Option<String>,
}

impl View {
    /// The theme on screen when the appearance is `light`.
    pub fn worn(&self, light: bool) -> AppThemeRef {
        if light { self.light } else { self.dark }
    }
}

/// The result of importing a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub id: ThemeId,
    pub name: String,
    pub skipped: Vec<String>,
}

#[derive(Default)]
struct Dirty {
    themes: bool,
    slots: bool,
    mode: bool,
}

struct Inner {
    ctx: Option<egui::Context>,
    book: AppThemeBook,
    slots: AppThemeSlots,
    mode: AppTheme,
    themes_unwritable: Option<String>,
    dirty: Dirty,
    changed_at: Option<Instant>,
    notice: Option<String>,
}

impl Inner {
    fn light_slot(&self, theme: AppThemeRef) -> bool {
        match theme {
            AppThemeRef::BuiltIn(built_in) => built_in.is_light(),
            AppThemeRef::Custom(id) => self.book.get(id).is_some_and(CustomTheme::is_light),
        }
    }

    fn palette(&self, light: bool) -> crate::model::app_theme::AppPalette {
        match self.slots.worn(light, &self.book) {
            AppThemeRef::BuiltIn(built_in) => built_in.palette(),
            // `worn` only names a custom theme the book holds.
            AppThemeRef::Custom(id) => self
                .book
                .get(id)
                .map_or_else(|| AppBuiltIn::Dark.palette(), CustomTheme::palette),
        }
    }

    /// Hands the app its colours and appearance.
    fn publish(&self) {
        theme::wear(self.ctx.as_ref(), &self.palette(false), &self.palette(true));
        if let Some(ctx) = &self.ctx {
            theme::apply(ctx, self.mode);
        }
    }

    fn changed(&mut self) {
        self.changed_at = Some(Instant::now());
        self.publish();
    }

    /// Puts `theme` in the slot it belongs to and shows that appearance.
    fn wear(&mut self, theme: AppThemeRef) {
        let light = self.light_slot(theme);
        self.slots.set(light, theme);
        self.dirty.slots = true;
        // Under System the Mac decides what shows; picking a theme must show it.
        let mode = if light {
            AppTheme::Light
        } else {
            AppTheme::Dark
        };
        if self.mode != mode {
            self.mode = mode;
            self.dirty.mode = true;
        }
    }

    /// Puts `theme` on screen, to be edited or just made: in its slot, leaving "System" only when
    /// the Mac shows the other appearance.
    fn show(&mut self, theme: AppThemeRef) {
        let light = self.light_slot(theme);
        if self.mode == AppTheme::System && light == theme::is_light() {
            self.slots.set(light, theme);
            self.dirty.slots = true;
        } else {
            self.wear(theme);
        }
    }

    fn writable(&self) -> Result<(), String> {
        match &self.themes_unwritable {
            Some(why) => Err(why.clone()),
            None => Ok(()),
        }
    }

    fn flush(&mut self, store: &Store) {
        let mut failed = None;
        if self.dirty.themes && self.themes_unwritable.is_none() {
            match store.replace_app_themes(self.book.saved()) {
                Ok(()) => self.dirty.themes = false,
                Err(error) => failed = Some(error),
            }
        }
        if self.dirty.slots {
            match store.set_app_theme_slots(&self.slots) {
                Ok(()) => self.dirty.slots = false,
                Err(error) => failed = Some(error),
            }
        }
        if self.dirty.mode {
            match store.set_setting(THEME_KEY, &self.mode) {
                Ok(()) => self.dirty.mode = false,
                Err(error) => failed = Some(error),
            }
        }
        match failed {
            Some(error) => {
                self.notice = Some(tr!("Could not save your themes: {error}", error = error))
            }
            None => {
                self.changed_at = None;
                self.notice = None;
            }
        }
    }
}

#[derive(Clone)]
pub struct AppThemeHost {
    inner: Arc<Mutex<Inner>>,
}

impl Default for AppThemeHost {
    /// A placeholder: a field's default or a test's stand-in. It does **not** publish, so
    /// constructing one never undoes the real host's choice.
    fn default() -> Self {
        Self::build(Loaded {
            book: AppThemeBook::default(),
            slots: AppThemeSlots::default(),
            mode: AppTheme::default(),
            themes_unwritable: None,
        })
    }
}

impl AppThemeHost {
    /// The app's host: what was saved is worn at once, so a context installed after this has it.
    pub fn new(loaded: Loaded) -> Self {
        let host = Self::build(loaded);
        host.lock().publish();
        host
    }

    fn build(loaded: Loaded) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                ctx: None,
                book: loaded.book,
                slots: loaded.slots,
                mode: loaded.mode,
                themes_unwritable: loaded.themes_unwritable,
                dirty: Dirty::default(),
                changed_at: None,
                notice: None,
            })),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    /// Tells the host which context to repaint.
    pub fn attach(&self, ctx: &egui::Context) {
        let mut inner = self.lock();
        inner.ctx = Some(ctx.clone());
        inner.publish();
    }

    /// Once a frame: saves what changed a moment ago.
    pub fn tick(&self, store: &Store, now: Instant) {
        let mut inner = self.lock();
        if inner
            .changed_at
            .is_some_and(|at| now.duration_since(at) >= SAVE_DELAY)
        {
            inner.flush(store);
        }
    }

    /// Reads everything again, after iCloud Sync changed it. Unsaved changes of this Mac are not
    /// thrown away: they are saved a moment later and win, as the later edit.
    pub fn reload(&self, store: &Store) {
        let mut inner = self.lock();
        if inner.dirty.themes || inner.dirty.slots || inner.dirty.mode {
            return;
        }
        let loaded = store.load_app_themes();
        inner.book = loaded.book;
        inner.slots = loaded.slots;
        inner.mode = loaded.mode;
        inner.themes_unwritable = loaded.themes_unwritable;
        inner.publish();
    }

    /// Saves anything not saved yet. The app calls it as it quits.
    pub fn flush(&self, store: &Store) {
        self.lock().flush(store);
    }

    pub fn view(&self) -> View {
        let inner = self.lock();
        View {
            mode: inner.mode,
            light: inner.slots.worn(true, &inner.book),
            dark: inner.slots.worn(false, &inner.book),
            customs: inner.book.saved().to_vec(),
            unwritable: inner.themes_unwritable.clone(),
            notice: inner.notice.clone(),
        }
    }

    pub fn set_mode(&self, mode: AppTheme) {
        let mut inner = self.lock();
        inner.mode = mode;
        inner.dirty.mode = true;
        inner.changed();
    }

    /// Wears `theme`: in its slot, with that appearance showing.
    pub fn select(&self, theme: AppThemeRef) {
        let mut inner = self.lock();
        inner.wear(theme);
        inner.changed();
    }

    /// Shows `theme` while it is being edited.
    pub fn preview(&self, theme: AppThemeRef) {
        let mut inner = self.lock();
        inner.show(theme);
        inner.changed();
    }

    /// Chooses the theme of one appearance, for "System".
    pub fn set_slot(&self, light: bool, theme: AppThemeRef) {
        let mut inner = self.lock();
        inner.slots.set(light, theme);
        inner.dirty.slots = true;
        inner.changed();
    }

    /// Why `name` cannot be used for a theme (a new one, or `renaming`'s), if it cannot.
    pub fn name_problem(&self, name: &str, renaming: Option<ThemeId>) -> Option<String> {
        self.lock()
            .book
            .check_name(name, renaming)
            .err()
            .map(ThemeError::message)
    }

    pub fn theme(&self, id: ThemeId) -> Option<CustomTheme> {
        self.lock().book.get(id).cloned()
    }

    fn edit<R>(
        &self,
        change: impl FnOnce(&mut Inner) -> Result<R, ThemeError>,
    ) -> Result<R, String> {
        let mut inner = self.lock();
        inner.writable()?;
        let result = change(&mut inner).map_err(ThemeError::message)?;
        inner.dirty.themes = true;
        inner.changed();
        Ok(result)
    }

    /// Makes a theme from `source` and wears it.
    pub fn create(&self, name: &str, source: AppThemeRef) -> Result<ThemeId, String> {
        self.edit(|inner| {
            let id = inner.book.create(new_user_id(), name, source, now_ms())?;
            inner.show(AppThemeRef::Custom(id));
            Ok(id)
        })
    }

    /// A copy of `source`, to customise. It is worn.
    pub fn duplicate(&self, source: AppThemeRef) -> Result<ThemeId, String> {
        self.edit(|inner| {
            let id = inner.book.duplicate(new_user_id(), source, now_ms())?;
            inner.show(AppThemeRef::Custom(id));
            Ok(id)
        })
    }

    pub fn rename(&self, id: ThemeId, name: &str) -> Result<(), String> {
        self.edit(|inner| inner.book.rename(id, name, now_ms()))
    }

    /// Deletes a theme. An appearance that wore it goes back to its built-in.
    pub fn delete(&self, id: ThemeId) -> Result<(), String> {
        self.edit(|inner| {
            inner.book.delete(id)?;
            let gone = Some(AppThemeRef::Custom(id));
            if inner.slots.light == gone {
                inner.slots.light = None;
                inner.dirty.slots = true;
            }
            if inner.slots.dark == gone {
                inner.slots.dark = None;
                inner.dirty.slots = true;
            }
            Ok(())
        })
    }

    pub fn set_color(&self, id: ThemeId, key: AppColor, color: Rgba) -> Result<(), String> {
        self.edit(|inner| inner.book.set_color(id, key, color, now_ms()))
    }

    pub fn reset_colors(&self, id: ThemeId, keys: &[AppColor]) -> Result<(), String> {
        self.edit(|inner| inner.book.reset_colors(id, keys, now_ms()))
    }

    pub fn reset_all(&self, id: ThemeId) -> Result<(), String> {
        self.edit(|inner| inner.book.reset_all(id, now_ms()))
    }

    /// Puts a theme back as it was, for "Reset Changes".
    pub fn restore(&self, previous: CustomTheme) -> Result<(), String> {
        self.edit(|inner| inner.book.restore(previous))
    }

    /// The text of a theme file for a built-in or custom theme, and a name for the file.
    pub fn export(&self, source: AppThemeRef) -> Result<(String, String), String> {
        let theme = match source {
            AppThemeRef::BuiltIn(built_in) => CustomTheme {
                id: 0,
                name: built_in.name().to_owned(),
                base: built_in.id().to_owned(),
                overrides: Default::default(),
                version: 1,
                created_at: 0,
                updated_at: 0,
                extra: Default::default(),
            },
            AppThemeRef::Custom(id) => self
                .theme(id)
                .ok_or_else(|| ThemeError::Missing.message())?,
        };
        Ok((file_stem(&theme.name), codec::export(&theme)))
    }

    /// Asks for a theme file and reads it, on a worker that may wait as long as the person does.
    pub fn choose_file(&self) -> FileRead {
        let ctx = self.lock().ctx.clone();
        work_queue::SNAPSHOTS.start(ctx.as_ref().map(Into::into), || {
            files::choose_and_read(codec::MAX_FILE_BYTES)
        })
    }

    /// Asks where to save `source` as a theme file and writes it. Returns the file's stem and the
    /// job.
    pub fn save_file(&self, source: AppThemeRef) -> Result<(String, FileSave), String> {
        let (stem, text) = self.export(source)?;
        let ctx = self.lock().ctx.clone();
        let name = stem.clone();
        let job = work_queue::SNAPSHOTS.start(ctx.as_ref().map(Into::into), move || {
            files::save(&name, files::APP_KIND, &text)
        });
        Ok((stem, job))
    }

    /// Reads a theme file and wears the theme it makes. A file never replaces a theme.
    pub fn import(&self, text: &str) -> Result<Imported, String> {
        let read = codec::import(text).map_err(|error| error.message())?;
        self.edit(|inner| {
            let id = inner.book.import(new_user_id(), read.theme, now_ms())?;
            inner.show(AppThemeRef::Custom(id));
            let name = inner
                .book
                .get(id)
                .map(|theme| theme.name.clone())
                .unwrap_or_default();
            Ok(Imported {
                id,
                name,
                skipped: read.skipped,
            })
        })
    }
}

#[cfg(test)]
mod tests;
