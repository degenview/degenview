//! Parquet files. Unlike the other formats they cannot be read as they arrive: the layout is at
//! the end and the values lie column by column, so a host gives [`Ranges`], any part of the file
//! at any time. Rows come out as JSON objects, read like any other.
//!
//! Only flat columns are taken. Lists and maps are left out; a struct's parts are named
//! `outer.inner`.

use crate::decode::DecodeError;
use bytes::Bytes;
use parquet::basic::{ConvertedType, LogicalType, TimeUnit};
use parquet::column::reader::{ColumnReader, ColumnReaderImpl};
use parquet::data_type::DataType;
use parquet::errors::ParquetError;
use parquet::file::reader::{ChunkReader, FileReader, Length, SerializedFileReader};
use parquet::schema::types::ColumnDescriptor;
use serde_json::{Map, Number, Value};
use std::io::{self, BufReader, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

/// The bytes every Parquet file starts and ends with.
pub const MAGIC: &[u8] = b"PAR1";
/// The most columns, and the most one row group may unpack to.
const MAX_COLUMNS: usize = 500;
const MAX_GROUP_BYTES: i64 = 1 << 30;
/// Rows unpacked at a time.
const ROWS: usize = 1024;

/// A file's bytes, wherever they are.
pub trait Ranges: Send + Sync + 'static {
    fn size(&self) -> u64;
    /// The bytes from `start`, `length` of them; fewer only at the end of the file.
    fn read(&self, start: u64, length: usize) -> Result<Vec<u8>, String>;
}

impl Ranges for Vec<u8> {
    fn size(&self) -> u64 {
        self.len() as u64
    }

    fn read(&self, start: u64, length: usize) -> Result<Vec<u8>, String> {
        let start = usize::try_from(start).unwrap_or(usize::MAX).min(self.len());
        let end = start.saturating_add(length).min(self.len());
        Ok(self[start..end].to_vec())
    }
}

/// An open file: what its columns are called and its rows.
pub struct Table<R: Ranges> {
    reader: SerializedFileReader<Chunks<R>>,
    columns: Vec<String>,
    /// Where each of those is among the file's leaf columns.
    at: Vec<usize>,
}

