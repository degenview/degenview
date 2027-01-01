//! The editor's themes and typography, shared by every window and by Settings.
//!
//! The host owns the custom themes ([`ThemeBook`]) and the choices ([`EditorPrefs`]) in memory.
//! Every change takes effect at once, in this process: the appearance and font the editors read
//! ([`editor_appearance::publish`]) are replaced and every window is asked to repaint. Saving is
//! separate and unhurried: [`EditorThemeHost::tick`] writes a change a moment after the last one, so
//! dragging a colour writes the database once, not every frame. The app flushes on exit. iCloud Sync
//! writes the same store, so a save lays this Mac's changes over what the store holds by then
//! (`Inner::rebase`) and never puts back a list read earlier. Nothing here touches the store while
//! a window is drawing, so Settings can call it while it holds the store.
//!
//! Fonts: the font a person picked is found among the installed fonts ([`FontCatalog`]), read on a
//! thread and handed to egui when it arrives. Until then, and when the font is not installed on
//! this Mac, the editor keeps the system's monospace font and the saved name is kept, so the font
//! comes back when it does.

use crate::clock::now_ms;
use crate::i18n::tr;
use crate::model::editor_theme::codec;
use crate::model::editor_theme::{
    BUNDLED_FONT, BuiltInTheme, ColorKey, EditorPrefs, EditorTheme, Rgba, SYSTEM_FONT, ThemeBook,
    ThemeError, ThemeId, ThemeSelection, ThemeSource, Typography, TypographyOverride, lay_over,
    new_user_id, note_arrivals,
};
use crate::service::editor_theme::files::{self, ThemeFileError};
use crate::service::editor_theme::fonts::{FontCatalog, FontError, check_outlines, read_font};
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use crate::store::Store;
use crate::store::editor_theme::Loaded;
use crate::ui::editor_appearance::{self, Appearance, EditorFont};
use crate::ui::theme::{self, EditorFontSource};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long after the last change the database is written.
pub const SAVE_DELAY: Duration = Duration::from_millis(400);

/// What the editor's font is doing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FontStatus {
    /// The system's monospace font, which is what was chosen.
    System,
    /// Waiting for the list of installed fonts, or for the file to be read.
    Loading(String),
    Using(String),
    /// The chosen font is not installed on this Mac. The name is kept.
    Missing(String),
    Failed(String, String),
}

type FontReply = (String, Result<Arc<egui::FontData>, FontError>);

/// A theme file being chosen and read: its text, `None` when the person cancels.
pub type FileRead = Pending<Result<Option<String>, ThemeFileError>>;
/// A theme file being saved: where it went, `None` when the person cancels.
pub type FileSave = Pending<Result<Option<PathBuf>, ThemeFileError>>;

/// Why a change to the custom themes, the editor's or the app's, was refused.
#[derive(Debug, thiserror::Error)]
pub enum ThemeChangeError {
    /// A stored theme could not be read, so none is changed: saving would drop it. Holds the
    /// store's own account of it, which Settings shows all the while.
    #[error("{0}")]
    Unwritable(String),
    #[error("{}", .0.message())]
    Theme(ThemeError),
}

impl From<ThemeError> for ThemeChangeError {
    fn from(error: ThemeError) -> Self {
        Self::Theme(error)
    }
}

/// Why no theme was made of a file's text.
#[derive(Debug, thiserror::Error)]
pub enum ThemeImportError {
    #[error("{}", .0.message())]
    File(codec::ImportError),
    #[error(transparent)]
    Change(#[from] ThemeChangeError),
}

/// What the store held when it was last read or written. Where this Mac's state differs from it,
/// it has a change to save.
struct Stored {
    book: ThemeBook,
    prefs: EditorPrefs,
}

struct Inner {
    ctx: Option<egui::Context>,
    book: ThemeBook,
    prefs: EditorPrefs,
    /// Why changes to themes are not saved, when a stored row could not be read.
    themes_unwritable: Option<String>,
    arrivals: HashMap<ThemeId, u64>,
    stored: Stored,
    changed_at: Option<Instant>,
    catalog: FontCatalog,
    font: FontStatus,
    /// What the app's `editor-code` family starts with, and the family that is (`None`: the system
    /// font). The app starts with the bundled font (`theme::install_fonts`).
    source: EditorFontSource,
    installed: Option<String>,
    /// Whether the context has been given [`Self::source`]: not until there is a context.
    applied: bool,
    /// The family being read from disk.
    pending: Option<String>,
    replies: Receiver<FontReply>,
    reply_to: Sender<FontReply>,
    families: Option<Arc<Vec<String>>>,
    /// What the last save, or the last refused change, said.
    notice: Option<String>,
}

/// What Settings draws.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub selected: ThemeSelection,
    pub customs: Vec<CustomTheme>,
    /// What a person set for the editor.
    pub typography: Typography,
    /// What the editor uses: the selected theme's own typography over [`Self::typography`].
    pub effective: Typography,
    pub font: FontStatus,
    pub fonts_ready: bool,
    /// The installed monospaced families, sorted.
    pub fonts: Arc<Vec<String>>,
    pub unwritable: Option<String>,
    pub notice: Option<String>,
    /// How often each theme was changed by something other than this Mac's own edits.
    pub arrivals: HashMap<ThemeId, u64>,
}

