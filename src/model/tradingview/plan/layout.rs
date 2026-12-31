//! One TradingView layout as a DegenView layout: its charts in their grid, each with its market,
//! look, comparisons, indicators and drawings. A drawing synced in the layout stays so. One that
//! is not synced goes to the first chart that shows its market, and of a market no chart shows to
//! the first chart, where switching to that market finds it.

use super::drawings::{Converter, Groups, PlannedShared, level};
use super::{Fallback, LeftOut, Mappings, Market, Placements, PlannedLayout};
use crate::model::chart::kind::ChartType;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::drawings::groups as drawing_groups;
use crate::model::drawings::market::MarketDrawings;
use crate::model::drawings::synced::SyncedDrawing;
use crate::model::indicators::EMA_PERIODS;
use crate::model::pine::bundled::{self, BundledIndicator};
use crate::model::pine::instance::PineInstance;
use crate::model::tradingview::drawing::RawDrawing;
use crate::model::tradingview::library::{
    Layout, LayoutChart, Library, Study, StudyKind, StudyName,
};
use crate::model::tradingview::{TvSymbol, interval};
use crate::model::{BuiltIn, ChartAppearance, Drawing, IndicatorConfig, PersistedChart};
use degenview_chart_core::grid::ChartColumn;
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use std::collections::{BTreeMap, BTreeSet};

/// TradingView's built-in indicators DegenView draws natively.
const NATIVE: [(&str, BuiltIn); 2] = [("Volume", BuiltIn::Volume), ("BB", BuiltIn::Bollinger)];

/// TradingView's built-in indicators DegenView ships as Pine.
const BUNDLED: [(&str, &str); 19] = [
    ("RSI", "rsi"),
    ("MACD", "macd"),
    ("ATR", "atr"),
    ("Stochastic", "stochastic"),
    ("StochasticRSI", "stochastic-rsi"),
    ("CCI", "cci"),
    ("VWAP", "vwap"),
    ("OBV", "obv"),
    ("AROON", "aroon"),
    ("MF", "money-flow-index"),
    ("WilliamR", "williams-r"),
    ("IchimokuCloud", "ichimoku-cloud"),
    ("PSAR", "parabolic-sar"),
    ("DM", "adx-dmi"),
    ("AwesomeOscillator", "awesome-oscillator"),
    ("CMF", "chaikin-money-flow"),
    ("DONCH", "donchian-channels"),
    ("KLTNR", "keltner-channels"),
    ("WilliamsFractal", "williams-fractals"),
];

/// TradingView's series style numbers.
fn chart_type(style: i64) -> Option<ChartType> {
    Some(match style {
        0 => ChartType::Bars,
        1 => ChartType::Candles,
        2 => ChartType::Line,
        3 => ChartType::Area,
        4 => ChartType::Renko,
        5 => ChartType::Kagi,
        6 => ChartType::PointAndFigure,
        7 => ChartType::LineBreak,
        8 => ChartType::HeikinAshi,
        9 => ChartType::HollowCandles,
        10 => ChartType::Baseline,
        11 => ChartType::Range,
        12 => ChartType::HighLowBars,
        13 => ChartType::Columns,
        14 => ChartType::LineWithMarkers,
        15 => ChartType::StepLine,
        16 => ChartType::HlcArea,
        19 => ChartType::VolumeCandles,
        _ => return None,
    })
}

struct Building {
    chart: PersistedChart,
    /// The chart's TradingView interval; `None` is one with no timeframe here.
    interval: Option<Timeframe>,
    symbol: TvSymbol,
    drawings: BTreeMap<String, Vec<Drawing>>,
    next_drawing: u64,
}

