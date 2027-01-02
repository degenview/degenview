//! Reads the documents the TradingView app fetched into a [`Library`]. The documents are the web
//! app's own responses; none is a published format, so every field is optional here and a document
//! that does not have the expected shape contributes nothing rather than failing the rest.

use super::drawing::{PRICE_SERIES, RawDrawing, named_owner, named_symbol};
use super::grid::Grid;
use super::library::{
    GlobalDrawings, Layout, LayoutChart, Library, Script, Study, TvGroup, TvWatchlist, WatchRow,
};
use super::{TvSymbol, interval};
use crate::model::drawings::synced::Reach;
use degenview_pine::compiler::{self, NoLibraries};
use degenview_pine::syntax::token::Limits;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// One response of TradingView's, by what it holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Document {
    /// A chart page: the layout it opened, id and settings, sits in the page's start-up script.
    /// (Its address does not always name the layout.)
    LayoutPage { html: String },
    /// Drawings asked for by a layout, one set or a batch of them. A batch can hold globally
    /// synced drawings too.
    Sources {
        layout: String,
        /// What the answer is complete for; `None` when that is not known.
        scope: Option<Scope>,
        json: String,
    },
    /// Globally synced drawings, in the same shape.
    GlobalSources { scope: Option<Scope>, json: String },
    /// One watchlist, or several; `complete` when it is every list the account has.
    Watchlists { json: String, complete: bool },
    /// One version of a script of the account's own.
    Script { id: String, json: String },
    /// The list of scripts the account has saved.
    SavedScripts { json: String },
}

/// The drawings an answer lists all of: an earlier one among them that it leaves out was deleted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scope {
    /// Chart ids, [`SHARED_SET`] and [`GLOBAL_SET`].
    pub sets: Vec<String>,
    pub of: Covered,
}

/// Which drawings of a set.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Covered {
    /// Those on the price chart of this market.
    Market(TvSymbol),
    /// Those on indicator panes, whatever the market: all but the ones that belong to these price
    /// series, which the address names by their ids.
    Indicators { besides: Vec<String> },
}

/// The set of the drawings a layout's charts share.
pub const SHARED_SET: &str = "_shared";
/// The set of the drawings synced to every layout.
pub const GLOBAL_SET: &str = "UserSync";

/// A document and when TradingView received it (epoch milliseconds).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fetched {
    pub at_ms: i64,
    /// Which data folder it came from. Folders can belong to different accounts.
    pub folder: usize,
    pub document: Document,
}

/// A script found, with whether the account's saved list names it.
#[derive(Default)]
struct ScriptBuild {
    newest: Option<((u32, u32), Script)>,
    folder: usize,
}

/// What an answer says of one drawing.
enum Change {
    Drawn(Box<RawDrawing>),
    Unreadable,
    Deleted,
}

/// A drawing as last answered, with what a later answer needs to speak for it.
struct Filed {
    change: Change,
    set: String,
    market: Option<TvSymbol>,
    /// The series or indicator it belongs to.
    owner: Option<String>,
    /// From an answer about a market, which holds what is on the price chart.
    of_market: bool,
    folder: usize,
}

impl Filed {
    /// Whether it is on the price chart rather than an indicator's pane, in a layout with these
    /// price series; `None` when it does not say what it belongs to. An owner that may be a price
    /// series not known of is one when the answer was about a market.
    fn on_price(&self, price_series: &PriceSeries) -> Option<bool> {
        let owner = self.owner.as_deref()?;
        Some(
            owner == PRICE_SERIES
                || price_series.ids.contains(owner)
                || (self.of_market && !price_series.all_known),
        )
    }
}

/// What the price series of a layout's charts are called. Newer layouts call each of them
/// [`PRICE_SERIES`], older ones gave them ids of their own. The page names them all; an address
/// that asks for the drawings on indicators names those of the charts it is about.
#[derive(Default)]
struct PriceSeries {
    ids: BTreeSet<String>,
    all_known: bool,
}

impl PriceSeries {
    fn named(&mut self, id: &str) {
        self.all_known |= id == PRICE_SERIES;
        self.ids.insert(id.to_owned());
    }
}

/// What a drawings response says.
struct Answer {
    sections: Vec<Section>,
    /// Every drawing it lists, when it was read whole: only then does leaving one out mean
    /// anything.
    listed: Option<BTreeSet<String>>,
}

/// One set of drawings in a response, and their groups.
struct Section {
    set: String,
    changes: Vec<(String, Filed)>,
    groups: Vec<(String, Option<TvGroup>)>,
}

/// A rebuilt layout shows at most this many markets; the rest keep their drawings under a chart.
const MAX_REBUILT_CHARTS: usize = 4;

#[derive(Default)]
struct LayoutBuild {
    page: Option<Page>,
    price_series: PriceSeries,
    /// Drawing id to its newest state.
    drawings: BTreeMap<String, Filed>,
    /// Group id to its newest state.
    groups: BTreeMap<String, TvGroup>,
    seen_at_ms: i64,
}

struct Page {
    name: String,
    grid: Grid,
    charts: Vec<LayoutChart>,
    /// The ids of the charts' price series.
    price_series: BTreeSet<String>,
}

