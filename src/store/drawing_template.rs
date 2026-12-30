//! Persistence for drawing styles: the saved templates (the `drawing_template` document table),
//! each tool's default style (the `drawing.defaults` setting) and the strip's drawing options
//! (the `drawing.prefs` setting).
//!
//! [`DrawingTemplateStore`] mirrors [`ChartTemplateStore`](super::chart::template): every change
//! reads the table again first so a second window cannot overwrite a stale list, validates,
//! writes in one transaction and only then shows the result, and a table that cannot be read is
//! never written. None of it holds a drawing's coordinates.
//!
//! The strip's options are one set for the whole app: a tab writes only the options it changed
//! and takes the others from the store.

use crate::clock::now_ms;
use crate::model::chart::template::{TemplateError, TemplateId, new_user_id};
use crate::model::drawings::synced::Reach;
use crate::model::drawings::template::{DrawingTemplate, TemplateBook, style_for};
use crate::model::{CursorMode, DrawingStyle, Tool, Visibility};
use crate::store::{Document, SharedStore, Store};
use degenview_market_core::lock::lock;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TABLE: &str = "drawing_template";
const DEFAULTS_KEY: &str = "drawing.defaults";
/// The timeframes each tool's next drawing is shown on: the look's other half, kept apart from
/// `drawing.defaults` so a build from before it was kept still reads that setting whole.
const VISIBILITY_KEY: &str = "drawing.default_visibility";
const PREFS_KEY: &str = "drawing.prefs";
/// How long the defaults read from the store are trusted before another tab's change is looked
/// for.
const REFRESH_AFTER: Duration = Duration::from_secs(3);

impl Document for DrawingTemplate {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

/// The strip's drawing options, remembered between launches.
///
/// This setting syncs, so a newer build may have written a value this one does not know (a tool it
/// has not got, a magnet mode it lacks). Each field is read on its own: one it cannot read falls
/// back to its default and the others are kept, instead of every option resetting.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct DrawingPrefs {
    #[serde(deserialize_with = "magnet_or_default")]
    pub magnet: crate::model::MagnetMode,
    /// Whether a drawing tool stays in hand after it has drawn; off, as in TradingView.
    ///
    /// Stored as `keep_tool`. `keep_drawing`, which this replaces, defaulted to on and was saved
    /// along with any other option, so it does not say what anyone chose. It is left unread (and
    /// untouched, for the older builds that sync it).
    #[serde(rename = "keep_tool", deserialize_with = "keep_drawing_or_default")]
    pub keep_drawing: bool,
    /// The tool the grouped brushes, arrows and shapes tile shows.
    #[serde(deserialize_with = "group_tool_or_default")]
    pub group_tool: Tool,
    /// The tool the Lines tile shows.
    #[serde(deserialize_with = "line_tool_or_default")]
    pub line_tool: Tool,
    /// The tool the text and notes tile shows.
    #[serde(deserialize_with = "note_tool_or_default")]
    pub note_tool: Tool,
    /// The tool the chart patterns, Elliott waves and cycles tile shows.
    #[serde(deserialize_with = "pattern_tool_or_default")]
    pub pattern_tool: Tool,
    /// The tool the forecasting, volume and measurement tile shows.
    #[serde(deserialize_with = "forecast_tool_or_default")]
    pub forecast_tool: Tool,
    /// The tool the Fibonacci and Gann tile shows.
    #[serde(deserialize_with = "fib_tool_or_default")]
    pub fib_tool: Tool,
    /// The cursor over the plot.
    #[serde(deserialize_with = "cursor_or_default")]
    pub cursor: CursorMode,
    /// Whether holding the button still shows the values of the bar under the pointer.
    #[serde(deserialize_with = "values_tooltip_or_default")]
    pub values_tooltip: bool,
    /// What to do with the locked drawings when a group or a selection is removed: `None` asks,
    /// else the answer given with "Don't show again" (remove them, or keep them).
    #[serde(deserialize_with = "remove_locked_or_default")]
    pub remove_locked: Option<bool>,
    /// How far a new drawing is shared; `None` keeps it the chart's own. Shared in its layout
    /// unless said otherwise, as in TradingView.
    #[serde(deserialize_with = "sync_or_default")]
    pub sync: Option<Reach>,
}

/// `T` read from whatever the field holds, or `fallback` when this version cannot read it.
fn field_or<'de, D, T>(deserializer: D, fallback: T) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or(fallback))
}

fn magnet_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<crate::model::MagnetMode, D::Error> {
    field_or(deserializer, DrawingPrefs::default().magnet)
}

fn keep_drawing_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().keep_drawing)
}