pub(super) fn plan(
    found: &Layout,
    chosen: Option<Timeframe>,
    mappings: &Mappings,
    placements: &Placements,
    ticks: &BTreeMap<&TvSymbol, f64>,
    library: &Library,
    base: &ChartAppearance,
) -> PlannedLayout {
    let mut left_out = Vec::new();
    let mut own_scripts = Vec::new();
    let mut studies = Studies::default();
    let mut building: Vec<Building> = Vec::new();
    // The chart id given to the chart at each place of TradingView's list.
    let mut places: BTreeMap<usize, u64> = BTreeMap::new();

    let hidden = found.charts.iter().filter(|chart| !chart.shown).count();
    if hidden > 0 {
        left_out.push(LeftOut::HiddenCharts(hidden));
    }
    let mut stand_in = stand_in(found, mappings);
    for (place, source) in found.charts.iter().enumerate().filter(|(_, c)| c.shown) {
        // The symbol the chart is built on: its own, or the one standing in for it.
        let (symbol, market) = match mappings.market(&source.symbol) {
            Some(market) => (&source.symbol, market),
            None => match stand_in.take() {
                Some((symbol, market)) => {
                    left_out.push(LeftOut::StandIn {
                        symbol: source.symbol.clone(),
                        source: market.source,
                        market: market.symbol.clone(),
                    });
                    (symbol, market)
                }
                None => {
                    lose_chart(&source.symbol, &mut left_out);
                    continue;
                }
            },
        };
        let listing = InstrumentId::new(market.source, &market.symbol).listing();
        let interval = match interval::timeframe(&source.interval) {
            Some(timeframe) if listing.serves(timeframe) => Some(timeframe),
            unusable => {
                let entry = match unusable {
                    Some(timeframe) => LeftOut::Unserved {
                        source: market.source,
                        timeframe,
                    },
                    None => LeftOut::Interval(source.interval.clone()),
                };
                left_out.push(entry);
                None
            }
        };
        let id = building.len() as u64 + 1;
        let main = InstrumentId::new(market.source, &market.symbol);
        let mut appearance = *base;
        if let Some(style) = source.style {
            match chart_type(style) {
                Some(kind) => appearance.style.chart_type = kind,
                None => left_out.push(LeftOut::ChartStyle),
            }
        }
        let mut chart = PersistedChart {
            timeframe: None,
            session: Default::default(),
            id,
            symbol: market.symbol.clone(),
            source: market.source,
            log_scale: false,
            scale_mode: Some(PriceScaleMode::Regular),
            scale_inverted: false,
            y_zoom: 1.0,
            indicators: IndicatorConfig::default(),
            appearance,
            drawings: MarketDrawings::default(),
            pine_instances: Vec::new(),
            candle_count: 0,
            viewport: Default::default(),
            // A pair is named by its pair, not the address or number it is fetched by.
            title: market
                .source
                .is_opaque(&market.symbol)
                .then(|| market.name.clone()),
            pm_series: Vec::new(),
            image_url: market.image_url.clone(),
            card: None,
            overlays: Default::default(),
            legend_collapsed: false,
        };
        for overlay in &source.overlays {
            match mappings.market(overlay) {
                Some(other) => {
                    let instrument = InstrumentId::new(other.source, &other.symbol);
                    chart.overlays.add(&main, instrument, None);
                }
                None => left_out.push(LeftOut::Comparison(overlay.clone())),
            }
        }
        indicators(source, &mut chart, library, &mut own_scripts, &mut studies);
        places.insert(place, id);
        building.push(Building {
            interval,
            chart,
            symbol: symbol.clone(),
            drawings: BTreeMap::new(),
            next_drawing: 1,
        });
    }

    studies.report(&mut left_out);

    // The layout's shared timeframe is the first chart's; a chart on another keeps its own.
    let fallback = fallback(&building, chosen);
    let replacement = fallback
        .as_ref()
        .map_or(Timeframe::DAY_1, |fallback| fallback.timeframe);

    let filed = if building.is_empty() {
        left_out.push(LeftOut::NoChart);
        Filed::default()
    } else {
        file_drawings(
            found,
            mappings,
            placements,
            ticks,
            &mut building,
            replacement,
            !library.global.drawings.is_empty(),
            &mut left_out,
        )
    };

    let timeframe = building
        .first()
        .and_then(|built| built.interval)
        .unwrap_or(replacement);
    let count = building.len();
    let charts: Vec<PersistedChart> = building
        .into_iter()
        .map(|mut built| {
            let own = built.interval.unwrap_or(replacement);
            built.chart.timeframe = (own != timeframe).then_some(own);
            for (market, mut drawings) in built.drawings {
                // TradingView's stacking numbers need not keep a group's drawings together.
                drawing_groups::normalize(&mut drawings);
                built.chart.drawings.put(&market, drawings);
            }
            built.chart
        })
        .collect();
    // TradingView's columns, without the places of charts that were left out.
    let columns = found
        .grid
        .columns
        .iter()
        .map(|column| {
            column
                .iter()
                .filter_map(|place| places.get(place).copied())
                .collect::<Vec<_>>()
        })
        .filter(|ids| !ids.is_empty())
        .enumerate()
        .map(|(index, ids)| ChartColumn::new(count as u64 + index as u64 + 1, ids))
        .collect();

    PlannedLayout {
        source_id: found.id.clone(),
        name: found.display_name(),
        timeframe,
        fallback,
        charts,
        columns,
        own_scripts,
        drawings: filed.count,
        shared: filed.shared,
        left_out: each_once(left_out),
    }
}

