//! A data source being set up: what the person has chosen so far, what is still wrong with it,
//! what their first rows read as and, once nothing is wrong, the definitions to keep.

mod database;
mod dxfeed;
mod market;
mod twelvedata;
mod web;

pub use database::{DatabaseForm, EngineKind};
pub use dxfeed::{
    DxFeedForm, DxFeedProblem, Length as DxFeedLength, MAX_DAYS as MAX_DXFEED_DAYS,
    MAX_SYMBOLS as MAX_DXFEED_SYMBOLS,
};
pub use market::Market as PresetMarket;
pub use twelvedata::{
    Length as TwelveDataLength, MAX_DAYS as MAX_TWELVE_DATA_DAYS,
    MAX_EVERY_SECS as MAX_TWELVE_DATA_EVERY_SECS, MAX_SYMBOLS as MAX_TWELVE_DATA_SYMBOLS,
    TwelveDataForm, TwelveDataProblem,
};
pub use web::{Asked, AuthKind, Form, FormProblem, PageKind, Secret, WebForm};

use degenview_data::database::Engine;
use degenview_data::decode::{Columns, Format, Record};
use degenview_data::detect::Detection;
use degenview_data::mapping::{Converter, Mapping, MappingError, RowError, ValueColumns};
use degenview_data::source::{Connector, Setup, SourceDefinition};
use degenview_data::time::TimeFormat;
use degenview_data_core::{
    Availability, Classification, DataKind, DefinitionError, FieldName, NameError, Observation,
    SessionCalendar, SymbolCode, SymbolDefinition,
};
use degenview_market_core::Timeframe;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The most series one source may be split into here.
pub const MAX_SERIES: usize = 100;

/// A part of a record a kind of data needs a column for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Open,
    High,
    Low,
    Close,
    Volume,
    Price,
    Size,
    Bid,
    Ask,
    BidSize,
    AskSize,
}

impl Role {
    /// The roles of a kind of data, and whether each must have a column. Quotes need one of their
    /// two sides, which [`Draft::problems`] says.
    pub fn of(kind: DataKind) -> &'static [(Role, bool)] {
        match kind {
            DataKind::Candles => &[
                (Role::Open, true),
                (Role::High, true),
                (Role::Low, true),
                (Role::Close, true),
                (Role::Volume, false),
            ],
            DataKind::Trades => &[(Role::Price, true), (Role::Size, false)],
            DataKind::Ticks => &[(Role::Price, true)],
            DataKind::Quotes => &[
                (Role::Bid, false),
                (Role::Ask, false),
                (Role::BidSize, false),
                (Role::AskSize, false),
            ],
            DataKind::Values => &[],
        }
    }
}

/// What is being done with a setup that already exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reuse {
    /// Changing a source: its codes stay.
    Edit,
    /// A new source set up like one, with codes of its own.
    Copy,
    /// A new source set up from a saved file, which also says how the data is written.
    Saved,
}