fn group_tool_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Tool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().group_tool)
}

fn line_tool_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Tool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().line_tool)
}

fn note_tool_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Tool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().note_tool)
}

fn pattern_tool_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Tool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().pattern_tool)
}

fn forecast_tool_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Tool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().forecast_tool)
}

fn fib_tool_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Tool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().fib_tool)
}

fn cursor_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<CursorMode, D::Error> {
    field_or(deserializer, DrawingPrefs::default().cursor)
}

fn values_tooltip_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    field_or(deserializer, DrawingPrefs::default().values_tooltip)
}

fn remove_locked_or_default<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<bool>, D::Error> {
    field_or(deserializer, DrawingPrefs::default().remove_locked)
}

fn sync_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Reach>, D::Error> {
    field_or(deserializer, DrawingPrefs::default().sync)
}

impl Default for DrawingPrefs {
    fn default() -> Self {
        Self {
            magnet: crate::model::MagnetMode::Off,
            keep_drawing: false,
            group_tool: Tool::Brush,
            line_tool: Tool::TrendLine,
            note_tool: Tool::Text,
            pattern_tool: Tool::XabcdPattern,
            forecast_tool: Tool::LongPosition,
            fib_tool: Tool::FibRetracement,
            cursor: CursorMode::Cross,
            values_tooltip: true,
            remove_locked: None,
            sync: Some(Reach::Layout),
        }
    }
}

impl DrawingPrefs {
    /// The prefs with each tile's tool brought back to one its menu holds, so a stored value
    /// that names something else (a hand-edited row) cannot leave a tile with the wrong glyph.
    pub fn sanitized(mut self) -> Self {
        use crate::model::ToolGroup;
        let defaults = Self::default();
        if !ToolGroup::MENU.contains(&self.group_tool.spec().group) {
            self.group_tool = defaults.group_tool;
        }
        if !ToolGroup::LINE_MENU.contains(&self.line_tool.spec().group) {
            self.line_tool = defaults.line_tool;
        }
        if !ToolGroup::NOTE_MENU.contains(&self.note_tool.spec().group) {
            self.note_tool = defaults.note_tool;
        }
        if !ToolGroup::PATTERN_MENU.contains(&self.pattern_tool.spec().group) {
            self.pattern_tool = defaults.pattern_tool;
        }
        if !ToolGroup::FORECAST_MENU.contains(&self.forecast_tool.spec().group) {
            self.forecast_tool = defaults.forecast_tool;
        }
        if !ToolGroup::FIB_MENU.contains(&self.fib_tool.spec().group) {
            self.fib_tool = defaults.fib_tool;
        }
        self.cursor = self.cursor.resting();
        self
    }
}

impl Store {
    /// The strip's remembered options.
    pub fn drawing_prefs(&self) -> DrawingPrefs {
        self.setting::<DrawingPrefs>(PREFS_KEY)
            .unwrap_or_default()
            .sanitized()
    }

    /// Writes the options that differ between `from` and `to` over the stored ones. Every other
    /// option keeps what is stored, including one this version cannot read: another tab, or
    /// another Mac, may have chosen it since the caller last looked.
    fn change_drawing_prefs(&self, from: &DrawingPrefs, to: &DrawingPrefs) -> rusqlite::Result<()> {
        let fields = |prefs| match serde_json::to_value(prefs) {
            Ok(serde_json::Value::Object(fields)) => fields,
            _ => Default::default(),
        };
        let before = fields(from);
        let mut changed = fields(to);
        changed.retain(|key, value| before.get(key) != Some(value));
        if changed.is_empty() {
            return Ok(());
        }
        let mut stored: serde_json::Map<String, serde_json::Value> =
            self.setting(PREFS_KEY).unwrap_or_default();
        stored.extend(changed);
        self.set_setting(PREFS_KEY, &stored)
    }

    /// The saved templates in the order they were made. One row this version cannot decode fails
    /// the read, so a caller that writes the list back can never drop that row.
    pub fn drawing_templates_strict(&self) -> rusqlite::Result<Vec<DrawingTemplate>> {
        self.documents_strict(TABLE)
    }

    pub fn replace_drawing_templates(&self, templates: &[DrawingTemplate]) -> rusqlite::Result<()> {
        self.replace_documents(TABLE, templates)
    }
}

pub struct DrawingTemplateStore {
    store: SharedStore,
    book: TemplateBook,
    /// `book`'s templates, shared with the charts' frames so a frame copies nothing.
    shared_templates: Arc<[DrawingTemplate]>,
    defaults: HashMap<Tool, DrawingStyle>,
    default_visibility: HashMap<Tool, Visibility>,
    /// Why the saved templates could not be read; nothing is written while it is set.
    load_error: Option<String>,
    /// Why the defaults could not be read; they are not written while it is set.
    defaults_error: Option<String>,
    read_at: Instant,
}