/// Builds the library from every document, applying them oldest first so that a newer response
/// replaces what an older one said.
pub fn library(mut documents: Vec<Fetched>) -> Library {
    documents.sort_by_key(|fetched| fetched.at_ms);
    let mut layouts: BTreeMap<String, LayoutBuild> = BTreeMap::new();
    let mut watchlists: BTreeMap<String, (i64, usize, TvWatchlist)> = BTreeMap::new();
    let mut scripts: BTreeMap<String, ScriptBuild> = BTreeMap::new();
    let mut saved: BTreeMap<String, String> = BTreeMap::new();
    let mut global = GlobalBuild::default();

    for Fetched {
        at_ms,
        folder,
        document,
    } in documents
    {
        match document {
            Document::LayoutPage { html } => {
                if let Some((layout, mut page)) = embedded_id(&html).zip(page(&html)) {
                    let build = layouts.entry(layout).or_default();
                    // A page in a shape that names none says nothing of them.
                    build.price_series.all_known |= !page.price_series.is_empty();
                    build.price_series.ids.append(&mut page.price_series);
                    build.page = Some(page);
                    build.seen_at_ms = at_ms;
                }
            }
            Document::Sources {
                layout,
                scope,
                json,
            } => {
                let Some(answer) = answer(&json, scope.as_ref(), folder) else {
                    continue;
                };
                // Kept also when nothing is on an indicator: drawings answered later need it.
                if let Some(Covered::Indicators { besides }) = scope.as_ref().map(|s| &s.of) {
                    let build = layouts.entry(layout.clone()).or_default();
                    for id in besides {
                        build.price_series.named(id);
                    }
                }
                if let Some((scope, listed)) = scope.as_ref().zip(answer.listed.as_ref()) {
                    if let Some(build) = layouts.get_mut(&layout) {
                        forget(
                            &mut build.drawings,
                            &build.price_series,
                            scope,
                            listed,
                            folder,
                        );
                    }
                    forget(
                        &mut global.drawings,
                        &PriceSeries::default(),
                        scope,
                        listed,
                        folder,
                    );
                }
                for section in answer.sections {
                    if section.set == GLOBAL_SET {
                        global.apply(section, &mut layouts);
                    } else {
                        let build = layouts.entry(layout.clone()).or_default();
                        build.seen_at_ms = at_ms;
                        build.apply(section, &mut global);
                    }
                }
            }
            Document::GlobalSources { scope, json } => {
                let Some(answer) = answer(&json, scope.as_ref(), folder) else {
                    continue;
                };
                if let Some((scope, listed)) = scope.as_ref().zip(answer.listed.as_ref()) {
                    forget(
                        &mut global.drawings,
                        &PriceSeries::default(),
                        scope,
                        listed,
                        folder,
                    );
                }
                for section in answer.sections {
                    global.apply(section, &mut layouts);
                }
            }
            Document::Watchlists { json, complete } => {
                // A list missing from a newer list of all of them was deleted.
                if complete && let Some(ids) = listed(&json, number_id) {
                    watchlists.retain(|id, (_, from, _)| *from != folder || ids.contains(id));
                }
                for list in watchlists_of(&json) {
                    watchlists.insert(list.id.clone(), (at_ms, folder, list));
                }
            }
            Document::Script { id, json } => {
                if let Some((version, script)) = script(&id, &json) {
                    let build = scripts.entry(id).or_default();
                    build.folder = folder;
                    if build.newest.as_ref().is_none_or(|(old, _)| *old <= version) {
                        build.newest = Some((version, script));
                    }
                }
            }
            Document::SavedScripts { json } => {
                // Likewise a script a newer saved list no longer names.
                if let Some(ids) = listed(&json, |script| {
                    script.get("scriptIdPart")?.as_str().map(str::to_owned)
                }) {
                    scripts.retain(|id, build| build.folder != folder || ids.contains(id));
                }
                saved.extend(saved_names(&json));
            }
        }
    }

    let mut layouts: Vec<Layout> = layouts
        .into_iter()
        .filter_map(|(id, build)| layout(id, build))
        .collect();
    layouts.sort_by(|a, b| b.seen_at_ms.cmp(&a.seen_at_ms).then(a.id.cmp(&b.id)));

    let mut watchlists: Vec<(i64, TvWatchlist)> = watchlists
        .into_values()
        .map(|(at_ms, _, list)| (at_ms, list))
        .filter(|(_, list)| list.symbols().next().is_some())
        .collect();
    watchlists.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.cmp(&b.1.name)));

    let mut scripts: Vec<Script> = scripts
        .into_iter()
        .filter_map(|(id, build)| {
            let (_, mut script) = build.newest?;
            if let Some(name) = saved.get(&id) {
                script.name.clone_from(name);
            }
            script.overlay = draws_over_the_price(&script.source);
            Some(script)
        })
        .collect();
    scripts.sort_by_key(|script| script.name.to_lowercase());

    let (drawings, unreadable) = drawn(global.drawings);
    Library {
        global: GlobalDrawings {
            drawings,
            groups: global.groups,
            unreadable,
        },
        layouts,
        watchlists: watchlists.into_iter().map(|(_, list)| list).collect(),
        scripts,
    }
}

#[derive(Default)]
struct GlobalBuild {
    drawings: BTreeMap<String, Filed>,
    groups: BTreeMap<String, TvGroup>,
}

/// Drops the drawings in `scope` that an answer about it does not list. Another folder may be
/// another account's, so an answer speaks only for its own.
fn forget(
    drawings: &mut BTreeMap<String, Filed>,
    price_series: &PriceSeries,
    scope: &Scope,
    listed: &BTreeSet<String>,
    folder: usize,
) {
    drawings.retain(|id, filed| {
        let on_price = filed.on_price(price_series);
        let of = match &scope.of {
            Covered::Market(market) => {
                on_price == Some(true) && filed.market.as_ref() == Some(market)
            }
            Covered::Indicators { .. } => on_price == Some(false),
        };
        listed.contains(id) || !(of && filed.folder == folder && scope.sets.contains(&filed.set))
    });
}

impl LayoutBuild {
    fn apply(&mut self, section: Section, global: &mut GlobalBuild) {
        for (id, mut filed) in section.changes {
            if filed.owner.as_deref() == Some(PRICE_SERIES) {
                self.price_series.named(PRICE_SERIES);
            }
            match &filed.change {
                Change::Drawn(drawing) if drawing.reach == Some(Reach::Global) => {
                    self.drawings.remove(&id);
                    filed.set = GLOBAL_SET.to_owned();
                    global.drawings.insert(id, filed);
                }
                change => {
                    // It is synced globally no longer.
                    if !matches!(change, Change::Deleted) {
                        global.drawings.remove(&id);
                    }
                    self.drawings.insert(id, filed);
                }
            }
        }
        apply_groups(&mut self.groups, section.groups);
    }
}

impl GlobalBuild {
    fn apply(&mut self, section: Section, layouts: &mut BTreeMap<String, LayoutBuild>) {
        for (id, mut filed) in section.changes {
            if let Change::Drawn(drawing) = &mut filed.change {
                drawing.reach = Some(Reach::Global);
            }
            // It is in no one layout any more.
            if !matches!(filed.change, Change::Deleted) {
                for build in layouts.values_mut() {
                    build.drawings.remove(&id);
                }
            }
            filed.set = GLOBAL_SET.to_owned();
            self.drawings.insert(id, filed);
        }
        apply_groups(&mut self.groups, section.groups);
    }
}

fn apply_groups(groups: &mut BTreeMap<String, TvGroup>, changes: Vec<(String, Option<TvGroup>)>) {
    for (id, group) in changes {
        match group {
            Some(group) => groups.insert(id, group),
            None => groups.remove(&id),
        };
    }
}

/// The drawings there are, and how many could not be read.
fn drawn(filed: BTreeMap<String, Filed>) -> (Vec<RawDrawing>, usize) {
    let mut drawings = Vec::new();
    let mut unreadable = 0;
    for filed in filed.into_values() {
        match filed.change {
            Change::Drawn(drawing) => drawings.push(*drawing),
            Change::Unreadable => unreadable += 1,
            Change::Deleted => {}
        }
    }
    (drawings, unreadable)
}