/// Several charts can lose the same thing, which is said once for the layout.
fn each_once(entries: Vec<LeftOut>) -> Vec<LeftOut> {
    let mut once = Vec::with_capacity(entries.len());
    for entry in entries {
        if !once.contains(&entry) {
            once.push(entry);
        }
    }
    once
}

fn lose_chart(lost: &TvSymbol, left_out: &mut Vec<LeftOut>) {
    let counted = left_out.iter_mut().find_map(|entry| match entry {
        LeftOut::Chart { symbol, count } if symbol == lost => Some(count),
        _ => None,
    });
    match counted {
        Some(count) => *count += 1,
        None => left_out.push(LeftOut::Chart {
            symbol: lost.clone(),
            count: 1,
        }),
    }
}

/// Indicators by the name shown, in the order met, with the ids of those that have it.
#[derive(Default)]
struct Named<'a>(Vec<(String, BTreeSet<&'a str>)>);

impl<'a> Named<'a> {
    fn add(&mut self, name: &str, study: &'a Study) {
        let id = study.script_id();
        match self.0.iter_mut().find(|(known, _)| known == name) {
            Some((_, ids)) => {
                ids.insert(id);
            }
            None => self.0.push((name.to_owned(), BTreeSet::from([id]))),
        }
    }

    fn counted(self) -> impl Iterator<Item = (String, usize)> + use<'a> {
        self.0.into_iter().map(|(name, ids)| (name, ids.len()))
    }
}

/// What a layout's charts lose of their indicators. Each is counted once however many charts have
/// it, by its id: two scripts can have one title.
#[derive(Default)]
struct Studies<'a> {
    missing: Named<'a>,
    /// Those whose names are not known.
    unnamed: BTreeMap<StudyKind, BTreeSet<&'a str>>,
    /// Those brought over with other settings.
    reset: Named<'a>,
}

impl<'a> Studies<'a> {
    fn leave_out(&mut self, study: &'a Study) {
        match (Counterpart::of(study), &study.name) {
            (Some(counterpart), _) => self.missing.add(&counterpart.name(study), study),
            (None, StudyName::Known(name)) => self.missing.add(name, study),
            (None, StudyName::Unknown(kind)) => {
                self.unnamed
                    .entry(*kind)
                    .or_default()
                    .insert(study.script_id());
            }
        }
    }

    fn report(self, left_out: &mut Vec<LeftOut>) {
        left_out.extend(
            self.missing
                .counted()
                .map(|(name, count)| LeftOut::Indicator { name, count }),
        );
        left_out.extend(
            self.unnamed
                .into_iter()
                .map(|(kind, ids)| LeftOut::UnnamedIndicators(kind, ids.len())),
        );
        left_out.extend(
            self.reset
                .counted()
                .map(|(name, count)| LeftOut::IndicatorSettings { name, count }),
        );
    }
}

/// The indicator of DegenView's that a TradingView built-in is.
enum Counterpart {
    /// One line, at one of a few lengths.
    Ema,
    Native(BuiltIn),
    Bundled(&'static BundledIndicator),
}

impl Counterpart {
    fn of(study: &Study) -> Option<Self> {
        let (kind, package) = study.id.split_once('@')?;
        if package != "tv-basicstudies" {
            return None;
        }
        if kind == "MAExp" {
            return Some(Self::Ema);
        }
        if let Some((_, native)) = NATIVE.iter().find(|(id, _)| *id == kind) {
            return Some(Self::Native(*native));
        }
        let (_, id) = BUNDLED.iter().find(|(id, _)| *id == kind)?;
        bundled::find(id).map(Self::Bundled)
    }