/// What a menu of themes needs: the theme worn and the names of the custom ones, in the order
/// Settings lists them. Far smaller than a [`View`], which copies every custom theme's colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    pub selected: ThemeSelection,
    pub customs: Vec<(ThemeId, String)>,
}

/// A custom theme as a tile and an editor need it.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomTheme {
    pub theme: EditorTheme,
    pub base: BuiltInTheme,
}

/// The result of importing a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub id: ThemeId,
    pub name: String,
    pub skipped: Vec<String>,
}

/// The families the picker offers: the built-in font first, then the installed ones, sorted. An
/// installed family with the built-in's name is the built-in (so the editor looks the same on every
/// machine), and one called [`SYSTEM_FONT`] cannot be told from the choice of that name.
pub fn family_list(installed: impl Iterator<Item = String>) -> Vec<String> {
    let mut rest: Vec<String> = installed
        .filter(|family| {
            !family.eq_ignore_ascii_case(BUNDLED_FONT) && !family.eq_ignore_ascii_case(SYSTEM_FONT)
        })
        .collect();
    rest.sort_by_key(|family| family.to_lowercase());
    rest.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    std::iter::once(BUNDLED_FONT.to_owned())
        .chain(rest)
        .collect()
}

/// A name safe to give a file: letters, digits, spaces, dashes and underscores of any script, the
/// rest as dashes.
pub fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let stem = stem.trim().trim_matches('-').trim();
    if stem.is_empty() {
        "theme".to_owned()
    } else {
        stem.to_owned()
    }
}

fn effective(book: &ThemeBook, prefs: &EditorPrefs) -> Typography {
    match prefs.selected {
        ThemeSelection::Custom(id) => book.get(id).map_or_else(
            || prefs.typography.clone(),
            |theme| prefs.typography.with(&theme.typography),
        ),
        _ => prefs.typography.clone(),
    }
}

impl Inner {
    /// What the editor is wearing: the chosen theme, or Automatic when the choice names a theme
    /// that is not here. That is not written back: a theme chosen on another Mac can arrive after
    /// the choice does, and rewriting the choice meanwhile would undo it everywhere.
    fn selection(&self) -> ThemeSelection {
        match self.prefs.selected {
            ThemeSelection::Custom(id) if self.book.get(id).is_none() => ThemeSelection::Auto,
            other => other,
        }
    }

    fn appearance(&self) -> Option<Arc<Appearance>> {
        match self.selection() {
            ThemeSelection::Auto => None,
            ThemeSelection::BuiltIn(theme) => Some(editor_appearance::of_built_in(theme)),
            ThemeSelection::Custom(id) => self
                .book
                .get(id)
                .map(|theme| Arc::new(Appearance::from_palette(&theme.palette()))),
        }
    }

    /// Hands the editors what they should draw with, and asks every window to repaint.
    fn publish(&mut self) {
        let typography = effective(&self.book, &self.prefs);
        editor_appearance::publish(
            self.appearance(),
            EditorFont {
                custom: self.installed.is_some(),
                size: typography.font_size,
                line_height: typography.line_height,
            },
        );
        if let Some(ctx) = &self.ctx {
            crate::host::wake_all(ctx);
        }
    }

    fn changed(&mut self) {
        self.changed_at = Some(Instant::now());
        self.sync_font();
        self.publish();
    }