fn layout(id: String, mut build: LayoutBuild) -> Option<Layout> {
    for filed in build.drawings.values_mut() {
        if filed.on_price(&build.price_series) == Some(true)
            && let Change::Drawn(drawing) = &mut filed.change
        {
            drawing.owner = None;
        }
    }
    let (drawings, unreadable) = drawn(build.drawings);
    let (name, grid, charts) = match build.page {
        Some(page) => (Some(page.name), page.grid, page.charts),
        None => {
            let charts = charts_from_drawings(&drawings);
            (None, Grid::square(charts.len()), charts)
        }
    };
    (!charts.is_empty()).then_some(Layout {
        id,
        name,
        grid,
        charts,
        drawings,
        groups: build.groups,
        unreadable,
        seen_at_ms: build.seen_at_ms,
    })
}

/// A chart for each of the markets drawn on most, at the interval most of its drawings were made
/// on. Drawings on indicators do not count: the charts have none.
fn charts_from_drawings(drawings: &[RawDrawing]) -> Vec<LayoutChart> {
    let on_price = || drawings.iter().filter(|drawing| drawing.owner.is_none());
    let mut markets: Vec<(TvSymbol, usize)> = Vec::new();
    for drawing in on_price() {
        match markets
            .iter_mut()
            .find(|(symbol, _)| *symbol == drawing.symbol)
        {
            Some((_, count)) => *count += 1,
            None => markets.push((drawing.symbol.clone(), 1)),
        }
    }
    markets.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    markets
        .into_iter()
        .take(MAX_REBUILT_CHARTS)
        .map(|(symbol, _)| {
            let mut intervals: BTreeMap<&str, usize> = BTreeMap::new();
            for drawing in on_price().filter(|drawing| drawing.symbol == symbol) {
                if interval::timeframe(&drawing.interval).is_some() {
                    *intervals.entry(&drawing.interval).or_default() += 1;
                }
            }
            let interval = intervals
                .into_iter()
                .max_by_key(|(_, count)| *count)
                .map_or_else(|| "D".to_owned(), |(text, _)| text.to_owned());
            LayoutChart {
                symbol,
                interval,
                style: None,
                overlays: Vec::new(),
                studies: Vec::new(),
                tick: None,
                shown: true,
            }
        })
        .collect()
}

/// The layout id assigned to `initData.uid`; empty on a chart that was never saved.
fn embedded_id(html: &str) -> Option<String> {
    let after = &html[html.find("initData.uid")? + "initData.uid".len()..];
    let value = after.trim_start().strip_prefix('=')?.trim_start();
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let id = value[1..].split(quote).next()?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_owned())
}

/// The JSON assigned to `initData.content` in a chart page.
fn embedded_content(html: &str) -> Option<Value> {
    let after = &html[html.find("initData.content")? + "initData.content".len()..];
    let json = after.trim_start().strip_prefix('=')?.trim_start();
    let value: Value = serde_json::Deserializer::from_str(json)
        .into_iter::<Value>()
        .next()?
        .ok()?;
    // Some builds assign the JSON as a string.
    match value {
        Value::String(text) => serde_json::from_str(&text).ok(),
        other => Some(other),
    }
}

fn page(html: &str) -> Option<Page> {
    let content = embedded_content(html)?;
    let name = content.get("name")?.as_str()?.trim().to_owned();
    let stored = content.get("charts")?.as_array()?;
    let price_series = stored
        .iter()
        .flat_map(sources_on)
        .filter(|source| source.get("type").and_then(Value::as_str) == Some("MainSeries"))
        .filter_map(|source| source.get("id")?.as_str())
        .map(str::to_owned)
        .collect();
    let mut charts: Vec<LayoutChart> = stored
        .iter()
        // Every stored chart keeps its place: the grid counts them by it.
        .map(chart)
        .collect();
    if charts.is_empty() {
        return None;
    }
    let code = content.get("layout").and_then(Value::as_str).unwrap_or("s");
    let grid = Grid::of(code, charts.len());
    // A chart is shown when the grid has a place for it.
    for (index, chart) in charts.iter_mut().enumerate() {
        chart.shown = grid.columns.iter().any(|column| column.contains(&index));
    }
    Some(Page {
        name,
        grid,
        charts,
        price_series,
    })
}