    fn name(&self, study: &Study) -> String {
        match self {
            Self::Ema => format!("EMA {}", ema_length(study)),
            Self::Native(native) => native.display_title().to_owned(),
            Self::Bundled(indicator) => indicator.name.text().to_owned(),
        }
    }
}

/// An EMA's length: TradingView's default when the study does not say.
fn ema_length(study: &Study) -> usize {
    study.length.map_or(9, |length| length as usize)
}

/// What the charts without a usable interval open on, when there is any such chart: one of the
/// layout's other intervals that all their markets serve, or a day, which every market does.
/// `chosen` is the person's pick among them.
fn fallback(building: &[Building], chosen: Option<Timeframe>) -> Option<Fallback> {
    let stranded: Vec<_> = building
        .iter()
        .filter(|built| built.interval.is_none())
        .map(|built| InstrumentId::new(built.chart.source, &built.chart.symbol).listing())
        .collect();
    if stranded.is_empty() {
        return None;
    }
    let mut choices: Vec<Timeframe> = Vec::new();
    let others = building.iter().filter_map(|built| built.interval);
    for timeframe in others.chain([Timeframe::DAY_1]) {
        if !choices.contains(&timeframe) && stranded.iter().all(|listing| listing.serves(timeframe))
        {
            choices.push(timeframe);
        }
    }
    let timeframe = chosen
        .filter(|chosen| choices.contains(chosen))
        .or_else(|| choices.first().copied())
        .unwrap_or(Timeframe::DAY_1);
    Some(Fallback { timeframe, choices })
}

/// For a layout none of whose charts has a market: the symbol most of its drawings are on, among
/// those that have one, so that the first chart can open there instead of the drawings being lost
/// with the layout. `None` while any shown chart has a market.
fn stand_in<'a>(found: &'a Layout, mappings: &'a Mappings) -> Option<(&'a TvSymbol, &'a Market)> {
    if found
        .shown_charts()
        .any(|chart| mappings.market(&chart.symbol).is_some())
    {
        return None;
    }
    let mut drawn: BTreeMap<&TvSymbol, usize> = BTreeMap::new();
    for drawing in &found.drawings {
        *drawn.entry(&drawing.symbol).or_default() += 1;
    }
    drawn
        .into_iter()
        .filter_map(|(symbol, count)| Some((count, symbol, mappings.market(symbol)?)))
        .max_by_key(|(count, ..)| *count)
        .map(|(_, symbol, market)| (symbol, market))
}

fn indicators<'a>(
    source: &'a LayoutChart,
    chart: &mut PersistedChart,
    library: &Library,
    own_scripts: &mut Vec<(u64, u64, String)>,
    studies: &mut Studies<'a>,
) {
    let feed = chart.source.indicator_feed();
    let takes_scripts = chart.source.takes_scripts();
    for study in &source.studies {
        let instance_id = chart.pine_instances.len() as u64 + 1;
        match Counterpart::of(study) {
            Some(Counterpart::Ema) if BuiltIn::Ema.works_on(feed) => {
                let length = ema_length(study);
                if chart.indicators.show_ema || !EMA_PERIODS.contains(&length) {
                    studies.leave_out(study);
                } else {
                    BuiltIn::Ema.set_applied(&mut chart.indicators, true);
                    chart.indicators.ema_period = length;
                }
            }
            Some(Counterpart::Native(native)) if native.works_on(feed) => {
                native.set_applied(&mut chart.indicators, true);
                if native == BuiltIn::Bollinger && study.length.is_some_and(|l| l != 20) {
                    studies.reset.add(native.display_title(), study);
                }
            }
            Some(Counterpart::Bundled(indicator)) if takes_scripts => {
                chart.pine_instances.push(PineInstance::new(
                    instance_id,
                    Some(bundled::script_id(indicator)),
                    indicator.name.text(),
                    indicator.source,
                ));
                studies.reset.add(indicator.name.text(), study);
            }
            _ => {
                let Some(script) = own_script(study, library).filter(|_| takes_scripts) else {
                    studies.leave_out(study);
                    continue;
                };
                chart.pine_instances.push(PineInstance::new(
                    instance_id,
                    None,
                    &script.name,
                    &script.source,
                ));
                own_scripts.push((chart.id, instance_id, script.id.clone()));
                studies.reset.add(&script.name, study);
            }
        }
    }
}

/// The account's own script a study runs, when its source was found.
fn own_script<'a>(
    study: &Study,
    library: &'a Library,
) -> Option<&'a crate::model::tradingview::Script> {
    library
        .scripts
        .iter()
        .find(|script| study.script_id() == script.id)
}

