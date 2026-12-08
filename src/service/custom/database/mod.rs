//! Asking a database: runs the source's query and hands its rows to the source's series.
//! [`degenview_data::database`] says what a query may be; a SQLite file is read by
//! `degenview-data-sqlite`, a PostgreSQL server by [`postgres`].

mod postgres;

#[cfg(test)]
mod tests;

use super::import::{self, Gate, ImportError, Imported, Writer};
use degenview_data::database::{self, DatabaseError, DatabaseSettings, Engine, MAX_ROWS, Query};
use degenview_data::ingest::Ingest;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{Observation, ObservationStore, SymbolCode, SymbolDefinition};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

/// The longest one run of a query may take.
const RUN_LIMIT: Duration = Duration::from_secs(30);
/// The most the rows of one run may hold.
const MAX_BYTES: usize = 64 << 20;
/// Rows read to propose how to read the rest.
const SAMPLE_ROWS: usize = 200;
/// Runs of one pull, each taking up where the one before was cut off.
const MAX_RUNS: usize = 20;

/// The rows of one run, as JSON Lines.
#[derive(Debug)]
struct Table {
    columns: Vec<String>,
    lines: Vec<u8>,
    rows: usize,
    /// There were more rows than were taken.
    cut: bool,
}

impl Table {
    fn new(columns: Vec<String>) -> Self {
        Self {
            columns,
            lines: Vec::new(),
            rows: 0,
            cut: false,
        }
    }

    /// Takes a row, and says whether there is room for another.
    fn push(&mut self, values: Vec<Value>, most: usize) -> bool {
        if self.rows == most || self.lines.len() >= MAX_BYTES {
            self.cut = true;
            return false;
        }
        database::push_row(&self.columns, values, &mut self.lines);
        self.rows += 1;
        true
    }
}

fn run(
    settings: &DatabaseSettings,
    query: &Query,
    since_ms: i64,
    password: Option<&str>,
    gate: &Gate,
    most: usize,
) -> Result<Table, ImportError> {
    let now = crate::clock::now_ms();
    match &settings.engine {
        Engine::Sqlite { path } => {
            let (sql, values) = query.bound(since_ms, now);
            let until = Instant::now() + RUN_LIMIT;
            let mut table: Option<Table> = None;
            let columns = degenview_data_sqlite::query(
                Path::new(path),
                &sql,
                &values,
                move || Instant::now() < until,
                |columns, values| {
                    let table = table.get_or_insert_with(|| Table::new(columns.to_vec()));
                    !gate.is_closed() && table.push(values, most)
                },
            )
            .map_err(|error| ImportError::Query(error.to_string()))?;
            database::check_columns(&columns)?;
            if gate.is_closed() {
                return Err(ImportError::Stopped);
            }
            Ok(table.unwrap_or_else(|| Table::new(columns)))
        }
        Engine::Postgres { .. } => postgres::run(
            settings,
            &query.written(since_ms, now),
            password,
            gate,
            most,
        ),
    }
}

/// The first rows, as JSON Lines, for proposing how to read them.
pub fn sample(settings: &DatabaseSettings, password: Option<&str>) -> Result<Vec<u8>, ImportError> {
    let since = settings.from_ms.unwrap_or(0);
    let query = settings.validate()?;
    let gate = Gate::default();
    let table = run(settings, &query, since, password, &gate, SAMPLE_ROWS)?;
    if table.rows == 0 {
        return Err(ImportError::NoRows(None));
    }
    Ok(table.lines)
}

/// Brings `series`, which `source` feeds, up to date. A result that does not fit one run is read
/// in several, each from where the one before ended, which needs the query to ask for what is
/// newer than `{since}`.
pub fn pull(
    source: &SourceDefinition,
    series: &[SymbolDefinition],
    observations: &dyn ObservationStore,
    password: Option<&str>,
    gate: &Gate,
) -> Result<Imported, ImportError> {
    pull_in_runs(source, series, observations, password, gate, MAX_ROWS)
}

fn pull_in_runs(
    source: &SourceDefinition,
    series: &[SymbolDefinition],
    observations: &dyn ObservationStore,
    password: Option<&str>,
    gate: &Gate,
    most: usize,
) -> Result<Imported, ImportError> {
    let Connector::Database { database, format } = &source.connector else {
        return Err(ImportError::NotAFile);
    };
    if database.needs_secret() && password.is_none() {
        return Err(DatabaseError::NoPassword.into());
    }
    let query = database.validate()?;
    let mut ingest = Ingest::new(format, &source.mapping, &source.aliases, series)?;
    let mut writer = Writer::new(series, observations, gate);
    let mut since = super::web::complete(series, observations)
        .or(database.from_ms)
        .unwrap_or(0);
    // The query as asked of the database once its result has not fitted one run.
    let mut sorted: Option<Query> = None;
    let mut shown;
    let mut newest = None;
    let mut run_number = 1;
    let mut cut_short = false;
    loop {
        let asked = sorted.as_ref().unwrap_or(&query);
        let table = run(database, asked, since, password, gate, most)?;
        // Where the next run starts is read off the newest row taken, and rows in another order
        // than their time's, series by series say, can hold older ones further on.
        if table.cut && query.asks_since() && sorted.is_none() {
            let time = &source.mapping.time;
            sorted = Some(query.oldest_first(time.strip_prefix('/').unwrap_or(time)));
            continue;
        }
        {
            let mut sink = |code: &SymbolCode, batch: &[Observation]| writer.write(code, batch);
            ingest.push(&table.lines, crate::clock::now_ms(), &mut sink)??;
            let times = ingest.end_document(crate::clock::now_ms(), &mut sink)??;
            newest = newest.max(times.map(|(_, last)| last));
        }
        shown = super::web::first_lines(&table.lines);
        if !table.cut {
            break;
        }
        // Text that the database sorts otherwise than by date.
        if sorted.is_some() && ingest.report().out_of_order {
            return Err(DatabaseError::Unordered.into());
        }
        // Just short of the newest, so that rows sharing its time are not left out.
        let next = newest.map(|newest| newest.saturating_sub(1));
        match next {
            Some(next) if query.asks_since() && next > since && run_number < MAX_RUNS => {
                since = next;
                ingest.rewind(since);
                run_number += 1;
            }
            // More runs are left for the next pull.
            Some(next) if query.asks_since() && next > since => {
                cut_short = true;
                break;
            }
            _ => return Err(DatabaseError::TooManyRows.into()),
        }
    }
    if let Some(newest) = newest
        && super::web::may_move_on(ingest.report(), writer.inserted())
    {
        if cut_short {
            writer.mark_all(series, newest)?;
        } else {
            writer.mark(series, newest)?;
        }
    }
    import::trim(series, observations, gate)?;
    let mut imported = writer.imported(ingest.report());
    imported.sample = shown;
    Ok(imported)
}