/// What a stored chart has on its panes: the price series, its indicators and comparisons.
fn sources_on(chart: &Value) -> impl Iterator<Item = &Value> {
    chart
        .get("panes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pane| pane.get("sources")?.as_array())
        .flatten()
}

fn chart(chart: &Value) -> LayoutChart {
    let sources = sources_on(chart);
    let mut main = None;
    let mut overlays = Vec::new();
    let mut studies = Vec::new();
    for source in sources {
        let kind = source.get("type").and_then(Value::as_str).unwrap_or("");
        let state = source.get("state");
        if kind == "MainSeries" {
            main = Some(source);
            continue;
        }
        if !(kind == "Study" || kind.starts_with("study")) {
            continue;
        }
        let inputs = state.and_then(|state| state.get("inputs"));
        let Some((id, name)) = study_identity(source) else {
            continue;
        };
        if id.starts_with("Overlay@") || id.starts_with("Compare@") {
            let symbol = inputs
                .and_then(|inputs| inputs.get("symbol"))
                .and_then(Value::as_str)
                .and_then(TvSymbol::read);
            if let Some(symbol) = symbol {
                super::library::push_unique(&mut overlays, &symbol);
            }
        } else {
            let length = inputs
                .and_then(|inputs| inputs.get("length"))
                .and_then(Value::as_u64)
                .and_then(|length| u32::try_from(length).ok());
            let source = source
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            studies.push(Study {
                id,
                name,
                length,
                source,
            });
        }
    }
    let state = main.and_then(|main| main.get("state"));
    let text = |key: &str| {
        state
            .and_then(|state| state.get(key))
            .and_then(Value::as_str)
    };
    let number = |key: &str| {
        main.and_then(|main| main.get("formattingDeps"))
            .and_then(|deps| deps.get(key))
            .and_then(Value::as_f64)
            .filter(|value| *value > 0.0)
    };
    LayoutChart {
        symbol: text("symbol")
            .and_then(TvSymbol::read)
            .unwrap_or_else(TvSymbol::unknown),
        interval: text("interval").unwrap_or("D").to_owned(),
        style: state
            .and_then(|state| state.get("style"))
            .and_then(Value::as_i64),
        overlays,
        studies,
        tick: number("pricescale").map(|scale| number("minmov").unwrap_or(1.0) / scale),
        shown: true,
    }
}

/// A study's id without its version, and a name to show.
fn study_identity(source: &Value) -> Option<(String, String)> {
    let meta = source.get("metaInfo");
    let full = match meta {
        Some(Value::String(text)) => text.as_str(),
        Some(object) => object
            .get("fullId")
            .or_else(|| object.get("id"))
            .and_then(Value::as_str)?,
        None => return None,
    };
    // `RSI@tv-basicstudies-274` is version 274 of `RSI@tv-basicstudies`.
    let id = match full.rsplit_once('-') {
        Some((head, version)) if version.chars().all(|c| c.is_ascii_digit()) => head,
        _ => full,
    }
    .to_owned();
    let name = meta
        .and_then(|meta| meta.get("description"))
        .and_then(Value::as_str)
        .map_or_else(
            || id.split('@').next().unwrap_or(&id).to_owned(),
            str::to_owned,
        );
    Some((id, name))
}

/// Reads a drawings response; `None` when it is not JSON with a payload. One asked for on its
/// own holds one set (`payload.sources`), the one `scope` names. A symbol batch holds one for
/// each chart, one the layout shares and the global one; a base batch holds them one level down,
/// under `mainSeries`, beside the drawings on each chart's indicators under `studies`.
fn answer(json: &str, scope: Option<&Scope>, folder: usize) -> Option<Answer> {
    let body: Value = serde_json::from_str(json).ok()?;
    let payload = body.get("payload")?;
    let unnamed = scope.and_then(|scope| scope.sets.first());
    let sets = sets_of(payload, unnamed.map_or("", String::as_str));
    let whole = scope.is_some_and(|scope| {
        body.get("success").and_then(Value::as_bool) == Some(true)
            && is_whole(payload, &sets, scope)
    });
    let of_market = scope.is_some_and(|scope| matches!(scope.of, Covered::Market(_)));
    let ids = |key: &str| -> BTreeSet<String> {
        sets.iter()
            .filter_map(|(_, set)| set.get(key)?.as_object())
            .flatten()
            .filter(|(_, value)| key == "sources" || !value.is_null())
            .map(|(id, _)| id.clone())
            .collect()
    };
    let mut sections: Vec<Section> = sets
        .iter()
        .map(|(set, drawings)| Section {
            set: (*set).to_owned(),
            changes: changes(drawings, set, of_market, folder),
            groups: drawing_groups(drawings),
        })
        .filter(|section| !section.changes.is_empty() || !section.groups.is_empty())
        .collect();
    // A whole answer describes every group of what it lists: one it names and does not describe
    // was deleted, whatever an older answer said of it.
    if whole {
        let described = ids("drawing_groups");
        for section in &mut sections {
            for (_, filed) in &mut section.changes {
                if let Change::Drawn(drawing) = &mut filed.change {
                    drawing.group.take_if(|group| !described.contains(group));
                }
            }
            for group in section
                .groups
                .iter_mut()
                .filter_map(|(_, group)| group.as_mut())
            {
                group.parent.take_if(|parent| !described.contains(parent));
            }
        }
    }
    Some(Answer {
        listed: whole.then(|| ids("sources")),
        sections,
    })
}

/// The sets a payload holds, by name; `unnamed` for one asked for on its own.
fn sets_of<'a>(payload: &'a Value, unnamed: &'a str) -> Vec<(&'a str, &'a Value)> {
    fn keyed(map: &Value) -> impl Iterator<Item = (&str, &Value)> {
        map.as_object()
            .into_iter()
            .flatten()
            .map(|(key, set)| (key.as_str(), set))
    }
    match (payload.get("mainSeries"), payload.get("studies")) {
        (Some(main), Some(studies)) => keyed(main).chain(keyed(studies)).collect(),
        _ if payload.get("sources").is_some() || payload.get("drawing_groups").is_some() => {
            vec![(unnamed, payload)]
        }
        _ => keyed(payload).collect(),
    }
}

/// Whether all of a payload is understood: an answer to `scope` in a shape known here. In any
/// other, a drawing that seems to be missing may only be somewhere this does not look.
fn is_whole(payload: &Value, sets: &[(&str, &Value)], scope: &Scope) -> bool {
    // Nothing but drawings and groups, each by id; a plain value beside them is no listing.
    let is_set = |set: &Value| {
        set.as_object().is_some_and(|set| {
            set.iter().all(|(key, value)| match key.as_str() {
                "sources" | "drawing_groups" => value.is_object(),
                _ => !value.is_object() && !value.is_array(),
            })
        })
    };
    let Some(payload) = payload.as_object() else {
        return false;
    };
    let nested = payload.contains_key("mainSeries") || payload.contains_key("studies");
    let shaped = !nested || (payload.len() == 2 && payload.values().all(Value::is_object));
    shaped
        && sets.iter().all(|(name, set)| {
            is_set(set)
                && (scope.sets.iter().any(|asked| asked == name)
                    || [SHARED_SET, GLOBAL_SET].contains(name))
        })
}

/// The drawing changes of one set.
fn changes(drawings: &Value, set: &str, of_market: bool, folder: usize) -> Vec<(String, Filed)> {
    let Some(sources) = drawings.get("sources").and_then(Value::as_object) else {
        return Vec::new();
    };
    sources
        .iter()
        .filter_map(|(id, source)| {
            let change = match source {
                Value::Null => Change::Deleted,
                // A newer state replaces the older one even when it cannot be read: the older
                // one is no longer what the drawing looks like.
                source => match RawDrawing::read(id, source) {
                    Some(drawing) => Change::Drawn(Box::new(drawing)),
                    None if is_drawing(source) => Change::Unreadable,
                    None => return None,
                },
            };
            let filed = Filed {
                change,
                set: set.to_owned(),
                market: named_symbol(source),
                owner: named_owner(source).map(str::to_owned),
                of_market,
                folder,
            };
            Some((id.clone(), filed))
        })
        .collect()
}

/// The group changes of one set: a group named with `null` was deleted.
fn drawing_groups(drawings: &Value) -> Vec<(String, Option<TvGroup>)> {
    let Some(groups) = drawings.get("drawing_groups").and_then(Value::as_object) else {
        return Vec::new();
    };
    groups
        .iter()
        .filter_map(|(id, group)| {
            if group.is_null() {
                return Some((id.clone(), None));
            }
            let name = group.get("name")?.as_str()?.to_owned();
            let parent = group
                .get("parentId")
                .and_then(Value::as_str)
                .filter(|parent| !parent.is_empty())
                .map(str::to_owned);
            Some((id.clone(), Some(TvGroup { name, parent })))
        })
        .collect()
}

/// Whether a source is a drawing, readable or not (a study kept among them is not).
fn is_drawing(source: &Value) -> bool {
    source
        .get("state")
        .and_then(|state| state.get("type"))
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.starts_with("LineTool"))
}