/// Where a layout's drawings went.
#[derive(Default)]
struct Filed {
    count: usize,
    /// Those synced in the layout.
    shared: Vec<PlannedShared>,
}

/// Files the layout's drawings, bottom first: those synced in the layout on their own, the rest
/// under its charts.
#[expect(clippy::too_many_arguments)]
fn file_drawings(
    found: &Layout,
    mappings: &Mappings,
    placements: &Placements,
    ticks: &BTreeMap<&TvSymbol, f64>,
    building: &mut [Building],
    replacement: Timeframe,
    numbered: bool,
    left_out: &mut Vec<LeftOut>,
) -> Filed {
    let mut ordered: Vec<&RawDrawing> = found.drawings.iter().collect();
    ordered.sort_by(|a, b| a.z.total_cmp(&b.z).then_with(|| a.id.cmp(&b.id)));

    let mut converter = Converter::new(mappings, placements, ticks);
    converter.broken = found.unreadable;
    let mut groups = Groups::of(&found.groups);
    let mut filed = Filed::default();
    // Shared drawings stack among the charts' own, so those say their place too.
    let numbered = numbered || ordered.iter().any(|raw| raw.reach.is_some());
    // Brought over, but not on the screen when the layout opens.
    let mut hidden_on_interval = 0;
    // On a market no chart opens on, by market.
    let mut elsewhere: BTreeMap<String, (DataSource, String, usize)> = BTreeMap::new();
    for raw in ordered {
        let Some(market) = converter.market(raw) else {
            continue;
        };
        let key = InstrumentId::new(market.source, &market.symbol).key();
        let opens_on = |built: &Building| {
            InstrumentId::new(built.chart.source, &built.chart.symbol).key() == key
        };
        // The chart with TradingView's symbol, else one that opens on the market it became.
        let mut candidates: Vec<usize> = (0..building.len())
            .filter(|index| building[*index].symbol == raw.symbol)
            .collect();
        if candidates.is_empty() {
            candidates = (0..building.len())
                .filter(|index| opens_on(&building[*index]))
                .collect();
        }
        // Charts of one symbol keep their own intervals: a drawing limited to some of them goes
        // to the first chart whose interval shows it.
        let shows_it = (candidates.len() > 1)
            .then(|| converter.probe(raw, market))
            .flatten()
            .and_then(|probe| {
                candidates.iter().copied().find(|index| {
                    probe.is_visible(building[*index].interval.unwrap_or(replacement))
                })
            });
        let index = shows_it
            .or_else(|| candidates.first().copied())
            .unwrap_or(0);
        let shared = raw.reach.is_some();
        let id = if shared {
            SyncedDrawing::new_id()
        } else {
            building[index].next_drawing
        };
        let Some(mut drawing) = converter.bring(raw, market, id, &mut groups) else {
            continue;
        };
        let interval = building[index].interval.unwrap_or(replacement);
        hidden_on_interval += usize::from(!drawing.hidden() && !drawing.is_visible(interval));
        // A synced drawing shows on every chart of its market, a chart's own only on that chart.
        let on_screen = if shared {
            building.iter().any(opens_on)
        } else {
            opens_on(&building[index])
        };
        if !on_screen {
            elsewhere
                .entry(key.clone())
                .or_insert((market.source, market.symbol.clone(), 0))
                .2 += 1;
        }
        filed.count += 1;
        if shared {
            filed.shared.push(PlannedShared {
                market: key,
                z: level(raw),
                drawing,
            });
            continue;
        }
        if numbered && let Some(filing) = drawing.filing_mut() {
            filing.z = Some(level(raw));
        }
        let target = &mut building[index];
        target.drawings.entry(key).or_default().push(drawing);
        target.next_drawing += 1;
    }
    let synced = filed.shared.len();
    let mut between: Vec<LeftOut> = (synced > 0)
        .then_some(LeftOut::SyncedInLayout(synced))
        .into_iter()
        .collect();
    between.extend(
        elsewhere
            .into_values()
            .map(|(source, symbol, count)| LeftOut::OtherMarket {
                source,
                symbol,
                count,
            }),
    );
    if hidden_on_interval > 0 {
        between.push(LeftOut::HiddenOnInterval(hidden_on_interval));
    }
    converter.report(left_out, between);
    filed
}
