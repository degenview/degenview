//! What an import does: the person's choice of what to bring over and of which market each
//! TradingView symbol becomes ([`Mappings`]), turned into the layouts, watchlists and scripts to
//! add ([`Plan`]) and everything that is left out of them ([`LeftOut`]). Building a plan changes
//! nothing; the preview shows it and the host applies it.

mod drawings;
mod layout;
mod mapping;

pub use drawings::{PlannedGlobal, PlannedShared};

pub use mapping::{Mappings, Market, Match, Unmatched, Usage};

use super::library::{Library, StudyKind, WatchRow};
use crate::model::ChartSyncSettings;
use crate::model::pine::script_name;
use crate::model::tradingview::TvSymbol;
use crate::model::tradingview::drawing::RawDrawing;
use crate::model::tradingview::placement::Spot;
use crate::model::watchlist::{MAX_NAME_CHARS, Watchlist, WatchlistInstrument};
use crate::model::{ChartAppearance, PersistedChart};
use degenview_chart_core::grid::ChartColumn;
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The prices worked out for [`Selection::spots`]; `None` is a spot that has none.
pub type Placements = HashMap<Spot, Option<f64>>;

/// What to bring over.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Selection {
    pub layouts: BTreeSet<String>,
    pub watchlists: BTreeSet<String>,
    pub scripts: BTreeSet<String>,
    /// What a layout's charts without a usable interval open on, when the person picked.
    pub fallbacks: BTreeMap<String, Timeframe>,
}

impl Selection {
    /// Everything found.
    pub fn all(library: &Library) -> Self {
        Self {
            layouts: library.layouts.iter().map(|l| l.id.clone()).collect(),
            watchlists: library.watchlists.iter().map(|l| l.id.clone()).collect(),
            scripts: library.scripts.iter().map(|s| s.id.clone()).collect(),
            fallbacks: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.layouts.is_empty() && self.watchlists.is_empty() && self.scripts.is_empty()
    }

    /// The choice for a library read again: what was left out of `before` stays out, and what is
    /// new comes in.
    pub fn carried_to(&self, before: &Library, after: &Library) -> Self {
        let mut next = Self::all(after);
        for layout in &before.layouts {
            if !self.layouts.contains(&layout.id) {
                next.layouts.remove(&layout.id);
            }
        }
        for list in &before.watchlists {
            if !self.watchlists.contains(&list.id) {
                next.watchlists.remove(&list.id);
            }
        }
        for script in &before.scripts {
            if !self.scripts.contains(&script.id) {
                next.scripts.remove(&script.id);
            }
        }
        next.fallbacks.clone_from(&self.fallbacks);
        next
    }

    /// Every market the chosen layouts and watchlists name, with what uses it, in the order they
    /// are met.
    /// The places the chosen layouts' drawings need worked out, now that markets are known.
    pub fn spots(&self, library: &Library, mappings: &Mappings) -> Vec<Spot> {
        library
            .layouts
            .iter()
            .filter(|layout| self.layouts.contains(&layout.id))
            .flat_map(|layout| &layout.drawings)
            .chain(self.global(library))
            .filter_map(|raw| Spot::of(raw, mappings.market(&raw.symbol)?))
            .collect()
    }

    /// The globally synced drawings that come along: they belong to no layout, and show once any
    /// is imported.
    fn global<'a>(&self, library: &'a Library) -> &'a [RawDrawing] {
        let any = library
            .layouts
            .iter()
            .any(|layout| self.layouts.contains(&layout.id));
        if any { &library.global.drawings } else { &[] }
    }

    pub fn symbols(&self, library: &Library) -> Vec<(TvSymbol, Usage)> {
        let mut order: Vec<TvSymbol> = Vec::new();
        let mut usage: BTreeMap<TvSymbol, Usage> = BTreeMap::new();
        let mut count = |symbol: &TvSymbol, add: fn(&mut Usage)| {
            if !usage.contains_key(symbol) {
                order.push(symbol.clone());
            }
            add(usage.entry(symbol.clone()).or_default());
        };
        for layout in &library.layouts {
            if !self.layouts.contains(&layout.id) {
                continue;
            }
            for chart in layout.shown_charts() {
                count(&chart.symbol, |u| u.charts += 1);
                for overlay in &chart.overlays {
                    count(overlay, |u| u.charts += 1);
                }
            }
            for drawing in &layout.drawings {
                count(&drawing.symbol, |u| u.drawings += 1);
            }
        }
        for drawing in self.global(library) {
            count(&drawing.symbol, |u| u.drawings += 1);
        }
        for list in &library.watchlists {
            if self.watchlists.contains(&list.id) {
                for symbol in list.symbols() {
                    count(symbol, |u| u.watchlists += 1);
                }
            }
        }
        order
            .into_iter()
            .map(|symbol| {
                let used = usage.get(&symbol).copied().unwrap_or_default();
                (symbol, used)
            })
            .collect()
    }
}