fn watchlists_of(json: &str) -> Vec<TvWatchlist> {
    let Ok(body) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let lists = match &body {
        Value::Array(lists) => lists.iter().collect(),
        list => vec![list],
    };
    lists.into_iter().filter_map(watchlist).collect()
}

/// The ids a whole listing names. `None` unless it is a list that names something: an error, or
/// the empty answer of a signed-out account, says nothing about what was deleted.
fn listed(json: &str, id: impl Fn(&Value) -> Option<String>) -> Option<BTreeSet<String>> {
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(json) else {
        return None;
    };
    let ids: BTreeSet<String> = entries.iter().filter_map(id).collect();
    (!ids.is_empty()).then_some(ids)
}

fn number_id(list: &Value) -> Option<String> {
    list.get("id")?.as_i64().map(|id| id.to_string())
}

/// A list the account made. The colour-flag lists are not lists of their own.
fn watchlist(list: &Value) -> Option<TvWatchlist> {
    if list.get("type").and_then(Value::as_str) != Some("custom") {
        return None;
    }
    let id = number_id(list)?;
    let name = list.get("name")?.as_str()?.trim().to_owned();
    let mut seen = BTreeSet::new();
    let rows = list
        .get("symbols")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|text| match text.strip_prefix("###") {
            // A section separator carries an invisible character after its title.
            Some(title) => Some(WatchRow::Section(
                title
                    .trim_matches(|c: char| c.is_whitespace() || c == '\u{2064}')
                    .to_owned(),
            )),
            None => TvSymbol::read(text)
                .filter(|symbol| seen.insert(symbol.clone()))
                .map(WatchRow::Market),
        })
        .collect();
    Some(TvWatchlist { id, name, rows })
}

