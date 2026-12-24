//! One reading of a source's data: bytes in, batches of observations for each series out, and an
//! account of what was refused.

use crate::decode::{DecodeError, Decoder, Format, Record};
use crate::mapping::{Converter, Mapping, MappingError, RowError};
use degenview_data_core::{DataKind, Observation, SymbolCode, SymbolDefinition};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Observations of one series handed over at a time.
const BATCH: usize = 5_000;
/// How many times a reading that never ends tells rows apart in.
const TIMES_REMEMBERED: usize = 10_000;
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
    /// Candles that say there is no bar (all prices `NaN`): a gap, not a row that could not be read.
    pub empty: u64,
    /// The first rows refused, by their number among the rows (from 1).
    pub errors: Vec<(u64, RowError)>,
    /// What skipped rows called their series.
    pub unknown_symbols: BTreeSet<String>,
    pub first_event_ms: Option<i64>,
    pub last_event_ms: Option<i64>,
    /// A row was older than one before it in the same document, whichever series they are of.
    pub out_of_order: bool,
}

struct Route {
    code: SymbolCode,
    converter: Converter,
    batch: Vec<Observation>,
    /// How many rows each time has had, where rows of one time are different observations.
    times: Option<BTreeMap<i64, u32>>,
}

pub struct Ingest {
    format: Format,
    decoder: Decoder,
    routes: Vec<Route>,
    aliases: BTreeMap<String, SymbolCode>,
    by_symbol: bool,
    report: Report,
    /// The earliest and latest times accepted in the document being read.
    document: Span,
    /// How many times are remembered to tell rows of one time apart.
    remembered: usize,
}