/// The names already in use, which an import never takes over.
#[derive(Clone, Debug, Default)]
pub struct Taken {
    pub layouts: Vec<String>,
    pub watchlists: Vec<String>,
    pub scripts: Vec<String>,
    /// The ids of the shared drawings here, and of those deleted.
    pub drawings: HashSet<u64>,
}

/// What an import added.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Summary {
    /// `(id, name)` of each saved layout.
    pub layouts: Vec<(u64, String)>,
    pub drawings: usize,
    /// The names of the watchlists and scripts added.
    pub watchlists: Vec<String>,
    pub scripts: Vec<String>,
    pub failures: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub layouts: Vec<PlannedLayout>,
    pub watchlists: Vec<PlannedWatchlist>,
    pub scripts: Vec<PlannedScript>,
    pub global: PlannedGlobal,
}

impl Plan {
    pub fn drawing_count(&self) -> usize {
        let layouts: usize = self.layouts.iter().map(|layout| layout.drawings).sum();
        layouts + self.global.drawings.len()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedLayout {
    pub source_id: String,
    pub name: String,
    /// The layout's shared timeframe; a chart on another interval carries its own.
    pub timeframe: Timeframe,
    /// Set when a chart's TradingView interval could not be kept.
    pub fallback: Option<Fallback>,
    pub charts: Vec<PersistedChart>,
    pub columns: Vec<ChartColumn>,
    /// Applied scripts of the account's own: `(chart id, instance id, TradingView script id)`.
    pub own_scripts: Vec<(u64, u64, String)>,
    /// All its drawings, those synced in the layout included.
    pub drawings: usize,
    pub shared: Vec<PlannedShared>,
    pub left_out: Vec<LeftOut>,
}

/// The timeframe charts open on whose TradingView interval has no timeframe here, or none their
/// market serves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fallback {
    pub timeframe: Timeframe,
    /// What all those charts' markets serve, for the person to pick from.
    pub choices: Vec<Timeframe>,
}

impl PlannedLayout {
    /// How many drawings `chart` holds or will show of those synced in the layout.
    pub fn drawings_on(&self, chart: &PersistedChart) -> usize {
        let market = InstrumentId::new(chart.source, &chart.symbol).key();
        let synced = self.shared.iter().filter(|shared| shared.market == market);
        chart.drawings.count() + synced.count()
    }

    /// The timeframes the charts open on, each once, in chart order.
    pub fn intervals(&self) -> Vec<Timeframe> {
        let mut intervals = Vec::new();
        for chart in &self.charts {
            let timeframe = chart.timeframe.unwrap_or(self.timeframe);
            if !intervals.contains(&timeframe) {
                intervals.push(timeframe);
            }
        }
        intervals
    }