impl<R: Ranges> Table<R> {
    pub fn open(source: R) -> Result<Self, DecodeError> {
        guarded(|| {
            let reader = SerializedFileReader::new(Chunks(Arc::new(source))).map_err(said)?;
            let schema = reader.metadata().file_metadata().schema_descr();
            let (at, columns): (Vec<usize>, Vec<String>) = schema
                .columns()
                .iter()
                .enumerate()
                .filter(|(_, column)| column.max_rep_level() == 0)
                .map(|(index, column)| (index, column.path().string()))
                .unzip();
            if columns.is_empty() {
                return Err(unreadable("it has no column of single values"));
            }
            if columns.len() > MAX_COLUMNS {
                return Err(unreadable("it has too many columns"));
            }
            Ok(Self {
                reader,
                columns,
                at,
            })
        })
    }

    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// Calls `each` with every row in the file's order, until it says to stop.
    pub fn read(
        &self,
        mut each: impl FnMut(&Map<String, Value>) -> bool,
    ) -> Result<(), DecodeError> {
        for group in 0..self.reader.num_row_groups() {
            let mut columns = guarded(|| {
                let group = self.reader.get_row_group(group).map_err(said)?;
                if group.metadata().total_byte_size() > MAX_GROUP_BYTES {
                    return Err(unreadable("a row group is too large"));
                }
                let schema = self.reader.metadata().file_metadata().schema_descr();
                self.at
                    .iter()
                    .map(|&index| {
                        let reader = group.get_column_reader(index).map_err(said)?;
                        Ok((reader, schema.column(index)))
                    })
                    .collect::<Result<Vec<_>, DecodeError>>()
            })?;
            loop {
                let rows = guarded(|| {
                    let mut rows: Vec<Map<String, Value>> = Vec::new();
                    for (name, (reader, descriptor)) in self.columns.iter().zip(&mut columns) {
                        let values = column(reader, descriptor)?;
                        if rows.is_empty() {
                            rows.resize_with(values.len(), Map::new);
                        }
                        if rows.len() != values.len() {
                            return Err(unreadable("its columns are of different lengths"));
                        }
                        for (row, value) in rows.iter_mut().zip(values) {
                            row.insert(name.clone(), value);
                        }
                    }
                    Ok(rows)
                })?;
                if rows.is_empty() {
                    break;
                }
                for row in &rows {
                    if !each(row) {
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }
}

/// A damaged file is an error, also where the library it is read with gives up instead.
fn guarded<T>(work: impl FnOnce() -> Result<T, DecodeError>) -> Result<T, DecodeError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(unreadable("it is damaged")))
}

fn unreadable(why: &str) -> DecodeError {
    DecodeError::Parquet(why.to_owned())
}

fn said(error: ParquetError) -> DecodeError {
    DecodeError::Parquet(error.to_string())
}

/// What the stored numbers or bytes stand for.
#[derive(Clone, Copy)]
enum Meaning {
    Plain,
    Unsigned,
    /// Days since 1970.
    Date,
    Decimal(i32),
    /// Since 1970, in units of this many nanoseconds. Not `utc`: a clock's time, whose zone the
    /// source's settings say.
    Instant {
        nanos: i64,
        utc: bool,
    },
    Float16,
}

fn meaning(column: &ColumnDescriptor) -> Meaning {
    match column.logical_type_ref() {
        Some(LogicalType::Timestamp(timestamp)) => Meaning::Instant {
            nanos: match timestamp.unit {
                TimeUnit::MILLIS => 1_000_000,
                TimeUnit::MICROS => 1_000,
                TimeUnit::NANOS => 1,
            },
            utc: timestamp.is_adjusted_to_u_t_c,
        },
        Some(LogicalType::Decimal(decimal)) => Meaning::Decimal(decimal.scale),
        Some(LogicalType::Date) => Meaning::Date,
        Some(LogicalType::Integer(integer)) if !integer.is_signed => Meaning::Unsigned,
        Some(LogicalType::Float16) => Meaning::Float16,
        Some(_) => Meaning::Plain,
        // Files written before logical types.
        None => match column.converted_type() {
            ConvertedType::TIMESTAMP_MILLIS => Meaning::Instant {
                nanos: 1_000_000,
                utc: true,
            },
            ConvertedType::TIMESTAMP_MICROS => Meaning::Instant {
                nanos: 1_000,
                utc: true,
            },
            ConvertedType::DECIMAL => Meaning::Decimal(column.type_scale()),
            ConvertedType::DATE => Meaning::Date,
            ConvertedType::UINT_8
            | ConvertedType::UINT_16
            | ConvertedType::UINT_32
            | ConvertedType::UINT_64 => Meaning::Unsigned,
            _ => Meaning::Plain,
        },
    }
}

/// The next rows of one column, a null where there is no value.
fn column(
    reader: &mut ColumnReader,
    descriptor: &ColumnDescriptor,
) -> Result<Vec<Value>, DecodeError> {
    let meaning = meaning(descriptor);
    let most = descriptor.max_def_level();
    match reader {
        ColumnReader::BoolColumnReader(reader) => values(reader, most, Value::Bool),
        ColumnReader::Int32ColumnReader(reader) => values(reader, most, |value| match meaning {
            Meaning::Unsigned => Value::from(value as u32),
            Meaning::Date => date(value),
            Meaning::Decimal(scale) => decimal(i128::from(value), scale),
            _ => Value::from(value),
        }),
        ColumnReader::Int64ColumnReader(reader) => values(reader, most, |value| match meaning {
            Meaning::Unsigned => Value::from(value as u64),
            Meaning::Instant { nanos, utc } => instant(i128::from(value) * i128::from(nanos), utc),
            Meaning::Decimal(scale) => decimal(i128::from(value), scale),
            _ => Value::from(value),
        }),
        // Only old writers' times are stored so.
        ColumnReader::Int96ColumnReader(reader) => values(reader, most, |value| {
            instant(int96_nanos(value.data()), true)
        }),
        ColumnReader::FloatColumnReader(reader) => {
            // As written, not with the digits a wider number would add.
            values(reader, most, |value| {
                value.to_string().parse().map_or(Value::Null, number)
            })
        }
        ColumnReader::DoubleColumnReader(reader) => values(reader, most, number),
        ColumnReader::ByteArrayColumnReader(reader) => {
            values(reader, most, |value| bytes(value.data(), meaning))
        }
        ColumnReader::FixedLenByteArrayColumnReader(reader) => {
            values(reader, most, |value| bytes(value.data(), meaning))
        }
    }
}

fn values<T: DataType>(
    reader: &mut ColumnReaderImpl<T>,
    most: i16,
    convert: impl Fn(T::T) -> Value,
) -> Result<Vec<Value>, DecodeError> {
    let mut levels = Vec::with_capacity(ROWS);
    let mut present = Vec::with_capacity(ROWS);
    let (records, _, _) = reader
        .read_records(ROWS, (most > 0).then_some(&mut levels), None, &mut present)
        .map_err(said)?;
    let mut present = present.into_iter().map(convert);
    Ok((0..records)
        .map(|row| {
            let here = most == 0 || levels.get(row) == Some(&most);
            here.then(|| present.next())
                .flatten()
                .unwrap_or(Value::Null)
        })
        .collect())
}

fn number(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn decimal(unscaled: i128, scale: i32) -> Value {
    number(unscaled as f64 / 10f64.powi(scale))
}

/// Nanoseconds since 1970 of an INT96 time: the nanoseconds within a day, low word first, and the
/// Julian day. Worked in 128 bits, as the library's own conversion wraps in 64, which a time before
/// 1678 or after 2262 does not fit.
fn int96_nanos(words: &[u32]) -> i128 {
    const EPOCH_DAY: i128 = 2_440_588;
    const DAY_NANOS: i128 = 86_400_000_000_000;
    let [low, high, day] = [0, 1, 2].map(|word| words.get(word).copied().unwrap_or(0));
    let within = u64::from(high) << 32 | u64::from(low);
    (i128::from(day as i32) - EPOCH_DAY) * DAY_NANOS + i128::from(within)
}

fn date(days: i32) -> Value {
    jiff::civil::date(1970, 1, 1)
        .checked_add(
            jiff::Span::new()
                .try_days(i64::from(days))
                .unwrap_or_default(),
        )
        .map_or(Value::Null, |date| Value::String(date.to_string()))
}

fn instant(nanos: i128, utc: bool) -> Value {
    let Ok(at) = jiff::Timestamp::from_nanosecond(nanos) else {
        return Value::Null;
    };
    let mut text = at.to_string();
    if !utc {
        text.pop();
    }
    Value::String(text)
}

fn bytes(data: &[u8], meaning: Meaning) -> Value {
    match meaning {
        // Big-endian, two's complement.
        Meaning::Decimal(scale) if (1..=16).contains(&data.len()) => {
            let sign = if data[0] & 0x80 == 0 { 0 } else { -1_i128 };
            let unscaled = data
                .iter()
                .fold(sign, |all, byte| (all << 8) | i128::from(*byte));
            decimal(unscaled, scale)
        }
        Meaning::Decimal(_) => Value::Null,
        Meaning::Float16 => data
            .try_into()
            .map_or(Value::Null, |two| number(half(u16::from_le_bytes(two)))),
        _ => std::str::from_utf8(data).map_or(Value::Null, |text| text.into()),
    }
}

/// An IEEE 754 binary16 as a wider number.
fn half(bits: u16) -> f64 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f64::from(bits & 0x3ff);
    sign * match exponent {
        0 => fraction * 2f64.powi(-24),
        0x1f if fraction == 0.0 => f64::INFINITY,
        0x1f => f64::NAN,
        _ => (1024.0 + fraction) * 2f64.powi(exponent - 25),
    }
}

/// [`Ranges`] as the library asks for them.
struct Chunks<R>(Arc<R>);

impl<R: Ranges> Length for Chunks<R> {
    fn len(&self) -> u64 {
        self.0.size()
    }
}

impl<R: Ranges> ChunkReader for Chunks<R> {
    type T = BufReader<Rest<R>>;

    fn get_read(&self, start: u64) -> Result<Self::T, ParquetError> {
        Ok(BufReader::new(Rest {
            source: self.0.clone(),
            at: start,
        }))
    }

    fn get_bytes(&self, start: u64, length: usize) -> Result<Bytes, ParquetError> {
        // Asked of the file only once it is known to hold that much.
        let held = start
            .checked_add(length as u64)
            .is_some_and(|end| end <= self.0.size());
        if !held {
            return Err(ParquetError::EOF("past the end of the file".to_owned()));
        }
        let read = self.0.read(start, length).map_err(ParquetError::General)?;
        if read.len() != length {
            return Err(ParquetError::EOF("the file ended early".to_owned()));
        }
        Ok(read.into())
    }
}

/// The file from one place on.
struct Rest<R> {
    source: Arc<R>,
    at: u64,
}

impl<R: Ranges> Read for Rest<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let left = self.source.size().saturating_sub(self.at);
        let length = into.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let read = self
            .source
            .read(self.at, length)
            .map_err(io::Error::other)?;
        let count = read.len().min(into.len());
        into[..count].copy_from_slice(&read[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

#[cfg(test)]
mod tests;
