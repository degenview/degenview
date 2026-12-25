//! Watchlist domain: a named, flat, ordered list of markets and section dividers.
//! Pure data and invariants — no persistence, no UI. `WatchlistStore` (Stage 6a)
//! wraps these and decides how they are saved.

pub mod chart_price;
pub mod daily_change;
pub mod layout;
pub mod quote;
pub mod text;

use crate::clock::now_ms;
use crate::i18n::{tr, tr_c};
use degenview_market_core::market::asset_name::company_name;
use degenview_market_core::market::{crypto_cap, well_known};
use degenview_market_core::{DataSource, InstrumentId};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Identity of one row (instrument or section), so drag, selection and removal
/// never depend on array offsets.
pub type EntryId = u64;

/// A fresh id: wall-clock nanoseconds, bumped when two are requested in the same tick.
pub fn new_id() -> EntryId {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos() as u64);
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(last + 1);
        match LAST.compare_exchange_weak(last, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(actual) => last = actual,
        }
    }
}

/// The most markets and sections one list holds. iCloud Sync refuses a larger record, so a
/// list that grew past it here would silently stop syncing.
pub const MAX_ENTRIES_PER_LIST: usize = 5_000;
/// The most characters in a list or section name (and in an imported title).
pub const MAX_NAME_CHARS: usize = 200;
/// The most lists. Nothing syncs or draws well past this; it stops runaway imports.
pub const MAX_LISTS: usize = 200;

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WatchlistError {
    #[error("\"{0}\" is already in this watchlist")]
    Duplicate(String),
    #[error("That watchlist item no longer exists")]
    NotFound,
    #[error("A name can't be empty")]
    EmptyName,
    #[error("A name can be at most {MAX_NAME_CHARS} characters")]
    NameTooLong,
    #[error("A name can't contain control characters")]
    InvalidName,
    /// Two sections have the same title, so a title does not say which is meant.
    #[error("More than one section is called \"{0}\": use its section_id")]
    AmbiguousSection(String),
    /// The list is at `MAX_ENTRIES_PER_LIST`.
    #[error("A watchlist holds at most {MAX_ENTRIES_PER_LIST} items")]
    ListFull,
    /// There are already `MAX_LISTS` lists.
    #[error("You can have at most {MAX_LISTS} watchlists")]
    TooManyLists,
    #[error("Your saved watchlists couldn't be read, so changes are turned off to protect them")]
    PersistenceUnavailable,
    /// The change was refused by the database; the lists are as they were.
    #[error("Your watchlists couldn't be saved")]
    SaveFailed,
}

/// A refusal as the sidebar shows it: a short title and the sentence under it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WatchlistNotice {
    pub title: &'static str,
    pub message: String,
}

impl WatchlistNotice {
    pub fn new(title: &'static str, message: impl Into<String>) -> Self {
        Self {
            title,
            message: message.into(),
        }
    }
}

impl WatchlistError {
    pub fn notice(&self) -> WatchlistNotice {
        let title = match self {
            Self::Duplicate(_) => tr!("Already in Watchlist"),
            Self::NotFound => tr!("Item Not Found"),
            Self::EmptyName | Self::NameTooLong | Self::InvalidName => tr!("Invalid Name"),
            Self::AmbiguousSection(_) => tr!("Ambiguous Section"),
            Self::ListFull => tr!("Watchlist Full"),
            Self::TooManyLists => tr!("Too Many Watchlists"),
            Self::PersistenceUnavailable => tr!("Changes Turned Off"),
            Self::SaveFailed => tr!("Couldn\u{2019}t Save"),
        };
        let message = match self {
            Self::Duplicate(name) => {
                tr!(
                    "\u{201c}{name}\u{201d} is already in this watchlist.",
                    name = name
                )
            }
            other => format!("{other}."),
        };
        WatchlistNotice::new(title, message)
    }
}

/// A column the sidebar can show next to the symbol, which is always present.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum WatchlistColumn {
    Last,
    Bid,
    Ask,
    Change,
    ChangePercent,
    Volume,
    /// The move of a stock's extended-hours price from its regular close.
    ExtendedHours,
    Exchange,
    Status,
}

impl WatchlistColumn {
    pub const ALL: [Self; 9] = [
        Self::Last,
        Self::Bid,
        Self::Ask,
        Self::Change,
        Self::ChangePercent,
        Self::Volume,
        Self::ExtendedHours,
        Self::Exchange,
        Self::Status,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Last => tr!("Last"),
            Self::Bid => tr_c!("watchlist column", "Bid"),
            Self::Ask => tr_c!("watchlist column", "Ask"),
            Self::Change => tr!("Chg"),
            Self::ChangePercent => tr!("Chg%"),
            Self::Volume => tr!("Vol"),
            Self::ExtendedHours => tr_c!("watchlist column, extended hours", "Ext"),
            Self::Exchange => tr!("Exchange"),
            Self::Status => tr!("Status"),
        }
    }

    /// Spoken name, since the header is abbreviated.
    pub fn accessibility_title(self) -> &'static str {
        match self {
            Self::Last => tr!("Last price"),
            Self::Bid => tr_c!("watchlist column", "Bid"),
            Self::Ask => tr_c!("watchlist column", "Ask"),
            Self::Change => tr_c!("price change, spoken in full", "Change"),
            Self::ChangePercent => tr!("Change percent"),
            Self::Volume => tr!("Volume"),
            Self::ExtendedHours => tr!("Extended hours"),
            Self::Exchange => tr!("Exchange"),
            Self::Status => tr!("Market status"),
        }
    }

    /// The sort a click on this column's heading selects, if it can sort.
    pub fn sort_key(self) -> Option<WatchlistSortKey> {
        match self {
            Self::Last => Some(WatchlistSortKey::Last),
            Self::Change => Some(WatchlistSortKey::Change),
            Self::ChangePercent => Some(WatchlistSortKey::ChangePercent),
            Self::Volume => Some(WatchlistSortKey::Volume),
            Self::ExtendedHours => Some(WatchlistSortKey::ExtendedHours),
            Self::Bid | Self::Ask | Self::Exchange | Self::Status => None,
        }
    }
}

/// Which value orders the instruments inside each section. `Manual` is the stored order.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum WatchlistSortKey {
    #[default]
    Manual,
    Symbol,
    Last,
    Change,
    ChangePercent,
    Volume,
    ExtendedHours,
}

impl WatchlistSortKey {
    pub const ALL: [Self; 7] = [
        Self::Manual,
        Self::Symbol,
        Self::Last,
        Self::Change,
        Self::ChangePercent,
        Self::Volume,
        Self::ExtendedHours,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Manual => tr!("Manual"),
            Self::Symbol => tr!("Symbol"),
            Self::Last => tr!("Last"),
            Self::Change => tr_c!("price change, column header", "Change"),
            Self::ChangePercent => tr!("Change %"),
            Self::Volume => tr!("Volume"),
            Self::ExtendedHours => tr!("Extended hours"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WatchlistSort {
    pub key: WatchlistSortKey,
    pub ascending: bool,
}

impl Default for WatchlistSort {
    fn default() -> Self {
        Self::MANUAL
    }
}

impl WatchlistSort {
    pub const MANUAL: Self = Self {
        key: WatchlistSortKey::Manual,
        ascending: true,
    };

    /// A click on a column heading: first click sorts (largest first for numbers,
    /// A to Z for symbols), the next flips, the next returns to Manual.
    pub fn after_clicking(self, key: WatchlistSortKey) -> Self {
        if self.key != key {
            return Self {
                key,
                ascending: key == WatchlistSortKey::Symbol,
            };
        }
        let first_ascending = key == WatchlistSortKey::Symbol;
        if self.ascending == first_ascending {
            Self {
                key,
                ascending: !first_ascending,
            }
        } else {
            Self::MANUAL
        }
    }
}

/// A colour mark on a market. Flags belong to the market, not to a list.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum WatchlistFlag {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl WatchlistFlag {
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Red => tr!("Red"),
            Self::Orange => tr!("Orange"),
            Self::Yellow => tr!("Yellow"),
            Self::Green => tr!("Green"),
            Self::Blue => tr!("Blue"),
            Self::Purple => tr!("Purple"),
        }
    }
}

/// What a watchlist row leads with for a market that has both a company or asset name and a ticker.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum WatchlistSymbolDisplay {
    /// Company or asset name ("Apple Inc."); default.
    #[default]
    CompanyName,
    /// Ticker symbol only ("AAPL").
    Ticker,
}

impl WatchlistSymbolDisplay {
    pub const ALL: [Self; 2] = [Self::CompanyName, Self::Ticker];

    pub fn title(self) -> &'static str {
        match self {
            Self::CompanyName => tr!("Company Name"),
            Self::Ticker => tr!("Ticker Symbol"),
        }
    }
}

