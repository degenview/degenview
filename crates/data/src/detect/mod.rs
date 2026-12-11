//! A proposal for how to read some data: its format, which columns are which and how the times are
//! written. A proposal only, for a person to see and change before anything is imported.

use crate::decode::{Cell, DecodeError, Decoder, Format, Record};
use crate::mapping::{Mapping, ValueColumns, number};
use crate::time::{TimeFormat, TimeReader};
use degenview_data_core::{DataKind, FieldName};
use degenview_market_core::{TimeUnit, Timeframe};
use serde_json::Value;
use thiserror::Error;

/// Rows looked at.
const LOOKED_AT: usize = 500;

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum DetectError {
    #[error("there is nothing in it")]
    Empty,
    #[error(transparent)]
    Decode(#[from] DecodeError),
}

/// What the sample seems to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub format: Format,
    pub columns: Vec<String>,
    /// The rows looked at, the first few hundred, as text under `columns`.
    pub rows: Vec<Vec<String>>,
    /// `None` when no column holds times or none holds numbers: the person has to say.
    pub mapping: Option<Mapping>,
    /// The length of one candle, from the usual distance between rows.
    pub resolution: Option<Timeframe>,
    /// The dates read both month first and day first; month first was taken.
    pub ambiguous_dates: bool,
    /// The same document read from its other lists of rows, for the person to take instead.
    pub others: Vec<Detection>,
}

impl Detection {
    /// The reading of `format` in place of this one, where the document still has those rows.
    pub fn preferring(mut self, format: &Format) -> Self {
        let Some(at) = self.others.iter().position(|other| other.format == *format) else {
            return self;
        };
        let mut chosen = self.others.remove(at);
        chosen.others = std::mem::take(&mut self.others);
        chosen.others.insert(0, self);
        chosen
    }
}

/// How a Parquet file with data starts: its mark, then the header of the first page.
pub const PARQUET_START: &[u8] = b"PAR1\x15";

/// Reads the start of some data. `complete` says that `sample` is all of it, which a JSON document
/// has to be.
pub fn detect(sample: &[u8], complete: bool) -> Result<Detection, DetectError> {
    // A Parquet file is opened whole, not sampled.
    if sample.starts_with(PARQUET_START) {
        return Err(DecodeError::NotAStream.into());
    }
    let sample = sample.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(sample);
    // The last line of a part of a file may be cut in two.
    let whole_lines = || match sample.iter().rposition(|byte| *byte == b'\n') {
        Some(end) if !complete => &sample[..=end],
        _ => sample,
    };
    let first = sample
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .ok_or(DetectError::Empty)?;
    match first {
        b'{' | b'[' if is_lines_of_json(whole_lines()) => {
            propose_for(Format::Ndjson, whole_lines())
        }
        b'{' | b'[' => document(sample),
        _ => propose_for(table_format(whole_lines()), whole_lines()),
    }
}

/// A JSON document, read from each of its lists of rows.
fn document(bytes: &[u8]) -> Result<Detection, DetectError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| DecodeError::Json(error.to_string()))?;
    let mut places = Vec::new();
    find_rows(&value, "", 3, &mut places);
    let mut readings = Vec::new();
    let mut failed = None;
    for rows in places {
        match propose_for(Format::Json { rows }, bytes) {
            Ok(reading) => readings.push(reading),
            Err(error) => failed = failed.or(Some(error)),
        }
    }
    if readings.is_empty() {
        return Err(failed.unwrap_or_else(|| DecodeError::NoRows(String::new()).into()));
    }
    let mut chosen = readings.remove(0);
    chosen.others = readings;
    Ok(chosen)
}

/// As [`detect`] where the sample is known to be JSON Lines, even of one line.
pub fn detect_lines(sample: &[u8]) -> Result<Detection, DetectError> {
    propose_for(Format::Ndjson, sample)
}