/// One series the file will feed.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesDraft {
    /// The definition it comes from, whose other parts are kept.
    base: Option<Box<SymbolDefinition>>,
    /// The code is in use by this source already and cannot be changed.
    pub fixed: bool,
    /// What the file calls it, when the file holds several.
    pub in_file: Option<String>,
    /// As typed: `CUSTOM:CODE`.
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// No column is chosen for the time.
    NoTime,
    NoColumn(Role),
    NoQuoteSide,
    NoValueColumns,
    NoResolution,
    Mapping(MappingError),
    Definition(DefinitionError),
    /// The scale is not a number other than zero.
    Scale,
    /// The decimal places are not a small whole number.
    Decimals,
    /// The publication delay is not a number of days.
    Lag,
    /// The expected interval is not a whole number of minutes.
    Every,
    /// The days to keep are not a whole number.
    Keep,
    Code {
        index: usize,
        error: NameError,
    },
    CodeTaken {
        index: usize,
    },
    /// The column named for series holds none, or more than [`MAX_SERIES`].
    SeriesCount,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// Where the data is and how it is written.
    pub connector: Connector,
    pub columns: Vec<String>,
    /// The first few hundred rows, as text.
    pub rows: Vec<Vec<String>>,
    pub ambiguous_dates: bool,
    /// Every reading of a document with several lists of rows; empty where there is one.
    places: Vec<Detection>,

    pub kind: DataKind,
    pub time: Option<String>,
    pub time_format: TimeFormat,
    pub time_zone: String,
    pub time_is_close: bool,
    roles: [Option<String>; 11],
    /// The columns a series of values takes, in order.
    pub fields: Vec<(FieldName, String)>,
    pub symbol_column: Option<String>,
    pub published: Option<String>,
    pub key: Option<String>,
    pub decimal_comma: bool,
    /// As typed; empty means 1.
    pub scale: String,

    pub series: Vec<SeriesDraft>,
    pub resolution: Option<Timeframe>,
    pub currency: String,
    pub unit: String,
    /// As typed; empty leaves it to the size of the value.
    pub decimals: String,
    /// The zone the series' days are cut in.
    pub days_zone: String,
    /// For figures published late without saying when: days after the period, as typed.
    pub lag_days: String,
    pub description: String,
    pub class: Classification,
    pub calendar: SessionCalendar,
    /// As typed: the smallest price step.
    pub min_tick: String,
    /// As typed: how often new data is expected, in minutes.
    pub every_minutes: String,
    /// As typed: days of data kept; empty keeps everything.
    pub keep_days: String,
    /// The source being changed: its id and whether it is on.
    pub editing: Option<(String, bool)>,
    /// Codes other sources have.
    taken: BTreeSet<SymbolCode>,
}

impl Draft {
    /// What was found at `connector`, ready to be changed. `taken` are the codes in use.
    pub fn new(
        mut connector: Connector,
        mut found: Detection,
        taken: BTreeSet<SymbolCode>,
    ) -> Self {
        connector.set_format(found.format.clone());
        let mut places = std::mem::take(&mut found.others);
        if !places.is_empty() {
            places.insert(0, found.clone());
        }
        let mut draft = Self {
            connector,
            columns: found.columns,
            rows: found.rows,
            ambiguous_dates: found.ambiguous_dates,
            places,
            kind: DataKind::Values,
            time: None,
            time_format: TimeFormat::default(),
            time_zone: "UTC".to_owned(),
            time_is_close: false,
            roles: Default::default(),
            fields: Vec::new(),
            symbol_column: None,
            published: None,
            key: None,
            decimal_comma: false,
            scale: String::new(),
            series: Vec::new(),
            resolution: found.resolution,
            currency: String::new(),
            unit: String::new(),
            decimals: String::new(),
            days_zone: "UTC".to_owned(),
            lag_days: String::new(),
            description: String::new(),
            class: Classification::default(),
            calendar: SessionCalendar::default(),
            min_tick: String::new(),
            every_minutes: String::new(),
            keep_days: String::new(),
            editing: None,
            taken,
        };
        if let Some(mapping) = found.mapping {
            draft.take(mapping);
        }
        draft.name_series();
        draft
    }