/// How one watchlist looks. Sorting lives here but never rewrites the manual order.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "StoredDisplay", into = "StoredDisplay")]
pub struct WatchlistDisplaySettings {
    pub columns: Vec<WatchlistColumn>,
    pub sort: WatchlistSort,
    pub shows_description: bool,
    /// The last month of daily closes drawn small beside the values. On for lists saved before
    /// it existed too.
    pub shows_chart: bool,
    /// Whether rows lead with the company name (default) or only the ticker symbol.
    pub symbol_display: WatchlistSymbolDisplay,
    /// Whether the user has picked the columns, even if that choice matches the default. Keeps an
    /// untouched option list from re-showing Bid and Ask after the user hid them.
    pub columns_chosen: bool,
}

impl Default for WatchlistDisplaySettings {
    fn default() -> Self {
        Self {
            columns: vec![WatchlistColumn::Last, WatchlistColumn::ChangePercent],
            sort: WatchlistSort::MANUAL,
            shows_description: true,
            shows_chart: true,
            symbol_display: WatchlistSymbolDisplay::default(),
            columns_chosen: false,
        }
    }
}

impl WatchlistDisplaySettings {
    /// Shows or hides a column, keeping the canonical column order.
    pub fn set_column(&mut self, column: WatchlistColumn, visible: bool) {
        if self.columns.contains(&column) == visible {
            return;
        }
        self.columns_chosen = true;
        self.set_column_raw(column, visible);
    }

    /// Applies the stored column state without counting it as a user choice.
    fn set_column_raw(&mut self, column: WatchlistColumn, visible: bool) {
        self.columns = WatchlistColumn::ALL
            .into_iter()
            .filter(|candidate| {
                if *candidate == column {
                    visible
                } else {
                    self.columns.contains(candidate)
                }
            })
            .collect();
    }
}

/// [`WatchlistDisplaySettings`] as it is stored. A build refuses every watchlist when one holds
/// a column or sort key it does not know, so the extended-hours column and its sort are written
/// as fields of their own, which an older build skips.
#[derive(Deserialize, Serialize)]
#[serde(default)]
struct StoredDisplay {
    columns: Vec<WatchlistColumn>,
    sort: WatchlistSort,
    shows_description: bool,
    shows_chart: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    shows_bid: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    shows_ask: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    shows_extended_hours: bool,
    /// Ascending or not, while the list is sorted by extended hours; `sort` is then Manual.
    #[serde(skip_serializing_if = "Option::is_none")]
    extended_hours_ascending: Option<bool>,
}

impl Default for StoredDisplay {
    fn default() -> Self {
        WatchlistDisplaySettings::default().into()
    }
}

impl From<WatchlistDisplaySettings> for StoredDisplay {
    fn from(display: WatchlistDisplaySettings) -> Self {
        let mut columns = display.columns;
        let shows_bid = columns.contains(&WatchlistColumn::Bid);
        let shows_ask = columns.contains(&WatchlistColumn::Ask);
        let shows_extended_hours = columns.contains(&WatchlistColumn::ExtendedHours);
        columns.retain(|column| {
            !matches!(
                column,
                WatchlistColumn::Bid | WatchlistColumn::Ask | WatchlistColumn::ExtendedHours
            )
        });
        let by_extended = display.sort.key == WatchlistSortKey::ExtendedHours;
        Self {
            shows_bid,
            shows_ask,
            shows_extended_hours,
            columns,
            sort: if by_extended {
                WatchlistSort::MANUAL
            } else {
                display.sort
            },
            extended_hours_ascending: by_extended.then_some(display.sort.ascending),
            shows_description: display.shows_description,
            shows_chart: display.shows_chart,
        }
    }
}

impl From<StoredDisplay> for WatchlistDisplaySettings {
    fn from(stored: StoredDisplay) -> Self {
        // A sort another build chose since wins over the one kept beside it.
        let sort = match stored.extended_hours_ascending {
            Some(ascending) if stored.sort.key == WatchlistSortKey::Manual => WatchlistSort {
                key: WatchlistSortKey::ExtendedHours,
                ascending,
            },
            _ => stored.sort,
        };
        let mut display = Self {
            columns: stored.columns,
            sort,
            shows_description: stored.shows_description,
            shows_chart: stored.shows_chart,
            // Persisted separately in the `watchlist.symbolDisplay` setting so older builds never
            // strip it when re-saving a watchlist.
            symbol_display: WatchlistSymbolDisplay::default(),
            columns_chosen: false,
        };
        if stored.shows_bid {
            display.set_column_raw(WatchlistColumn::Bid, true);
        }
        if stored.shows_ask {
            display.set_column_raw(WatchlistColumn::Ask, true);
        }
        if stored.shows_extended_hours {
            display.set_column_raw(WatchlistColumn::ExtendedHours, true);
        }
        display
    }
}

/// A labelled divider. The instruments after it, up to the next section, belong to it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WatchlistSection {
    pub id: EntryId,
    pub title: String,
    #[serde(default)]
    pub is_collapsed: bool,
}

impl WatchlistSection {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: new_id(),
            title: title.into(),
            is_collapsed: false,
        }
    }
}

/// What a stock's row is called: the company without the security its listing appends
/// ("Apple Inc. Common Stock" is "Apple Inc."). A listing that is only the ticker takes the name
/// of a well-known company, else stays the ticker.
fn stock_name(source: DataSource, listed: &str, ticker: &str) -> String {
    // An index, a future or a currency pair is no company: it has one name, whatever the caller
    // read it from.
    if let Some(index) = source.index(ticker) {
        return index.name.to_owned();
    }
    if let Some(contract) = source.contract(ticker) {
        return contract.name.to_owned();
    }
    let listed = listed.trim();
    if listed.is_empty() || listed.eq_ignore_ascii_case(ticker) {
        return well_known::company(ticker).map_or_else(|| listed.to_owned(), str::to_owned);
    }
    company_name(listed)
}

/// One market in a watchlist. Carries only what is needed to find the market again
/// and to label it before a quote arrives; prices are transient and never stored.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WatchlistInstrument {
    pub id: EntryId,
    pub instrument: InstrumentId,
    /// Title shown first: "Bitcoin", "BTC/USDT", a prediction-market question.
    pub name: String,
    /// Short secondary label: "BTC", the symbol.
    pub label: String,
    /// Set for prediction markets, whose symbol is an opaque token id.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Provider artwork captured with the market metadata (prediction events in particular).
    #[serde(default)]
    pub image_url: Option<String>,
    /// Set for a portfolio card kept as a favorite; `instrument` is then its placeholder
    /// identity (`PortfolioCard::instrument_id`) and nothing is quoted.
    #[serde(default)]
    pub card: Option<crate::model::portfolio::card::PortfolioCard>,
    /// The company a stock saved by its ticker alone is shown as, once the provider's list says.
    /// Only what this run learned: never saved and never synced, so it cannot count as an edit of
    /// the row (an edit beats another Mac's removal of it). `shown_name` reads it.
    #[serde(skip)]
    pub resolved_name: Option<String>,
}

impl WatchlistInstrument {
    /// A row for a portfolio card: the card's name, and the portfolio it covers beneath.
    pub fn for_card(card: crate::model::portfolio::card::PortfolioCard, scope_name: &str) -> Self {
        Self {
            card: Some(card),
            ..Self::new(card.instrument_id(), card.kind.title(), scope_name)
        }
    }

    pub fn new(
        instrument: InstrumentId,
        name: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        Self {
            id: new_id(),
            instrument,
            name: name.into(),
            label: label.into(),
            display_name: None,
            image_url: None,
            card: None,
            resolved_name: None,
        }
    }

