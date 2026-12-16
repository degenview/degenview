//! Push sources in Settings: adding and changing one, its token, and what its card shows.

use super::held;
use crate::i18n::tr;
use crate::ingest::{self, ListenState};
use crate::model::custom::Secret;
use crate::service::custom::catalog;
use crate::store::Store;
use crate::ui::settings::data_sources::{Preset, PushRow, PushSheet};
use degenview_data::mapping::Mapping;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::SourceStatus;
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

/// The name of the source the MetaTrader 5 bridge sends to. The product's name: not interface text.
const METATRADER: &str = "MetaTrader 5";

/// What a click on "Add MetaTrader 5…" comes to.
pub(super) enum MetaTrader {
    /// The sheet that shows a token: of a source just added, or of one added before that nothing
    /// has sent to, whose token nobody has.
    Sheet(PushSheet),
    /// A MetaTrader 5 source already receives data. Its token is not replaced behind the bridge's
    /// back, so there is nothing to open: the person is told where to make a new one.
    InUse,
}

/// A source for the MetaTrader 5 bridge, made at once: the name and the permissions are what the
/// bridge needs (it adds symbols and never removes any), so there is nothing to fill in. One that is
/// there and empty is used again rather than left beside a second.
pub(super) fn metatrader(store: &Store) -> Result<MetaTrader, String> {
    let held_before: Vec<_> = store
        .data_sources()
        .into_iter()
        .filter(|source| {
            source.name == METATRADER && matches!(source.connector, Connector::Push { .. })
        })
        .collect();
    let unused = held_before
        .iter()
        .find(|source| held(store, &source.id).is_some_and(|(_, series)| series.is_empty()));
    if let Some(source) = unused {
        return Ok(match new_token(store, &source.id)? {
            Some(sheet) => MetaTrader::Sheet(PushSheet {
                preset: Some(Preset::MetaTrader5),
                created: Some(source.id.clone()),
                ..sheet
            }),
            None => MetaTrader::InUse,
        });
    }
    if !held_before.is_empty() {
        return Ok(MetaTrader::InUse);
    }
    let sheet = PushSheet {
        name: METATRADER.to_owned(),
        preset: Some(Preset::MetaTrader5),
        ..blank(store)
    };
    let kept = keep(store, &sheet)?;
    Ok(MetaTrader::Sheet(PushSheet {
        token: kept.token,
        created: Some(kept.id),
        ..sheet
    }))
}

/// Keeps what the sheet says. What stays open: nothing after a change, the token after adding,
/// and the form with the reason when it could not be kept.
pub(super) fn save(store: &Store, mut sheet: PushSheet) -> Option<PushSheet> {
    match keep(store, &sheet) {
        Ok(kept) => kept.token.map(|token| PushSheet {
            token: Some(token),
            created: Some(kept.id),
            problem: None,
            ..sheet
        }),
        Err(problem) => {
            sheet.problem = Some(problem);
            Some(sheet)
        }
    }
}

/// A source that was kept: which, and its token when it was just added.
struct Kept {
    id: String,
    token: Option<Secret>,
}

/// Saves the source the sheet describes. The token is that of a source just added.
fn keep(store: &Store, sheet: &PushSheet) -> Result<Kept, String> {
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
    let id = source.id.clone();
    catalog::save(store, source, series)
        .and_then(catalog::Changed::activate)
        .map_err(|error| error.to_string())?;
    Ok(Kept { id, token })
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
    let listening = ingest::push_status(source.enabled, status, received_ms);
    if let ListenState::Failed { port, error } = &listening
        && source.enabled
    {
        status.detail = Some(tr!(
            "Port {port} could not be opened: {error}",
            port = port,
            error = error
        ));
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
