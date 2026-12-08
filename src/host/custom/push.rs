//! Push sources in Settings: adding and changing one, its token, and what its card shows.

use super::held;
use crate::i18n::tr;
use crate::ingest::{self, ListenState};
use crate::model::custom::Secret;
use crate::service::custom::catalog;
use crate::store::Store;
use crate::ui::settings::data_sources::{PushRow, PushSheet};
use degenview_data::mapping::Mapping;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{ConnectionState, SourceStatus};
use std::collections::BTreeMap;

pub(super) fn blank(store: &Store) -> PushSheet {
    PushSheet {
        port: ingest::port(store).to_string(),
        ..PushSheet::default()
    }
}

/// The sheet on a push source that exists.
pub(super) fn of(store: &Store, id: &str) -> Option<PushSheet> {
    let (source, _) = held(store, id)?;
    let Connector::Push {
        register, delete, ..
    } = source.connector
    else {
        return None;
    };
    Some(PushSheet {
        editing: Some(source.id),
        name: source.name,
        register,
        delete,
        ..blank(store)
    })
}

/// Keeps what the sheet says. What stays open: nothing after a change, the token after adding,
/// and the form with the reason when it could not be kept.
pub(super) fn save(store: &Store, mut sheet: PushSheet) -> Option<PushSheet> {
    match keep(store, &sheet) {
        Ok(token) => token.map(|token| PushSheet {
            token: Some(token),
            problem: None,
            ..sheet
        }),
        Err(problem) => {
            sheet.problem = Some(problem);
            Some(sheet)
        }
    }
}

/// The token of a source just added.
fn keep(store: &Store, sheet: &PushSheet) -> Result<Option<Secret>, String> {
    let port = sheet
        .port_number()
        .ok_or_else(|| tr!("The port is a number from 1024 to 65535.").to_owned())?;
    let said = |error: getrandom::Error| error.to_string();
    let (source, series, token) = match &sheet.editing {
        Some(id) => {
            let (mut source, series) =
                held(store, id).ok_or_else(|| tr!("This source was removed.").to_owned())?;
            source.name = sheet.name.trim().to_owned();
            if let Connector::Push {
                register, delete, ..
            } = &mut source.connector
            {
                *register = sheet.register;
                *delete = sheet.delete;
            }
            (source, series, None)
        }
        None => {
            let (token, token_sha256) = ingest::token::generate().map_err(said)?;
            let source = SourceDefinition {
                id: format!("push-{:x}", getrandom::u64().map_err(said)?),
                name: sheet.name.trim().to_owned(),
                enabled: true,
                connector: Connector::Push {
                    token_sha256,
                    register: sheet.register,
                    delete: sheet.delete,
                },
                mapping: Mapping::unused(),
                aliases: BTreeMap::new(),
            };
            (source, Vec::new(), Some(Secret(token)))
        }
    };
    if port != ingest::port(store) {
        store
            .set_setting(ingest::PORT_SETTING, &port)
            .map_err(|error| error.to_string())?;
        ingest::restart();
    }
    catalog::save(store, source, series)
        .and_then(catalog::Changed::activate)
        .map_err(|error| error.to_string())?;
    Ok(token)
}

/// Replaces a source's token and opens the sheet that shows it.
pub(super) fn new_token(store: &Store, id: &str) -> Result<Option<PushSheet>, String> {
    let Some((mut source, series)) = held(store, id) else {
        return Ok(None);
    };
    let Connector::Push { token_sha256, .. } = &mut source.connector else {
        return Ok(None);
    };
    let (token, verifier) = ingest::token::generate().map_err(|error| error.to_string())?;
    *token_sha256 = verifier;
    catalog::save(store, source, series)
        .and_then(catalog::Changed::activate)
        .map_err(|error| error.to_string())?;
    Ok(of(store, id).map(|sheet| PushSheet {
        token: Some(Secret(token)),
        ..sheet
    }))
}

/// What a push source's card shows. Its state is the listener's: nothing connects to it but the
/// programs that send.
pub(super) fn row(
    store: &Store,
    source: &SourceDefinition,
    status: &mut SourceStatus,
    received_ms: Option<i64>,
) -> Option<PushRow> {
    if !matches!(source.connector, Connector::Push { .. }) {
        return None;
    }
    status.last_success_ms = received_ms;
    status.last_data_ms = received_ms;
    let listening = ingest::state();
    if source.enabled {
        (status.state, status.detail) = match &listening {
            ListenState::Listening { .. } => (ConnectionState::Connected, None),
            ListenState::Off => (ConnectionState::Connecting, None),
            ListenState::Failed { port, error } => (
                ConnectionState::Error,
                Some(tr!(
                    "Port {port} could not be opened: {error}",
                    port = port,
                    error = error
                )),
            ),
        };
    }
    Some(PushRow {
        port: match listening {
            ListenState::Listening { port } => port,
            _ => ingest::port(store),
        },
        refused: ingest::tally(&source.id)
            .recent
            .back()
            .map(|refusal| (refusal.at_ms, refusal.message.clone())),
    })
}