    /// Gives the context the editor's font, if it has none of this kind yet.
    fn use_font(&mut self, family: Option<&str>, source: EditorFontSource) {
        if self.applied && self.installed.as_deref() == family {
            return;
        }
        self.source = source;
        self.installed = family.map(str::to_owned);
        self.applied = false;
        self.apply();
    }

    /// Hands the context the font chosen, as soon as there is a context.
    fn apply(&mut self) {
        if let Some(ctx) = &self.ctx {
            theme::install_editor_font(ctx, &self.source);
            self.applied = true;
        }
    }

    /// The system's own monospace font, because that is what was chosen.
    fn use_system(&mut self) {
        self.use_font(None, EditorFontSource::System);
    }

    /// The built-in font: chosen, or what draws when the chosen one cannot.
    fn use_bundled(&mut self) {
        self.use_font(Some(BUNDLED_FONT), EditorFontSource::Bundled);
    }

    /// Makes the app's fonts follow the family the editor should use, once the installed fonts
    /// are known, unless that family is already loaded, known to be missing, or being read.
    fn sync_font(&mut self) {
        let Some(family) = effective(&self.book, &self.prefs).font_family else {
            self.use_system();
            self.pending = None;
            self.font = FontStatus::System;
            return;
        };
        // The built-in font needs no file, no scan and no thread: it is there before anything else.
        if family.eq_ignore_ascii_case(BUNDLED_FONT) {
            self.use_bundled();
            self.pending = None;
            self.font = FontStatus::Using(BUNDLED_FONT.to_owned());
            return;
        }
        let is = |name: &String| name.eq_ignore_ascii_case(&family);
        if matches!(&self.font,
            FontStatus::Using(name) | FontStatus::Missing(name) | FontStatus::Failed(name, _)
            if is(name))
            || self.pending.as_ref().is_some_and(is)
        {
            return;
        }
        if !self.catalog.is_ready() {
            self.font = FontStatus::Loading(family);
            return;
        }
        let Some(entry) = self.catalog.find(&family) else {
            self.use_bundled();
            self.font = FontStatus::Missing(family);
            return;
        };
        self.font = FontStatus::Loading(family.clone());
        self.pending = Some(family.clone());
        let reply_to = self.reply_to.clone();
        let read = self.ctx.as_ref().map(Notify::from);
        let spawned = std::thread::Builder::new()
            .name("font-read".into())
            .spawn(move || {
                let result = read_font(&entry)
                    .map_err(FontError::from)
                    .and_then(|font| check_outlines(&font).map(|()| font))
                    .map(|font| {
                        let mut data = egui::FontData::from_owned(font.bytes);
                        data.index = font.index;
                        Arc::new(data)
                    });
                let _ = reply_to.send((family, result));
                if let Some(read) = read {
                    read.notify();
                }
            });
        if let Err(error) = spawned {
            self.pending = None;
            self.font = FontStatus::Failed(
                effective(&self.book, &self.prefs)
                    .font_family
                    .unwrap_or_default(),
                error.to_string(),
            );
        }
    }

