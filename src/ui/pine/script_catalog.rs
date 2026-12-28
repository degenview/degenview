//! The saved scripts a chart can run, as the "+" menu and the chart settings list them.
//!
//! `ScriptStore::all_scripts` rescans the Scripts folder, so nothing may call it per frame: the
//! list is read at most every [`REFRESH`] and shared by every chart and the settings sheet, and a
//! caller asks for it only while a menu or the Scripts page is open.

use crate::model::pine::script::{LocalScript, ScriptType};
use crate::store::scripts::ScriptStore;
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(2);

/// Every saved indicator and strategy, by name. Libraries are not scripts a chart can run.
pub type Scripts = Arc<Vec<Arc<LocalScript>>>;

/// Saved library include files, by file name (`Helpers.mqh`).
pub type IncludeFiles = Arc<HashMap<String, String>>;

#[derive(Clone)]
struct Cache {
    scripts: Scripts,
    includes: IncludeFiles,
    read_at: Instant,
}

fn cache_id() -> egui::Id {
    egui::Id::unique("script-catalog")
}

fn cached(ctx: &egui::Context) -> Option<Cache> {
    ctx.data(|data| data.get_temp::<Cache>(cache_id()))
}

fn empty_cache() -> Cache {
    Cache {
        scripts: Arc::new(Vec::new()),
        includes: Arc::new(HashMap::new()),
        read_at: Instant::now(),
    }
}

fn refreshable(ctx: &egui::Context) -> Cache {
    if let Some(cache) = cached(ctx)
        && (cfg!(test) || cache.read_at.elapsed() < REFRESH)
    {
        return cache;
    }
    let read = if cfg!(test) {
        None
    } else {
        ScriptStore::default_location().and_then(|mut store| store.all_scripts().ok())
    };
    match read {
        Some(all) => {
            publish(ctx, all);
            cached(ctx).unwrap_or_else(empty_cache)
        }
        // A failed read keeps the last list rather than emptying the menu.
        None => cached(ctx).unwrap_or_else(empty_cache),
    }
}

/// The saved scripts, re-read from disk when the last read is older than [`REFRESH`].
pub fn scripts(ctx: &egui::Context) -> Scripts {
    refreshable(ctx).scripts
}

/// The saved library includes, from the same read as [`scripts`].
pub fn include_files(ctx: &egui::Context) -> IncludeFiles {
    refreshable(ctx).includes
}

/// Stars the script `id`, or takes its star away, and shows it in the list at once.
pub fn set_favorite(ctx: &egui::Context, id: &str, favorite: bool) {
    // A test's scripts are only the published ones, never the folder.
    if !cfg!(test)
        && let Some(mut store) = ScriptStore::default_location()
        && store.set_favorite(id, favorite).is_err()
    {
        return;
    }
    if let Some(mut cache) = cached(ctx) {
        let updated = cache
            .scripts
            .iter()
            .map(|script| {
                let mut script = LocalScript::clone(script);
                if script.id == id {
                    script.is_favorite = favorite;
                }
                Arc::new(script)
            })
            .collect();
        cache.scripts = Arc::new(updated);
        cache.read_at = Instant::now();
        ctx.data_mut(|data| data.insert_temp(cache_id(), cache));
    }
}

/// Makes `all` the list [`scripts`] returns until the next read. Libraries are dropped from the
/// script list and kept as include files.
pub fn publish(ctx: &egui::Context, all: Vec<LocalScript>) -> Scripts {
    let mut scripts: Vec<Arc<LocalScript>> = Vec::new();
    let mut includes = HashMap::new();
    for script in all {
        if script.script_type == ScriptType::Library {
            let file = format!(
                "{}.{}",
                script.name,
                script.language.extension_for(script.script_type)
            );
            includes.insert(file, script.source);
        } else {
            scripts.push(Arc::new(script));
        }
    }
    scripts.sort_by_cached_key(|script| script.name.to_lowercase());
    let scripts = Arc::new(scripts);
    ctx.data_mut(|data| {
        data.insert_temp(
            cache_id(),
            Cache {
                scripts: scripts.clone(),
                includes: Arc::new(includes),
                read_at: Instant::now(),
            },
        );
    });
    scripts
}

/// The scripts whose name contains `query` (ignoring case and surrounding spaces): names that
/// start with it first, then the rest, each in the order given.
pub fn matching<'a>(
    scripts: impl IntoIterator<Item = &'a Arc<LocalScript>>,
    query: &str,
) -> Vec<&'a Arc<LocalScript>> {
    let needle = query.trim().to_lowercase();
    let mut prefix = Vec::new();
    let mut inside = Vec::new();
    for script in scripts {
        let name = script.name.to_lowercase();
        if needle.is_empty() || name.starts_with(&needle) {
            prefix.push(script);
        } else if name.contains(&needle) {
            inside.push(script);
        }
    }
    prefix.extend(inside);
    prefix
}

#[cfg(test)]
pub(crate) fn sample(id: &str, name: &str, script_type: ScriptType) -> LocalScript {
    LocalScript {
        id: id.to_owned(),
        name: name.to_owned(),
        script_type,
        language: crate::model::pine::script::ScriptLanguage::Pine,
        source: format!("//@version=6\nindicator(\"{name}\")\nplot(close)\n"),
        latest_revision_id: None,
        created_at_ms: 0,
        modified_at_ms: 0,
        is_favorite: false,
        compile_record: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names<'a>(found: &[&'a Arc<LocalScript>]) -> Vec<&'a str> {
        found.iter().map(|script| script.name.as_str()).collect()
    }

    #[test]
    fn libraries_are_left_out_and_names_sort_ignoring_case() {
        let ctx = egui::Context::default();
        let mut helpers = sample("3", "helpers", ScriptType::Library);
        helpers.language = crate::model::pine::script::ScriptLanguage::Mql5;
        helpers.source = "double DoubleValue(int x) { return x * 2.0; }\n".to_owned();
        let list = publish(
            &ctx,
            vec![
                sample("1", "zigzag", ScriptType::Indicator),
                sample("2", "Alpha", ScriptType::Strategy),
                helpers,
                sample("4", "beta", ScriptType::Indicator),
            ],
        );
        assert_eq!(
            names(&list.iter().collect::<Vec<_>>()),
            ["Alpha", "beta", "zigzag"]
        );
        assert_eq!(scripts(&ctx), list, "tests read only what they published");
        assert_eq!(
            include_files(&ctx).get("helpers.mqh").map(String::as_str),
            Some("double DoubleValue(int x) { return x * 2.0; }\n")
        );
    }

    #[test]
    fn a_match_is_a_case_blind_substring_with_prefixes_first() {
        let ctx = egui::Context::default();
        let list = publish(
            &ctx,
            vec![
                sample("1", "Bollinger Squeeze", ScriptType::Indicator),
                sample("2", "Squeeze Momentum", ScriptType::Indicator),
                sample("3", "RSI", ScriptType::Indicator),
            ],
        );
        assert_eq!(
            names(&matching(list.iter(), "  squeeze ")),
            ["Squeeze Momentum", "Bollinger Squeeze"]
        );
        assert_eq!(names(&matching(list.iter(), "")).len(), 3);
        assert!(matching(list.iter(), "macd").is_empty());
    }
}
