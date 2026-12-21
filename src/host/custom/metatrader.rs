//! MetaTrader 5 in Settings: opening its sheet on what exists, and keeping what it says.

use super::{held, own_name};
use crate::i18n::tr;
use crate::model::custom::{MetaTraderForm, replaced};
use crate::service::custom::{catalog, library, supervisor};
use crate::store::Store;
use crate::ui::settings::data_sources::{MetaTraderSheet, words};
use degenview_data::metatrader::Survey;
use degenview_data::source::Connector;
use degenview_data_core::{SymbolCode, SymbolDefinition};
use degenview_market::ports::series::SeriesLibrary;
use std::collections::{BTreeMap, BTreeSet};

/// The sheet on a MetaTrader source that exists.
pub(super) fn of(store: &Store, id: &str) -> Option<MetaTraderSheet> {
    let (source, _) = held(store, id)?;
    let Connector::MetaTrader { terminal } = &source.connector else {
        return None;
    };
    Some(MetaTraderSheet {
        editing: Some(source.id.clone()),
        form: MetaTraderForm::of(terminal, &source.aliases),
        ..MetaTraderSheet::default()
    })
}

/// Takes the terminal's answer into the sheet. A new source starts with what Market Watch holds
/// and what a push source already has, so that replacing the bridge's loses nothing.
pub(super) fn read(store: &Store, sheet: &mut MetaTraderSheet, survey: Survey) {
    if sheet.editing.is_none() && sheet.form.picked.is_empty() {
        let sources = store.data_sources();
        let series = store.data_series();
        let of = |wanted: fn(&Connector) -> bool| -> BTreeSet<&SymbolCode> {
            series
                .iter()
                .filter(|series| {
                    sources
                        .iter()
                        .any(|source| source.id == series.source && wanted(&source.connector))
                })
                .map(|series| &series.code)
                .collect()
        };
        let sent = of(|connector| matches!(connector, Connector::Push { .. }));
        let read = of(|connector| matches!(connector, Connector::MetaTrader { .. }));
        sheet.form.picked = survey
            .symbols
            .iter()
            .filter(|symbol| {
                degenview_data::metatrader::code_for(&symbol.name).is_some_and(|code| {
                    sent.contains(&code) || (symbol.in_market_watch && !read.contains(&code))
                })
            })
            .map(|symbol| symbol.name.clone())
            .collect();
    }
    sheet.read(survey);
}

/// Keeps the source the sheet describes, in the place of the push sources whose series it takes
/// over.
pub(super) fn save(store: &Store, sheet: &MetaTraderSheet, survey: &Survey) -> Result<(), String> {
    let said = |error: catalog::CatalogError| error.to_string();
    let before = match &sheet.editing {
        Some(id) => {
            Some(held(store, id).ok_or_else(|| tr!("This source was removed.").to_owned())?)
        }
        None => None,
    };
    let id = match &before {
        Some((source, _)) => source.id.clone(),
        None => {
            let random = getrandom::u64().map_err(|error| error.to_string())?;
            format!("mt5-{random:x}")
        }
    };
    let kept: BTreeMap<String, SymbolDefinition> = before
        .iter()
        .flat_map(|(source, series)| {
            source.aliases.iter().filter_map(|(name, code)| {
                let definition = series.iter().find(|series| series.code == *code)?;
                Some((name.clone(), definition.clone()))
            })
        })
        .collect();
    let (mut source, series) = sheet
        .form
        .build(&id, &survey.symbols, &survey.clocks, &kept)
        .map_err(|problem| words::metatrader(&problem))?;

    let sources = store.data_sources();
    let all = store.data_series();
    let of: Vec<Vec<SymbolDefinition>> = sources
        .iter()
        .map(|held| {
            all.iter()
                .filter(|series| series.source == held.id)
                .cloned()
                .collect()
        })
        .collect();
    let replaced = replaced(
        &sheet.form.codes(),
        sources.iter().zip(of.iter().map(Vec::as_slice)),
    );
    let gone = |source_id: &str| source_id == id || replaced.iter().any(|one| one.id == source_id);
    let taken = series.iter().find(|new| {
        all.iter()
            .any(|held| held.code == new.code && !gone(&held.source))
    });
    if let Some(taken) = taken {
        return Err(tr!(
            "A series called {code} already exists. Remove it first, or use another symbol.",
            code = taken.code.as_str()
        )
        .to_owned());
    }
    for one in &replaced {
        catalog::remove(store, &one.id)
            .and_then(catalog::Changed::activate)
            .map_err(said)?;
    }

    // What was read another way would sit beside what is read now: it goes first.
    let stale: Vec<SymbolCode> = before
        .iter()
        .filter(|(old, _)| source.connector.reads_differently(&old.connector))
        .flat_map(|(_, series)| series.iter().map(|series| series.code.clone()))
        .collect();
    match &before {
        Some((old, _)) => {
            source.name.clone_from(&old.name);
            source.enabled = old.enabled;
        }
        None => source.name = own_name(store, &id, &source.name),
    }
    let changed = catalog::save(store, source, series).map_err(said)?;
    if !stale.is_empty() {
        let observations = library()
            .observations()
            .map_err(|error| error.to_string())?;
        supervisor().stop(&id);
        stale
            .iter()
            .try_for_each(|code| observations.clear(code))
            .map_err(|error| error.to_string())?;
    }
    changed.activate().map_err(said)
}