impl DrawingTemplateStore {
    pub fn new(store: SharedStore) -> Self {
        let mut this = Self {
            store,
            book: TemplateBook::default(),
            shared_templates: Arc::from([]),
            defaults: HashMap::new(),
            default_visibility: HashMap::new(),
            load_error: None,
            defaults_error: None,
            read_at: Instant::now(),
        };
        this.reload();
        this
    }

    fn reload(&mut self) {
        let shared = self.store.clone();
        let store = lock(&shared);
        match store.drawing_templates_strict() {
            Ok(templates) => {
                self.set_book(TemplateBook::new(templates));
                self.load_error = None;
            }
            Err(error) => self.load_error = Some(error.to_string()),
        }
        match store.setting_strict::<HashMap<Tool, DrawingStyle>>(DEFAULTS_KEY) {
            Ok(defaults) => {
                self.defaults = defaults
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(tool, style)| (tool, style.sanitized()))
                    .collect();
                self.defaults_error = None;
            }
            Err(error) => self.defaults_error = Some(error.to_string()),
        }
        match store.setting_strict::<HashMap<Tool, Visibility>>(VISIBILITY_KEY) {
            Ok(visibility) => self.default_visibility = visibility.unwrap_or_default(),
            Err(error) => self.defaults_error = Some(error.to_string()),
        }
        self.read_at = Instant::now();
    }

    /// Reads the store again when what was read is a few seconds old, so a default set in
    /// another tab reaches this one.
    pub fn refresh(&mut self, now: Instant) {
        if now.saturating_duration_since(self.read_at) >= REFRESH_AFTER {
            self.reload();
        }
    }

    fn set_book(&mut self, book: TemplateBook) {
        self.shared_templates = book.saved().into();
        self.book = book;
    }

    /// The saved templates, for sharing: cloning the handle copies none of them.
    pub fn templates(&self) -> Arc<[DrawingTemplate]> {
        Arc::clone(&self.shared_templates)
    }

    pub fn book(&self) -> &TemplateBook {
        &self.book
    }

    /// The user's default styles by tool; a tool without one starts from its built-in look.
    pub fn defaults(&self) -> &HashMap<Tool, DrawingStyle> {
        &self.defaults
    }

    /// The timeframes a tool's next drawing is shown on; a tool without one shows everywhere.
    pub fn default_visibility(&self) -> &HashMap<Tool, Visibility> {
        &self.default_visibility
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    fn mutate<R>(
        &mut self,
        change: impl FnOnce(&mut TemplateBook) -> Result<R, TemplateError>,
    ) -> Result<R, String> {
        if let Some(error) = &self.load_error {
            return Err(format!(
                "Saved drawing templates could not be read ({error}), so none are changed."
            ));
        }
        let shared = self.store.clone();
        let store = lock(&shared);
        let fresh = match store.drawing_templates_strict() {
            Ok(fresh) => fresh,
            Err(error) => {
                self.load_error = Some(error.to_string());
                return Err(format!(
                    "Saved drawing templates could not be read ({error}), so none are changed."
                ));
            }
        };
        let mut book = TemplateBook::new(fresh);
        let result = change(&mut book).map_err(TemplateError::message);
        if result.is_ok() {
            store
                .replace_drawing_templates(book.saved())
                .map_err(|error| format!("Could not save the template: {error}"))?;
        }
        self.set_book(book);
        result
    }

    pub fn save(
        &mut self,
        name: &str,
        tool: Tool,
        style: &DrawingStyle,
        text: Option<String>,
        visibility: Visibility,
    ) -> Result<TemplateId, String> {
        let style = *style;
        self.mutate(|book| book.save(new_user_id(), name, tool, style, text, visibility, now_ms()))
    }

    /// Saves over the template `id`: it keeps its name and takes `style`, `text` and `visibility`.
    pub fn save_over(
        &mut self,
        id: TemplateId,
        style: &DrawingStyle,
        text: Option<String>,
        visibility: Visibility,
    ) -> Result<(), String> {
        let style = *style;
        self.mutate(|book| book.save_over(id, style, text, visibility, now_ms()))
    }

    pub fn rename(&mut self, id: TemplateId, name: &str) -> Result<(), String> {
        self.mutate(|book| book.rename(id, name, now_ms()))
    }

    pub fn delete(&mut self, id: TemplateId) -> Result<(), String> {
        self.mutate(|book| book.delete(id))
    }

    /// Makes `style` and `visibility` the look new drawings of `tool` start with.
    pub fn set_default(
        &mut self,
        tool: Tool,
        style: &DrawingStyle,
        visibility: Visibility,
    ) -> Result<(), String> {
        self.write_defaults(|defaults, shown| {
            defaults.insert(tool, style.sanitized());
            set_shown(shown, tool, visibility);
        })
    }

    /// Makes `style` the look of `tool`'s next drawing, as a restyle does. Whether that differs
    /// is judged against the stored defaults, never this store's copy, which another tab may
    /// have outdated. A look the next drawing would have anyway stores nothing.
    pub fn remember(
        &mut self,
        tool: Tool,
        style: &DrawingStyle,
        visibility: Visibility,
    ) -> Result<(), String> {
        let style = style.sanitized();
        self.write_defaults(|defaults, shown| {
            if style_for(tool, defaults) != style {
                defaults.insert(tool, style);
            }
            set_shown(shown, tool, visibility);
        })
    }

    /// Goes back to the built-in look for `tool`.
    pub fn reset_default(&mut self, tool: Tool) -> Result<(), String> {
        self.write_defaults(|defaults, shown| {
            defaults.remove(&tool);
            shown.remove(&tool);
        })
    }

    fn write_defaults(
        &mut self,
        change: impl FnOnce(&mut HashMap<Tool, DrawingStyle>, &mut HashMap<Tool, Visibility>),
    ) -> Result<(), String> {
        if let Some(error) = &self.defaults_error {
            return Err(format!(
                "Default styles could not be read ({error}), so none are changed."
            ));
        }
        let shared = self.store.clone();
        let store = lock(&shared);
        // Read and written under one write lock, so what is replaced is what was read.
        let written = store.in_transaction(|| {
            let mut defaults = store
                .setting_strict::<HashMap<Tool, DrawingStyle>>(DEFAULTS_KEY)
                .map_err(DefaultsError::Unreadable)?
                .unwrap_or_default();
            let mut shown = store
                .setting_strict::<HashMap<Tool, Visibility>>(VISIBILITY_KEY)
                .map_err(DefaultsError::Unreadable)?
                .unwrap_or_default();
            let (stored, stored_shown) = (defaults.clone(), shown.clone());
            change(&mut defaults, &mut shown);
            if defaults != stored {
                store.set_setting(DEFAULTS_KEY, &defaults)?;
            }
            if shown != stored_shown {
                store.set_setting(VISIBILITY_KEY, &shown)?;
            }
            Ok((defaults, shown))
        });
        match written {
            Ok((defaults, shown)) => {
                self.defaults = defaults;
                self.default_visibility = shown;
                Ok(())
            }
            Err(DefaultsError::Unreadable(error)) => {
                self.defaults_error = Some(error.to_string());
                Err(format!(
                    "Default styles could not be read ({error}), so none are changed."
                ))
            }
            Err(DefaultsError::Save(error)) => Err(format!("Could not save the default: {error}")),
        }
    }

    /// The strip's remembered options.
    pub fn prefs(&self) -> DrawingPrefs {
        *lock(&self.store).drawing_prefs_cached()
    }

    /// Saves what a tab changed, from the options it last saw (`seen`) to the ones it holds
    /// (`mine`), and answers the options as they are now. With nothing changed this only reads.
    /// A change that cannot be saved stays the tab's.
    pub fn sync_prefs(&self, seen: &DrawingPrefs, mine: &DrawingPrefs) -> DrawingPrefs {
        if seen != mine && lock(&self.store).change_drawing_prefs(seen, mine).is_err() {
            return *mine;
        }
        self.prefs()
    }

    /// Remembers what to do with locked drawings in a removal, instead of asking.
    pub fn set_remove_locked(&self, remove: bool) {
        let prefs = self.prefs();
        let answered = DrawingPrefs {
            remove_locked: Some(remove),
            ..prefs
        };
        let _ = lock(&self.store).change_drawing_prefs(&prefs, &answered);
    }
}

