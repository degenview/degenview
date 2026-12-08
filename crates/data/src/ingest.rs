//! One reading of a source's data: bytes in, batches of observations for each series out, and an
//! account of what was refused.

use crate::decode::{DecodeError, Decoder, Format, Record};
use crate::mapping::{Converter, Mapping, MappingError, RowError};
use degenview_data_core::{DataKind, Observation, SymbolCode, SymbolDefinition};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use thiserror::Error;

/// Observations of one series handed over at a time.
const BATCH: usize = 5_000;
/// Refused rows described; the rest are only counted.
const ERRORS_KEPT: usize = 100;
const NAMES_KEPT: usize = 50;

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum IngestError {
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error(transparent)]
    Mapping(#[from] MappingError),
    #[error("the source feeds no series")]
    NoSeries,
    #[error("the source feeds several series: say which column names them")]
    NoSymbolColumn,
}

/// What came of the rows read so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub rows: u64,
    pub accepted: u64,
    pub rejected: u64,
    /// Rows of a series the source does not feed.
    pub skipped: u64,
    /// The first rows refused, by their number among the rows (from 1).
    pub errors: Vec<(u64, RowError)>,
    /// What skipped rows called their series.
    pub unknown_symbols: BTreeSet<String>,
    pub first_event_ms: Option<i64>,
    pub last_event_ms: Option<i64>,
}

struct Route {
    code: SymbolCode,
    converter: Converter,
    batch: Vec<Observation>,
    /// How many rows each time has had, where rows of one time are different observations.
    times: Option<HashMap<i64, u32>>,
}

pub struct Ingest {
    decoder: Decoder,
    routes: Vec<Route>,
    aliases: BTreeMap<String, SymbolCode>,
    by_symbol: bool,
    report: Report,
}

