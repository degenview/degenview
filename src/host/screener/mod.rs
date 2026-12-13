//! The Pine Screener's work: loading its script, running it over a watchlist, keeping what the
//! user chose, and turning the results into a file or a watchlist. The tab
//! ([`crate::ui::screener`]) shows what this holds.

pub mod extract;
pub mod scan;
pub mod script;

use crate::i18n::tr;
use crate::model::screener::text::{figure, marker};
use crate::model::screener::{
    self, Column, ColumnKind, Filter, Row, RowState, ScreenSpec, Sort, SortKey, export,
};
use crate::model::watchlist::{EntryId, Watchlist, WatchlistInstrument, new_id};
use crate::pine::compiler::program::InputValue;
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Pending};
use crate::store::SharedStore;
use crate::store::scripts::registry::LibraryRegistry;
use crate::store::watchlist::WatchlistStore;
use degenview_market_core::Timeframe;
use scan::{Market, Plan, ProviderCandles, Scan};
use script::{Loaded, Refusal};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub use script::Refusal as ScriptRefusal;

/// The script a new screen runs.
pub const DEFAULT_SCRIPT: &str = "builtin:rsi";
const KEY: &str = "screener.state";

/// What the screen's script is doing.
pub enum ScriptView<'a> {
    Loading,
    Ready(&'a Loaded),
    Refused(&'a Refusal),
}

/// A watchlist a screen can scan.
#[derive(Clone, Debug, PartialEq)]
pub struct ListInfo {
    pub id: EntryId,
    pub name: String,
    /// Its markets (portfolio cards are not markets).
    pub count: usize,
}

/// What a finished scan was made from, to tell whether it still describes the screen.
struct Scanned {
    spec: ScreenSpec,
    library_revision: u64,
    keys: Vec<String>,
}

pub struct ScreenerHost {
    store: SharedStore,
    watchlist: Arc<Mutex<WatchlistStore>>,
    notify: Option<Notify>,
    spec: ScreenSpec,
    loading: Option<(String, Pending<Result<Loaded, Refusal>>)>,
    script: Option<(String, Result<Loaded, Refusal>)>,
    /// What was scanned, and one row for each.
    items: Vec<WatchlistInstrument>,
    rows: Vec<Row>,
    scan: Option<Scan>,
    scanned: Option<Scanned>,
    /// The script just chosen has not yet put its alert conditions in as filters.
    starting: bool,
}

impl ScreenerHost {
    pub fn new(store: SharedStore, watchlist: Arc<Mutex<WatchlistStore>>) -> Self {
        let spec: ScreenSpec = store
            .lock()
            .ok()
            .and_then(|store| store.setting(KEY))
            .unwrap_or_default();
        Self {
            starting: spec.script.is_none() && spec.filters.is_empty(),
            store,
            watchlist,
            notify: None,
            spec,
            loading: None,
            script: None,
            items: Vec::new(),
            rows: Vec::new(),
            scan: None,
            scanned: None,
        }
    }

    pub fn spec(&self) -> &ScreenSpec {
        &self.spec
    }

    /// Changes what the user chose and keeps it.
    pub fn edit(&mut self, change: impl FnOnce(&mut ScreenSpec)) {
        let before = self.spec.clone();
        change(&mut self.spec);
        if self.spec != before
            && let Ok(store) = self.store.lock()
        {
            let _ = store.set_setting(KEY, &self.spec);
        }
    }

    pub fn script_id(&self) -> &str {
        self.spec.script.as_deref().unwrap_or(DEFAULT_SCRIPT)
    }

    /// Chooses the script; its filters, columns and inputs start clean.
    pub fn choose_script(&mut self, id: &str) {
        if self.script_id() != id {
            self.starting = true;
        }
        self.edit(|spec| spec.choose_script(Some(id.to_owned())));
    }

    /// The filters a script starts with: each of its first alert conditions, on.
    pub fn starting_filters(&self) -> Vec<Filter> {
        match self.script() {
            ScriptView::Ready(loaded) => loaded
                .columns
                .starting_alerts()
                .map(|alert| Filter::alert(alert.site))
                .collect(),
            _ => Vec::new(),
        }
    }

    // MARK: Frame

    /// Moves what runs in the background forward: the script that is loading, the scan.
    pub fn tick(&mut self, notify: &Notify) {
        self.notify = Some(notify.clone());
        let wanted = self.script_id().to_owned();
        if self.loading.as_ref().is_some_and(|(id, _)| id != &wanted) {
            self.loading = None;
        }
        if let Some((id, pending)) = &mut self.loading
            && let Some(result) = pending.poll_or(|| Err(Refusal::Missing))
        {
            let id = id.clone();
            self.loading = None;
            self.script = Some((id, result));
            if self.starting && matches!(self.script(), ScriptView::Ready(_)) {
                self.starting = false;
                let filters = self.starting_filters();
                self.set_filters(filters);
            }
        }
        let have = self.script.as_ref().is_some_and(|(id, _)| id == &wanted);
        if !have && self.loading.is_none() {
            let id = wanted.clone();
            self.loading = Some((
                wanted,
                work_queue::start(Some(notify.clone()), move || script::load(&id)),
            ));
        }
        self.poll_scan();
    }

    fn poll_scan(&mut self) {
        let Some(scan) = &mut self.scan else {
            return;
        };
        for finished in scan.poll() {
            if let Some(slot) = self.rows.get_mut(finished.index) {
                *slot = finished.row;
            }
        }
        if !scan.is_running() {
            self.scan = None;
        }
    }

    pub fn script(&self) -> ScriptView<'_> {
        let wanted = self.script_id();
        match &self.script {
            Some((id, Ok(loaded))) if id == wanted => ScriptView::Ready(loaded),
            Some((id, Err(refusal))) if id == wanted => ScriptView::Refused(refusal),
            _ => ScriptView::Loading,
        }
    }

    /// The script's name, or its id while it has not loaded.
    pub fn script_label(&self) -> String {
        match self.script() {
            ScriptView::Ready(loaded) => loaded.name.clone(),
            _ => self.script_id().to_owned(),
        }
    }

    // MARK: Source

    /// The watchlists that can be scanned.
    pub fn lists(&self) -> Vec<ListInfo> {
        let Ok(store) = self.watchlist.lock() else {
            return Vec::new();
        };
        store
            .lists()
            .iter()
            .map(|list| ListInfo {
                id: list.id,
                name: list.name.clone(),
                count: list
                    .instruments()
                    .filter(|item| item.card.is_none())
                    .count(),
            })
            .collect()
    }

    /// The list the screen scans: the chosen one, else the first.
    pub fn chosen_list(&self) -> Option<ListInfo> {
        let lists = self.lists();
        self.spec
            .watchlist
            .and_then(|id| lists.iter().find(|list| list.id == id).cloned())
            .or_else(|| lists.into_iter().next())
    }

    fn current_items(&self) -> Vec<WatchlistInstrument> {
        let Some(chosen) = self.chosen_list() else {
            return Vec::new();
        };
        let Ok(store) = self.watchlist.lock() else {
            return Vec::new();
        };
        store
            .lists()
            .iter()
            .find(|list| list.id == chosen.id)
            .map(|list| {
                list.instruments()
                    .filter(|item| item.card.is_none())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    // MARK: Scan

    /// Whether a scan can start: a script that screens and a list with markets.
    pub fn can_scan(&self) -> bool {
        matches!(self.script(), ScriptView::Ready(_))
            && self.chosen_list().is_some_and(|list| list.count > 0)
    }

    /// Runs the script over the chosen watchlist, replacing the rows.
    pub fn start_scan(&mut self) {
        let ScriptView::Ready(loaded) = self.script() else {
            return;
        };
        let (program, columns) = (
            Arc::clone(&loaded.program),
            Arc::new(loaded.columns.clone()),
        );
        let items = self.current_items();
        if items.is_empty() {
            return;
        }
        let inputs: HashMap<String, InputValue> = self
            .spec
            .inputs
            .iter()
            .map(|(id, value)| (id.clone(), InputValue::from(value.clone())))
            .collect();
        let markets: Vec<Market> = items
            .iter()
            .map(|item| Market {
                key: item.instrument.key(),
                label: item.label.clone(),
                source: item.instrument.source,
                symbol: item.instrument.symbol.clone(),
            })
            .collect();
        self.rows = markets
            .iter()
            .map(|market| Row::waiting(market.key.clone(), market.label.clone()))
            .collect();
        self.scanned = Some(Scanned {
            spec: self.spec.clone(),
            library_revision: LibraryRegistry::revision(),
            keys: markets.iter().map(|market| market.key.clone()).collect(),
        });
        self.items = items;
        let plan = Plan {
            program,
            columns,
            inputs,
            timeframe: self.spec.timeframe,
            markets,
        };
        self.scan = Some(Scan::start(plan, ProviderCandles, self.notify.clone()));
    }

    pub fn stop_scan(&mut self) {
        if let Some(scan) = self.scan.take() {
            scan.stop();
        }
        // What had not answered is not waiting any more.
        for row in &mut self.rows {
            if row.state == RowState::Waiting {
                row.state = RowState::Failed(screener::RowError::Incomplete);
            }
        }
    }

    pub fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    /// Markets answered and markets asked.
    pub fn progress(&self) -> (usize, usize) {
        self.scan
            .as_ref()
            .map_or((self.rows.len(), self.rows.len()), Scan::progress)
    }

    pub fn has_results(&self) -> bool {
        self.scanned.is_some()
    }

    /// Whether the rows no longer describe the screen: its source, script, inputs or timeframe
    /// changed, a library did, or the list's markets did.
    pub fn is_stale(&self) -> bool {
        let Some(scanned) = &self.scanned else {
            return false;
        };
        if !self.spec.same_scan(&scanned.spec)
            || scanned.library_revision != LibraryRegistry::revision()
        {
            return true;
        }
        let keys: Vec<String> = self
            .current_items()
            .iter()
            .map(|item| item.instrument.key())
            .collect();
        keys != scanned.keys
    }

    // MARK: Results

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn item(&self, row: usize) -> Option<&WatchlistInstrument> {
        self.items.get(row)
    }

    /// The rows that pass the filters, in the screen's order: indices into [`Self::rows`].
    pub fn visible(&self) -> Vec<usize> {
        screener::visible(&self.rows, &self.spec.filters, self.spec.sort)
    }

    /// The plots in the table.
    pub fn shown(&self) -> Vec<Column> {
        match self.script() {
            ScriptView::Ready(loaded) => loaded
                .columns
                .shown(&self.spec.columns)
                .into_iter()
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn set_timeframe(&mut self, timeframe: Timeframe) {
        self.edit(|spec| spec.timeframe = timeframe);
    }

    pub fn set_watchlist(&mut self, list: EntryId) {
        self.edit(|spec| spec.watchlist = Some(list));
    }

    pub fn set_sort(&mut self, key: SortKey) {
        self.edit(|spec| {
            spec.sort = match spec.sort {
                Some(sort) if sort.key == key && !sort.descending => Some(Sort {
                    key,
                    descending: true,
                }),
                Some(sort) if sort.key == key => None,
                _ => Some(Sort {
                    key,
                    descending: false,
                }),
            };
        });
    }

    pub fn set_filters(&mut self, filters: Vec<Filter>) {
        self.edit(|spec| spec.filters = filters);
    }

    // MARK: Out

    /// The visible rows as CSV: the symbol, then each shown plot.
    pub fn csv(&self) -> String {
        let shown = self.shown();
        let mut header = vec![tr!("Symbol").to_owned()];
        header.extend(shown.iter().map(Column::name));
        let rows: Vec<Vec<String>> = self
            .visible()
            .into_iter()
            .map(|index| {
                let row = &self.rows[index];
                let mut line = vec![row.label.clone()];
                line.extend(shown.iter().map(|column| {
                    match row.cell(column.site).and_then(|cell| cell.last) {
                        Some(value) if column.kind == ColumnKind::Series => value.to_string(),
                        Some(value) => marker(value).to_owned(),
                        None => String::new(),
                    }
                }));
                line
            })
            .collect();
        export(&header, &rows)
    }

    /// The visible rows as a watchlist called `name` (or `name 2`, … when it is taken). Returns the
    /// name it got.
    pub fn save_as_watchlist(&self, name: &str) -> Result<String, String> {
        let items: Vec<WatchlistInstrument> = self
            .visible()
            .into_iter()
            .filter_map(|index| self.items.get(index))
            .map(|item| WatchlistInstrument {
                id: new_id(),
                ..item.clone()
            })
            .collect();
        let mut store = self
            .watchlist
            .lock()
            .map_err(|_| tr!("The watchlists are busy.").to_owned())?;
        let mut last = String::new();
        for attempt in 1..=20 {
            let candidate = if attempt == 1 {
                name.to_owned()
            } else {
                format!("{name} {attempt}")
            };
            let mut list = Watchlist::new(&candidate);
            for item in &items {
                // A market listed twice, or one the list has no room for, is left out.
                let _ = list.add(item.clone(), None);
            }
            match store.add_lists(vec![list]).pop() {
                Some(Ok(_)) => return Ok(candidate),
                Some(Err(error)) => last = error.to_string(),
                None => {}
            }
        }
        Err(last)
    }
}

/// Plots that show a value: used by the table for what a cell says.
pub fn cell_text(column: &Column, value: Option<f64>) -> String {
    match value {
        None => "—".to_owned(),
        Some(value) if column.kind == ColumnKind::Series => figure(value),
        Some(value) => marker(value).to_owned(),
    }
}