/// Why a change to the default styles was not saved.
/// Keeps only a visibility that differs from showing everywhere, which a missing entry says.
fn set_shown(shown: &mut HashMap<Tool, Visibility>, tool: Tool, visibility: Visibility) {
    if visibility == Visibility::default() {
        shown.remove(&tool);
    } else {
        shown.insert(tool, visibility);
    }
}

enum DefaultsError {
    Unreadable(rusqlite::Error),
    Save(rusqlite::Error),
}

impl From<rusqlite::Error> for DefaultsError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Save(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MagnetMode, VisibilityRow};
    use std::sync::{Arc, Mutex};

    fn shared() -> SharedStore {
        Arc::new(Mutex::new(Store::open_in_memory().expect("open")))
    }

    fn style(width: f32) -> DrawingStyle {
        let mut style = Tool::Rectangle.default_style();
        style.stroke.width = width;
        style
    }

    #[test]
    fn defaults_made_unreadable_while_a_save_waited_are_not_written_over() {
        use crate::store::other_writer::{database, while_another_writes};
        let path = database("late-default");
        let store = Arc::new(Mutex::new(Store::open(&path).expect("open")));
        let mut templates = DrawingTemplateStore::new(store.clone());
        let late = format!("INSERT INTO setting (key, value) VALUES ('{DEFAULTS_KEY}', '7')");

        let saved = while_another_writes(&path, &late, || {
            templates.set_default(Tool::Rectangle, &style(2.0), Visibility::ALL)
        });

        assert!(saved.is_err());
        let kept = store.lock().unwrap().setting::<u32>(DEFAULTS_KEY);
        assert_eq!(kept, Some(7));
    }

    #[test]
    fn every_tools_template_and_default_keep_its_levels_and_settings() {
        let store = shared();
        let mut templates = DrawingTemplateStore::new(store.clone());
        for tool in Tool::GROUPED {
            let mut custom = tool.default_style();
            custom.pitchfork_levels[2].ratio = 0.45;
            custom.pitchfork_levels[2].line.enabled = true;
            custom.channel_levels[1].line.enabled = true;
            custom.regression.upper_dev = 1.25;
            custom.regression.pearson = false;
            custom.use_one_color = true;
            custom.text.size = 20.0;
            templates
                .save("Mine", tool, &custom, None, Visibility::ALL)
                .unwrap_or_else(|error| panic!("{tool:?}: {error}"));
            templates
                .set_default(tool, &custom, Visibility::ALL)
                .unwrap();
        }
        // A new session reads every one back, for the tool it was saved for.
        let mut again = DrawingTemplateStore::new(store);
        again.refresh(Instant::now() + REFRESH_AFTER);
        for tool in Tool::GROUPED {
            let saved = again.book().for_tool(tool);
            assert_eq!(saved.len(), 1, "{tool:?}");
            let style = saved[0].style;
            assert_eq!(style.pitchfork_levels[2].ratio, 0.45, "{tool:?}");
            assert!(style.channel_levels[1].line.enabled && style.use_one_color);
            assert_eq!(style.regression.upper_dev, 1.25);
            assert!(!style.regression.pearson);
            assert_eq!(again.defaults()[&tool], style, "{tool:?}");
        }
        // And a new Ray starts from what its default says, not the built-in look.
        assert_eq!(again.defaults()[&Tool::Ray].text.size, 20.0);
    }

    #[test]
    fn templates_persist_and_a_new_session_reads_them_back() {
        let store = shared();
        let mut templates = DrawingTemplateStore::new(store.clone());
        let id = templates
            .save("Zone", Tool::Rectangle, &style(5.0), None, Visibility::ALL)
            .expect("saved");
        let other = templates
            .save("Ring", Tool::Ellipse, &style(3.0), None, Visibility::ALL)
            .expect("saved");
        templates.rename(other, "Halo").expect("renamed");

        let restarted = DrawingTemplateStore::new(store);
        let saved = restarted.book().saved();
        assert_eq!(saved.len(), 2);
        assert_eq!((saved[0].id, saved[0].name.as_str()), (id, "Zone"));
        assert_eq!(saved[0].style.stroke.width, 5.0);
        assert_eq!(saved[1].name, "Halo");
        assert!(restarted.load_error().is_none());
    }

    #[test]
    fn a_replaced_template_is_read_back_with_its_new_style_and_text() {
        let shared = shared();
        let mut first = DrawingTemplateStore::new(shared.clone());
        let id = first
            .save(
                "Zone",
                Tool::Rectangle,
                &style(2.0),
                Some("Support".into()),
                Visibility::ALL,
            )
            .unwrap();
        first
            .save_over(id, &style(7.0), Some("Resistance".into()), Visibility::ALL)
            .unwrap();
        let second = DrawingTemplateStore::new(shared);
        let template = second.book().get(id).expect("saved");
        assert_eq!(
            (
                template.name.as_str(),
                template.style.stroke.width,
                template.text.as_deref()
            ),
            ("Zone", 7.0, Some("Resistance"))
        );
        assert!(
            first
                .save_over(id + 1, &style(1.0), None, Visibility::ALL)
                .is_err()
        );
    }

    #[test]
    fn a_change_made_elsewhere_is_not_overwritten() {
        let store = shared();
        let mut first = DrawingTemplateStore::new(store.clone());
        let mut second = DrawingTemplateStore::new(store.clone());
        first
            .save("From one", Tool::Arc, &style(1.0), None, Visibility::ALL)
            .unwrap();
        second
            .save("From two", Tool::Arc, &style(2.0), None, Visibility::ALL)
            .unwrap();
        let reread = DrawingTemplateStore::new(store);
        let names: Vec<&str> = reread
            .book()
            .saved()
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(names, vec!["From one", "From two"]);
        // A clash is reported and changes nothing.
        let error = second
            .save("from ONE", Tool::Arc, &style(3.0), None, Visibility::ALL)
            .unwrap_err();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(second.book().saved().len(), 2);
    }

    #[test]
    fn a_row_this_version_cannot_read_is_never_written_over() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .connection
            .execute(
                "INSERT INTO drawing_template (id, position, payload) VALUES ('1', 0, '{not json')",
                [],
            )
            .unwrap();
        let mut templates = DrawingTemplateStore::new(store.clone());
        assert!(templates.load_error().is_some());
        let error = templates
            .save("New", Tool::Arc, &style(1.0), None, Visibility::ALL)
            .unwrap_err();
        assert!(error.contains("could not be read"), "{error}");
        assert!(store.lock().unwrap().drawing_templates_strict().is_err());
    }

    #[test]
    fn a_remembered_look_is_judged_against_the_store_not_a_stale_copy() {
        let store = shared();
        let mut here = DrawingTemplateStore::new(store.clone());
        here.set_default(Tool::Rectangle, &style(2.0), Visibility::ALL)
            .unwrap();
        let mut there = DrawingTemplateStore::new(store.clone());
        there
            .remember(Tool::Rectangle, &style(4.0), Visibility::ALL)
            .unwrap();
        // `here` still holds 2 px, and the user picks 2 px in its tab.
        here.remember(Tool::Rectangle, &style(2.0), Visibility::ALL)
            .unwrap();
        let reread = DrawingTemplateStore::new(store);
        assert_eq!(reread.defaults()[&Tool::Rectangle].stroke.width, 2.0);
    }

    #[test]
    fn remembering_the_built_in_look_stores_nothing() {
        let mut templates = DrawingTemplateStore::new(shared());
        templates
            .remember(
                Tool::Rectangle,
                &Tool::Rectangle.default_style(),
                Visibility::ALL,
            )
            .unwrap();
        assert!(templates.defaults().is_empty());
    }

    #[test]
    fn defaults_are_set_and_reset_per_tool_and_survive_a_restart() {
        let store = shared();
        let mut templates = DrawingTemplateStore::new(store.clone());
        assert!(templates.defaults().is_empty());
        templates
            .set_default(Tool::Rectangle, &style(6.0), Visibility::ALL)
            .unwrap();
        templates
            .set_default(Tool::Arc, &style(4.0), Visibility::ALL)
            .unwrap();
        templates.reset_default(Tool::Arc).unwrap();
        let restarted = DrawingTemplateStore::new(store);
        assert_eq!(restarted.defaults().len(), 1);
        assert_eq!(restarted.defaults()[&Tool::Rectangle].stroke.width, 6.0);
    }

    #[test]
    fn the_timeframes_of_the_last_look_are_the_next_drawings_and_survive_a_restart() {
        let store = shared();
        let mut templates = DrawingTemplateStore::new(store.clone());
        let hidden = Visibility::ALL.with_row(VisibilityRow::Weeks, false);
        // The look is the built-in one, yet the timeframes differ: they are kept on their own.
        templates
            .remember(Tool::Rectangle, &Tool::Rectangle.default_style(), hidden)
            .unwrap();
        assert!(templates.defaults().is_empty());
        let restarted = DrawingTemplateStore::new(store.clone());
        assert_eq!(restarted.default_visibility()[&Tool::Rectangle], hidden);
        assert!(!restarted.default_visibility().contains_key(&Tool::Arc));
        // Showing everywhere again drops the entry, and Reset forgets them with the style.
        let mut again = DrawingTemplateStore::new(store.clone());
        again
            .remember(Tool::Rectangle, &style(3.0), Visibility::ALL)
            .unwrap();
        assert!(again.default_visibility().is_empty());
        again
            .remember(Tool::Rectangle, &style(3.0), hidden)
            .unwrap();
        again.reset_default(Tool::Rectangle).unwrap();
        assert!(
            DrawingTemplateStore::new(store)
                .default_visibility()
                .is_empty()
        );
    }

    #[test]
    fn a_default_set_in_another_tab_arrives_on_refresh() {
        let store = shared();
        let mut here = DrawingTemplateStore::new(store.clone());
        let mut there = DrawingTemplateStore::new(store);
        there
            .set_default(Tool::Circle, &style(8.0), Visibility::ALL)
            .unwrap();
        assert!(here.defaults().is_empty());
        here.refresh(Instant::now());
        assert!(here.defaults().is_empty(), "too soon to look");
        here.refresh(Instant::now() + REFRESH_AFTER);
        assert_eq!(here.defaults()[&Tool::Circle].stroke.width, 8.0);
    }

    #[test]
    fn unreadable_defaults_are_not_replaced() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .set_setting(DEFAULTS_KEY, &"not a map")
            .unwrap();
        let mut templates = DrawingTemplateStore::new(store.clone());
        assert!(
            templates
                .set_default(Tool::Arc, &style(2.0), Visibility::ALL)
                .is_err()
        );
        let kept: String = store.lock().unwrap().setting(DEFAULTS_KEY).unwrap();
        assert_eq!(kept, "not a map");
    }

    #[test]
    fn the_strips_options_are_remembered_and_a_tool_is_put_down_by_default() {
        let store = shared();
        let templates = DrawingTemplateStore::new(store.clone());
        assert_eq!(templates.prefs(), DrawingPrefs::default());
        assert!(!templates.prefs().keep_drawing);
        let chosen = DrawingPrefs {
            magnet: MagnetMode::Strong,
            keep_drawing: true,
            group_tool: Tool::Curve,
            line_tool: Tool::SchiffPitchfork,
            note_tool: Tool::Pin,
            pattern_tool: Tool::SineLine,
            forecast_tool: Tool::DateAndPriceRange,
            fib_tool: Tool::FibRetracement,
            cursor: CursorMode::Dot,
            values_tooltip: false,
            remove_locked: None,
            sync: None,
        };
        assert_eq!(templates.sync_prefs(&templates.prefs(), &chosen), chosen);
        assert_eq!(DrawingTemplateStore::new(store).prefs(), chosen);
    }

    #[test]
    fn a_keep_drawing_saved_while_it_was_the_default_does_not_hold_the_tool() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({"magnet": "weak", "keep_drawing": true}),
            )
            .unwrap();
        let templates = DrawingTemplateStore::new(store.clone());
        let seen = templates.prefs();
        assert!(!seen.keep_drawing);
        assert_eq!(seen.magnet, MagnetMode::Weak, "the other options are kept");
        templates.sync_prefs(
            &seen,
            &DrawingPrefs {
                keep_drawing: true,
                ..seen
            },
        );
        assert!(
            DrawingTemplateStore::new(store.clone())
                .prefs()
                .keep_drawing
        );
        let kept: serde_json::Value = store.lock().unwrap().setting(PREFS_KEY).unwrap();
        assert_eq!(
            kept["keep_drawing"], true,
            "left for the builds that read it"
        );
    }

    #[test]
    fn a_tab_saves_only_what_it_changed_and_takes_the_rest_from_the_store() {
        let store = shared();
        let first = DrawingTemplateStore::new(store.clone());
        let second = DrawingTemplateStore::new(store.clone());
        let stale = second.prefs();
        first.sync_prefs(
            &stale,
            &DrawingPrefs {
                sync: Some(Reach::Global),
                ..stale
            },
        );
        first.set_remove_locked(true);
        let now = second.sync_prefs(
            &stale,
            &DrawingPrefs {
                magnet: MagnetMode::Strong,
                ..stale
            },
        );
        assert_eq!(now.magnet, MagnetMode::Strong);
        assert_eq!(now.sync, Some(Reach::Global));
        assert_eq!(now.remove_locked, Some(true));
        assert_eq!(first.prefs(), now);
    }

    #[test]
    fn saving_an_option_keeps_what_this_version_cannot_read() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({"magnet": "a_future_mode", "a_future_option": 1}),
            )
            .unwrap();
        let templates = DrawingTemplateStore::new(store.clone());
        let seen = templates.prefs();
        templates.sync_prefs(
            &seen,
            &DrawingPrefs {
                keep_drawing: true,
                ..seen
            },
        );
        let kept: serde_json::Value = store.lock().unwrap().setting(PREFS_KEY).unwrap();
        assert_eq!(
            kept,
            serde_json::json!({
                "magnet": "a_future_mode",
                "a_future_option": 1,
                "keep_tool": true,
            })
        );
    }

    #[test]
    fn a_value_this_version_does_not_know_resets_only_its_own_option() {
        let store = shared();
        // A newer build's tile tool, and a magnet mode this one lacks, beside options it reads.
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({
                    "magnet": "a_future_mode",
                    "keep_tool": true,
                    "group_tool": "Arc",
                    "line_tool": "AToolFromTheFuture",
                    "note_tool": "Callout",
                    "pattern_tool": "ElliottImpulse",
                    "forecast_tool": "AnchoredVwap",
                    "fib_tool": "AToolFromTheFuture",
                }),
            )
            .unwrap();
        let prefs = DrawingTemplateStore::new(store.clone()).prefs();
        assert_eq!(prefs.magnet, MagnetMode::Off, "the unknown mode falls back");
        assert!(prefs.keep_drawing, "what it can read is kept");
        assert_eq!(prefs.group_tool, Tool::Arc);
        assert_eq!(
            prefs.line_tool,
            Tool::TrendLine,
            "the unknown tool falls back"
        );
        assert_eq!(prefs.note_tool, Tool::Callout);
        assert_eq!(prefs.pattern_tool, Tool::ElliottImpulse);
        assert_eq!(prefs.forecast_tool, Tool::AnchoredVwap);
        assert_eq!(prefs.fib_tool, Tool::FibRetracement);
        // A value of the wrong kind altogether is the same.
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({"keep_tool": "yes", "note_tool": 7, "group_tool": "Arc"}),
            )
            .unwrap();
        let prefs = DrawingTemplateStore::new(store).prefs();
        assert!(!prefs.keep_drawing, "the default");
        assert_eq!(prefs.note_tool, Tool::Text);
        assert_eq!(prefs.group_tool, Tool::Arc);
    }

    #[test]
    fn the_cursor_defaults_to_the_cross_with_the_tooltip_on() {
        let prefs = DrawingPrefs::default();
        assert_eq!(prefs.cursor, CursorMode::Cross);
        assert!(prefs.values_tooltip);
    }

    #[test]
    fn prefs_saved_before_the_cursor_menu_read_as_the_cross() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({"magnet": "weak", "keep_tool": true}),
            )
            .unwrap();
        let prefs = DrawingTemplateStore::new(store).prefs();
        assert_eq!(prefs.cursor, CursorMode::Cross);
        assert!(prefs.values_tooltip, "on, as it always effectively was");
        assert!(prefs.keep_drawing, "the options it had are kept");
    }

    #[test]
    fn a_cursor_this_version_does_not_know_resets_only_the_cursor() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({
                    "cursor": "Magic",
                    "values_tooltip": false,
                    "keep_tool": true,
                }),
            )
            .unwrap();
        let prefs = DrawingTemplateStore::new(store).prefs();
        assert_eq!(prefs.cursor, CursorMode::Cross);
        assert!(!prefs.values_tooltip, "what it can read is kept");
        assert!(prefs.keep_drawing);
    }

    #[test]
    fn a_stored_mode_of_the_moment_comes_back_as_the_cross() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .set_setting(PREFS_KEY, &serde_json::json!({ "cursor": "Eraser" }))
            .unwrap();
        let prefs = DrawingTemplateStore::new(store).prefs();
        assert_eq!(
            prefs.cursor,
            CursorMode::Cross,
            "the Eraser must not persist"
        );
    }

    #[test]
    fn prefs_saved_before_a_tile_open_on_its_first_tool_and_odd_tools_are_replaced() {
        let store = shared();
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({"magnet": "weak", "group_tool": "Arc"}),
            )
            .unwrap();
        let prefs = DrawingTemplateStore::new(store.clone()).prefs();
        assert_eq!(prefs.line_tool, Tool::TrendLine);
        assert_eq!(prefs.group_tool, Tool::Arc);
        // A tile can only show a tool its own menu holds.
        store
            .lock()
            .unwrap()
            .set_setting(
                PREFS_KEY,
                &serde_json::json!({
                    "group_tool": "Ray",
                    "line_tool": "Brush",
                    "note_tool": "Arc",
                    "pattern_tool": "Rectangle",
                    "forecast_tool": "Rectangle",
                    "fib_tool": "Rectangle",
                }),
            )
            .unwrap();
        let prefs = DrawingTemplateStore::new(store).prefs();
        assert_eq!(prefs.group_tool, Tool::Brush);
        assert_eq!(prefs.line_tool, Tool::TrendLine);
        assert_eq!(prefs.note_tool, Tool::Text);
        assert_eq!(prefs.pattern_tool, Tool::XabcdPattern);
        assert_eq!(prefs.forecast_tool, Tool::LongPosition);
        assert_eq!(prefs.fib_tool, Tool::FibRetracement);
    }
}