/// As [`detect`] for a Parquet file: its columns and first rows.
#[cfg(feature = "parquet")]
pub fn detect_table<R: crate::columnar::Ranges>(
    table: &crate::columnar::Table<R>,
) -> Result<Detection, DetectError> {
    let columns = table.columns().to_vec();
    let mut rows: Vec<Vec<String>> = Vec::new();
    table.read(|row| {
        let text = |column: &String| match row.get(column) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        rows.push(columns.iter().map(text).collect());
        rows.len() < LOOKED_AT
    })?;
    proposed(Format::Parquet, columns, rows)
}

fn propose_for(format: Format, bytes: &[u8]) -> Result<Detection, DetectError> {
    let (columns, rows) = read_rows(&format, bytes)?;
    proposed(format, columns, rows)
}

fn proposed(
    format: Format,
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
) -> Result<Detection, DetectError> {
    if columns.is_empty() || rows.is_empty() {
        return Err(DetectError::Empty);
    }
    let proposal = propose(&columns, &rows);
    Ok(Detection {
        format,
        columns,
        rows,
        resolution: proposal.resolution,
        ambiguous_dates: proposal.ambiguous_dates,
        mapping: proposal.mapping,
        others: Vec::new(),
    })
}

fn is_lines_of_json(bytes: &[u8]) -> bool {
    let mut lines = bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace));
    let complete = |line: &[u8]| {
        serde_json::from_slice::<Value>(line)
            .is_ok_and(|value| value.is_object() || value.is_array())
    };
    lines.next().is_some_and(complete) && lines.next().is_some_and(complete)
}

/// The most lists of rows of one document that are offered.
const MOST_PLACES: usize = 8;

/// Where in a document lists of rows are, as JSON Pointers, the likeliest first.
fn find_rows(value: &Value, at: &str, depth: u8, places: &mut Vec<String>) {
    const LIKELY: [&str; 9] = [
        "data",
        "results",
        "items",
        "rows",
        "values",
        "candles",
        "history",
        "observations",
        "prices",
    ];
    if places.len() >= MOST_PLACES {
        return;
    }
    match value {
        Value::Array(rows) => {
            // Objects beside lists are not rows: an envelope such as `[about, [rows]]`.
            let envelope = rows.iter().any(Value::is_object) && rows.iter().any(Value::is_array);
            if envelope {
                let Some(depth) = depth.checked_sub(1) else {
                    return;
                };
                for (index, part) in rows.iter().take(MOST_PLACES).enumerate() {
                    find_rows(part, &format!("{at}/{index}"), depth, places);
                }
            } else if rows
                .first()
                .is_some_and(|row| row.is_object() || row.is_array())
            {
                places.push(at.to_owned());
            }
        }
        Value::Object(object) => {
            // Parallel arrays: several lists of single values side by side.
            let lists = object
                .values()
                .filter(|value| {
                    value.as_array().is_some_and(|list| {
                        list.first()
                            .is_some_and(|item| item.is_number() || item.is_string())
                    })
                })
                .count();
            if lists >= 2 {
                places.push(at.to_owned());
            }
            let Some(depth) = depth.checked_sub(1) else {
                return;
            };
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort_by_key(|key| {
                LIKELY
                    .iter()
                    .position(|likely| likely == key)
                    .unwrap_or(LIKELY.len())
            });
            for key in keys {
                let step = key.replace('~', "~0").replace('/', "~1");
                find_rows(&object[key], &format!("{at}/{step}"), depth, places);
            }
        }
        _ => {}
    }
}