    /// A row for a search hit or a chart's market. `symbol` is what the hit displays
    /// ("BTCUSDT", "AAPL — Apple Inc.", a market's question); `full_symbol` is the
    /// provider's own id and becomes the identity.
    pub fn from_market(source: DataSource, symbol: &str, full_symbol: &str) -> Self {
        let (name, label, display_name) = if source.is_prediction_market() {
            // The provider id is an opaque token, not a useful row label. Keep it solely as the
            // instrument identity and let the subtitle identify the provider.
            (symbol.to_owned(), String::new(), Some(symbol.to_owned()))
        } else {
            match source {
                source if source.is_named_by_listing(full_symbol) => {
                    let name = match symbol.split_once(" — ") {
                        Some((_, company)) => company.to_owned(),
                        None => symbol.to_owned(),
                    };
                    (
                        stock_name(source, &name, full_symbol),
                        full_symbol.to_uppercase(),
                        None,
                    )
                }
                // Named by its table, whichever way it came: the search's label carries the title.
                DataSource::CryptoCap => match crypto_cap::find(full_symbol) {
                    Some(cap) => (cap.name.to_owned(), cap.symbol.to_owned(), None),
                    None => (symbol.to_owned(), symbol.to_uppercase(), None),
                },
                DataSource::Deriv => {
                    let name = source
                        .synthetic(full_symbol)
                        .map_or_else(|| full_symbol.to_owned(), |index| index.name.to_owned());
                    (name, full_symbol.to_owned(), None)
                }
                DataSource::CoinGecko => {
                    let name = full_symbol
                        .split('-')
                        .filter(|word| !word.is_empty())
                        .map(|word| {
                            let mut chars = word.chars();
                            chars.next().map_or_else(String::new, |first| {
                                first
                                    .to_uppercase()
                                    .chain(chars.flat_map(char::to_lowercase))
                                    .collect()
                            })
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    (name, symbol.to_uppercase(), None)
                }
                DataSource::Hyperliquid => match symbol.split_once(" — ") {
                    Some((ticker, alias)) => (alias.to_owned(), ticker.to_owned(), None),
                    None => (symbol.to_owned(), symbol.to_owned(), None),
                },
                _ => (symbol.to_owned(), symbol.to_uppercase(), None),
            }
        };
        Self {
            display_name,
            ..Self::new(InstrumentId::new(source, full_symbol), name, label)
        }
    }

    /// The name to show: the row's own, or the company this run resolved for a stock saved by
    /// its ticker alone.
    pub fn shown_name(&self) -> &str {
        self.resolved_name
            .as_deref()
            .filter(|_| self.is_named_by_ticker())
            .unwrap_or(&self.name)
    }

    /// A stock whose name is only its ticker: it was saved before anything said the company.
    pub fn is_named_by_ticker(&self) -> bool {
        self.card.is_none()
            && self
                .instrument
                .source
                .is_named_by_listing(&self.instrument.symbol)
            && self
                .name
                .trim()
                .eq_ignore_ascii_case(&self.instrument.symbol)
    }

    /// A copy under a new identity, for duplicated lists.
    pub fn copy(&self) -> Self {
        Self {
            id: new_id(),
            ..self.clone()
        }
    }
}

/// One row of a watchlist's flat, ordered list.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum WatchlistEntry {
    Instrument(WatchlistInstrument),
    Section(WatchlistSection),
}

impl WatchlistEntry {
    pub fn id(&self) -> EntryId {
        match self {
            Self::Instrument(item) => item.id,
            Self::Section(section) => section.id,
        }
    }

    pub fn instrument(&self) -> Option<&WatchlistInstrument> {
        match self {
            Self::Instrument(item) => Some(item),
            Self::Section(_) => None,
        }
    }

    pub fn section(&self) -> Option<&WatchlistSection> {
        match self {
            Self::Section(section) => Some(section),
            Self::Instrument(_) => None,
        }
    }
}

/// A named, ordered list of markets and section dividers.
///
/// `entries` is one flat vector. A section owns the instruments after it until the
/// next section, so reordering anything is a single move and deleting a section only
/// removes its header: its instruments fall into the section above, or the root.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Watchlist {
    pub id: EntryId,
    pub name: String,
    #[serde(default)]
    pub entries: Vec<WatchlistEntry>,
    #[serde(default)]
    pub display: WatchlistDisplaySettings,
    /// The list the chart-card star adds to. Exactly one list has this; it can be
    /// renamed but not deleted.
    #[serde(default)]
    pub is_favorites: bool,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
}

type Result<T> = std::result::Result<T, WatchlistError>;