fn version_of(text: &str) -> (u32, u32) {
    let mut parts = text.split('.').map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

fn script(id: &str, json: &str) -> Option<((u32, u32), Script)> {
    let body: Value = serde_json::from_str(json).ok()?;
    let source = body.get("source")?.as_str()?;
    // Protected and invite-only scripts come without readable source.
    if !source.contains("//@version")
        && !source.contains("indicator(")
        && !source.contains("strategy(")
        && !source.contains("study(")
        && !source.contains("library(")
    {
        return None;
    }
    let text = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let version = text("version").unwrap_or("0").to_owned();
    let name = text("scriptName")
        .or_else(|| text("scriptTitle"))
        .unwrap_or("TradingView script")
        .to_owned();
    Some((
        version_of(&version),
        Script {
            id: id.to_owned(),
            name,
            source: source.replace("\r\n", "\n"),
            version,
            // Worked out once it is known to be the newest.
            overlay: false,
        },
    ))
}

/// Whether a script declares that it draws over the price.
fn draws_over_the_price(source: &str) -> bool {
    compiler::compile(source, Limits::default(), &NoLibraries)
        .declaration
        .overlay
}

fn saved_names(json: &str) -> Vec<(String, String)> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let id = entry.get("scriptIdPart")?.as_str()?;
            let name = entry.get("scriptName")?.as_str()?.trim();
            (id.starts_with("USER;") && !name.is_empty()).then(|| (id.to_owned(), name.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tradingview::fixtures;

    #[test]
    fn a_layout_page_gives_its_charts_overlays_studies_and_grid() {
        let found = library(fixtures::documents());
        let layout = &found.layouts[0];
        assert_eq!(layout.name.as_deref(), Some("Majors"));
        assert_eq!(layout.grid.columns, [[0], [1]], "side by side");
        assert_eq!(layout.charts.len(), 3, "the hidden third chart is kept");
        assert_eq!(layout.shown_charts().count(), 2);
        let first = &layout.charts[0];
        assert_eq!(first.symbol.as_str(), "BINANCE:BTCUSDT");
        assert_eq!(first.interval, "5");
        assert_eq!(first.tick, Some(0.01));
        assert_eq!(first.overlays[0].as_str(), "OKX:ETHUSDT");
        assert_eq!(first.studies[0].id, "RSI@tv-basicstudies");
        assert_eq!(first.studies[0].length, Some(14));
    }

    #[test]
    fn a_drawing_names_the_indicator_whose_pane_it_is_on() {
        use fixtures::{on_pane, sharing, trend_line};
        let mut inside = trend_line("inside");
        inside
            .as_object_mut()
            .expect("an entry")
            .remove("ownerSource");
        inside["state"]["ownerSource"] = "rsi1".into();
        let drawings = [
            trend_line("price"),
            on_pane(trend_line("pane"), "rsi1"),
            inside,
            // Only drawings on the price chart are ever synced.
            on_pane(sharing(trend_line("synced"), 1), "older"),
        ];
        let own = |id: &str| Some(id.to_owned());
        let mut documents = vec![
            fixtures::layout_page("Ab", 10),
            fixtures::sources("Ab", 20, &drawings),
        ];
        assert_eq!(
            owners(documents.clone()),
            [
                ("inside".to_owned(), own("rsi1")),
                ("pane".to_owned(), own("rsi1")),
                ("price".to_owned(), None),
                ("synced".to_owned(), None),
            ]
        );
        assert_eq!(
            library(documents.clone()).layouts[0].charts[0].studies[0].source,
            "rsi1"
        );

        // A layout from before every price series was called the same names its own.
        if let Document::LayoutPage { html } = &mut documents[0].document {
            *html = html.replace("_seriesId", "older");
        }
        documents.push(fixtures::sources(
            "Ab",
            30,
            &[on_pane(trend_line("old-price"), "older")],
        ));
        let owners = owners(documents);
        assert!(
            owners.contains(&("old-price".to_owned(), None)),
            "{owners:?}"
        );
        assert!(
            owners.contains(&("pane".to_owned(), own("rsi1"))),
            "{owners:?}"
        );
    }

    /// An answer a chart asked for, complete for `of`, with these drawings.
    fn answered(at_ms: i64, of: Option<Covered>, drawings: &[serde_json::Value]) -> Fetched {
        let mut fetched = fixtures::sources("Ab", at_ms, drawings);
        if let Document::Sources { scope, .. } = &mut fetched.document {
            *scope = of.map(|of| Scope {
                sets: vec!["1".to_owned()],
                of,
            });
        }
        fetched
    }

    fn btc() -> Option<Covered> {
        TvSymbol::read("BINANCE:BTCUSDT").map(Covered::Market)
    }

    fn on_indicators(price_series: &str) -> Option<Covered> {
        Some(Covered::Indicators {
            besides: vec![price_series.to_owned()],
        })
    }

    /// Each drawing's id and the indicator it is on.
    fn owners(documents: Vec<Fetched>) -> Vec<(String, Option<String>)> {
        library(documents)
            .layouts
            .iter()
            .flat_map(|layout| &layout.drawings)
            .map(|drawing| (drawing.id.clone(), drawing.owner.clone()))
            .collect()
    }

    /// Before every price series was called the same, a layout's had an id of its own. Without
    /// the layout's page, the address that asks for the drawings on indicators still names it.
    #[test]
    fn an_old_layouts_price_drawings_are_known_without_its_page() {
        use fixtures::{on_pane, trend_line};
        let price = || on_pane(trend_line("price"), "id6k4X");
        let pane = || on_pane(trend_line("pane"), "VdFnq7");
        let on_price = ("price".to_owned(), None);
        let on_rsi = ("pane".to_owned(), Some("VdFnq7".to_owned()));
        for documents in [
            vec![
                answered(1, btc(), &[price()]),
                answered(2, on_indicators("id6k4X"), &[pane()]),
            ],
            vec![
                answered(1, on_indicators("id6k4X"), &[pane()]),
                answered(2, btc(), &[price()]),
            ],
            // Another chart's is named, and what the answer was about tells.
            vec![
                answered(1, on_indicators("Vb2"), &[pane()]),
                answered(2, btc(), &[price()]),
            ],
            // The address is all that names it: what the drawing came with says nothing.
            vec![
                answered(1, None, &[price()]),
                answered(2, on_indicators("id6k4X"), &[pane()]),
            ],
        ] {
            assert_eq!(owners(documents), [on_rsi.clone(), on_price.clone()]);
        }
        // Nothing names it: an answer about a market holds what is on the price chart.
        let alone = vec![answered(1, btc(), &[price()])];
        assert_eq!(owners(alone), [on_price]);
        // In a layout of today the price series is known, and another owner is an indicator.
        let today = vec![answered(1, btc(), &[trend_line("today"), pane()])];
        assert_eq!(owners(today), [on_rsi, ("today".to_owned(), None)]);
    }

    #[test]
    fn a_page_that_names_no_price_series_does_not_make_its_drawings_an_indicators() {
        use fixtures::{on_pane, trend_line};
        let price = || on_pane(trend_line("price"), "id6k4X");
        let with_page = |page: Fetched| {
            owners(vec![page, answered(2, btc(), &[price()])])
                .remove(0)
                .1
        };
        // One that names them all does: this owner is none of them.
        let page = fixtures::layout_page("Ab", 1);
        assert_eq!(with_page(page.clone()).as_deref(), Some("id6k4X"));
        let mut silent = page;
        if let Document::LayoutPage { html } = &mut silent.document {
            *html = html.replace(r#""id":"_seriesId","#, "");
            assert!(!html.contains("_seriesId"), "{html}");
        }
        assert_eq!(with_page(silent), None);
    }

    #[test]
    fn an_answer_about_indicators_leaves_an_old_layouts_price_drawings() {
        use fixtures::{on_pane, trend_line};
        let price = |id: &str| on_pane(trend_line(id), "id6k4X");
        let then = |later: Fetched| {
            let pane = on_pane(trend_line("pane"), "VdFnq7");
            vec![
                answered(1, btc(), &[price("price"), price("gone")]),
                answered(2, on_indicators("id6k4X"), &[pane]),
                later,
            ]
        };
        let ids = |documents: Vec<Fetched>| -> Vec<String> {
            owners(documents).into_iter().map(|(id, _)| id).collect()
        };
        // Nothing is on an indicator any more.
        let none = answered(3, on_indicators("id6k4X"), &[]);
        assert_eq!(ids(then(none)), ["gone", "price"]);
        // An answer about the market speaks for the price drawings, and only for them.
        let market = answered(3, btc(), &[price("price")]);
        assert_eq!(ids(then(market)), ["pane", "price"]);
    }

    #[test]
    fn a_layout_is_not_rebuilt_from_drawings_on_indicators() {
        use fixtures::{drawing, on_pane, trend_line};
        let on_eth = |id: &str| {
            let points = &[(0, 30.0), (1, 40.0)];
            let none = serde_json::json!({"interval": "5"});
            on_pane(
                drawing(id, "LineToolTrendLine", "BINANCE:ETHUSDT", none, points),
                "rsi1",
            )
        };
        let found = library(vec![fixtures::sources(
            "Ab",
            1,
            &[trend_line("a"), on_eth("b"), on_eth("c")],
        )]);
        let layout = &found.layouts[0];
        let markets: Vec<&str> = layout.charts.iter().map(|c| c.symbol.as_str()).collect();
        assert_eq!(markets, ["BINANCE:BTCUSDT"]);
        assert_eq!(
            layout.drawings.len(),
            3,
            "the preview says they are left out"
        );
        let alone = library(vec![fixtures::sources("Ab", 1, &[on_eth("b")])]);
        assert!(alone.layouts.is_empty(), "no chart to open");
    }

    #[test]
    fn a_script_says_whether_it_draws_over_the_price() {
        let overlay = |declaration: &str| {
            let source = format!("//@version=6\n{declaration}\nplot(close)\n");
            let found = library(vec![Fetched {
                at_ms: 1,
                folder: 0,
                document: Document::Script {
                    id: "USER;a".into(),
                    json: serde_json::json!({"version": "1.0", "source": source}).to_string(),
                },
            }]);
            found.scripts[0].overlay
        };
        assert!(overlay(r#"indicator("Bands", overlay = true)"#));
        assert!(!overlay(r#"indicator("Bands")"#));
    }

    #[test]
    fn a_newer_response_replaces_and_deletes_drawings() {
        let found = library(fixtures::documents());
        let ids: Vec<&str> = found.layouts[0]
            .drawings
            .iter()
            .map(|drawing| drawing.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["line", "rect"],
            "`gone` was deleted by the later delta"
        );
        assert_eq!(found.layouts[0].drawings[0].points[1].price, 120.0);
    }

    #[test]
    fn a_batch_gives_the_drawings_of_every_set_in_it() {
        use fixtures::{by_id, sharing, trend_line};
        let set = |id: &str, mode| serde_json::json!({"sources": by_id(&[sharing(trend_line(id), mode)])});
        let mut global = set("global", 2);
        global["drawing_groups"] = serde_json::json!({"g": {"name": "Everywhere"}});
        let symbol = serde_json::json!({
            "1": set("own", 0),
            "_shared": set("shared", 1),
            "UserSync": global,
        });
        let base = serde_json::json!({
            "mainSeries": {"_shared": set("base", 1)},
            "studies": {"1": set("on-study", 0)},
        });
        let found = library(vec![
            fixtures::layout_response("Ab", 1, symbol),
            fixtures::layout_response("Ab", 2, base),
        ]);
        let ids = |drawings: &[RawDrawing]| -> Vec<String> {
            drawings.iter().map(|drawing| drawing.id.clone()).collect()
        };
        assert_eq!(
            ids(&found.layouts[0].drawings),
            ["base", "on-study", "own", "shared"]
        );
        assert_eq!(ids(&found.global.drawings), ["global"]);
        assert_eq!(found.global.groups["g"].name, "Everywhere");
    }

    #[test]
    fn a_newer_answer_drops_what_it_no_longer_lists() {
        use fixtures::{by_id, sharing, trend_line};
        const MARKET: &str = "BINANCE:BTCUSDT";
        let answer = |at_ms, sets: &[&str], of: Covered, payload: serde_json::Value| {
            let mut fetched = fixtures::layout_response("Ab", at_ms, payload);
            if let Document::Sources { scope, .. } = &mut fetched.document {
                let sets = sets.iter().map(|set| (*set).to_owned()).collect();
                *scope = Some(Scope { sets, of });
            }
            fetched
        };
        let market = || Covered::Market(TvSymbol::read(MARKET).expect("a symbol"));
        let listing =
            |drawings: &[serde_json::Value]| serde_json::json!({"sources": by_id(drawings)});
        let mut on_pane = trend_line("on-pane");
        on_pane["ownerSource"] = "abc123".into();
        let mut elsewhere = trend_line("other-market");
        elsewhere["symbol"] = "BINANCE:ETHUSDT".into();
        let before = || {
            vec![
                answer(
                    1,
                    &["1"],
                    market(),
                    listing(&[trend_line("kept"), trend_line("deleted"), on_pane.clone()]),
                ),
                answer(
                    2,
                    &["1"],
                    Covered::Market(TvSymbol::read("BINANCE:ETHUSDT").expect("a symbol")),
                    listing(&[elsewhere.clone()]),
                ),
                answer(
                    3,
                    &[SHARED_SET],
                    market(),
                    listing(&[trend_line("unshared")]),
                ),
                answer(
                    4,
                    &[GLOBAL_SET],
                    market(),
                    listing(&[sharing(trend_line("global"), 2)]),
                ),
            ]
        };
        let after = |later: Fetched| -> Vec<String> {
            let mut documents = before();
            documents.push(later);
            let found = library(documents);
            let mut ids: Vec<String> = found
                .layouts
                .iter()
                .flat_map(|layout| &layout.drawings)
                .chain(&found.global.drawings)
                .map(|drawing| drawing.id.clone())
                .collect();
            ids.sort();
            ids
        };
        let all = [
            "deleted",
            "global",
            "kept",
            "on-pane",
            "other-market",
            "unshared",
        ];
        // A batch answers for the chart, the layout's shared set and the global one, and lists
        // none of the sets that are empty.
        let batch = |at_ms| {
            answer(
                at_ms,
                &["1", SHARED_SET, GLOBAL_SET],
                market(),
                serde_json::json!({"1": listing(&[trend_line("kept")])}),
            )
        };
        assert_eq!(after(batch(9)), ["kept", "on-pane", "other-market"]);
        assert_eq!(
            after(answer(
                9,
                &["1"],
                Covered::Indicators {
                    besides: vec![PRICE_SERIES.to_owned()]
                },
                serde_json::json!({})
            )),
            all.map(str::to_owned)
                .into_iter()
                .filter(|id| id != "on-pane")
                .collect::<Vec<_>>()
        );
        // A drawing that names its market only in its settings is spoken for like any other.
        let mut nested = trend_line("nested");
        nested.as_object_mut().expect("an entry").remove("symbol");
        let mut documents = before();
        documents.push(answer(5, &["1"], market(), listing(&[nested])));
        documents.push(batch(9));
        let found = library(documents);
        assert!(found.layouts[0].drawings.iter().all(|d| d.id != "nested"));
        // One listed in a form that is no drawing is not left out.
        let odd = serde_json::json!({"1": {"sources": {"deleted": {"state": {}}}}});
        assert_eq!(
            after(answer(9, &["1", SHARED_SET, GLOBAL_SET], market(), odd)),
            ["deleted", "on-pane", "other-market"]
        );
        // Nothing is dropped on the word of an answer that is not understood whole.
        for payload in [
            serde_json::json!({"1": {"sources": []}}),
            serde_json::json!({"1": {"sources": null}}),
            serde_json::json!({"1": []}),
            serde_json::json!({"1": {"drawings": {}}}),
            serde_json::json!({"1": {}, "_shared": {"drawing_groups": []}}),
            serde_json::json!({"elsewhere": {}}),
            serde_json::json!({"sources": {}, "drawing_groups": []}),
            serde_json::json!({"mainSeries": {}, "studies": []}),
        ] {
            let asked = ["1", SHARED_SET, GLOBAL_SET];
            let unread = answer(9, &asked, market(), payload.clone());
            assert_eq!(after(unread), all, "{payload}");
        }
        // An answer from another folder, which may be another account's, and one that failed.
        let mut other = batch(9);
        other.folder = 1;
        assert_eq!(after(other), all);
        let mut failed = batch(9);
        if let Document::Sources { json, .. } = &mut failed.document {
            *json = r#"{"success":false,"payload":{}}"#.into();
        }
        assert_eq!(after(failed), all);
    }

    #[test]
    fn a_newer_answer_takes_away_the_groups_it_no_longer_describes() {
        use fixtures::{by_id, trend_line};
        let mut line = trend_line("a");
        line["groupId"] = "inner".into();
        let answer = |at_ms, groups: serde_json::Value| {
            let payload =
                serde_json::json!({"sources": by_id(&[line.clone()]), "drawing_groups": groups});
            let mut fetched = fixtures::layout_response("Ab", at_ms, payload);
            if let Document::Sources { scope, .. } = &mut fetched.document {
                *scope = Some(Scope {
                    sets: vec!["1".to_owned()],
                    of: Covered::Market(TvSymbol::read("BINANCE:BTCUSDT").expect("a symbol")),
                });
            }
            fetched
        };
        let both = serde_json::json!({
            "inner": {"name": "Inner", "parentId": "outer"},
            "outer": {"name": "Outer"},
        });
        let after = |later| {
            let found = library(vec![answer(1, both.clone()), answer(2, later)]);
            let layout = &found.layouts[0];
            let group = layout.drawings[0].group.clone();
            let parent = group
                .as_ref()
                .and_then(|group| layout.groups.get(group)?.parent.clone());
            (group, parent)
        };
        let inner = Some("inner".to_owned());
        assert_eq!(
            after(both.clone()),
            (inner.clone(), Some("outer".to_owned()))
        );
        // The group around it was deleted, then the drawing's own.
        let alone = serde_json::json!({"inner": {"name": "Inner", "parentId": "outer"}});
        assert_eq!(after(alone), (inner, None));
        assert_eq!(after(serde_json::json!({})), (None, None));
    }

    #[test]
    fn a_layout_with_only_drawings_is_rebuilt_from_them() {
        let found = library(vec![fixtures::sources(
            "Xy",
            5,
            &[fixtures::trend_line("a")],
        )]);
        let layout = &found.layouts[0];
        assert!(layout.is_rebuilt());
        assert_eq!(layout.charts[0].symbol.as_str(), "BINANCE:BTCUSDT");
        assert_eq!(layout.charts[0].interval, "60");
    }

    #[test]
    fn watchlists_keep_sections_and_skip_flag_lists() {
        let found = library(fixtures::documents());
        assert_eq!(found.watchlists.len(), 1);
        let rows = &found.watchlists[0].rows;
        assert_eq!(rows[0], WatchRow::Section("Crypto".into()));
        assert_eq!(rows.len(), 3, "the repeated market is listed once");
    }

    #[test]
    fn the_newest_version_of_a_script_wins_and_takes_its_saved_name() {
        let found = library(fixtures::documents());
        assert_eq!(found.scripts.len(), 1);
        assert_eq!(found.scripts[0].name, "My bands");
        assert_eq!(found.scripts[0].version, "12.0");
    }

    #[test]
    fn broken_documents_contribute_nothing() {
        let broken = |document| Fetched {
            at_ms: 1,
            folder: 0,
            document,
        };
        let found = library(vec![
            broken(Document::LayoutPage {
                html: r#"initData.uid = "a"; initData.content = {nope"#.into(),
            }),
            broken(Document::Sources {
                layout: "a".into(),
                scope: None,
                json: "[]".into(),
            }),
            broken(Document::Watchlists {
                complete: true,
                json: "null".into(),
            }),
            broken(Document::Script {
                id: "USER;1".into(),
                json: r#"{"source":"hidden"}"#.into(),
            }),
        ]);
        assert!(found.is_empty());
    }

    #[test]
    fn a_chart_that_cannot_be_a_market_keeps_its_place_in_the_grid() {
        let html = r#"initData.uid = "Cd"; initData.content = {"name": "S", "layout": "2h",
            "charts": [
              {"panes": [{"sources": [{"type": "MainSeries",
                  "state": {"symbol": "BINANCE:BTCUSDT/BINANCE:ETHUSDT"}}]}]},
              {"panes": [{"sources": [{"type": "MainSeries", "state": {"symbol": "NASDAQ:AAPL"}}]}]},
              {"panes": [{"sources": [{"type": "MainSeries", "state": {"symbol": "NASDAQ:MSFT"}}]}]}
            ]};"#;
        let found = library(vec![Fetched {
            at_ms: 1,
            folder: 0,
            document: Document::LayoutPage { html: html.into() },
        }]);
        let shown: Vec<bool> = found.layouts[0].charts.iter().map(|c| c.shown).collect();
        assert_eq!(shown, [true, true, false]);
        assert!(found.layouts[0].charts[0].symbol.is_expression());
    }

    #[test]
    fn a_newer_state_that_cannot_be_read_replaces_the_older_one_and_is_counted() {
        let mut broken = fixtures::trend_line("a");
        broken["state"]["points"] = serde_json::json!([{"price": 1.0}]);
        let found = library(vec![
            fixtures::sources(
                "Ab",
                1,
                &[fixtures::trend_line("a"), fixtures::trend_line("b")],
            ),
            fixtures::sources("Ab", 2, &[broken]),
        ]);
        let layout = &found.layouts[0];
        assert_eq!((layout.drawings.len(), layout.unreadable), (1, 1));
    }

    #[test]
    fn a_rebuilt_layout_shows_only_the_markets_drawn_on_most() {
        let drawings: Vec<serde_json::Value> = (0..9)
            .map(|index| {
                fixtures::drawing(
                    &format!("d{index}"),
                    "LineToolHorzLine",
                    &format!("X:M{}USD", index.min(7)),
                    serde_json::json!({}),
                    &[(0, 1.0)],
                )
            })
            .collect();
        let found = library(vec![fixtures::sources("Ab", 1, &drawings)]);
        let layout = &found.layouts[0];
        assert_eq!(layout.charts.len(), 4);
        assert_eq!(layout.charts[0].symbol.as_str(), "X:M7USD", "two drawings");
        assert_eq!(layout.drawings.len(), 9, "none is lost");
    }

    #[test]
    fn what_a_newer_listing_no_longer_names_was_deleted() {
        let lists = |at_ms, complete, json: serde_json::Value| Fetched {
            at_ms,
            folder: 0,
            document: Document::Watchlists {
                json: json.to_string(),
                complete,
            },
        };
        let saved = |at_ms, json: serde_json::Value| Fetched {
            at_ms,
            folder: 0,
            document: Document::SavedScripts {
                json: json.to_string(),
            },
        };
        let list = |id: i64| {
            serde_json::json!({"id": id, "type": "custom", "name": format!("L{id}"),
                               "symbols": ["BINANCE:BTCUSDT"]})
        };
        let names = |extra: Vec<Fetched>| {
            let mut documents = fixtures::documents();
            documents.extend(extra);
            let found = library(documents);
            (
                found
                    .watchlists
                    .iter()
                    .map(|l| l.name.clone())
                    .collect::<Vec<_>>(),
                found.scripts.len(),
            )
        };

        let gone = names(vec![
            lists(100, true, serde_json::json!([list(9)])),
            saved(
                100,
                serde_json::json!([{"scriptIdPart": "USER;other", "scriptName": "o"}]),
            ),
        ]);
        assert_eq!(gone, (vec!["L9".to_owned()], 0));

        // Another folder's listing, which may be another account's, deletes nothing here.
        let mut other = lists(100, true, serde_json::json!([list(9)]));
        other.folder = 1;
        assert_eq!(
            names(vec![other]),
            (vec!["L9".to_owned(), "Coins".to_owned()], 1)
        );

        // One list on its own, an error and a signed-out account's nothing delete nothing.
        let kept = names(vec![
            lists(100, false, serde_json::json!(list(9))),
            lists(101, true, serde_json::json!({"detail": "sign in"})),
            lists(102, true, serde_json::json!([])),
            saved(103, serde_json::json!([])),
        ]);
        assert_eq!(kept, (vec!["L9".to_owned(), "Coins".to_owned()], 1));
    }
}