/// The delimiter that cuts the first lines into the same number of parts, and whether the first
/// line names them.
fn table_format(bytes: &[u8]) -> Format {
    let text = String::from_utf8_lossy(bytes);
    let head: String = text.lines().take(20).collect::<Vec<_>>().join("\n");
    let delimiter = b",;\t|"
        .iter()
        .copied()
        .filter_map(|delimiter| {
            let rows = crate::csv::parse(&head, delimiter).ok()?;
            let width = rows.first()?.len();
            let same = rows.iter().filter(|row| row.len() == width).count();
            (width > 1).then_some((same * 100 / rows.len(), width, delimiter))
        })
        .max_by_key(|(same, width, _)| (*same, *width))
        .map_or(b',', |(_, _, delimiter)| delimiter);
    let first = crate::csv::parse(&head, delimiter)
        .ok()
        .and_then(|rows| rows.into_iter().next())
        .unwrap_or_default();
    // A line of names holds no number and no date.
    let header = first.iter().all(|cell| {
        let cell = cell.trim();
        number(cell, false).is_none()
            && number(cell, true).is_none()
            && time_formats()
                .iter()
                .all(|(format, _)| !reads(format, cell))
    });
    Format::Csv {
        delimiter: delimiter as char,
        header,
    }
}

/// The columns and the first rows as text.
fn read_rows(
    format: &Format,
    bytes: &[u8],
) -> Result<(Vec<String>, Vec<Vec<String>>), DetectError> {
    let mut columns: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    let mut decoder = Decoder::new(format)?;
    let mut each = |record: Record<'_>| {
        if rows.len() >= LOOKED_AT {
            return;
        }
        match record {
            Record::Row { columns: names, .. } if columns.is_empty() => {
                columns = names.names().to_vec();
            }
            Record::Row { .. } | Record::Broken => {}
            Record::Json(value) => add_names(value, &mut columns),
            Record::Parallel { arrays, .. } if columns.is_empty() => {
                columns = arrays
                    .iter()
                    .filter(|(_, value)| value.is_array())
                    .map(|(key, _)| key.clone())
                    .collect();
            }
            Record::Parallel { .. } => {}
        }
        if !matches!(record, Record::Broken) {
            let row = columns
                .iter()
                .map(|column| match record.get(column) {
                    Some(Cell::Text(text)) => text.to_owned(),
                    Some(Cell::Number(number)) => number.to_string(),
                    None => String::new(),
                })
                .collect::<Vec<_>>();
            rows.push(row);
        }
    };
    decoder.push(bytes, &mut each)?;
    decoder.finish(&mut each)?;
    for row in &mut rows {
        row.resize(columns.len(), String::new());
    }
    Ok((columns, rows))
}

/// The names a JSON record adds: its keys, one level of nesting as pointers.
fn add_names(value: &Value, columns: &mut Vec<String>) {
    let mut add = |name: String| {
        if !columns.contains(&name) && columns.len() < 256 {
            columns.push(name);
        }
    };
    match value {
        Value::Array(items) => (0..items.len()).for_each(|index| add(index.to_string())),
        Value::Object(object) => {
            for (key, value) in object {
                match value {
                    Value::Object(inner) => {
                        for name in inner.keys() {
                            add(format!("/{key}/{name}"));
                        }
                    }
                    Value::Array(_) => {}
                    _ => add(key.clone()),
                }
            }
        }
        _ => {}
    }
}

/// The formats tried, with whether a number alone can be one.
fn time_formats() -> Vec<(TimeFormat, bool)> {
    let mut formats = vec![(TimeFormat::Iso8601, false)];
    for date in [
        "%m/%d/%Y", "%d/%m/%Y", "%d.%m.%Y", "%Y/%m/%d", "%d-%m-%Y", "%Y.%m.%d",
    ] {
        for time in ["", " %H:%M", " %H:%M:%S"] {
            formats.push((
                TimeFormat::Pattern {
                    pattern: format!("{date}{time}"),
                },
                false,
            ));
        }
    }
    formats.push((
        TimeFormat::Pattern {
            pattern: "%Y%m%d".to_owned(),
        },
        true,
    ));
    formats
}