    /// What is at `connector` read the way `setup` says. For [`Reuse::Edit`], `editing` is the
    /// source being changed, and `taken` leaves out its own codes.
    pub fn from_setup(
        connector: Connector,
        found: Detection,
        setup: Setup,
        reuse: Reuse,
        editing: Option<&SourceDefinition>,
        taken: BTreeSet<SymbolCode>,
    ) -> Self {
        // The rows the source was set up on, where the data still has them.
        let found = found.preferring(&setup.format);
        let mut draft = Self::new(connector, found, taken);
        // The setup says how to read; what the file looks like only supplies columns and rows.
        draft.roles = Default::default();
        draft.fields.clear();
        let mapping = setup.mapping;
        draft.time_zone = mapping.time_zone.clone();
        draft.time_is_close = mapping.time_is_close;
        if mapping.scale != 1.0 {
            draft.scale = mapping.scale.to_string();
        }
        draft.take(mapping);
        // A saved setup may know more than a look at the data finds. A source opened again is
        // read as it is written now: its file or address may have been changed.
        if reuse == Reuse::Saved {
            draft.connector.set_format(setup.format);
        }
        if let Connector::File { watch, .. } = &mut draft.connector {
            *watch = setup.watch;
        }
        draft.editing = editing
            .filter(|_| reuse == Reuse::Edit)
            .map(|source| (source.id.clone(), source.enabled));
        let first = setup.series.first().cloned();
        if let Some(first) = &first {
            draft.resolution = first.resolution;
            draft.currency = first.currency.clone().unwrap_or_default();
            draft.unit = first.unit.clone().unwrap_or_default();
            draft.decimals = first.decimals.map(|d| d.to_string()).unwrap_or_default();
            draft.days_zone = first.time_zone.clone();
            draft.description = first.description.clone();
            draft.class = first.class;
            draft.calendar = first.calendar;
            draft.min_tick = first.min_tick.map(|t| t.to_string()).unwrap_or_default();
            draft.every_minutes = first
                .update_every_secs
                .map(|secs| (secs / 60).to_string())
                .unwrap_or_default();
            draft.keep_days = first
                .retention_days
                .map(|days| days.to_string())
                .unwrap_or_default();
            if let Availability::Lag { ms } = first.availability {
                draft.lag_days = (ms / 86_400_000).to_string();
            }
        }
        let mut used = draft.taken.clone();
        draft.series = setup
            .series
            .into_iter()
            .map(|definition| {
                let in_file = setup
                    .aliases
                    .iter()
                    .find(|(_, code)| **code == definition.code)
                    .map(|(name, _)| name.clone());
                let fixed = reuse == Reuse::Edit;
                let code = if fixed {
                    definition.code.to_string()
                } else {
                    unused(&mut used, definition.code.as_str())
                };
                SeriesDraft {
                    fixed,
                    in_file: in_file.or_else(|| {
                        draft
                            .symbol_column
                            .is_some()
                            .then(|| definition.code.to_string())
                    }),
                    code,
                    name: definition.name.clone(),
                    base: Some(Box::new(definition)),
                }
            })
            .collect();
        draft.add_series_found(&mut used);
        draft
    }

    /// Adds a series for each name of the series column that none covers yet.
    fn add_series_found(&mut self, used: &mut BTreeSet<SymbolCode>) {
        for name in self.names_in_file() {
            let covered = self.series.iter().any(|series| {
                series.in_file.as_deref() == Some(name.as_str())
                    || SymbolCode::parse(&name).is_ok_and(|code| code.as_str() == series.code)
            });
            if !covered && self.series.len() <= MAX_SERIES {
                self.series.push(SeriesDraft {
                    base: None,
                    fixed: false,
                    in_file: Some(name.clone()),
                    code: unused(used, &name),
                    name,
                });
            }
        }
    }

    fn names_in_file(&self) -> Vec<String> {
        let Some(at) = self
            .symbol_column
            .as_ref()
            .and_then(|column| self.columns.iter().position(|held| held == column))
        else {
            return Vec::new();
        };
        let names: BTreeSet<&str> = self
            .rows
            .iter()
            .map(|row| row[at].trim())
            .filter(|name| !name.is_empty())
            .collect();
        names
            .into_iter()
            .take(MAX_SERIES + 1)
            .map(str::to_owned)
            .collect()
    }