    /// Takes the fonts that have been read since the last look. Returns whether anything changed.
    fn poll_fonts(&mut self) -> bool {
        let mut changed = false;
        while let Ok((family, result)) = self.replies.try_recv() {
            if !self
                .pending
                .as_ref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&family))
            {
                continue; // a read for a font nobody wants any more
            }
            self.pending = None;
            let wanted = effective(&self.book, &self.prefs).font_family;
            if !wanted
                .as_ref()
                .is_some_and(|w| w.eq_ignore_ascii_case(&family))
            {
                self.sync_font();
                changed = true;
                continue;
            }
            match result {
                Ok(data) => {
                    self.applied = false;
                    self.use_font(Some(&family), EditorFontSource::File(data));
                    self.font = FontStatus::Using(family);
                }
                Err(error) => {
                    self.use_bundled();
                    self.font = FontStatus::Failed(family, error.to_string());
                }
            }
            changed = true;
        }
        // The list of fonts arrived while a saved font was waiting for it.
        if matches!(self.font, FontStatus::Loading(_))
            && self.pending.is_none()
            && self.catalog.is_ready()
        {
            self.sync_font();
            changed = true;
        }
        changed
    }

    fn writable(&self) -> Result<(), ThemeChangeError> {
        match &self.themes_unwritable {
            Some(why) => Err(ThemeChangeError::Unwritable(why.clone())),
            None => Ok(()),
        }
    }

    /// Takes what the store holds now and lays this Mac's unsaved changes over it, so that
    /// saving never takes back what iCloud Sync wrote in the meantime.
    fn rebase(&mut self, loaded: Loaded) {
        let themes = lay_over(
            self.stored.book.saved(),
            self.book.saved(),
            loaded.book.saved(),
            |theme| theme.id,
        );
        note_arrivals(
            self.book.saved(),
            &themes,
            |theme| theme.id,
            &mut self.arrivals,
        );
        self.book = ThemeBook::new(themes);
        let mut prefs = loaded.prefs.clone();
        if self.prefs.selected != self.stored.prefs.selected {
            prefs.selected = self.prefs.selected;
        }
        if self.prefs.typography != self.stored.prefs.typography {
            prefs.typography = self.prefs.typography.clone();
        }
        self.prefs = prefs;
        self.themes_unwritable = loaded.themes_unwritable;
        self.stored = Stored {
            book: loaded.book,
            prefs: loaded.prefs,
        };
        self.sync_font();
        self.publish();
    }

    fn flush(&mut self, store: &Store, now: Instant) {
        self.rebase(store.load_editor_themes());
        let mut failed = None;
        if self.book != self.stored.book && self.themes_unwritable.is_none() {
            match store.replace_editor_themes(self.book.saved()) {
                Ok(()) => self.stored.book = self.book.clone(),
                Err(error) => {
                    failed = Some(tr!("Could not save your themes: {error}", error = error))
                }
            }
        }
        if self.prefs != self.stored.prefs {
            match store.set_editor_prefs(&self.prefs) {
                Ok(()) => self.stored.prefs = self.prefs.clone(),
                Err(error) => {
                    failed = Some(tr!(
                        "Could not save the editor settings: {error}",
                        error = error
                    ))
                }
            }
        }
        // What could not be saved is tried again after the same pause, not every frame.
        self.changed_at = failed.is_some().then_some(now);
        self.notice = failed;
    }
}

#[derive(Clone)]
pub struct EditorThemeHost {
    inner: Arc<Mutex<Inner>>,
}

impl Default for EditorThemeHost {
    /// A placeholder host with no custom themes and no installed fonts: a field's default, a test's
    /// stand-in. It does **not** publish. Publishing replaces what every editor in the process
    /// draws, so merely constructing a placeholder must never undo the real host's choice. That is
    /// exactly what happened at launch: `SettingsHost::new`'s `..Self::default()` builds a throwaway
    /// default host for the field it then overwrites, and the throwaway published Automatic over the
    /// saved theme, so the Pine Studio opened Dark although Dracula was selected.
    fn default() -> Self {
        Self::build(
            Loaded {
                book: ThemeBook::default(),
                prefs: EditorPrefs::default(),
                themes_unwritable: None,
            },
            FontCatalog::default(),
            false,
        )
    }
}

impl EditorThemeHost {
    pub fn new(loaded: Loaded, catalog: FontCatalog) -> Self {
        Self::build(loaded, catalog, true)
    }