    /// What the saved layout links: timeframes only where every chart is on the shared one.
    pub fn sync(&self) -> ChartSyncSettings {
        ChartSyncSettings {
            timeframe: self.charts.iter().all(|chart| chart.timeframe.is_none()),
            relinked: false,
            ..ChartSyncSettings::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedWatchlist {
    pub source_id: String,
    pub list: Watchlist,
    pub markets: usize,
    pub left_out: Vec<LeftOut>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedScript {
    pub source_id: String,
    pub name: String,
    pub source: String,
}

/// Something TradingView has that the import does not bring over, or changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LeftOut {
    /// An interval the chart's market has no candles for.
    Unserved {
        source: DataSource,
        timeframe: Timeframe,
    },
    /// A layout none of whose charts has a market.
    NoChart,
    /// The charts of a market with no match.
    Chart { symbol: TvSymbol, count: usize },
    /// The same, in a layout where no chart has one: the chart opens on the market most of the
    /// layout's drawings are on.
    StandIn {
        symbol: TvSymbol,
        source: DataSource,
        market: String,
    },
    /// A compared market with no match.
    Comparison(TvSymbol),
    /// Drawings on a market with no match.
    DrawingsOfMarket { symbol: TvSymbol, count: usize },
    /// Drawings of a kind DegenView has no tool for.
    DrawingsOfTool { class: String, count: usize },
    /// Pictures, which TradingView keeps on its servers.
    Pictures(usize),
    /// Positions whose distances cannot be worked out.
    PositionsWithoutPriceStep(usize),
    /// Drawings whose points do not make their shape.
    BrokenDrawings(usize),
    /// Drawings whose text was cut to DegenView's limit.
    CutText(usize),
    /// Different indicators of one name; nearly always one.
    Indicator { name: String, count: usize },
    /// Different indicators whose names are not known, by whose they are.
    UnnamedIndicators(StudyKind, usize),
    /// Different indicators of one name, brought over with DegenView's settings, not TradingView's.
    IndicatorSettings { name: String, count: usize },
    /// Charts TradingView keeps but its grid does not show.
    HiddenCharts(usize),
    /// A chart type DegenView does not draw.
    ChartStyle,
    /// An interval that is not a length of time (ticks, ranges).
    Interval(String),
    /// A watchlist's markets with no match.
    Markets(usize),
    /// A watchlist none of whose symbols has a market.
    NoMarket,
    /// Symbols that became a market the list already has.
    SameMarket(usize),
    /// Symbols past what a watchlist holds.
    ListFull(usize),
    /// Fibonacci or Gann drawings brought over with DegenView's levels.
    DefaultLevels(usize),
    /// Drawings pinned to a place on the screen.
    Pinned(usize),
    /// Posts brought over at a height worked out from the candles around them.
    PostsEstimated(usize),
    /// Posts whose height is still being worked out.
    PostsPlacing(usize),
    /// Posts whose height could not be worked out.
    PostsUnplaced(usize),
    /// Anchored VWAPs whose percentage bands are off.
    PercentBands(usize),
    /// Drawings hidden in TradingView, which come over hidden.
    HiddenDrawings(usize),
    /// Drawings TradingView does not show on the interval their chart opens on.
    HiddenOnInterval(usize),
    /// Drawings brought over onto a market their chart does not open on: they show once it is
    /// switched to that market.
    OtherMarket {
        source: DataSource,
        symbol: String,
        count: usize,
    },
    /// Drawings synced in the layout, which stay so.
    SyncedInLayout(usize),
    /// Globally synced drawings imported before, or deleted since.
    AlreadyHere(usize),
}

impl LeftOut {
    /// Whether the thing still comes over, only not as it was, rather than not at all.
    pub fn is_change(&self) -> bool {
        match self {
            Self::StandIn { .. }
            | Self::CutText(_)
            | Self::IndicatorSettings { .. }
            | Self::ChartStyle
            | Self::Interval(_)
            | Self::Unserved { .. }
            | Self::SameMarket(_)
            | Self::DefaultLevels(_)
            | Self::OtherMarket { .. }
            | Self::SyncedInLayout(_)
            | Self::AlreadyHere(_)
            | Self::HiddenDrawings(_)
            | Self::HiddenOnInterval(_)
            | Self::PostsEstimated(_)
            | Self::PostsPlacing(_)
            | Self::PercentBands(_) => true,
            Self::NoChart
            | Self::Chart { .. }
            | Self::Comparison(_)
            | Self::DrawingsOfMarket { .. }
            | Self::DrawingsOfTool { .. }
            | Self::Pictures(_)
            | Self::PositionsWithoutPriceStep(_)
            | Self::BrokenDrawings(_)
            | Self::Indicator { .. }
            | Self::UnnamedIndicators(..)
            | Self::HiddenCharts(_)
            | Self::Markets(_)
            | Self::NoMarket
            | Self::ListFull(_)
            | Self::Pinned(_)
            | Self::PostsUnplaced(_) => false,
        }
    }
}

/// The plan for `selection`. `base` is the look a new chart gets here.
pub fn plan(
    library: &Library,
    selection: &Selection,
    mappings: &Mappings,
    placements: &Placements,
    taken: &Taken,
    base: &ChartAppearance,
) -> Plan {
    let mut script_names: HashSet<String> = taken
        .scripts
        .iter()
        .map(|name| script_name::key(name))
        .collect();
    let scripts: Vec<PlannedScript> = library
        .scripts
        .iter()
        .filter(|script| selection.scripts.contains(&script.id))
        .map(|script| {
            // Named as the library will name it.
            let base = script_name::portable(&script.name)
                .unwrap_or_else(|_| "TradingView script".to_owned());
            let name = script_name::numbered(&base, &script_names);
            script_names.insert(script_name::key(&name));
            PlannedScript {
                source_id: script.id.clone(),
                name,
                source: script.source.clone(),
            }
        })
        .collect();

    // The price step of a market, from whichever chart records it.
    let ticks: BTreeMap<&TvSymbol, f64> = library
        .layouts
        .iter()
        .flat_map(|layout| &layout.charts)
        .filter_map(|chart| Some((&chart.symbol, chart.tick?)))
        .collect();

    let mut layout_names = lower(&taken.layouts);
    let layouts: Vec<PlannedLayout> = library
        .layouts
        .iter()
        .filter(|found| selection.layouts.contains(&found.id))
        .map(|found| {
            let chosen = selection.fallbacks.get(&found.id).copied();
            let mut planned =
                layout::plan(found, chosen, mappings, placements, &ticks, library, base);
            if !planned.charts.is_empty() {
                planned.name = unique(&mut layout_names, &planned.name);
            }
            planned
        })
        .collect();

    let mut list_names = lower(&taken.watchlists);
    let watchlists = library
        .watchlists
        .iter()
        .filter(|found| selection.watchlists.contains(&found.id))
        .map(|found| {
            let name = Watchlist::sanitized_name(&found.name);
            let name = if name.is_empty() {
                "TradingView".to_owned()
            } else {
                name
            };
            // Named once it is known to be added: a list with no market takes no name.
            let mut list = Watchlist::new(name.clone());
            let mut section = None;
            let mut markets = 0;
            let (mut missing, mut same, mut full) = (0, 0, 0);
            let mut seen = HashSet::new();
            for row in &found.rows {
                match row {
                    WatchRow::Section(title) => {
                        // An unnamed section's markets stay outside any, not in the one before.
                        let title = Watchlist::sanitized_name(title);
                        section = (!title.is_empty())
                            .then(|| list.add_section(&title, None).ok())
                            .flatten()
                            .map(|added| added.id);
                    }
                    WatchRow::Market(symbol) => match mappings.market(symbol) {
                        Some(market) => {
                            let mut item = WatchlistInstrument::from_market(
                                market.source,
                                &market.name,
                                &market.symbol,
                            );
                            item.image_url.clone_from(&market.image_url);
                            // Two TradingView venues may map to one market here.
                            if !seen.insert(item.instrument.key()) {
                                same += 1;
                            } else if list.add_checked(item, section).is_ok() {
                                markets += 1;
                            } else {
                                full += 1;
                            }
                        }
                        None => missing += 1,
                    },
                }
            }
            if markets > 0 {
                list.name = unique(&mut list_names, &name);
            }
            PlannedWatchlist {
                source_id: found.id.clone(),
                list,
                markets,
                left_out: [
                    (missing, LeftOut::Markets(missing)),
                    (same, LeftOut::SameMarket(same)),
                    (full, LeftOut::ListFull(full)),
                    (usize::from(markets == 0), LeftOut::NoMarket),
                ]
                .into_iter()
                .filter_map(|(count, entry)| (count > 0).then_some(entry))
                .collect(),
            }
        })
        .collect();

    let global = if layouts.iter().any(|layout| !layout.charts.is_empty()) {
        drawings::global(library, mappings, placements, &ticks, &taken.drawings)
    } else {
        PlannedGlobal::default()
    };

    Plan {
        layouts,
        watchlists,
        scripts,
        global,
    }
}

fn lower(names: &[String]) -> HashSet<String> {
    names.iter().map(|name| name.to_lowercase()).collect()
}

/// A layout's or watchlist's `name`, numbered until it is not in use, and then in use.
fn unique(used: &mut HashSet<String>, name: &str) -> String {
    let name: String = name.chars().take(MAX_NAME_CHARS - 6).collect();
    let mut candidate = name.clone();
    let mut number = 2;
    while !used.insert(candidate.to_lowercase()) {
        candidate = format!("{name} {number}");
        number += 1;
    }
    candidate
}

#[cfg(test)]
mod tests;