    fn take(&mut self, mapping: Mapping) {
        self.kind = mapping.values.kind();
        self.time = Some(mapping.time);
        self.time_format = mapping.time_format;
        self.decimal_comma = mapping.decimal_comma;
        self.symbol_column = mapping.symbol;
        self.published = mapping.published;
        self.key = mapping.key;
        let mut set = |role: Role, column: Option<String>| self.roles[role as usize] = column;
        match mapping.values {
            ValueColumns::Candles {
                open,
                high,
                low,
                close,
                volume,
            } => {
                set(Role::Open, Some(open));
                set(Role::High, Some(high));
                set(Role::Low, Some(low));
                set(Role::Close, Some(close));
                set(Role::Volume, volume);
            }
            ValueColumns::Trades { price, size } => {
                set(Role::Price, Some(price));
                set(Role::Size, size);
            }
            ValueColumns::Ticks { price } => set(Role::Price, Some(price)),
            ValueColumns::Quotes {
                bid,
                ask,
                bid_size,
                ask_size,
            } => {
                set(Role::Bid, bid);
                set(Role::Ask, ask);
                set(Role::BidSize, bid_size);
                set(Role::AskSize, ask_size);
            }
            ValueColumns::Values { fields } => self.fields = fields,
        }
    }

    /// The lists of rows to choose between, as JSON Pointers, and which of them is read. Empty
    /// where there is no choice.
    pub fn row_places(&self) -> (Vec<&str>, usize) {
        let places: Vec<&str> = self
            .places
            .iter()
            .filter_map(|place| match &place.format {
                Format::Json { rows } => Some(rows.as_str()),
                _ => None,
            })
            .collect();
        let read = self
            .places
            .iter()
            .position(|place| place.format == *self.connector.format())
            .unwrap_or_default();
        (places, read)
    }

    /// Reads another list of rows: its columns, and what they seem to be.
    pub fn read_rows_from(&mut self, place: usize) {
        let Some(found) = self.places.get(place).cloned() else {
            return;
        };
        self.connector.set_format(found.format);
        self.columns = found.columns;
        self.rows = found.rows;
        self.ambiguous_dates = found.ambiguous_dates;
        self.resolution = found.resolution;
        self.kind = DataKind::Values;
        self.time = None;
        self.time_format = TimeFormat::default();
        self.decimal_comma = false;
        self.symbol_column = None;
        self.published = None;
        self.key = None;
        self.roles = Default::default();
        self.fields.clear();
        if let Some(mapping) = found.mapping {
            self.take(mapping);
        }
        self.name_series();
    }

    pub fn column(&self, role: Role) -> Option<&str> {
        self.roles[role as usize].as_deref()
    }

    pub fn set_column(&mut self, role: Role, column: Option<String>) {
        self.roles[role as usize] = column;
    }

    /// Takes the column of the series of values, or lets it go.
    pub fn toggle_field(&mut self, column: &str) {
        if let Some(at) = self.fields.iter().position(|(_, held)| held == column) {
            self.fields.remove(at);
            return;
        }
        let base = code_from(column, "VALUE");
        let mut name = base.clone();
        let mut next = 2;
        while self.fields.iter().any(|(field, _)| field.as_str() == name) {
            name = format!("{base:.28}_{next}");
            next += 1;
        }
        if let Ok(field) = FieldName::parse(&name) {
            self.fields.push((field, column.to_owned()));
        }
    }

    /// Proposes the series: one, named after the file or address, or one for each name in the
    /// series column. Called again when that column changes. A series the source already has stays.
    pub fn name_series(&mut self) {
        let stem = match &self.connector {
            Connector::File { path, .. } => Path::new(path)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Connector::Rest { request, .. } => request.stem(),
            Connector::Stream { stream, .. } => stream.stem(),
            Connector::Database { database, .. } => database.stem(),
            // Not set up with a draft: what sends to it names its series.
            Connector::Push { .. } => String::new(),
        };
        let mut used = self.taken.clone();
        self.series.retain(|series| series.fixed);
        used.extend(
            self.series
                .iter()
                .filter_map(|series| SymbolCode::parse(&series.code).ok()),
        );
        if self.symbol_column.is_some() {
            self.add_series_found(&mut used);
        } else if self.series.is_empty() {
            self.series.push(SeriesDraft {
                base: None,
                fixed: false,
                in_file: None,
                code: unused(&mut used, &stem),
                name: stem,
            });
        }
    }

