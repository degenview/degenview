//! Turning TradingView's drawings into DegenView's, with what cannot come over counted, and the
//! drawings TradingView syncs globally, which belong to no layout.

use super::{LeftOut, Mappings, Market, Placements};
use crate::i18n::tr_c;
use crate::model::Drawing;
use crate::model::drawings::filing::{GroupTag, MAX_GROUP_DEPTH, clean_name, new_group_id};
use crate::model::drawings::layers;
use crate::model::drawings::synced::{END_ID, FIRST_ID};
use crate::model::encoding::sha256_hex;
use crate::model::tradingview::TvSymbol;
use crate::model::tradingview::convert::{self, Unsupported};
use crate::model::tradingview::drawing::RawDrawing;
use crate::model::tradingview::library::{Library, TvGroup};
use crate::model::tradingview::placement::Spot;
use degenview_market_core::InstrumentId;
use std::collections::{BTreeMap, HashSet};

/// A drawing to be stored on its own, for every chart of its market to show.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedShared {
    /// `InstrumentId::key`.
    pub market: String,
    /// Its place in the stack.
    pub z: i64,
    /// Carries the id its row will have.
    pub drawing: Drawing,
}

/// The drawings synced globally: every layout shows them, here as in TradingView.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlannedGlobal {
    pub drawings: Vec<PlannedShared>,
    pub left_out: Vec<LeftOut>,
}

/// Where TradingView's stacking number puts a drawing among DegenView's. The same everywhere, so
/// that drawings of a layout and global ones interleave as they did.
pub(super) fn level(raw: &RawDrawing) -> i64 {
    (raw.z * layers::GAP as f64).round() as i64
}

/// The id of a globally synced drawing: made of TradingView's own, so that importing it again, here
/// or on another Mac, does not add a second one.
pub(super) fn global_id(raw: &RawDrawing) -> u64 {
    let digest = sha256_hex(format!("tradingview\n{}\n{}", raw.symbol.as_str(), raw.id).as_bytes());
    let number = digest
        .get(..16)
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .unwrap_or_default();
    FIRST_ID + number % (END_ID - FIRST_ID)
}

/// The groups drawings are filed in: an id of our own for each of TradingView's, so that two
/// imports never make one group.
pub(super) struct Groups<'a> {
    found: &'a BTreeMap<String, TvGroup>,
    ids: BTreeMap<&'a str, u64>,
}

impl<'a> Groups<'a> {
    pub(super) fn of(found: &'a BTreeMap<String, TvGroup>) -> Self {
        Self {
            found,
            ids: BTreeMap::new(),
        }
    }

    /// The groups a drawing in `innermost` is in, the outermost first. A group TradingView no
    /// longer describes (a deleted one a drawing still names) is no group, as TradingView reads
    /// it.
    fn path(&mut self, innermost: &str) -> Vec<GroupTag> {
        let found = self.found;
        let mut chain = Vec::new();
        let mut next = found.get_key_value(innermost);
        while let Some((id, group)) = next {
            // A loop, or nesting past the limit, ends the walk.
            if chain.iter().any(|(seen, _)| *seen == id) || chain.len() == MAX_GROUP_DEPTH {
                break;
            }
            chain.push((id, group));
            next = group
                .parent
                .as_deref()
                .and_then(|parent| found.get_key_value(parent));
        }
        chain
            .into_iter()
            .rev()
            .map(|(id, group)| GroupTag {
                id: *self.ids.entry(id.as_str()).or_insert_with(new_group_id),
                name: match clean_name(&group.name) {
                    name if name.is_empty() => {
                        tr_c!("a group of drawings in the Object tree", "Group").to_owned()
                    }
                    name => name,
                },
                rev: 0,
            })
            .collect()
    }
}

/// Converts drawings one by one and keeps count of what did not come over as it was.
pub(super) struct Converter<'a> {
    mappings: &'a Mappings,
    placements: &'a Placements,
    ticks: &'a BTreeMap<&'a TvSymbol, f64>,
    unmapped: BTreeMap<TvSymbol, usize>,
    tools: BTreeMap<String, usize>,
    pictures: usize,
    positions: usize,
    cut: usize,
    default_levels: usize,
    pub(super) broken: usize,
    pinned: usize,
    estimated: usize,
    unplaced: usize,
    percent_bands: usize,
    /// Whose price is still being looked up.
    placing: usize,
    /// Brought over, but hidden.
    hidden: usize,
    /// On the pane of an indicator that has none here.
    pub(super) without_pane: usize,
}

impl<'a> Converter<'a> {
    pub(super) fn new(
        mappings: &'a Mappings,
        placements: &'a Placements,
        ticks: &'a BTreeMap<&'a TvSymbol, f64>,
    ) -> Self {
        Self {
            mappings,
            placements,
            ticks,
            unmapped: BTreeMap::new(),
            tools: BTreeMap::new(),
            pictures: 0,
            positions: 0,
            cut: 0,
            default_levels: 0,
            broken: 0,
            pinned: 0,
            estimated: 0,
            unplaced: 0,
            percent_bands: 0,
            placing: 0,
            hidden: 0,
            without_pane: 0,
        }
    }