    /// `publish`: whether the editors are given this host's appearance now. Only a host that is
    /// meant to be the app's does that (`new`); a placeholder (`default`) must not.
    fn build(loaded: Loaded, catalog: FontCatalog, publish: bool) -> Self {
        let (reply_to, replies) = channel();
        let mut inner = Inner {
            ctx: None,
            stored: Stored {
                book: loaded.book.clone(),
                prefs: loaded.prefs.clone(),
            },
            book: loaded.book,
            prefs: loaded.prefs,
            themes_unwritable: loaded.themes_unwritable,
            arrivals: HashMap::new(),
            changed_at: None,
            catalog,
            font: FontStatus::System,
            source: EditorFontSource::Bundled,
            installed: Some(BUNDLED_FONT.to_owned()),
            applied: false,
            pending: None,
            replies,
            reply_to,
            families: None,
            notice: None,
        };
        inner.sync_font();
        if publish {
            inner.publish();
        }
        Self {
            inner: Arc::new(Mutex::new(inner)),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    /// Tells the host which context to repaint and to install fonts into, and picks up a font the
    /// saved choices name.
    pub fn attach(&self, ctx: &egui::Context) {
        let mut inner = self.lock();
        inner.ctx = Some(ctx.clone());
        inner.applied = false;
        inner.apply();
        inner.sync_font();
        inner.publish();
    }

    /// Once a frame: picks up fonts that have been read, and saves what changed a moment ago.
    pub fn tick(&self, store: &Store, now: Instant) {
        let mut inner = self.lock();
        if inner.poll_fonts() {
            inner.publish();
        }
        if inner
            .changed_at
            .is_some_and(|at| now.duration_since(at) >= SAVE_DELAY)
        {
            inner.flush(store, now);
        }
    }

    /// Reads the themes and choices again, after iCloud Sync changed them. Unsaved changes of this
    /// Mac stay on top: they are saved a moment later and win, as the later edit.
    pub fn reload(&self, store: &Store) {
        self.lock().rebase(store.load_editor_themes());
    }

    /// Saves anything not saved yet. The app calls it as it quits.
    pub fn flush(&self, store: &Store) {
        self.lock().flush(store, Instant::now());
    }

    pub fn view(&self) -> View {
        let mut inner = self.lock();
        let ready = inner.catalog.is_ready();
        if ready && inner.families.is_none() {
            let names = family_list(inner.catalog.entries().into_iter().map(|e| e.family));
            inner.families = Some(Arc::new(names));
        }
        View {
            selected: inner.selection(),
            customs: inner
                .book
                .saved()
                .iter()
                .map(|theme| CustomTheme {
                    base: theme.base_theme(),
                    theme: theme.clone(),
                })
                .collect(),
            typography: inner.prefs.typography.clone(),
            effective: effective(&inner.book, &inner.prefs),
            font: inner.font.clone(),
            fonts_ready: ready,
            // The built-in font is there before the installed ones have been found.
            fonts: inner
                .families
                .clone()
                .unwrap_or_else(|| Arc::new(family_list(std::iter::empty()))),
            unwritable: inner.themes_unwritable.clone(),
            notice: inner.notice.clone(),
            arrivals: inner.arrivals.clone(),
        }
    }

    /// The themes to pick from and the one worn, for a menu.
    pub fn choices(&self) -> Choices {
        let inner = self.lock();
        Choices {
            selected: inner.selection(),
            customs: inner
                .book
                .saved()
                .iter()
                .map(|theme| (theme.id, theme.name.clone()))
                .collect(),
        }
    }

    /// Why `name` cannot be used for a theme (a new one, or `renaming`'s), if it cannot.
    pub fn name_problem(&self, name: &str, renaming: Option<ThemeId>) -> Option<String> {
        self.lock()
            .book
            .check_name(name, renaming)
            .err()
            .map(ThemeError::message)
    }

    /// The custom theme `id`, as it is now.
    pub fn theme(&self, id: ThemeId) -> Option<EditorTheme> {
        self.lock().book.get(id).cloned()
    }

    pub fn select(&self, selection: ThemeSelection) {
        let mut inner = self.lock();
        inner.prefs.selected = selection;
        inner.changed();
    }

    pub fn set_typography(&self, typography: Typography) {
        let mut inner = self.lock();
        inner.prefs.typography = typography.sanitized();
        inner.changed();
    }

    fn edit<R>(
        &self,
        change: impl FnOnce(&mut Inner) -> Result<R, ThemeError>,
    ) -> Result<R, ThemeChangeError> {
        let mut inner = self.lock();
        inner.writable()?;
        let result = change(&mut inner)?;
        inner.changed();
        Ok(result)
    }

    /// Makes a theme from `source` and wears it.
    pub fn create(&self, name: &str, source: ThemeSource) -> Result<ThemeId, ThemeChangeError> {
        self.edit(|inner| {
            let id = inner.book.create(new_user_id(), name, source, now_ms())?;
            inner.prefs.selected = ThemeSelection::Custom(id);
            Ok(id)
        })
    }

    /// A copy of `source`, to customise. It is worn.
    pub fn duplicate(&self, source: ThemeSource) -> Result<ThemeId, ThemeChangeError> {
        self.edit(|inner| {
            let id = inner.book.duplicate(new_user_id(), source, now_ms())?;
            inner.prefs.selected = ThemeSelection::Custom(id);
            Ok(id)
        })
    }

    pub fn rename(&self, id: ThemeId, name: &str) -> Result<(), ThemeChangeError> {
        self.edit(|inner| inner.book.rename(id, name, now_ms()))
    }

    /// Deletes a theme. If it was worn, the editor goes back to following the app.
    pub fn delete(&self, id: ThemeId) -> Result<(), ThemeChangeError> {
        self.edit(|inner| {
            inner.book.delete(id)?;
            if inner.prefs.selected == ThemeSelection::Custom(id) {
                inner.prefs.selected = ThemeSelection::Auto;
            }
            Ok(())
        })
    }

    pub fn set_color(
        &self,
        id: ThemeId,
        key: ColorKey,
        color: Rgba,
    ) -> Result<(), ThemeChangeError> {
        self.edit(|inner| inner.book.set_color(id, key, color, now_ms()))
    }

    pub fn reset_colors(&self, id: ThemeId, keys: &[ColorKey]) -> Result<(), ThemeChangeError> {
        self.edit(|inner| inner.book.reset_colors(id, keys, now_ms()))
    }

    pub fn reset_all(&self, id: ThemeId) -> Result<(), ThemeChangeError> {
        self.edit(|inner| inner.book.reset_all(id, now_ms()))
    }

    pub fn set_theme_typography(
        &self,
        id: ThemeId,
        typography: TypographyOverride,
    ) -> Result<(), ThemeChangeError> {
        self.edit(|inner| inner.book.set_typography(id, typography, now_ms()))
    }

    /// Puts a theme back as it was, for "Reset Changes".
    pub fn restore(&self, previous: EditorTheme) -> Result<(), ThemeChangeError> {
        self.edit(|inner| inner.book.restore(previous))
    }

    /// The text of a theme file for a built-in or custom theme, and a name for the file.
    pub fn export(&self, source: ThemeSource) -> Result<(String, String), ThemeChangeError> {
        let inner = self.lock();
        let theme = match source {
            ThemeSource::BuiltIn(built_in) => EditorTheme {
                id: 0,
                name: built_in.name().to_owned(),
                base: built_in.id().to_owned(),
                overrides: Default::default(),
                typography: TypographyOverride::default(),
                version: 1,
                created_at: 0,
                updated_at: 0,
                extra: Default::default(),
            },
            ThemeSource::Custom(id) => inner.book.get(id).cloned().ok_or(ThemeError::Missing)?,
        };
        Ok((file_stem(&theme.name), codec::export(&theme)))
    }

    /// Asks for a theme file and reads it, on a worker that may wait as long as the person does.
    /// The answer is `None` when they cancel; [`Self::import`] takes the text.
    pub fn choose_file(&self) -> FileRead {
        let ctx = self.lock().ctx.clone();
        work_queue::SNAPSHOTS.start(ctx.as_ref().map(Into::into), || {
            files::choose_and_read(codec::MAX_FILE_BYTES)
        })
    }

    /// Asks where to save `source` as a theme file and writes it, on a worker that may wait as
    /// long as the person does. Returns the file's stem and the job, whose answer is the path it
    /// was written to (`None` when the person cancels).
    pub fn save_file(&self, source: ThemeSource) -> Result<(String, FileSave), ThemeChangeError> {
        let (stem, text) = self.export(source)?;
        let ctx = self.lock().ctx.clone();
        let name = stem.clone();
        let job = work_queue::SNAPSHOTS.start(ctx.as_ref().map(Into::into), move || {
            files::save(&name, files::EDITOR_KIND, &text)
        });
        Ok((stem, job))
    }

    /// Reads a theme file and wears the theme it makes. A file never replaces a theme: its name
    /// is made free and it gets an id of its own.
    pub fn import(&self, text: &str) -> Result<Imported, ThemeImportError> {
        let read = codec::import(text).map_err(ThemeImportError::File)?;
        let imported = self.edit(|inner| {
            let id = inner.book.import(new_user_id(), read.theme, now_ms())?;
            inner.prefs.selected = ThemeSelection::Custom(id);
            let name = inner
                .book
                .get(id)
                .map(|t| t.name.clone())
                .unwrap_or_default();
            Ok(Imported {
                id,
                name,
                skipped: read.skipped,
            })
        })?;
        Ok(imported)
    }
}

#[cfg(test)]
mod tests;