    fn scale_value(&self) -> Option<f64> {
        let text = self.scale.trim();
        if text.is_empty() {
            return Some(1.0);
        }
        let scale: f64 = text.parse().ok()?;
        (scale.is_finite() && scale != 0.0).then_some(scale)
    }

    fn decimals_value(&self) -> Result<Option<u8>, Problem> {
        match self.decimals.trim() {
            "" => Ok(None),
            text => text.parse().map(Some).map_err(|_| Problem::Decimals),
        }
    }

    /// The publication delay in milliseconds, `None` where none is given.
    fn lag_ms(&self) -> Result<Option<i64>, Problem> {
        let text = self.lag_days.trim();
        if text.is_empty() || self.kind != DataKind::Values || self.published.is_some() {
            return Ok(None);
        }
        match text.parse::<u32>() {
            Ok(days) if days <= 3_660 => Ok(Some(i64::from(days) * 86_400_000)),
            _ => Err(Problem::Lag),
        }
    }

    /// A positive whole number as typed, `None` where nothing is.
    fn whole(&self, text: &str) -> Result<Option<u32>, ()> {
        match text.trim() {
            "" => Ok(None),
            text => match text.parse::<u32>() {
                Ok(number) if number > 0 => Ok(Some(number)),
                _ => Err(()),
            },
        }
    }

    fn min_tick_value(&self) -> Result<Option<f64>, Problem> {
        match self.min_tick.trim() {
            "" => Ok(None),
            text => text
                .parse::<f64>()
                .ok()
                .filter(|tick| tick.is_finite() && *tick > 0.0)
                .map(Some)
                .ok_or(Problem::Definition(DefinitionError::BadTick)),
        }
    }