    /// The market a drawing goes to; `None`, and counted, when there is none.
    pub(super) fn market(&mut self, raw: &RawDrawing) -> Option<&'a Market> {
        let mappings = self.mappings;
        let market = mappings.market(&raw.symbol);
        if market.is_none() {
            *self.unmapped.entry(raw.symbol.clone()).or_default() += 1;
        }
        market
    }

    /// The price worked out for a drawing beside a bar, put on it.
    fn placed(&self, raw: &RawDrawing, market: &Market) -> Option<RawDrawing> {
        let spot = Spot::of(raw, market)?;
        let price = self.placements.get(&spot).copied().flatten()?;
        Some(raw.at_price(price))
    }

    /// The drawing as it would come over, counting nothing: to see where it shows.
    pub(super) fn probe(&self, raw: &RawDrawing, market: &Market) -> Option<Drawing> {
        let placed = self.placed(raw, market);
        let source = placed.as_ref().unwrap_or(raw);
        convert::convert(source, 1, self.ticks.get(&raw.symbol).copied())
            .ok()
            .map(|converted| converted.drawing)
    }

    /// The drawing as DegenView draws it, under `id` and filed in its groups. `None` when it is
    /// left out, which is counted.
    pub(super) fn bring(
        &mut self,
        raw: &RawDrawing,
        market: &Market,
        id: u64,
        groups: &mut Groups,
    ) -> Option<Drawing> {
        if Spot::of(raw, market).is_some_and(|spot| !self.placements.contains_key(&spot)) {
            self.placing += 1;
            return None;
        }
        let placed = self.placed(raw, market);
        let source = placed.as_ref().unwrap_or(raw);
        match convert::convert(source, id, self.ticks.get(&raw.symbol).copied()) {
            Ok(mut converted) => {
                if let (Some(group), Some(filing)) = (&raw.group, converted.drawing.filing_mut()) {
                    filing.groups = groups.path(group);
                }
                self.hidden += usize::from(converted.drawing.hidden());
                self.cut += usize::from(converted.cut_text);
                self.default_levels += usize::from(converted.default_levels);
                self.percent_bands += usize::from(converted.percent_bands);
                self.estimated += usize::from(placed.is_some());
                return Some(converted.drawing);
            }
            Err(Unsupported::Tool) => {
                *self
                    .tools
                    .entry(convert::class_label(&raw.tool).to_owned())
                    .or_default() += 1;
            }
            Err(Unsupported::Picture) => self.pictures += 1,
            Err(Unsupported::PriceStep) => self.positions += 1,
            Err(Unsupported::Points) => self.broken += 1,
            Err(Unsupported::Pinned) => self.pinned += 1,
            Err(Unsupported::Unplaced) => self.unplaced += 1,
        }
        None
    }

    /// Adds what was counted to `left_out`. `between` goes after the markets and tools.
    pub(super) fn report(self, left_out: &mut Vec<LeftOut>, between: Vec<LeftOut>) {
        left_out.extend(
            self.unmapped
                .into_iter()
                .map(|(symbol, count)| LeftOut::DrawingsOfMarket { symbol, count }),
        );
        left_out.extend(
            self.tools
                .into_iter()
                .map(|(class, count)| LeftOut::DrawingsOfTool { class, count }),
        );
        left_out.extend(between);
        for (count, entry) in [
            (self.hidden, LeftOut::HiddenDrawings(self.hidden)),
            (self.pictures, LeftOut::Pictures(self.pictures)),
            (
                self.positions,
                LeftOut::PositionsWithoutPriceStep(self.positions),
            ),
            (self.broken, LeftOut::BrokenDrawings(self.broken)),
            (self.without_pane, LeftOut::WithoutPane(self.without_pane)),
            (self.cut, LeftOut::CutText(self.cut)),
            (
                self.default_levels,
                LeftOut::DefaultLevels(self.default_levels),
            ),
            (self.pinned, LeftOut::Pinned(self.pinned)),
            (self.estimated, LeftOut::PostsEstimated(self.estimated)),
            (self.unplaced, LeftOut::PostsUnplaced(self.unplaced)),
            (self.placing, LeftOut::PostsPlacing(self.placing)),
            (
                self.percent_bands,
                LeftOut::PercentBands(self.percent_bands),
            ),
        ] {
            if count > 0 {
                left_out.push(entry);
            }
        }
    }
}

/// The globally synced drawings to add: those of `library` that `here` does not hold already or
/// has deleted.
pub(super) fn global(
    library: &Library,
    mappings: &Mappings,
    placements: &Placements,
    ticks: &BTreeMap<&TvSymbol, f64>,
    here: &HashSet<u64>,
) -> PlannedGlobal {
    let mut ordered: Vec<&RawDrawing> = library.global.drawings.iter().collect();
    ordered.sort_by(|a, b| a.z.total_cmp(&b.z).then_with(|| a.id.cmp(&b.id)));

    let mut converter = Converter::new(mappings, placements, ticks);
    converter.broken = library.global.unreadable;
    let mut groups = Groups::of(&library.global.groups);
    let mut drawings = Vec::new();
    let mut already = 0;
    for raw in ordered {
        let id = global_id(raw);
        if here.contains(&id) {
            already += 1;
            continue;
        }
        let Some(market) = converter.market(raw) else {
            continue;
        };
        if let Some(drawing) = converter.bring(raw, market, id, &mut groups) {
            drawings.push(PlannedShared {
                market: InstrumentId::new(market.source, &market.symbol).key(),
                z: level(raw),
                drawing,
            });
        }
    }
    let mut left_out = Vec::new();
    let between = (already > 0)
        .then_some(LeftOut::AlreadyHere(already))
        .into_iter()
        .collect();
    converter.report(&mut left_out, between);
    PlannedGlobal { drawings, left_out }
}