fn reads(format: &TimeFormat, text: &str) -> bool {
    // An eight-digit number is a date only if it names one in a likely year.
    if matches!(format, TimeFormat::Pattern { pattern } if pattern == "%Y%m%d")
        && !(text.len() == 8 && (text.starts_with("19") || text.starts_with("20")))
    {
        return false;
    }
    TimeReader::new(format.clone(), "UTC").is_ok_and(|reader| reader.read(text).is_ok())
}

/// The unit of a count since 1970, by its size.
fn unix_format(values: &[&str]) -> Option<TimeFormat> {
    let sizes: Vec<f64> = values
        .iter()
        .map(|value| value.parse::<f64>())
        .collect::<Result<_, _>>()
        .ok()?;
    let within = |from: f64, to: f64| sizes.iter().all(|size| (from..to).contains(size));
    [
        (1e8, 1e11, TimeFormat::UnixSeconds),
        (1e11, 1e14, TimeFormat::UnixMillis),
        (1e14, 1e17, TimeFormat::UnixMicros),
        (1e17, 1e20, TimeFormat::UnixNanos),
    ]
    .into_iter()
    .find(|(from, to, _)| within(*from, *to))
    .map(|(_, _, format)| format)
}

/// `name` stripped to what it says: `Open_Time` is `opentime`.
fn plain(name: &str) -> String {
    name.rsplit('/')
        .next()
        .unwrap_or(name)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

const TIME_NAMES: [&str; 12] = [
    "timestamp",
    "time",
    "datetime",
    "date",
    "ts",
    "t",
    "opentime",
    "timestampms",
    "period",
    "closetime",
    "observationdate",
    "eventtime",
];

struct Column<'a> {
    name: &'a str,
    plain: String,
    values: Vec<&'a str>,
}

struct Proposal {
    mapping: Option<Mapping>,
    resolution: Option<Timeframe>,
    ambiguous_dates: bool,
}

/// The format every value of the column is written in, and whether two read them differently.
fn time_format_of(column: &Column<'_>) -> Option<(TimeFormat, bool)> {
    if column.values.is_empty() {
        return None;
    }
    let named = TIME_NAMES.contains(&column.plain.as_str());
    // A column of numbers is a time only if its name says so: a large price is not one.
    if named && let Some(format) = unix_format(&column.values) {
        return Some((format, false));
    }
    let mut fitting = time_formats().into_iter().filter(|(format, from_number)| {
        (named || !from_number) && column.values.iter().all(|value| reads(format, value))
    });
    let (first, _) = fitting.next()?;
    let month_first =
        matches!(&first, TimeFormat::Pattern { pattern } if pattern.starts_with("%m"));
    let ambiguous = month_first
        && fitting.any(|(format, _)| {
            matches!(&format, TimeFormat::Pattern { pattern } if pattern.starts_with("%d"))
        });
    Some((first, ambiguous))
}

/// The time of rows that are lists, as exchanges answer with: nothing names the columns, and the
/// first holds counts since 1970 that run strictly one way.
fn leading_count<'a, 'b>(columns: &'a [Column<'b>]) -> Option<(&'a Column<'b>, TimeFormat)> {
    let unnamed = columns
        .iter()
        .enumerate()
        .all(|(index, column)| column.name == index.to_string());
    let first = columns.first().filter(|_| unnamed)?;
    let format = unix_format(&first.values)?;
    let counts: Vec<f64> = first
        .values
        .iter()
        .filter_map(|value| value.parse().ok())
        .collect();
    let rising = counts.windows(2).all(|pair| pair[0] < pair[1]);
    let falling = counts.windows(2).all(|pair| pair[0] > pair[1]);
    (counts.len() > 1 && (rising || falling)).then_some((first, format))
}