    /// The mapping as chosen, or what is missing from it.
    fn mapping(&self) -> Result<Mapping, Vec<Problem>> {
        let mut problems = Vec::new();
        if self.time.is_none() {
            problems.push(Problem::NoTime);
        }
        for &(role, required) in Role::of(self.kind) {
            if required && self.column(role).is_none() {
                problems.push(Problem::NoColumn(role));
            }
        }
        let chosen = |role| self.column(role).map(str::to_owned);
        if self.kind == DataKind::Quotes && chosen(Role::Bid).or(chosen(Role::Ask)).is_none() {
            problems.push(Problem::NoQuoteSide);
        }
        if self.kind == DataKind::Values && self.fields.is_empty() {
            problems.push(Problem::NoValueColumns);
        }
        if self.scale_value().is_none() {
            problems.push(Problem::Scale);
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let required = |role| chosen(role).unwrap_or_default();
        let values = match self.kind {
            DataKind::Candles => ValueColumns::Candles {
                open: required(Role::Open),
                high: required(Role::High),
                low: required(Role::Low),
                close: required(Role::Close),
                volume: chosen(Role::Volume),
            },
            DataKind::Trades => ValueColumns::Trades {
                price: required(Role::Price),
                size: chosen(Role::Size),
            },
            DataKind::Ticks => ValueColumns::Ticks {
                price: required(Role::Price),
            },
            DataKind::Quotes => ValueColumns::Quotes {
                bid: chosen(Role::Bid),
                ask: chosen(Role::Ask),
                bid_size: chosen(Role::BidSize),
                ask_size: chosen(Role::AskSize),
            },
            DataKind::Values => ValueColumns::Values {
                fields: self.fields.clone(),
            },
        };
        let mut mapping = Mapping::new(self.time.clone().unwrap_or_default(), values);
        mapping.time_format = self.time_format.clone();
        mapping.time_zone = self.time_zone.trim().to_owned();
        mapping.time_is_close = self.time_is_close && self.kind == DataKind::Candles;
        mapping.published = self
            .published
            .clone()
            .filter(|_| self.kind == DataKind::Values);
        mapping.symbol = self.symbol_column.clone();
        mapping.key = self.key.clone().filter(|_| self.kind == DataKind::Trades);
        mapping.decimal_comma = self.decimal_comma;
        mapping.scale = self.scale_value().unwrap_or(1.0);
        Ok(mapping)
    }

    /// The series `index` as it would be kept, with a placeholder code while the typed one is no
    /// code: what a preview needs.
    fn definition(&self, index: usize, source: &str) -> Option<SymbolDefinition> {
        let series = self.series.get(index)?;
        let code = SymbolCode::parse(&series.code)
            .or_else(|_| SymbolCode::parse("DRAFT"))
            .ok()?;
        let mut definition = match &series.base {
            Some(base) => SymbolDefinition {
                code,
                source: source.to_owned(),
                kind: self.kind,
                fields: Vec::new(),
                availability: Availability::default(),
                ..(**base).clone()
            },
            None => SymbolDefinition::new(code, source, self.kind),
        };
        let name = series.name.trim();
        definition.name = if name.is_empty() {
            definition.code.to_string()
        } else {
            name.to_owned()
        };
        definition.description = self.description.trim().to_owned();
        definition.class = self.class;
        definition.calendar = self.calendar;
        definition.min_tick = self.min_tick_value().ok().flatten();
        definition.update_every_secs = self
            .whole(&self.every_minutes)
            .ok()
            .flatten()
            .map(|minutes| u64::from(minutes) * 60);
        definition.retention_days = self.whole(&self.keep_days).ok().flatten();
        let text = |value: &str| Some(value.trim().to_owned()).filter(|value| !value.is_empty());
        definition.currency = text(&self.currency).map(|currency| currency.to_ascii_uppercase());
        definition.unit = text(&self.unit);
        definition.decimals = self.decimals_value().ok().flatten();
        definition.time_zone = self.days_zone.trim().to_owned();
        definition.resolution = self.resolution.filter(|_| self.kind == DataKind::Candles);
        if self.kind == DataKind::Values {
            definition.fields = self.fields.iter().map(|(field, _)| field.clone()).collect();
            if self.published.is_some() {
                definition.availability = Availability::Published;
            } else if let Ok(Some(ms)) = self.lag_ms() {
                definition.availability = Availability::Lag { ms };
            }
        }
        definition.has_volume = match self.kind {
            DataKind::Candles => self.column(Role::Volume).is_some(),
            DataKind::Trades => self.column(Role::Size).is_some(),
            _ => false,
        };
        Some(definition)
    }

    /// Everything that stands in the way of adding the source.
    pub fn problems(&self) -> Vec<Problem> {
        let mut problems = match self.mapping() {
            Ok(mapping) => self
                .definition(0, "")
                .and_then(|definition| Converter::new(&definition, &mapping).err())
                .map(Problem::Mapping)
                .into_iter()
                .collect(),
            Err(problems) => problems,
        };
        if self.kind == DataKind::Candles && self.resolution.is_none() {
            problems.push(Problem::NoResolution);
        }
        if self.decimals_value().is_err() {
            problems.push(Problem::Decimals);
        }
        if self.lag_ms().is_err() {
            problems.push(Problem::Lag);
        }
        if let Err(problem) = self.min_tick_value() {
            problems.push(problem);
        }
        if self.whole(&self.every_minutes).is_err() {
            problems.push(Problem::Every);
        }
        if self.whole(&self.keep_days).is_err() {
            problems.push(Problem::Keep);
        }
        if self.series.is_empty() || self.series.len() > MAX_SERIES {
            problems.push(Problem::SeriesCount);
        }
        let mut codes = BTreeSet::new();
        for (index, series) in self.series.iter().enumerate() {
            match SymbolCode::parse(&series.code) {
                Err(error) => problems.push(Problem::Code { index, error }),
                Ok(code) if self.taken.contains(&code) || !codes.insert(code.clone()) => {
                    problems.push(Problem::CodeTaken { index });
                }
                Ok(_) => {}
            }
        }
        // What the series themselves refuse, said once; the missing candle length is above.
        for problem in self
            .definition(0, "")
            .map(|definition| definition.problems())
            .unwrap_or_default()
        {
            if !matches!(
                problem,
                DefinitionError::NoResolution | DefinitionError::NoFields
            ) {
                problems.push(Problem::Definition(problem));
            }
        }
        problems
    }

    /// What the first `most` rows read as with the columns as chosen: each an observation or why
    /// not. `None` while the choices are not enough to read any.
    pub fn preview(&self, most: usize) -> Option<Vec<Result<Observation, RowError>>> {
        let mut mapping = self.mapping().ok()?;
        mapping.symbol = None;
        // A candle length not yet chosen should not hide whether the columns read.
        mapping.time_is_close &= self.resolution.is_some();
        let converter = Converter::new(&self.definition(0, "")?, &mapping).ok()?;
        let columns = Columns::new(self.columns.clone());
        Some(
            self.rows
                .iter()
                .take(most)
                .map(|cells| {
                    let record = Record::Row {
                        columns: &columns,
                        cells,
                    };
                    converter.observation(&record, 0)
                })
                .collect(),
        )
    }

    /// Whether what `source` has read so far no longer fits: the file, how it is read or what the
    /// series hold changed, so it has to be read from scratch.
    pub fn rereads(&self, source: &SourceDefinition, setup: &Setup) -> bool {
        let Some((next, series)) = self.build(&source.id) else {
            return false;
        };
        next.connector.reads_differently(&source.connector)
            || next.mapping != source.mapping
            || series.iter().any(|series| {
                setup.series.iter().any(|old| {
                    old.code == series.code
                        && (old.kind != series.kind
                            || old.resolution != series.resolution
                            || old.availability != series.availability
                            || old.fields != series.fields)
                })
            })
    }

    /// The source `id` and its series, once [`Self::problems`] is empty.
    pub fn build(&self, id: &str) -> Option<(SourceDefinition, Vec<SymbolDefinition>)> {
        if !self.problems().is_empty() {
            return None;
        }
        let mapping = self.mapping().ok()?;
        let series: Vec<SymbolDefinition> = (0..self.series.len())
            .map(|index| self.definition(index, id))
            .collect::<Option<_>>()?;
        let aliases: BTreeMap<String, SymbolCode> = self
            .series
            .iter()
            .zip(&series)
            .filter_map(|(draft, kept)| Some((draft.in_file.clone()?, kept.code.clone())))
            .collect();
        let name = match &self.connector {
            Connector::File { path, .. } => file_name(path),
            Connector::Rest { request, .. } => request.host(),
            Connector::Stream { stream, .. } => stream.host(),
            Connector::Database { database, .. } => match &database.engine {
                Engine::Sqlite { path } => file_name(path),
                Engine::Postgres { host, database, .. } => format!("{database} @ {host}"),
            },
            Connector::Push { .. } => String::new(),
        };
        let source = SourceDefinition {
            id: id.to_owned(),
            name,
            enabled: self.editing.as_ref().is_none_or(|(_, enabled)| *enabled),
            connector: self.connector.clone(),
            mapping,
            aliases,
        };
        Some((source, series))
    }
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

/// A code like `wanted` that is not in `used`, which it joins.
fn unused(used: &mut BTreeSet<SymbolCode>, wanted: &str) -> String {
    let base = code_from(wanted, "DATA");
    let mut code = base.clone();
    let mut next = 2;
    loop {
        match SymbolCode::parse(&code) {
            Ok(parsed) if used.insert(parsed.clone()) => return parsed.to_string(),
            _ => code = format!("{base:.28}_{next}"),
        }
        next += 1;
    }
}

/// `text` as a code: letters, digits and underscores.
fn code_from(text: &str, otherwise: &str) -> String {
    let mut code = String::new();
    for character in text.chars() {
        if code.len() == 32 {
            break;
        }
        if character.is_ascii_alphanumeric() {
            code.push(character.to_ascii_uppercase());
        } else if !code.is_empty() && !code.ends_with('_') {
            code.push('_');
        }
    }
    let code = code.trim_end_matches('_');
    if code.is_empty() {
        otherwise.to_owned()
    } else {
        code.to_owned()
    }
}

#[cfg(test)]
mod tests;
