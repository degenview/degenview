use crate::i18n::Preference;
use crate::model::MomentFormat;
use crate::model::app_theme::{AppTheme, AppThemeSlots, SLOTS_KEY};
use crate::model::chart::snapshot::{SnapshotHost, SnapshotPrefs};
use crate::model::chart::template::TemplateId;
use crate::model::drawings::favorites::FavoriteTools;
use crate::model::editor_theme::prefs::EditorPrefs;
use crate::model::timezone::ChartTimezone;
use crate::model::watchlist::{WatchlistSymbolDisplay, layout::Flags};
use crate::model::{DrawingStyle, Tool};
use crate::store::backup::Error;
use crate::store::{Store, drawing_template::DrawingPrefs};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

macro_rules! preferences {
    ($($field:ident: $type:ty => $key:literal),+ $(,)?) => {
        #[derive(Deserialize, PartialEq, Serialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct Preferences {
            $(pub(super) $field: Option<$type>,)+
            language: Preference,
            timezone: ChartTimezone,
            date_time: MomentFormat,
        }

        impl Preferences {
            const KEYS: &[&str] = &[$($key,)+];

            pub(super) fn capture(store: &Store) -> Result<Self, Error> {
                // Check the decodable optional storage before using the defaulting accessors.
                store.setting_strict::<Preference>(crate::store::language::KEY)?;
                store.setting_strict::<ChartTimezone>(crate::store::timezone::KEY)?;
                store.setting_strict::<MomentFormat>(crate::store::moment_format::KEY)?;
                if Self::KEYS != crate::sync::record::policy::PORTABLE_SETTINGS {
                    return Err(Error::Content);
                }
                let mut prefs = Self {
                    $($field: store.setting_strict($key)?,)+
                    language: store.language_preference(),
                    timezone: store.chart_timezone(),
                    date_time: store.moment_format(),
                };
                if let Some(snapshot) = &mut prefs.snapshot {
                    portable_snapshot(snapshot);
                }
                if let Some(slots) = &mut prefs.theme_slots {
                    slots.extra.clear();
                }
                if let Some(editor) = &mut prefs.editor {
                    editor.extra.clear();
                }
                Ok(prefs)
            }

            pub(super) fn apply(&self, store: &Store) -> Result<(), Error> {
                $(
                    match &self.$field {
                        Some(value) => store.set_setting($key, value)?,
                        None => store.remove_setting($key)?,
                    }
                )+
                store.set_language_preference(self.language)?;
                store.set_chart_timezone(self.timezone)?;
                store.set_moment_format(self.date_time)?;
                Ok(())
            }
        }
    };
}

preferences! {
    theme: AppTheme => "appTheme",
    theme_slots: AppThemeSlots => "app.themeSlots",
    drawing_defaults: HashMap<Tool, DrawingStyle> => "drawing.defaults",
    drawing: DrawingPrefs => "drawing.prefs",
    drawing_favorites: FavoriteTools => "drawing.favorites",
    snapshot: SnapshotPrefs => "snapshot.prefs",
    editor: EditorPrefs => "editor.prefs",
    indicator_favorites: Vec<String> => "indicatorPicker.favorites",
    pinned_timeframes: Vec<String> => "timeframePicker.pinned",
    favorite_timeframes: Vec<String> => "timeframePicker.favorites",
    hidden_timeframes: Vec<String> => "timeframePicker.hidden",
    default_template: TemplateId => "chart.defaultTemplate",
    watchlist_flags: Flags => "watchlist.flags",
    watchlist_symbol_display: HashMap<String, WatchlistSymbolDisplay> => "watchlist.symbolDisplay",
}

impl Preferences {
    pub(super) fn validate(&self) -> Result<(), Error> {
        if let Some(snapshot) = &self.snapshot {
            let mut reviewed = snapshot.clone();
            portable_snapshot(&mut reviewed);
            if &reviewed != snapshot {
                return Err(Error::Content);
            }
        }
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| !editor.extra.is_empty())
            || self
                .theme_slots
                .as_ref()
                .is_some_and(|slots| !slots.extra.is_empty())
        {
            return Err(Error::Content);
        }
        Ok(())
    }

    pub(super) fn preserve_local_fields(&self, store: &Store) -> Result<(), Error> {
        let local_snapshot: Option<SnapshotPrefs> = store.setting_strict(SnapshotPrefs::KEY)?;
        let local_editor: Option<EditorPrefs> =
            store.setting_strict(crate::model::editor_theme::prefs::KEY)?;
        let local_slots: Option<AppThemeSlots> = store.setting_strict(SLOTS_KEY)?;
        self.apply(store)?;
        if let Some(local) = local_slots
            && !local.extra.is_empty()
        {
            let mut merged = self.theme_slots.clone().unwrap_or_default();
            merged.extra = local.extra;
            store.set_setting(SLOTS_KEY, &merged)?;
        }

        if let Some(local) = local_snapshot {
            let mut local_only = local.clone();
            let mut portable = local;
            portable_snapshot(&mut portable);
            local_only.providers.retain(|id, values| {
                values.retain(|key, _| {
                    !portable
                        .providers
                        .get(id)
                        .is_some_and(|fields| fields.contains_key(key))
                });
                !values.is_empty()
            });
            if !local_only.consented.is_empty() || !local_only.providers.is_empty() {
                let mut merged = self.snapshot.clone().unwrap_or_default();
                merged.consented = local_only.consented;
                for (id, fields) in local_only.providers {
                    let destination = merged.providers.entry(id).or_default();
                    for (key, value) in fields {
                        destination.entry(key).or_insert(value);
                    }
                }
                store.set_setting(SnapshotPrefs::KEY, &merged)?;
            }
        }
        if let Some(local) = local_editor
            && !local.extra.is_empty()
        {
            let mut merged = self.editor.clone().unwrap_or_default();
            merged.extra = local.extra;
            store.set_setting(crate::model::editor_theme::prefs::KEY, &merged)?;
        }
        Ok(())
    }
}

fn portable_snapshot(prefs: &mut SnapshotPrefs) {
    use crate::model::chart::snapshot::SELF_HOSTED;
    prefs.consented.clear();
    prefs.provider = prefs
        .provider
        .take()
        .filter(|id| matches!(id.as_str(), SELF_HOSTED | "imgbb"));
    prefs.providers.retain(|id, fields| {
        // Only reviewed keys travel. In particular a generic provider field map must never
        // carry a credential even if an old build wrote one there.
        fields.retain(|key, value| match (id.as_str(), key.as_str()) {
            (SELF_HOSTED, "host") => SnapshotHost::parse(value).is_ok(),
            ("imgbb", "expiry") => matches!(
                value.as_str(),
                "1d" | "7d" | "30d" | "90d" | "180d" | "never"
            ),
            _ => false,
        });
        !fields.is_empty()
    });
}