/// The earliest and latest times of some rows; `None` where there were none.
pub type Span = Option<(i64, i64)>;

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
                    times: many_per_time.then(BTreeMap::new),
                })
            })
            .collect::<Result<_, MappingError>>()?;
        Ok(Self {
            format: format.clone(),
            decoder: Decoder::new(format)?,
            routes,
            aliases: aliases.clone(),
            by_symbol: mapping.symbol.is_some(),
            report: Report::default(),
            document: None,
            remembered: usize::MAX,
        })
    }

    /// For data that never ends: only the newest times are remembered, so that memory does not
    /// grow with the time listened. Rows of a time older than those count as the first of it.
    pub fn endless(mut self) -> Self {
        self.remembered = TIMES_REMEMBERED;
        self
    }

    /// The next document gives again everything from `from_ms` on, as a query asked again from
    /// there does: rows of those times are counted afresh, so they are the same observations as
    /// the first time and not further ones.
    pub fn rewind(&mut self, from_ms: i64) {
        for times in self
            .routes
            .iter_mut()
            .filter_map(|route| route.times.as_mut())
        {
            times.split_off(&from_ms);
        }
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
            format: _,
            decoder,
            routes,
            aliases,
            by_symbol,
            report,
            document,
            remembered,
        } = self;
        decoder.push(bytes, |record| {
            let taken = take(routes, aliases, *by_symbol, report, &record, now_ms);
            trim_times(routes, *remembered);
            widen(document, &mut report.out_of_order, taken);
        })?;
        Ok(self.hand_over(BATCH, sink))
    }

    /// Ends one document of data that comes in several, such as the pages of an answer, and
    /// starts the next; says what times the one that ended held. Rows are numbered and told apart
    /// across them all.
    pub fn end_document<E>(
        &mut self,
        now_ms: i64,
        sink: &mut impl FnMut(&SymbolCode, &[Observation]) -> Result<(), E>,
    ) -> Result<Result<Span, E>, IngestError> {
        let handed = self.finish(now_ms, sink)?;
        self.decoder = Decoder::new(&self.format)?;
        let held = self.document.take();
        Ok(handed.map(|()| held))
    }

    /// Reads a whole Parquet file, for a source of that format. `keep_going` is asked now and
    /// then.
    #[cfg(feature = "parquet")]
    pub fn table<R: crate::columnar::Ranges, E>(
        &mut self,
        table: &crate::columnar::Table<R>,
        now_ms: i64,
        keep_going: impl Fn() -> bool,
        sink: &mut impl FnMut(&SymbolCode, &[Observation]) -> Result<(), E>,
    ) -> Result<Result<(), E>, IngestError> {
        let mut refused = None;
        table.read(|row| {
            // The whole row, borrowed as a document would be.
            let row = serde_json::Value::Object(row.clone());
            let taken = take(
                &mut self.routes,
                &self.aliases,
                self.by_symbol,
                &mut self.report,
                &Record::Json(&row),
                now_ms,
            );
            trim_times(&mut self.routes, self.remembered);
            widen(&mut self.document, &mut self.report.out_of_order, taken);
            if let Err(error) = self.hand_over(BATCH, sink) {
                refused = Some(error);
            }
            refused.is_none() && keep_going()
        })?;
        match refused {
            Some(error) => Ok(Err(error)),
            None => self.finish(now_ms, sink),
        }
    }

    /// Reads what only the end of the data completes, and hands over what is left.
    pub fn finish<E>(
        &mut self,
        now_ms: i64,
        sink: &mut impl FnMut(&SymbolCode, &[Observation]) -> Result<(), E>,
    ) -> Result<Result<(), E>, IngestError> {
        let Self {
            format: _,
            decoder,
            routes,
            aliases,
            by_symbol,
            report,
            document,
            remembered,
        } = self;
        decoder.finish(|record| {
            let taken = take(routes, aliases, *by_symbol, report, &record, now_ms);
            trim_times(routes, *remembered);
            widen(document, &mut report.out_of_order, taken);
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

fn trim_times(routes: &mut [Route], remembered: usize) {
    for times in routes.iter_mut().filter_map(|route| route.times.as_mut()) {
        while times.len() > remembered {
            times.pop_first();
        }
    }
}

fn widen(span: &mut Span, out_of_order: &mut bool, time: Option<i64>) {
    if let Some(time) = time {
        let (first, last) = span.unwrap_or((time, time));
        *out_of_order |= time < last;
        *span = Some((first.min(time), last.max(time)));
    }
}

/// Takes one row in; the time it was accepted at.
fn take(
    routes: &mut [Route],
    aliases: &BTreeMap<String, SymbolCode>,
    by_symbol: bool,
    report: &mut Report,
    record: &Record<'_>,
    now_ms: i64,
) -> Option<i64> {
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
            return None;
        }
        found
    } else {
        routes.first_mut()
    };
    let route = route?;
    if route.converter.holds_nothing(record) {
        report.empty += 1;
        return None;
    }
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
            Some(event)
        }
        Err(error) => {
            report.rejected += 1;
            if report.errors.len() < ERRORS_KEPT {
                report.errors.push((report.rows, error));
            }
            None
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
    fn rows_of_one_time_split_over_two_pages_are_both_kept() {
        let mut mapping = Mapping::new("t", ValueColumns::Ticks { price: "p".into() });
        mapping.time_format = TimeFormat::UnixSeconds;
        let store = MemoryStore::new();
        let mut ingest =
            Ingest::new(&table(), &mapping, &BTreeMap::new(), &ticks(&["AYE"])).unwrap();
        let mut sink = |code: &SymbolCode, batch: &[Observation]| {
            store.write(code, batch).unwrap();
            Ok::<_, Infallible>(())
        };
        for page in ["t,p\n1,1\n", "t,p\n1,2"] {
            ingest.push(page.as_bytes(), 1, &mut sink).unwrap().unwrap();
            let held = ingest.end_document(1, &mut sink).unwrap().unwrap();
            assert_eq!(held, Some((1_000, 1_000)));
        }
        assert_eq!(ingest.report().rows, 2);
        assert_eq!(store.read(&code("AYE"), Range::default()).unwrap().len(), 2);
    }

    #[test]
    fn a_candle_with_every_price_blank_is_a_gap_and_a_half_blank_one_is_refused() {
        // dxFeed ends each snapshot with an event whose prices are all "NaN".
        let mut mapping = Mapping::new(
            "time",
            ValueColumns::Candles {
                open: "open".into(),
                high: "high".into(),
                low: "low".into(),
                close: "close".into(),
                volume: Some("volume".into()),
            },
        );
        mapping.time_format = TimeFormat::UnixMillis;
        let series = {
            let mut series = SymbolDefinition::new(code("BAR"), "s", DataKind::Candles);
            series.resolution = Some(degenview_market_core::Timeframe::MINUTE_1);
            series
        };
        let text = concat!(
            r#"{"time":60000,"open":"NaN","high":"NaN","low":"NaN","close":"NaN","volume":"NaN"}"#,
            "\n",
            r#"{"time":120000,"open":1,"high":2,"low":1,"close":2,"volume":3}"#,
            "\n",
            // Some prices there and some not is a row that could not be read.
            r#"{"time":180000,"open":1,"high":"NaN","low":1,"close":2}"#,
            "\n",
            // A column the data does not have is a mapping that is wrong, not a gap.
            r#"{"time":240000,"o":"NaN","h":"NaN","l":"NaN","c":"NaN"}"#,
            "\n",
        );
        let store = MemoryStore::new();
        let mut ingest =
            Ingest::new(&Format::Ndjson, &mapping, &BTreeMap::new(), &[series]).unwrap();
        assert_eq!(run(&mut ingest, &store, text), 1);
        let report = ingest.report();
        assert_eq!(
            (report.rows, report.accepted, report.empty, report.rejected),
            (4, 1, 1, 2)
        );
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
