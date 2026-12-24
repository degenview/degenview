//! The data tools' changes, run on the app thread. Each goes through the push API's own rules
//! (`degenview_data::push`), so a client is held to what a program with the source's token is,
//! and to its MCP permission besides.

use crate::host::mcp::confirmation;
use crate::mcp::bridge::{McpError, McpReply};
use crate::mcp::confirm::Summary;
use crate::mcp::data::{
    AddedResult, DataCommand, DataWorld, ReadResult, RegisteredResult, code_of, refusal, source_of,
};
use degenview_data::push::{self, ApiError, Context, Outcome, Permissions, Request};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::SymbolDefinition;
use serde_json::{Value, json};

/// Runs `command`. `keep` stores a registered series and takes it into use.
pub fn run(
    command: DataCommand,
    world: &dyn DataWorld,
    keep: impl FnOnce(&str, SymbolDefinition) -> Result<(), ApiError>,
    now_ms: i64,
) -> Result<McpReply, McpError> {
    match command {
        DataCommand::Register {
            source_id,
            symbol,
            definition,
        } => {
            let sources = world.sources();
            let source = source_of(&sources, &source_id)?;
            let code = code_of(&symbol)?;
            let body = Value::Object(definition).to_string();
            let path = format!("/v1/symbols/{code}");
            let (definition, new) = match handle(world, source, "PUT", &path, &body, now_ms)? {
                Outcome::Register { definition, new } => (*definition, new),
                _ => return Err(unexpected()),
            };
            let described = push::describe(&definition);
            keep(&source.id, definition).map_err(|error| refusal(&error))?;
            Ok(McpReply::DataSymbolRegistered(Box::new(RegisteredResult {
                status: if new { "added" } else { "updated" }.to_owned(),
                source_id,
                symbol: described,
            })))
        }
        DataCommand::Add {
            symbol,
            observations,
        } => {
            let code = code_of(&symbol)?;
            let owner = world
                .series()
                .iter()
                .find(|series| series.code == code)
                .map(|series| series.source.clone())
                .ok_or_else(|| McpError::NotFound("There is no such symbol".into()))?;
            let sources = world.sources();
            let source = source_of(&sources, &owner)?;
            let body = json!({ "symbol": code.to_string(), "observations": observations });
            let reply = match handle(
                world,
                source,
                "POST",
                "/v1/observations",
                &body.to_string(),
                now_ms,
            )? {
                Outcome::Wrote { body, .. } => body,
                _ => return Err(unexpected()),
            };
            let count = |name: &str| reply[name].as_u64().unwrap_or(0);
            Ok(McpReply::DataAdded(Box::new(AddedResult {
                symbol: format!("CUSTOM:{code}"),
                accepted: count("accepted"),
                inserted: count("inserted"),
                replaced: count("replaced"),
                unchanged: count("unchanged"),
            })))
        }
        DataCommand::Read { source_id } => {
            let sources = world.sources();
            let source = source_of(&sources, &source_id)?;
            if matches!(source.connector, Connector::Push { .. }) {
                return Err(McpError::Unsupported(
                    "This source is sent its data; there is nothing for DegenView to read".into(),
                ));
            }
            if !source.enabled || !world.read_now(&source.id) {
                return Err(McpError::Conflict(
                    "The source is switched off in Settings > Custom Sources".into(),
                ));
            }
            Ok(McpReply::DataSourceRead(ReadResult {
                source_id,
                status: "requested".to_owned(),
            }))
        }
    }
}

/// One request as the push API would take it from the source's own sender.
fn handle(
    world: &dyn DataWorld,
    source: &SourceDefinition,
    method: &str,
    path: &str,
    body: &str,
    now_ms: i64,
) -> Result<Outcome, McpError> {
    let Connector::Push { register, .. } = &source.connector else {
        return Err(McpError::Unsupported(
            "Only a push source takes symbols and values; this one is read by DegenView".into(),
        ));
    };
    if !source.enabled {
        return Err(McpError::Conflict(
            "The source is switched off in Settings > Custom Sources".into(),
        ));
    }
    let store = world.observations().map_err(|error| {
        McpError::AppUnavailable(format!("The data cannot be written: {error}"))
    })?;
    let mut outcome = None;
    world.undisturbed(&mut || {
        let series = world.series();
        outcome = Some(push::handle(
            Request {
                method,
                path,
                query: "",
                body: body.as_bytes(),
            },
            &Context {
                source: &source.id,
                permissions: Permissions {
                    register: *register,
                    // No MCP tool removes anything.
                    delete: false,
                },
                series: &series,
                store: store.as_ref(),
                now_ms,
            },
        ));
    });
    let outcome = outcome.ok_or_else(unexpected)?;
    match &outcome {
        Ok(Outcome::Wrote { body, .. }) => {
            world.record(&source.id, Ok(body["accepted"].as_u64().unwrap_or(0)));
        }
        Ok(_) => world.record(&source.id, Ok(0)),
        Err(error) => world.record(&source.id, Err(error)),
    }
    outcome.map_err(|error| refusal(&error))
}

fn unexpected() -> McpError {
    McpError::AppUnavailable("The data library gave an unexpected answer".into())
}

/// What a change would do, for the question to the user.
pub fn describe(command: &DataCommand, world: &dyn DataWorld) -> Result<Summary, McpError> {
    let mut summary = confirmation::plainly(command)?;
    if let DataCommand::Read { source_id } = command {
        summary.target = source_of(&world.sources(), source_id)?.name.clone();
    }
    Ok(summary)
}