fn propose(names: &[String], rows: &[Vec<String>]) -> Proposal {
    let nothing = Proposal {
        mapping: None,
        resolution: None,
        ambiguous_dates: false,
    };
    let columns: Vec<Column<'_>> = names
        .iter()
        .enumerate()
        .map(|(index, name)| Column {
            name,
            plain: plain(name),
            values: rows
                .iter()
                .map(|row| row[index].trim())
                .filter(|value| !value.is_empty())
                .collect(),
        })
        .collect();
    // Named like a time first, then any column of dates, then the count that leads unnamed rows.
    let named_time = TIME_NAMES.iter().find_map(|wanted| {
        let column = columns.iter().find(|column| column.plain == *wanted)?;
        time_format_of(column).map(|found| (column, found))
    });
    let dated = || {
        columns
            .iter()
            .find_map(|column| time_format_of(column).map(|found| (column, found)))
    };
    let Some((time, (time_format, ambiguous_dates))) = named_time
        .or_else(dated)
        .or_else(|| leading_count(&columns).map(|(column, format)| (column, (format, false))))
    else {
        return nothing;
    };

    let by_name = |wanted: &[&str]| {
        wanted.iter().find_map(|wanted| {
            columns
                .iter()
                .find(|column| column.plain == *wanted && column.name != time.name)
        })
    };
    let symbol = by_name(&["symbol", "ticker", "instrument", "pair", "series"]);
    let key = by_name(&["tradeid", "id", "sequence", "seq"]);
    let published = by_name(&[
        "published",
        "publishedat",
        "publicationdate",
        "releasedate",
        "released",
        "vintage",
        "realtimestart",
    ])
    .filter(|column| time_format_of(column).is_some_and(|(format, _)| format == time_format));

    let numeric = |column: &Column<'_>, comma: bool| {
        let mut any = false;
        let all = column.values.iter().all(|value| {
            let blank = matches!(
                value.to_ascii_lowercase().as_str(),
                "." | "-" | "na" | "n/a" | "nan" | "null" | "none"
            );
            any |= !blank;
            blank || number(value, comma).is_some()
        });
        any && all
    };
    let others: Vec<&Column<'_>> = columns
        .iter()
        .filter(|column| {
            ![Some(time), symbol, key, published]
                .iter()
                .flatten()
                .any(|taken| taken.name == column.name)
        })
        .collect();
    // Decimal commas show as numbers that only read that way.
    let decimal_comma = others
        .iter()
        .any(|column| !numeric(column, false) && numeric(column, true));
    let role = |wanted: &[&str]| {
        by_name(wanted)
            .filter(|column| numeric(column, decimal_comma))
            .map(|column| column.name.to_owned())
    };

    let open = role(&["open", "o", "openprice"]);
    let high = role(&["high", "h", "highprice"]);
    let low = role(&["low", "l", "lowprice"]);
    let close = role(&["close", "c", "closeprice"]);
    let bid = role(&["bid", "bidprice", "bestbid", "bp"]);
    let ask = role(&["ask", "askprice", "bestask", "offer", "ap"]);
    let price = role(&["price", "last", "px", "p", "lastprice"]);
    let numbers: Vec<&str> = others
        .iter()
        .filter(|column| numeric(column, decimal_comma))
        .map(|column| column.name)
        .collect();

    let values = if let (Some(open), Some(high), Some(low), Some(close)) = (open, high, low, close)
    {
        ValueColumns::Candles {
            open,
            high,
            low,
            close,
            volume: role(&["volume", "vol", "v"]),
        }
    } else if bid.is_some() || ask.is_some() {
        ValueColumns::Quotes {
            bid,
            ask,
            bid_size: role(&["bidsize", "bidqty", "bidvolume", "bs"]),
            ask_size: role(&["asksize", "askqty", "askvolume", "as"]),
        }
    } else if let Some(price) = price.clone()
        && let Some(size) = role(&[
            "size", "sz", "qty", "quantity", "amount", "volume", "q", "v",
        ])
    {
        ValueColumns::Trades {
            price,
            size: Some(size),
        }
    } else if let Some(price) = price
        && numbers.len() == 1
    {
        ValueColumns::Ticks { price }
    } else if !numbers.is_empty() {
        ValueColumns::Values {
            fields: field_names(&numbers),
        }
    } else {
        return nothing;
    };

    let resolution = (values.kind() == DataKind::Candles)
        .then(|| usual_distance(time, &time_format, symbol, rows, names))
        .flatten()
        .and_then(timeframe_of);
    let mut mapping = Mapping::new(time.name, values);
    mapping.time_format = time_format;
    mapping.symbol = symbol.map(|column| column.name.to_owned());
    // An `id` column of candles or figures usually numbers the rows, which says nothing.
    mapping.key = key
        .filter(|_| mapping.values.kind() == DataKind::Trades)
        .map(|column| column.name.to_owned());
    mapping.published = published
        .filter(|_| mapping.values.kind() == DataKind::Values)
        .map(|column| column.name.to_owned());
    mapping.decimal_comma = decimal_comma;
    Proposal {
        mapping: Some(mapping),
        resolution,
        ambiguous_dates,
    }
}