impl Watchlist {
    pub fn new(name: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            id: new_id(),
            name: name.into(),
            entries: Vec::new(),
            display: WatchlistDisplaySettings::default(),
            is_favorites: false,
            created_at_ms: now,
            updated_at_ms: now,
        }
    }

    // MARK: Reading

    pub fn instruments(&self) -> impl Iterator<Item = &WatchlistInstrument> {
        self.entries.iter().filter_map(WatchlistEntry::instrument)
    }

    /// Shows the stocks saved under their ticker alone (from a chart's star, a typed or imported
    /// list, an assistant) as the company `company` knows for it, without changing the rows: see
    /// `WatchlistInstrument::resolved_name`. A name someone or a search gave is left as it is.
    /// Returns whether a row's shown name changed.
    pub fn resolve_companies(&mut self, company: &dyn Fn(&InstrumentId) -> Option<String>) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            let WatchlistEntry::Instrument(item) = entry else {
                continue;
            };
            if !item.is_named_by_ticker() {
                continue;
            }
            let name = company(&item.instrument);
            if name.is_some() && item.resolved_name != name {
                item.resolved_name = name;
                changed = true;
            }
        }
        changed
    }

    pub fn sections(&self) -> impl Iterator<Item = &WatchlistSection> {
        self.entries.iter().filter_map(WatchlistEntry::section)
    }

    pub fn contains(&self, instrument: &InstrumentId) -> bool {
        self.entry_for(instrument).is_some()
    }

    pub fn entry_for(&self, instrument: &InstrumentId) -> Option<&WatchlistInstrument> {
        let key = instrument.key();
        self.instruments().find(|item| item.instrument.key() == key)
    }

    pub fn index_of(&self, entry_id: EntryId) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id() == entry_id)
    }

    /// The section an entry sits under, or `None` at the root.
    pub fn owning_section(&self, entry_id: EntryId) -> Option<&WatchlistSection> {
        let index = self.index_of(entry_id)?;
        self.entries[..index]
            .iter()
            .rev()
            .find_map(WatchlistEntry::section)
    }

    /// Appends a row without the duplicate check, as old stored data can hold one.
    #[cfg(test)]
    pub fn push_unchecked(&mut self, item: WatchlistInstrument) {
        self.entries.push(WatchlistEntry::Instrument(item));
    }

    /// Puts the rows right where it can without losing one: a repeated market goes (the first
    /// stays) and a repeated row id gets a fresh one. Returns whether anything changed.
    pub fn repair(&mut self) -> bool {
        let mut changed = self.collapse_duplicate_markets();
        changed |= self.rename_stocks();
        changed |= self.reveal_option_quotes();
        let mut ids = std::collections::HashSet::new();
        for entry in &mut self.entries {
            if !ids.insert(entry.id()) {
                let fresh = new_id();
                match entry {
                    WatchlistEntry::Instrument(item) => item.id = fresh,
                    WatchlistEntry::Section(section) => section.id = fresh,
                }
                ids.insert(fresh);
                changed = true;
            }
        }
        changed
    }

    /// Gives a stock row the name `stock_name` would give it today: rows saved with the listing's
    /// "Common Stock", or with the bare ticker of a well-known company. Returns whether any changed.
    fn rename_stocks(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            let WatchlistEntry::Instrument(item) = entry else {
                continue;
            };
            if item.instrument.source != DataSource::Alpaca || item.card.is_some() {
                continue;
            }
            let name = stock_name(item.instrument.source, &item.name, &item.instrument.symbol);
            if name != item.name {
                item.name = name;
                changed = true;
            }
        }
        changed
    }

    /// Drops a market's second and later rows (the same `InstrumentId::key`, which now counts
    /// `BTC` and `BTCUSDT` as one market). The first row stays, with its place and name.
    /// Returns whether any row went.
    fn collapse_duplicate_markets(&mut self) -> bool {
        let mut seen = std::collections::HashSet::new();
        let before = self.entries.len();
        self.entries.retain(|entry| match entry {
            WatchlistEntry::Instrument(item) => seen.insert(item.instrument.key()),
            WatchlistEntry::Section(_) => true,
        });
        self.entries.len() != before
    }

    fn is_section(&self, index: usize) -> bool {
        self.entries[index].section().is_some()
    }

    fn is_instrument(&self, index: usize) -> bool {
        self.entries[index].instrument().is_some()
    }

    // MARK: Instruments

    /// Adds at the end of a section's block, or at the end of the list when
    /// `section_id` is `None`.
    pub fn add(
        &mut self,
        instrument: WatchlistInstrument,
        section_id: Option<EntryId>,
    ) -> Result<()> {
        if self.contains(&instrument.instrument)
            || self.entries.iter().any(|entry| entry.id() == instrument.id)
        {
            return Err(WatchlistError::Duplicate(instrument.name));
        }
        self.add_checked(instrument, section_id)
    }

    /// `add` for a caller that has already ruled out a repeated market (an import keeps a set
    /// of the keys it has seen, which beats comparing every row of a long list per line).
    pub(crate) fn add_checked(
        &mut self,
        instrument: WatchlistInstrument,
        section_id: Option<EntryId>,
    ) -> Result<()> {
        if self.entries.len() >= MAX_ENTRIES_PER_LIST {
            return Err(WatchlistError::ListFull);
        }
        let index = match section_id {
            Some(section_id) => {
                let section_index = self
                    .index_of(section_id)
                    .filter(|index| self.is_section(*index))
                    .ok_or(WatchlistError::NotFound)?;
                self.block_end(section_index)
            }
            None => self.entries.len(),
        };
        let option = instrument
            .instrument
            .source
            .option(&instrument.instrument.symbol)
            .is_some();
        self.entries
            .insert(index, WatchlistEntry::Instrument(instrument));
        if option {
            self.reveal_option_quotes();
        }
        Ok(())
    }

    /// A list holding option contracts without columns of its own shows the bid and ask beside
    /// the last price: the last trade of an option is often stale, while its quotes are what it
    /// can be bought and sold at. A display the user has already changed keeps its columns.
    fn reveal_option_quotes(&mut self) -> bool {
        let has_options = self
            .entries
            .iter()
            .filter_map(WatchlistEntry::instrument)
            .any(|item| {
                item.instrument
                    .source
                    .option(&item.instrument.symbol)
                    .is_some()
            });
        let default = WatchlistDisplaySettings::default();
        if !has_options || self.display.columns_chosen || self.display.columns != default.columns {
            return false;
        }
        self.display.set_column_raw(WatchlistColumn::Bid, true);
        self.display.set_column_raw(WatchlistColumn::Ask, true);
        true
    }

    pub fn remove_instrument(&mut self, instrument: &InstrumentId) -> bool {
        let key = instrument.key();
        let Some(index) = self.entries.iter().position(|entry| {
            entry
                .instrument()
                .is_some_and(|item| item.instrument.key() == key)
        }) else {
            return false;
        };
        self.entries.remove(index);
        true
    }

    pub fn remove_entry(&mut self, entry_id: EntryId) -> Result<()> {
        let index = self
            .index_of(entry_id)
            .filter(|index| self.is_instrument(*index))
            .ok_or(WatchlistError::NotFound)?;
        self.entries.remove(index);
        Ok(())
    }

    // MARK: Ordering

    /// Moves an instrument or a whole section (header plus its block) to sit before
    /// `target_id`, or to the end when `None`. Dropping onto itself, or a section into
    /// its own block, changes nothing.
    pub fn move_entry(&mut self, entry_id: EntryId, before: Option<EntryId>) -> Result<()> {
        let from = self.index_of(entry_id).ok_or(WatchlistError::NotFound)?;
        let target = match before {
            Some(target_id) => Some(self.index_of(target_id).ok_or(WatchlistError::NotFound)?),
            None => None,
        };
        if before == Some(entry_id) {
            return Ok(());
        }

        if self.is_section(from) {
            let range = from..self.block_end(from);
            let mut destination =
                target.map_or(self.entries.len(), |index| self.block_start(index));
            if range.contains(&destination) || destination == range.end {
                return Ok(());
            }
            let block: Vec<WatchlistEntry> = self.entries.drain(range.clone()).collect();
            if destination > range.start {
                destination -= block.len();
            }
            self.entries.splice(destination..destination, block);
        } else {
            let entry = self.entries.remove(from);
            // The target's index may have shifted after the removal.
            let destination = match before {
                Some(target_id) => self.index_of(target_id).unwrap_or(self.entries.len()),
                None => self.entries.len(),
            };
            self.entries.insert(destination, entry);
        }
        Ok(())
    }

    /// Moves several entries together to sit before `before` (or at the end), keeping
    /// their relative order. Nothing moves if any id is unknown.
    pub fn move_entries(&mut self, ids: &[EntryId], before: Option<EntryId>) -> Result<()> {
        if ids.iter().any(|id| self.index_of(*id).is_none()) {
            return Err(WatchlistError::NotFound);
        }
        if before.is_some_and(|target| ids.contains(&target)) {
            return Ok(());
        }
        for id in ids {
            self.move_entry(*id, before)?;
        }
        Ok(())
    }

    /// Moves several instruments to the end of a section's block (or the root block),
    /// in the order given. Nothing moves if any id is not an instrument here, or the
    /// section does not exist.
    pub fn move_instruments(&mut self, ids: &[EntryId], section_id: Option<EntryId>) -> Result<()> {
        let all_instruments = ids.iter().all(|id| {
            self.index_of(*id)
                .is_some_and(|index| self.is_instrument(index))
        });
        if !all_instruments {
            return Err(WatchlistError::NotFound);
        }
        if let Some(section_id) = section_id
            && !self
                .index_of(section_id)
                .is_some_and(|index| self.is_section(index))
        {
            return Err(WatchlistError::NotFound);
        }
        for id in ids {
            self.move_instrument(*id, section_id)?;
        }
        Ok(())
    }

    /// Moves an instrument to the end of a section's block, or to the end of the root block.
    pub fn move_instrument(
        &mut self,
        entry_id: EntryId,
        section_id: Option<EntryId>,
    ) -> Result<()> {
        let from = self
            .index_of(entry_id)
            .filter(|index| self.is_instrument(*index))
            .ok_or(WatchlistError::NotFound)?;
        if let Some(section_id) = section_id
            && !self
                .index_of(section_id)
                .is_some_and(|index| self.is_section(index))
        {
            return Err(WatchlistError::NotFound);
        }
        let entry = self.entries.remove(from);
        let destination = match section_id {
            Some(section_id) => {
                let section_index = self.index_of(section_id).ok_or(WatchlistError::NotFound)?;
                self.block_end(section_index)
            }
            None => self
                .entries
                .iter()
                .position(|entry| entry.section().is_some())
                .unwrap_or(self.entries.len()),
        };
        self.entries.insert(destination, entry);
        Ok(())
    }

    // MARK: Sections

    pub fn add_section(
        &mut self,
        title: &str,
        before: Option<EntryId>,
    ) -> Result<WatchlistSection> {
        let section = WatchlistSection::new(Self::validated(title)?);
        if self.entries.len() >= MAX_ENTRIES_PER_LIST {
            return Err(WatchlistError::ListFull);
        }
        let destination = before
            .and_then(|id| self.index_of(id))
            .unwrap_or(self.entries.len());
        self.entries
            .insert(destination, WatchlistEntry::Section(section.clone()));
        Ok(section)
    }

    fn section_mut(&mut self, id: EntryId) -> Result<&mut WatchlistSection> {
        self.entries
            .iter_mut()
            .find_map(|entry| match entry {
                WatchlistEntry::Section(section) if section.id == id => Some(section),
                _ => None,
            })
            .ok_or(WatchlistError::NotFound)
    }

    /// The section a caller means by `reference`: its id, or failing that its title (case
    /// ignored). A title two sections share is refused rather than guessed.
    pub fn resolve_section(&self, reference: &str) -> Result<EntryId> {
        let reference = reference.trim();
        if let Ok(id) = reference.parse::<EntryId>()
            && self.sections().any(|section| section.id == id)
        {
            return Ok(id);
        }
        let mut found = self
            .sections()
            .filter(|section| section.title.to_lowercase() == reference.to_lowercase());
        match (found.next(), found.next()) {
            (Some(section), None) => Ok(section.id),
            (Some(_), Some(_)) => Err(WatchlistError::AmbiguousSection(reference.to_owned())),
            (None, _) => Err(WatchlistError::NotFound),
        }
    }

    pub fn rename_section(&mut self, id: EntryId, title: &str) -> Result<()> {
        let clean = Self::validated(title)?;
        self.section_mut(id)?.title = clean;
        Ok(())
    }

    pub fn set_section_collapsed(&mut self, id: EntryId, collapsed: bool) -> Result<()> {
        self.section_mut(id)?.is_collapsed = collapsed;
        Ok(())
    }

    /// Removes the header only; its instruments join the section above, or the root.
    pub fn delete_section(&mut self, id: EntryId) -> Result<()> {
        let index = self
            .index_of(id)
            .filter(|index| self.is_section(*index))
            .ok_or(WatchlistError::NotFound)?;
        self.entries.remove(index);
        Ok(())
    }

    // MARK: Whole list

    /// A copy under new identities throughout, so it never shares a row id with the original.
    pub fn duplicated(&self, name: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            id: new_id(),
            name: name.into(),
            entries: self
                .entries
                .iter()
                .map(|entry| match entry {
                    WatchlistEntry::Instrument(item) => WatchlistEntry::Instrument(item.copy()),
                    WatchlistEntry::Section(section) => WatchlistEntry::Section(WatchlistSection {
                        id: new_id(),
                        ..section.clone()
                    }),
                })
                .collect(),
            display: self.display.clone(),
            is_favorites: false,
            created_at_ms: now,
            updated_at_ms: now,
        }
    }

    /// Reasons this list breaks an invariant. Empty for a healthy list.
    #[cfg(test)]
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let mut ids = std::collections::HashSet::new();
        let mut markets = std::collections::HashSet::new();
        for entry in &self.entries {
            if !ids.insert(entry.id()) {
                problems.push(format!("duplicate entry id {}", entry.id()));
            }
            if let Some(item) = entry.instrument()
                && !markets.insert(item.instrument.key())
            {
                problems.push(format!("duplicate market {}", item.instrument.key()));
            }
        }
        problems
    }

    /// A list or section name as it is stored: runs of whitespace (a pasted newline, a tab)
    /// become one space, and an empty, over-long or control-character name is refused.
    pub fn validated(name: &str) -> Result<String> {
        let clean = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() {
            Err(WatchlistError::EmptyName)
        } else if clean.chars().any(char::is_control) {
            Err(WatchlistError::InvalidName)
        } else if clean.chars().count() > MAX_NAME_CHARS {
            Err(WatchlistError::NameTooLong)
        } else {
            Ok(clean)
        }
    }

    /// Imported or pasted text made fit for a name: control characters dropped, whitespace
    /// collapsed, cut at `MAX_NAME_CHARS`. Empty if nothing is left.
    pub fn sanitized_name(text: &str) -> String {
        let kept: String = text
            .chars()
            .filter(|c| !c.is_control() || c.is_whitespace())
            .collect();
        kept.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_NAME_CHARS)
            .collect()
    }

    /// Records that the list's content was edited (rows or names, not how it is shown).
    pub fn touch(&mut self) {
        self.updated_at_ms = now_ms().max(self.updated_at_ms);
    }

    // MARK: Block geometry

    /// Index just past the last instrument that belongs to the section at `section_index`.
    fn block_end(&self, section_index: usize) -> usize {
        let mut index = section_index + 1;
        while index < self.entries.len() && !self.is_section(index) {
            index += 1;
        }
        index
    }

    /// Where a section dropped "before" this entry should land: the header of the block
    /// the entry sits in, so a block is never split.
    fn block_start(&self, index: usize) -> usize {
        let mut cursor = index;
        while cursor > 0 && !self.is_section(cursor) {
            cursor -= 1;
        }
        if self.is_section(cursor) { cursor } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refusal_reads_as_a_titled_sentence() {
        let notice = WatchlistError::Duplicate("BTC".to_owned()).notice();
        assert_eq!(notice.title, "Already in Watchlist");
        assert_eq!(
            notice.message,
            "\u{201c}BTC\u{201d} is already in this watchlist."
        );
        let full = WatchlistError::ListFull.notice();
        assert_eq!(full.title, "Watchlist Full");
        assert!(full.message.ends_with("items."), "{}", full.message);
    }

    use super::*;
    use degenview_market_core::DataSource;

    fn item(symbol: &str) -> WatchlistInstrument {
        WatchlistInstrument::new(
            InstrumentId::new(DataSource::Binance, symbol),
            symbol,
            symbol.trim_end_matches("USDT"),
        )
    }

    #[test]
    fn a_stock_saved_by_its_ticker_is_shown_as_its_company_without_the_row_changing() {
        let stock = |symbol: &str, name: &str| {
            WatchlistInstrument::new(InstrumentId::new(DataSource::Alpaca, symbol), name, symbol)
        };
        let mut list = Watchlist::new("Stocks");
        for row in [
            stock("ANT", "ANT"),
            stock("AAPL", "My Apple"),
            stock("MSFT", "msft"),
            stock("NOPE", "NOPE"),
        ] {
            list.add(row, None).unwrap();
        }
        // A coin that happens to share a ticker with a company is not a stock.
        list.add(item("ANTUSDT"), None).unwrap();
        let company = |instrument: &InstrumentId| match instrument.symbol.as_str() {
            "ANT" => Some("Anthropic, PBC Class A".to_owned()),
            "AAPL" => Some("Apple Inc.".to_owned()),
            "MSFT" => Some("Microsoft Corporation".to_owned()),
            _ => None,
        };
        let saved = serde_json::to_string(&list).unwrap();
        assert!(list.resolve_companies(&company));
        // What is saved and synced is what it was: the company is not an edit of the row.
        assert_eq!(serde_json::to_string(&list).unwrap(), saved);
        let names: Vec<_> = list
            .instruments()
            .map(WatchlistInstrument::shown_name)
            .collect();
        assert_eq!(
            names,
            [
                "Anthropic, PBC Class A",
                "My Apple",
                "Microsoft Corporation",
                "NOPE",
                "ANTUSDT"
            ]
        );
        assert!(
            !list.resolve_companies(&company),
            "a second pass changes nothing"
        );
        // A row renamed afterwards shows its own name, not the company found for the old one.
        let ant = list.instruments().next().unwrap().id;
        let renamed = list
            .entries
            .iter_mut()
            .find_map(|entry| match entry {
                WatchlistEntry::Instrument(row) if row.id == ant => Some(row),
                _ => None,
            })
            .unwrap();
        renamed.name = "Claude Corp".to_owned();
        assert_eq!(renamed.shown_name(), "Claude Corp");
    }

    #[test]
    fn a_portfolio_card_is_a_favorite_by_its_kind_and_portfolio_not_its_range() {
        use crate::model::portfolio::card::{CardKind, PortfolioCard};
        use crate::model::portfolio::statistics::PortfolioHistoryRange;
        let mut list = Watchlist::new("Favorites");
        let mut card = PortfolioCard::new(CardKind::TopPerformers, Some(4));
        list.add(WatchlistInstrument::for_card(card, "Swing"), None)
            .unwrap();
        assert!(list.contains(&card.instrument_id()));

        // Another range of the same card is the same favorite; another portfolio is not.
        card.range = PortfolioHistoryRange::OneYear;
        assert!(list.contains(&card.instrument_id()));
        assert!(
            list.add(WatchlistInstrument::for_card(card, "Swing"), None)
                .is_err()
        );
        let other = PortfolioCard::new(CardKind::TopPerformers, None);
        assert!(!list.contains(&other.instrument_id()));

        let row = list.instruments().next().unwrap();
        assert_eq!(row.name, "Top Performers");
        assert_eq!(row.label, "Swing");
        let stored = serde_json::to_string(&list).unwrap();
        let decoded: Watchlist = serde_json::from_str(&stored).unwrap();
        assert_eq!(decoded, list);
    }

    #[test]
    fn a_market_row_saved_before_cards_decodes_without_one() {
        let mut row = serde_json::to_value(item("BTCUSDT")).unwrap();
        row.as_object_mut().unwrap().remove("card");
        let decoded: WatchlistInstrument = serde_json::from_value(row).unwrap();
        assert_eq!(decoded.card, None);
    }

    /// Titles/labels in stored order; sections in brackets.
    fn shape(list: &Watchlist) -> Vec<String> {
        list.entries
            .iter()
            .map(|entry| match entry {
                WatchlistEntry::Section(section) => format!("[{}]", section.title),
                WatchlistEntry::Instrument(item) => item.label.clone(),
            })
            .collect()
    }

    fn sample() -> (Watchlist, Vec<EntryId>) {
        // BTC ETH [Majors] SOL XRP [Watching] DOGE
        let mut list = Watchlist::new("Crypto");
        let mut ids = Vec::new();
        for symbol in ["BTCUSDT", "ETHUSDT"] {
            let entry = item(symbol);
            ids.push(entry.id);
            list.add(entry, None).unwrap();
        }
        ids.push(list.add_section("Majors", None).unwrap().id);
        for symbol in ["SOLUSDT", "XRPUSDT"] {
            let entry = item(symbol);
            ids.push(entry.id);
            list.add(entry, None).unwrap();
        }
        ids.push(list.add_section("Watching", None).unwrap().id);
        let doge = item("DOGEUSDT");
        ids.push(doge.id);
        list.add(doge, None).unwrap();
        (list, ids)
    }

    #[test]
    fn ids_are_unique_and_increasing() {
        let ids: Vec<EntryId> = (0..1_000).map(|_| new_id()).collect();
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn add_rejects_duplicates_case_insensitively() {
        let mut list = Watchlist::new("A");
        list.add(item("BTCUSDT"), None).unwrap();
        let again = WatchlistInstrument::new(
            InstrumentId::new(DataSource::Binance, "btcusdt"),
            "BTC",
            "BTC",
        );
        assert!(matches!(
            list.add(again, None),
            Err(WatchlistError::Duplicate(_))
        ));
        // The same symbol on another provider is a different market.
        let coinbase = WatchlistInstrument::new(
            InstrumentId::new(DataSource::Coinbase, "BTC-USD"),
            "BTC/USD",
            "BTC",
        );
        assert!(list.add(coinbase, None).is_ok());
    }

    #[test]
    fn add_to_section_lands_at_the_end_of_its_block() {
        let (mut list, ids) = sample();
        list.add(item("ADAUSDT"), Some(ids[2])).unwrap();
        assert_eq!(
            shape(&list),
            [
                "BTC",
                "ETH",
                "[Majors]",
                "SOL",
                "XRP",
                "ADA",
                "[Watching]",
                "DOGE"
            ]
        );
        assert_eq!(
            list.add(item("LTCUSDT"), Some(ids[0])),
            Err(WatchlistError::NotFound)
        );
    }

    #[test]
    fn spellings_of_one_market_are_one_row() {
        let mut list = Watchlist::new("L");
        list.add(item("BTCUSDT"), None).unwrap();
        assert!(matches!(
            list.add(item("btc"), None),
            Err(WatchlistError::Duplicate(_))
        ));
        assert!(list.contains(&InstrumentId::new(DataSource::Binance, "BTC/USDT")));
        assert!(list.remove_instrument(&InstrumentId::new(DataSource::Binance, "BTC")));
        assert_eq!(list.instruments().count(), 0);
    }

    #[test]
    fn collapsing_keeps_the_first_row_of_a_market_and_every_section() {
        let mut list = Watchlist::new("L");
        // Rows saved before aliases shared a key can sit side by side.
        list.entries.push(WatchlistEntry::Instrument(item("BTC")));
        list.add_section("Alts", None).unwrap();
        list.entries
            .push(WatchlistEntry::Instrument(item("BTCUSDT")));
        list.entries
            .push(WatchlistEntry::Instrument(item("ETHUSDT")));
        assert!(list.repair());
        let labels: Vec<String> = list.instruments().map(|item| item.label.clone()).collect();
        assert_eq!(labels, ["BTC", "ETH"]);
        assert_eq!(list.sections().count(), 1);
        assert!(!list.repair(), "nothing left to drop");
    }

    #[test]
    fn repair_renames_stocks_saved_with_their_security_kind_or_only_a_ticker() {
        let stock = |ticker: &str, name: &str| {
            WatchlistInstrument::new(InstrumentId::new(DataSource::Alpaca, ticker), name, ticker)
        };
        let mut list = Watchlist::new("L");
        list.entries.push(WatchlistEntry::Instrument(stock(
            "NVDA",
            "NVIDIA Corporation Common Stock",
        )));
        list.entries
            .push(WatchlistEntry::Instrument(stock("MSFT", "MSFT")));
        list.entries
            .push(WatchlistEntry::Instrument(stock("ZZZZ", "ZZZZ")));
        list.entries
            .push(WatchlistEntry::Instrument(item("BTCUSDT")));
        assert!(list.repair());
        let names: Vec<&str> = list.instruments().map(|item| item.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "NVIDIA Corporation",
                "Microsoft Corporation",
                "ZZZZ",
                "BTCUSDT"
            ]
        );
        assert!(!list.repair(), "a second pass changes nothing");
    }

    #[test]
    fn names_are_cleaned_then_checked() {
        assert_eq!(Watchlist::validated("  a \n b\t"), Ok("a b".to_owned()));
        assert_eq!(Watchlist::validated(" \n "), Err(WatchlistError::EmptyName));
        assert_eq!(
            Watchlist::validated("a\u{1b}b"),
            Err(WatchlistError::InvalidName)
        );
        let at_limit = "é".repeat(MAX_NAME_CHARS);
        assert!(Watchlist::validated(&at_limit).is_ok());
        assert_eq!(
            Watchlist::validated(&format!("{at_limit}é")),
            Err(WatchlistError::NameTooLong)
        );
        assert_eq!(Watchlist::sanitized_name("a\u{7} b\n c"), "a b c");
        assert_eq!(
            Watchlist::sanitized_name(&"x".repeat(MAX_NAME_CHARS + 9))
                .chars()
                .count(),
            MAX_NAME_CHARS
        );
    }

    #[test]
    fn a_list_stops_at_its_entry_limit() {
        let mut list = Watchlist::new("Big");
        for index in 0..MAX_ENTRIES_PER_LIST {
            list.push_unchecked(item(&format!("S{index:04}USDT")));
        }
        assert_eq!(
            list.add(item("LASTUSDT"), None),
            Err(WatchlistError::ListFull)
        );
        assert_eq!(
            list.add_section("More", None),
            Err(WatchlistError::ListFull)
        );
        list.remove_instrument(&InstrumentId::new(DataSource::Binance, "S0000USDT"));
        assert!(list.add(item("LASTUSDT"), None).is_ok());
    }

    #[test]
    fn a_repeated_row_id_gets_a_fresh_one_and_no_row_is_lost() {
        let mut list = Watchlist::new("L");
        let (a, mut b) = (item("BTCUSDT"), item("ETHUSDT"));
        b.id = a.id;
        let section = WatchlistSection::new("S".to_owned());
        list.push_unchecked(a);
        list.push_unchecked(b);
        list.entries.push(WatchlistEntry::Section(WatchlistSection {
            id: section.id,
            ..section.clone()
        }));
        list.entries.push(WatchlistEntry::Section(section));
        assert_eq!(list.validate().len(), 2);
        assert!(list.repair());
        assert!(list.validate().is_empty());
        assert_eq!(list.entries.len(), 4);
        assert!(!list.repair());
    }

    #[test]
    fn owning_section_of_an_entry() {
        let (list, ids) = sample();
        assert!(list.owning_section(ids[0]).is_none());
        assert_eq!(list.owning_section(ids[3]).unwrap().title, "Majors");
    }

    #[test]
    fn deleting_a_section_keeps_its_instruments() {
        let (mut list, ids) = sample();
        list.delete_section(ids[2]).unwrap();
        assert_eq!(
            shape(&list),
            ["BTC", "ETH", "SOL", "XRP", "[Watching]", "DOGE"]
        );
        assert_eq!(list.delete_section(ids[0]), Err(WatchlistError::NotFound));
    }

    #[test]
    fn move_instrument_before_target_and_to_end() {
        let (mut list, ids) = sample();
        list.move_entry(ids[0], Some(ids[4])).unwrap(); // BTC before XRP
        assert_eq!(
            shape(&list),
            ["ETH", "[Majors]", "SOL", "BTC", "XRP", "[Watching]", "DOGE"]
        );
        list.move_entry(ids[0], None).unwrap();
        assert_eq!(*shape(&list).last().unwrap(), "BTC");
        assert_eq!(list.move_entry(999, None), Err(WatchlistError::NotFound));
    }

    #[test]
    fn moving_a_section_carries_its_block_and_never_splits_one() {
        let (mut list, ids) = sample();
        // Majors block (+SOL, XRP) to the end.
        list.move_entry(ids[2], None).unwrap();
        assert_eq!(
            shape(&list),
            ["BTC", "ETH", "[Watching]", "DOGE", "[Majors]", "SOL", "XRP"]
        );
        // Drop Watching "before XRP": lands before the Majors header, not inside it.
        list.move_entry(ids[5], Some(ids[4])).unwrap();
        assert_eq!(
            shape(&list),
            ["BTC", "ETH", "[Watching]", "DOGE", "[Majors]", "SOL", "XRP"],
            "dropping a section inside the block that follows it is a no-op"
        );
        // Majors into the middle of Watching's block lands before the Watching header.
        list.move_entry(ids[2], Some(ids[6])).unwrap();
        assert_eq!(
            shape(&list),
            ["BTC", "ETH", "[Majors]", "SOL", "XRP", "[Watching]", "DOGE"]
        );
    }

    #[test]
    fn move_instruments_to_section_and_root() {
        let (mut list, ids) = sample();
        list.move_instruments(&[ids[0], ids[1]], Some(ids[5]))
            .unwrap();
        assert_eq!(
            shape(&list),
            ["[Majors]", "SOL", "XRP", "[Watching]", "DOGE", "BTC", "ETH"]
        );
        list.move_instruments(&[ids[1]], None).unwrap();
        assert_eq!(
            shape(&list),
            ["ETH", "[Majors]", "SOL", "XRP", "[Watching]", "DOGE", "BTC"]
        );
        assert_eq!(
            list.move_instruments(&[ids[2]], None),
            Err(WatchlistError::NotFound),
            "a section is not an instrument"
        );
        assert_eq!(
            list.move_instruments(&[ids[1]], Some(ids[1])),
            Err(WatchlistError::NotFound)
        );
    }

    #[test]
    fn move_entries_keeps_relative_order_and_is_atomic_on_unknown_ids() {
        let (mut list, ids) = sample();
        let before = shape(&list);
        assert_eq!(
            list.move_entries(&[ids[0], 12345], None),
            Err(WatchlistError::NotFound)
        );
        assert_eq!(shape(&list), before);
        // Before the Watching header: the end of the Majors block, order kept.
        list.move_entries(&[ids[0], ids[1]], Some(ids[5])).unwrap();
        assert_eq!(
            shape(&list),
            ["[Majors]", "SOL", "XRP", "BTC", "ETH", "[Watching]", "DOGE"]
        );
        // Before DOGE: inside the Watching block.
        list.move_entries(&[ids[0]], Some(ids[6])).unwrap();
        assert_eq!(
            shape(&list),
            ["[Majors]", "SOL", "XRP", "ETH", "[Watching]", "BTC", "DOGE"]
        );
    }

    #[test]
    fn sections_validate_and_rename() {
        let (mut list, ids) = sample();
        assert_eq!(list.add_section("  ", None), Err(WatchlistError::EmptyName));
        list.rename_section(ids[2], "  Core ").unwrap();
        assert_eq!(list.owning_section(ids[3]).unwrap().title, "Core");
        assert_eq!(
            list.rename_section(ids[0], "x"),
            Err(WatchlistError::NotFound)
        );
    }

    #[test]
    fn duplicate_shares_no_ids_and_is_not_favorites() {
        let (mut list, _) = sample();
        list.is_favorites = true;
        let copy = list.duplicated("Copy");
        assert!(!copy.is_favorites);
        assert_eq!(shape(&copy), shape(&list));
        let original: std::collections::HashSet<EntryId> =
            list.entries.iter().map(WatchlistEntry::id).collect();
        assert!(
            copy.entries
                .iter()
                .all(|entry| !original.contains(&entry.id()))
        );
        assert!(copy.validate().is_empty());
    }

    #[test]
    fn validate_reports_broken_invariants() {
        let (mut list, _) = sample();
        let duplicate = list.entries[0].clone();
        list.entries.push(duplicate);
        assert_eq!(list.validate().len(), 2);
    }

    #[test]
    fn remove_by_market_or_row() {
        let (mut list, ids) = sample();
        assert!(list.remove_instrument(&InstrumentId::new(DataSource::Binance, "ethusdt")));
        assert!(!list.remove_instrument(&InstrumentId::new(DataSource::Binance, "ethusdt")));
        list.remove_entry(ids[0]).unwrap();
        assert_eq!(list.remove_entry(ids[2]), Err(WatchlistError::NotFound));
    }

    #[test]
    fn sort_click_cycles_number_columns_and_symbol_differently() {
        let mut sort = WatchlistSort::MANUAL;
        sort = sort.after_clicking(WatchlistSortKey::ChangePercent);
        assert_eq!(
            (sort.key, sort.ascending),
            (WatchlistSortKey::ChangePercent, false)
        );
        sort = sort.after_clicking(WatchlistSortKey::ChangePercent);
        assert!(sort.ascending);
        sort = sort.after_clicking(WatchlistSortKey::ChangePercent);
        assert_eq!(sort, WatchlistSort::MANUAL);

        sort = sort.after_clicking(WatchlistSortKey::Symbol);
        assert_eq!((sort.key, sort.ascending), (WatchlistSortKey::Symbol, true));
        sort = sort.after_clicking(WatchlistSortKey::Symbol);
        assert!(!sort.ascending);
        sort = sort.after_clicking(WatchlistSortKey::Symbol);
        assert_eq!(sort, WatchlistSort::MANUAL);
    }

    #[test]
    fn rows_from_markets_follow_each_providers_labelling() {
        let btc = WatchlistInstrument::from_market(DataSource::Binance, "BTCUSDT", "BTCUSDT");
        assert_eq!(
            (btc.name.as_str(), btc.label.as_str()),
            ("BTCUSDT", "BTCUSDT")
        );

        let gecko = WatchlistInstrument::from_market(DataSource::CoinGecko, "btc", "bitcoin-cash");
        assert_eq!(
            (gecko.name.as_str(), gecko.label.as_str()),
            ("Bitcoin Cash", "BTC")
        );
        assert_eq!(gecko.instrument.symbol, "bitcoin-cash");

        let stock =
            WatchlistInstrument::from_market(DataSource::Alpaca, "AAPL — Apple Inc.", "aapl");
        assert_eq!(
            (stock.name.as_str(), stock.label.as_str()),
            ("Apple Inc.", "AAPL")
        );
        assert_eq!(stock.instrument.symbol, "aapl");

        // A Vietcap share is named as a stock is: its company, not the whole search label in
        // capitals.
        let vietnamese =
            WatchlistInstrument::from_market(DataSource::Vci, "FPT — Công ty Cổ phần FPT", "FPT");
        assert_eq!(
            (vietnamese.name.as_str(), vietnamese.label.as_str()),
            ("Công ty Cổ phần FPT", "FPT")
        );
        let board =
            WatchlistInstrument::from_market(DataSource::Vci, "VNINDEX — VN-Index", "VNINDEX");
        assert_eq!(
            (board.name.as_str(), board.label.as_str()),
            ("VN-Index", "VNINDEX")
        );

        // The listing's security kind is not part of the name, and a bare ticker of a
        // well-known company is named for it.
        let listed = WatchlistInstrument::from_market(
            DataSource::Alpaca,
            "TSLA — Tesla, Inc. Common Stock",
            "TSLA",
        );
        assert_eq!(listed.name, "Tesla, Inc.");
        let bare = WatchlistInstrument::from_market(DataSource::Alpaca, "MSFT", "MSFT");
        assert_eq!(
            (bare.name.as_str(), bare.label.as_str()),
            ("Microsoft Corporation", "MSFT")
        );
        let unknown = WatchlistInstrument::from_market(DataSource::Alpaca, "ZZZZ", "ZZZZ");
        assert_eq!(unknown.name, "ZZZZ");

        let market =
            WatchlistInstrument::from_market(DataSource::Polymarket, "Will it rain?", "9876");
        assert_eq!(market.name, "Will it rain?");
        assert!(market.label.is_empty());
        assert_eq!(market.display_name.as_deref(), Some("Will it rain?"));
        assert_eq!(market.instrument.symbol, "9876");
    }

    #[test]
    fn a_crypto_market_cap_is_one_row_whichever_way_it_was_added() {
        use super::text::{market_item, parse};
        let from_text = market_item(DataSource::CryptoCap, "total").unwrap();
        // The picker's pick and TradingView's match carry the search's label; a chart its ticker.
        let from_pick = WatchlistInstrument::from_market(
            DataSource::CryptoCap,
            "TOTAL — Crypto Total Market Cap",
            "TOTAL",
        );
        let from_chart = WatchlistInstrument::from_market(DataSource::CryptoCap, "TOTAL", "TOTAL");
        let parsed = parse("CRYPTOCAP:total", DataSource::Alpaca);
        let super::text::Row::Instrument(imported) = &parsed.rows[0] else {
            panic!("a row");
        };
        for row in [&from_pick, &from_chart, imported] {
            assert_eq!(
                (
                    &row.name,
                    &row.label,
                    &row.display_name,
                    row.instrument.key()
                ),
                (
                    &from_text.name,
                    &from_text.label,
                    &from_text.display_name,
                    from_text.instrument.key()
                )
            );
        }
        assert_eq!(from_text.name, "Crypto Total Market Cap");
        assert_eq!(from_text.label, "TOTAL");
    }

    #[test]
    fn watchlist_artwork_round_trips_and_old_rows_default_to_none() {
        let mut market =
            WatchlistInstrument::from_market(DataSource::Polymarket, "Will it rain?", "9876");
        market.image_url = Some("https://img/rain.png".into());
        let encoded = serde_json::to_value(&market).expect("serialize");
        let decoded: WatchlistInstrument =
            serde_json::from_value(encoded.clone()).expect("round trip");
        assert_eq!(decoded.image_url, market.image_url);

        let mut old = encoded;
        old.as_object_mut().unwrap().remove("image_url");
        let decoded: WatchlistInstrument = serde_json::from_value(old).expect("old row");
        assert_eq!(decoded.image_url, None);
    }

    #[test]
    fn columns_toggle_in_canonical_order() {
        let mut display = WatchlistDisplaySettings::default();
        display.set_column(WatchlistColumn::Volume, true);
        display.set_column(WatchlistColumn::Change, true);
        assert_eq!(
            display.columns,
            [
                WatchlistColumn::Last,
                WatchlistColumn::Change,
                WatchlistColumn::ChangePercent,
                WatchlistColumn::Volume
            ]
        );
        display.set_column(WatchlistColumn::Last, false);
        display.set_column(WatchlistColumn::Last, false);
        assert_eq!(display.columns.len(), 3);
        assert!(!display.columns.contains(&WatchlistColumn::Last));
    }

    fn option_row(symbol: &str) -> WatchlistInstrument {
        WatchlistInstrument::new(InstrumentId::new(DataSource::Ibkr, symbol), symbol, symbol)
    }

    #[test]
    fn an_option_list_reveals_bid_and_ask_until_its_columns_are_chosen() {
        let mut list = Watchlist::new("Options");
        list.add(option_row("AAPL261218C00200000"), None).unwrap();
        assert_eq!(
            list.display.columns,
            [
                WatchlistColumn::Last,
                WatchlistColumn::Bid,
                WatchlistColumn::Ask,
                WatchlistColumn::ChangePercent
            ]
        );
        let mut shares = Watchlist::new("Shares");
        shares
            .add(
                WatchlistInstrument::new(
                    InstrumentId::new(DataSource::Ibkr, "AAPL"),
                    "AAPL",
                    "AAPL",
                ),
                None,
            )
            .unwrap();
        assert_eq!(
            shares.display.columns,
            [WatchlistColumn::Last, WatchlistColumn::ChangePercent]
        );

        // An existing option list saved before the columns existed gets them on repair, once.
        let mut old = Watchlist::new("Old options");
        old.entries.push(WatchlistEntry::Instrument(option_row(
            "AAPL261218C00200000",
        )));
        assert_eq!(
            old.display.columns,
            [WatchlistColumn::Last, WatchlistColumn::ChangePercent]
        );
        assert!(old.repair());
        assert_eq!(
            old.display.columns,
            [
                WatchlistColumn::Last,
                WatchlistColumn::Bid,
                WatchlistColumn::Ask,
                WatchlistColumn::ChangePercent
            ]
        );
        assert!(!old.repair());
        // Columns the user chose are left alone, even hiding both back to the default. The choice
        // itself is kept in a separate synced setting, not in the list's JSON.
        old.display.set_column(WatchlistColumn::Bid, false);
        old.display.set_column(WatchlistColumn::Ask, false);
        assert!(old.display.columns_chosen);
        let stored = serde_json::to_value(&old.display).unwrap();
        assert_eq!(
            stored["columns"],
            serde_json::json!(["Last", "ChangePercent"])
        );
        assert!(stored.get("columns_chosen").is_none());
        let mut read: WatchlistDisplaySettings = serde_json::from_value(stored).unwrap();
        assert_eq!(
            read.columns,
            [WatchlistColumn::Last, WatchlistColumn::ChangePercent]
        );
        assert!(!read.columns_chosen);
        read.columns_chosen = true;
        let mut reloaded = Watchlist::new("Reloaded");
        reloaded.display = read;
        reloaded.entries.push(WatchlistEntry::Instrument(option_row(
            "AAPL261218C00200000",
        )));
        assert!(!reloaded.repair());
        assert_eq!(
            reloaded.display.columns,
            [WatchlistColumn::Last, WatchlistColumn::ChangePercent]
        );

        // A list whose columns were changed, or whose choice is already recorded, is not touched.
        let mut custom = Watchlist::new("Custom");
        custom.display.set_column(WatchlistColumn::Volume, true);
        custom.entries.push(WatchlistEntry::Instrument(option_row(
            "AAPL261218C00200000",
        )));
        let chosen = custom.display.columns.clone();
        assert!(!custom.repair());
        assert_eq!(custom.display.columns, chosen);

        let mut chosen_default = Watchlist::new("Chosen default");
        chosen_default.display.columns_chosen = true;
        chosen_default
            .entries
            .push(WatchlistEntry::Instrument(option_row(
                "AAPL261218C00200000",
            )));
        assert!(!chosen_default.repair());
        assert_eq!(
            chosen_default.display.columns,
            [WatchlistColumn::Last, WatchlistColumn::ChangePercent]
        );
    }

    #[test]
    fn bid_and_ask_columns_are_stored_where_an_older_build_does_not_look() {
        let mut display = WatchlistDisplaySettings::default();
        display.set_column(WatchlistColumn::Bid, true);
        display.set_column(WatchlistColumn::Ask, true);
        assert!(display.columns_chosen);
        let stored = serde_json::to_value(&display).unwrap();
        assert_eq!(
            stored["columns"],
            serde_json::json!(["Last", "ChangePercent"])
        );
        assert_eq!(stored["shows_bid"], true);
        assert_eq!(stored["shows_ask"], true);
        assert!(stored.get("columns_chosen").is_none());
        let read: WatchlistDisplaySettings = serde_json::from_value(stored).unwrap();
        assert_eq!(
            read,
            WatchlistDisplaySettings {
                columns_chosen: false,
                ..display
            }
        );
        let default = serde_json::to_value(WatchlistDisplaySettings::default()).unwrap();
        assert!(default.get("shows_bid").is_none());
        assert!(default.get("shows_ask").is_none());
        assert!(default.get("columns_chosen").is_none());
    }

    #[test]
    fn serde_round_trip_and_old_rows_decode() {
        let (list, _) = sample();
        let json = serde_json::to_string(&list).unwrap();
        assert_eq!(serde_json::from_str::<Watchlist>(&json).unwrap(), list);
        // Older rows lack everything but id and name.
        let minimal: Watchlist = serde_json::from_str(r#"{"id":1,"name":"Old"}"#).unwrap();
        assert!(minimal.entries.is_empty());
        assert_eq!(minimal.display, WatchlistDisplaySettings::default());
        // A list saved before the chart setting existed shows the chart.
        let display: WatchlistDisplaySettings =
            serde_json::from_str(r#"{"columns":["Last"],"shows_description":false}"#).unwrap();
        assert!(display.shows_chart);
        assert!(!minimal.is_favorites);
    }

    #[test]
    fn extended_hours_is_stored_where_an_older_build_does_not_look() {
        let mut display = WatchlistDisplaySettings::default();
        display.set_column(WatchlistColumn::ExtendedHours, true);
        display.sort = WatchlistSort {
            key: WatchlistSortKey::ExtendedHours,
            ascending: true,
        };
        let stored = serde_json::to_value(&display).unwrap();
        // An older build refuses every watchlist over a name it does not know.
        assert_eq!(
            stored["columns"],
            serde_json::json!(["Last", "ChangePercent"])
        );
        assert_eq!(stored["sort"]["key"], "Manual");
        assert_eq!(stored["shows_extended_hours"], true);
        assert_eq!(stored["extended_hours_ascending"], true);
        let read: WatchlistDisplaySettings = serde_json::from_value(stored).unwrap();
        assert_eq!(
            read,
            WatchlistDisplaySettings {
                columns_chosen: false,
                ..display
            }
        );
    }

    #[test]
    fn a_list_without_extended_hours_is_stored_as_before() {
        let stored = serde_json::to_value(WatchlistDisplaySettings::default()).unwrap();
        assert!(stored.get("shows_extended_hours").is_none());
        assert!(stored.get("extended_hours_ascending").is_none());
        assert!(stored.get("shows_ticker_only").is_none());
        let empty: WatchlistDisplaySettings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, WatchlistDisplaySettings::default());
        assert_eq!(empty.symbol_display, WatchlistSymbolDisplay::CompanyName);
    }

    #[test]
    fn symbol_display_defaults_to_company_name_and_stays_out_of_watchlist_json() {
        let mut display = WatchlistDisplaySettings::default();
        assert_eq!(display.symbol_display, WatchlistSymbolDisplay::CompanyName);
        display.symbol_display = WatchlistSymbolDisplay::Ticker;
        let stored = serde_json::to_value(&display).unwrap();
        assert!(stored.get("shows_ticker_only").is_none());
        assert!(stored.get("symbol_display").is_none());
    }

    #[test]
    fn hyperliquid_search_hit_splits_ticker_and_alias_preserving_case() {
        // dxFeed's indices are named by its list, as its shares are.
        let index =
            WatchlistInstrument::from_market(DataSource::DxFeed, "SPX — S&P 500 Index", "SPX");
        assert_eq!((&*index.name, &*index.label), ("S&P 500 Index", "SPX"));
        let spx = WatchlistInstrument::from_market(
            DataSource::Hyperliquid,
            "xyz:SP500 — S&P 500 (SPX)",
            "xyz:SP500",
        );
        assert_eq!(spx.name, "S&P 500 (SPX)");
        assert_eq!(spx.label, "xyz:SP500");
        let pepe = WatchlistInstrument::from_market(DataSource::Hyperliquid, "kPEPE", "kPEPE");
        assert_eq!(pepe.name, "kPEPE");
        assert_eq!(pepe.label, "kPEPE");
    }

    #[test]
    fn a_sort_chosen_elsewhere_wins_over_the_kept_extended_sort() {
        let merged = serde_json::json!({
            "sort": {"key": "Last", "ascending": false},
            "extended_hours_ascending": true,
        });
        let read: WatchlistDisplaySettings = serde_json::from_value(merged).unwrap();
        assert_eq!(read.sort.key, WatchlistSortKey::Last);
    }
}