impl Ingest {
    /// `series` are the series the data feeds; with more than one, `mapping` names the column that
    /// says which a row is of.
    pub fn new(
        format: &Format,
        mapping: &Mapping,
        aliases: &BTreeMap<String, SymbolCode>,
        series: &[SymbolDefinition],
    ) -> Result<Self, IngestError> {
        if series.is_empty() {
            return Err(IngestError::NoSeries);
        }
        if series.len() > 1 && mapping.symbol.is_none() {
            return Err(IngestError::NoSymbolColumn);
        }
        let routes = series
            .iter()
            .map(|definition| {
                // Trades, ticks and quotes of one time are all of them real. A candle or a figure
                // of one time is one thing, and a later row corrects it.
                let many_per_time = mapping.key.is_none()
                    && matches!(
                        definition.kind,
                        DataKind::Trades | DataKind::Ticks | DataKind::Quotes
                    );
                Ok(Route {
                    code: definition.code.clone(),
                    converter: Converter::new(definition, mapping)?,
                    batch: Vec::new(),
                    times: many_per_time.then(HashMap::new),
                })
            })
            .collect::<Result<_, MappingError>>()?;
        Ok(Self {
            decoder: Decoder::new(format)?,
            routes,
            aliases: aliases.clone(),
            by_symbol: mapping.symbol.is_some(),
            report: Report::default(),
        })
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    /// Reads the next bytes, which arrived at `now_ms`. Full batches go to `sink`.
    pub fn push<E>(
        &mut self,
        bytes: &[u8],
        now_ms: i64,
        sink: &mut impl FnMut(&SymbolCode, &[Observation]) -> Result<(), E>,
    ) -> Result<Result<(), E>, IngestError> {
        let Self {
            decoder,
            routes,
            aliases,
            by_symbol,
            report,
        } = self;
        decoder.push(bytes, |record| {
            take(routes, aliases, *by_symbol, report, &record, now_ms);
        })?;
        Ok(self.hand_over(BATCH, sink))
    }

    /// Reads what only the end of the data completes, and hands over what is left.
    pub fn finish<E>(
        &mut self,
        now_ms: i64,
        sink: &mut impl FnMut(&SymbolCode, &[Observation]) -> Result<(), E>,
    ) -> Result<Result<(), E>, IngestError> {
        let Self {
            decoder,
            routes,
            aliases,
            by_symbol,
            report,
        } = self;
        decoder.finish(|record| {
            take(routes, aliases, *by_symbol, report, &record, now_ms);
        })?;
        Ok(self.hand_over(1, sink))
    }

    fn hand_over<E>(
        &mut self,
        at_least: usize,
        sink: &mut impl FnMut(&SymbolCode, &[Observation]) -> Result<(), E>,
    ) -> Result<(), E> {
        for route in &mut self.routes {
            if route.batch.len() >= at_least {
                for batch in route.batch.chunks(BATCH) {
                    sink(&route.code, batch)?;
                }
                route.batch.clear();
            }
        }
        Ok(())
    }
}

fn take(
    routes: &mut [Route],
    aliases: &BTreeMap<String, SymbolCode>,
    by_symbol: bool,
    report: &mut Report,
    record: &Record<'_>,
    now_ms: i64,
) {
    report.rows += 1;
    let route = if by_symbol && !matches!(record, Record::Broken) {
        let name = routes[0].converter.symbol_of(record).unwrap_or_default();
        let code = aliases
            .get(&name)
            .cloned()
            .or_else(|| SymbolCode::parse(&name).ok());
        let found = routes
            .iter_mut()
            .find(|route| Some(&route.code) == code.as_ref());
        if found.is_none() {
            report.skipped += 1;
            if report.unknown_symbols.len() < NAMES_KEPT {
                report.unknown_symbols.insert(name);
            }
            return;
        }
        found
    } else {
        routes.first_mut()
    };
    let Some(route) = route else {
        return;
    };
    match route.converter.observation(record, now_ms) {
        Ok(mut observation) => {
            if let Some(times) = &mut route.times {
                let seen = times.entry(observation.event_ms).or_insert(0);
                if *seen > 0 {
                    observation.key = format!("{seen:06}");
                }
                *seen += 1;
            }
            let event = observation.event_ms;
            report.accepted += 1;
            report.first_event_ms = Some(report.first_event_ms.map_or(event, |ms| ms.min(event)));
            report.last_event_ms = Some(report.last_event_ms.map_or(event, |ms| ms.max(event)));
            route.batch.push(observation);
        }
        Err(error) => {
            report.rejected += 1;
            if report.errors.len() < ERRORS_KEPT {
                report.errors.push((report.rows, error));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::ValueColumns;
    use crate::time::TimeFormat;
    use degenview_data_core::{MemoryStore, ObservationStore, Range, Values};
    use std::convert::Infallible;

    fn code(text: &str) -> SymbolCode {
        SymbolCode::parse(text).unwrap()
    }

    fn ticks(names: &[&str]) -> Vec<SymbolDefinition> {
        names
            .iter()
            .map(|name| SymbolDefinition::new(code(name), "s", DataKind::Ticks))
            .collect()
    }

    fn table() -> Format {
        Format::Csv {
            delimiter: ',',
            header: true,
        }
    }

    fn run(ingest: &mut Ingest, store: &MemoryStore, text: &str) -> u64 {
        let mut written = 0;
        let mut sink = |code: &SymbolCode, batch: &[Observation]| {
            written += store.write(code, batch).unwrap().inserted as u64;
            Ok::<_, Infallible>(())
        };
        for chunk in text.as_bytes().chunks(9) {
            ingest.push(chunk, 1, &mut sink).unwrap().unwrap();
        }
        ingest.finish(1, &mut sink).unwrap().unwrap();
        written
    }

    #[test]
    fn several_series_in_one_file_and_ticks_of_one_time() {
        let mut mapping = Mapping::new("t", ValueColumns::Ticks { price: "p".into() });
        mapping.time_format = TimeFormat::UnixSeconds;
        mapping.symbol = Some("s".into());
        let aliases = BTreeMap::from([("bee/usd".to_owned(), code("BEE"))]);
        let text = "t,s,p\n1,aye,1\n1,aye,2\n2,bee/usd,3\n3,cee,4\n4,aye,x\n";
        let store = MemoryStore::new();
        let new = || Ingest::new(&table(), &mapping, &aliases, &ticks(&["AYE", "BEE"])).unwrap();
        let mut ingest = new();
        assert_eq!(run(&mut ingest, &store, text), 3);
        let report = ingest.report();
        assert_eq!(
            (
                report.rows,
                report.accepted,
                report.rejected,
                report.skipped
            ),
            (5, 3, 1, 1)
        );
        assert_eq!(report.errors[0].0, 5);
        assert_eq!(report.unknown_symbols, BTreeSet::from(["cee".to_owned()]));
        assert_eq!(
            (report.first_event_ms, report.last_event_ms),
            (Some(1_000), Some(2_000))
        );
        let prices: Vec<_> = store
            .read(&code("AYE"), Range::default())
            .unwrap()
            .into_iter()
            .map(|observation| observation.values)
            .collect();
        assert_eq!(
            prices,
            [Values::Tick { price: 1.0 }, Values::Tick { price: 2.0 }]
        );
        // Reading the same file again adds nothing.
        assert_eq!(run(&mut new(), &store, text), 0);
        assert_eq!(store.revision(&code("AYE")).unwrap(), 1);
    }

    #[test]
    fn what_a_source_cannot_be_read_with_is_said_before_reading() {
        let mapping = Mapping::new("t", ValueColumns::Ticks { price: "p".into() });
        let none = BTreeMap::new();
        let failure =
            |series: &[SymbolDefinition]| Ingest::new(&table(), &mapping, &none, series).err();
        assert_eq!(failure(&[]), Some(IngestError::NoSeries));
        assert_eq!(
            failure(&ticks(&["A", "B"])),
            Some(IngestError::NoSymbolColumn)
        );
    }
}