/// A field for each column, named after it.
fn field_names(columns: &[&str]) -> Vec<(FieldName, String)> {
    let mut fields: Vec<(FieldName, String)> = Vec::new();
    for column in columns.iter().take(64) {
        let cleaned: String = column
            .trim_start_matches('/')
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .take(28)
            .collect();
        let cleaned = cleaned.trim_matches('_');
        let base = if cleaned.is_empty() { "VALUE" } else { cleaned };
        let mut name = FieldName::parse(base);
        let mut suffix = 2;
        while let Ok(taken) = &name
            && fields.iter().any(|(field, _)| field == taken)
        {
            name = FieldName::parse(&format!("{base}_{suffix}"));
            suffix += 1;
        }
        if let Ok(name) = name {
            fields.push((name, (*column).to_owned()));
        }
    }
    fields
}

/// The median distance between one row's time and the next one's, of one series.
fn usual_distance(
    time: &Column<'_>,
    format: &TimeFormat,
    symbol: Option<&Column<'_>>,
    rows: &[Vec<String>],
    names: &[String],
) -> Option<i64> {
    let reader = TimeReader::new(format.clone(), "UTC").ok()?;
    let at = |name: &str| names.iter().position(|held| held == name);
    let time = at(time.name)?;
    let symbol = symbol.and_then(|column| at(column.name));
    let first = symbol.map(|index| rows[0][index].clone());
    let mut times: Vec<i64> = rows
        .iter()
        .filter(|row| symbol.map(|index| &row[index]) == first.as_ref())
        .filter_map(|row| reader.read(&row[time]).ok())
        .collect();
    times.sort_unstable();
    times.dedup();
    let mut gaps: Vec<i64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    gaps.sort_unstable();
    gaps.get(gaps.len() / 2).copied()
}

/// The candle length that rows `ms` apart are.
fn timeframe_of(ms: i64) -> Option<Timeframe> {
    const SECOND: i64 = 1_000;
    const MINUTE: i64 = 60 * SECOND;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    match ms {
        _ if ms == 7 * DAY => return Some(Timeframe::WEEK_1),
        _ if (28 * DAY..=31 * DAY).contains(&ms) => return Some(Timeframe::MONTH_1),
        _ if (89 * DAY..=92 * DAY).contains(&ms) => return Some(Timeframe::MONTH_3),
        _ if (365 * DAY..=366 * DAY).contains(&ms) => return Some(Timeframe::YEAR_1),
        _ => {}
    }
    let (length, unit) = [
        (DAY, TimeUnit::Day),
        (HOUR, TimeUnit::Hour),
        (MINUTE, TimeUnit::Minute),
        (SECOND, TimeUnit::Second),
    ]
    .into_iter()
    .find(|(length, _)| ms % length == 0)?;
    let count = u16::try_from(ms / length).ok()?;
    Timeframe::new(count, unit).ok()
}

#[cfg(test)]
mod tests;
