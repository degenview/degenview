//! The Object Tree's rows: the chart's symbol, the marks an IBKR statement puts on it, the markets
//! compared on it, its indicators and scripts, and its drawings.
//!
//! A view over state the chart already owns (`IndicatorConfig`, the Pine instances, the compared
//! markets, the drawing list), rebuilt from it; nothing here is stored. Drawings are listed topmost first, the order
//! the chart paints them back to front reversed, so the row on top is the one drawn on top.
//! Drawings in groups (`model::drawings::groups`) are listed under their group's row, indented.
//! A drawing's row is led by its tool's icon and says what is the drawing's own (its name, its
//! words, else its prices), not the tool's name again.
//! Pure: the panel draws the rows and the workspace applies what the user does to them.

use crate::i18n::tr;
use crate::model::PriceFormat;
use crate::model::drawings::Drawing;
use crate::model::drawings::filing::MAX_GROUP_DEPTH;
use crate::model::drawings::groups::{self, Item, Node, Place};
use crate::model::drawings::synced::Reach;
use crate::model::overlay::{OverlayId, OverlayList};
use crate::model::pine::instance::PineInstance;
use crate::model::{BrokerMark, BrokerMarks, BuiltIn, IndicatorConfig, IndicatorKey, Tool};
use std::borrow::Cow;
use std::collections::HashSet;

/// What a row stands for.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Key {
    Heading(Section),
    Symbol,
    /// One of the marks the account's IBKR statement puts on this market.
    Broker(BrokerMark),
    /// A market compared on the chart, by its id on the chart.
    Overlay(OverlayId),
    Indicator(IndicatorKey),
    Drawing(u64),
    /// A group of drawings, by its id.
    Group(u64),
}

impl Key {
    /// What the row stands for among the drawings.
    pub fn item(self) -> Option<Item> {
        match self {
            Self::Drawing(id) => Some(Item::Drawing(id)),
            Self::Group(id) => Some(Item::Group(id)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Section {
    Symbol,
    Broker,
    Overlays,
    Indicators,
    Drawings,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Symbol => tr!("Symbol"),
            Self::Broker => tr!("Broker"),
            Self::Overlays => tr!("Compared symbols"),
            Self::Indicators => tr!("Indicators"),
            Self::Drawings => tr!("Drawings"),
        }
    }
}

/// A broker mark's row name.
fn broker_label(mark: BrokerMark) -> &'static str {
    match mark {
        BrokerMark::CostBasis => tr!("Cost basis"),
        BrokerMark::Trades => tr!("Trades"),
        BrokerMark::SoldOptions => tr!("Options sold"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: Key,
    pub label: String,
    pub detail: String,
    /// The name the user gave a drawing or a group, which renaming starts from; empty for a
    /// drawing with none, whose label is its words or prices.
    pub name: String,
    /// `Some` when the row can be hidden: `true` while it shows.
    pub shown: Option<bool>,
    /// `Some` when the row can be locked: `true` while it is.
    pub locked: Option<bool>,
    /// The tool that drew a drawing, for its icon.
    pub tool: Option<Tool>,
    /// How far a drawing, or the drawings of a group, are shared.
    pub reach: Option<Reach>,
    /// On a heading, how many objects its section holds (before any filter).
    pub count: usize,
    /// How many groups the row is inside.
    pub depth: u8,
    /// How many groups deep a group row is itself: 1 with no group in it. 0 for every other row.
    pub height: u8,
    /// The drawings the row stands for: itself, or all a group holds. Empty for every other row.
    pub members: Vec<u64>,
}

impl Row {
    fn plain(key: Key, label: String) -> Self {
        Self {
            key,
            label,
            detail: String::new(),
            name: String::new(),
            shown: None,
            locked: None,
            tool: None,
            reach: None,
            count: 0,
            depth: 0,
            height: 0,
            members: Vec::new(),
        }
    }
}

/// What the tree lists.
pub struct Inputs<'a> {
    pub title: &'a str,
    pub source: &'a str,
    pub indicators: &'a IndicatorConfig,
    pub scripts: &'a [PineInstance],
    /// The statement's marks the chart has data for, in the order they are listed.
    pub broker: &'a [BrokerMark],
    /// Which of those marks the chart draws.
    pub broker_marks: BrokerMarks,
    /// The markets compared on the chart, in the order they are drawn.
    pub overlays: &'a OverlayList,
    pub drawings: &'a [Drawing],
    /// How the chart writes a price.
    pub price: PriceFormat,
}

/// Every row, each written and each group summed up once. Every row of a group is listed whether
/// or not the group is folded: folding is the panel's.
pub fn every(inputs: &Inputs) -> Vec<Row> {
    let heading = |section: Section, count: usize| Row {
        count,
        ..Row::plain(Key::Heading(section), section.title().to_owned())
    };

    let mut sections: Vec<(Section, Vec<Row>)> = Vec::new();
    sections.push((
        Section::Symbol,
        vec![Row {
            detail: inputs.source.to_owned(),
            ..Row::plain(Key::Symbol, inputs.title.to_owned())
        }],
    ));

    // The account's marks on this market. Only the kinds the statement gave it a row: a chart
    // with no holding, fill or sold option of a kind says nothing about it.
    let broker: Vec<Row> = inputs
        .broker
        .iter()
        .map(|mark| Row {
            shown: Some(inputs.broker_marks.shown(*mark)),
            ..Row::plain(Key::Broker(*mark), broker_label(*mark).to_owned())
        })
        .collect();
    sections.push((Section::Broker, broker));

    // The compared markets, in the order the list holds them (the legend's order too).
    let overlays: Vec<Row> = inputs
        .overlays
        .iter()
        .map(|overlay| Row {
            detail: overlay.instrument.source.display_name().to_owned(),
            shown: Some(overlay.visible),
            ..Row::plain(Key::Overlay(overlay.id), overlay.name())
        })
        .collect();
    sections.push((Section::Overlays, overlays));

    let mut indicators = Vec::new();
    for indicator in BuiltIn::ALL
        .into_iter()
        .filter(|indicator| indicator.applied(inputs.indicators))
    {
        indicators.push(Row {
            detail: indicator.display_title().to_owned(),
            shown: Some(!indicator.hidden(inputs.indicators)),
            ..Row::plain(
                Key::Indicator(IndicatorKey::BuiltIn(indicator)),
                indicator.chip_title(inputs.indicators),
            )
        });
    }
    for script in inputs.scripts {
        indicators.push(Row {
            detail: tr!("Script").to_owned(),
            shown: Some(script.visible),
            ..Row::plain(
                Key::Indicator(IndicatorKey::Script(script.id)),
                script.name.clone(),
            )
        });
    }
    sections.push((Section::Indicators, indicators));

    let mut out = Vec::new();
    for (section, rows) in sections {
        if rows.is_empty() {
            continue;
        }
        out.push(heading(section, rows.len()));
        out.extend(rows);
    }

    let tree = groups::build(inputs.drawings);
    let at = out.len();
    out.push(heading(Section::Drawings, 0));
    let total = drawing_rows(&tree, &Writer::new(inputs), 0, &mut out).total;
    if out.len() == at + 1 {
        out.pop();
    } else {
        out[at].count = total;
    }
    out
}

/// The rows of [`every`] that `filter` lists (empty lists everything; otherwise a case-insensitive
/// match on the label, the detail or the tool's name, with only the headings and groups that still
/// have rows). A group that matches is listed with all it holds.
pub fn matching<'a>(every: &'a [Row], filter: &str) -> Cow<'a, [Row]> {
    let needle = filter.trim().to_lowercase();
    if needle.is_empty() {
        return Cow::Borrowed(every);
    }
    let matches = |row: &Row| {
        row.label.to_lowercase().contains(&needle)
            || row.detail.to_lowercase().contains(&needle)
            || row
                .tool
                .is_some_and(|tool| tool.label().to_lowercase().contains(&needle))
    };
    let mut out = Vec::new();
    // The heading and group rows above the one looked at that are not listed yet: they are once
    // something under them is.
    let mut waiting: Vec<&Row> = Vec::new();
    // The depth of the matching group the walk is inside.
    let mut whole: Option<u8> = None;
    for row in every {
        if let Key::Heading(_) = row.key {
            waiting.clear();
            waiting.push(row);
            whole = None;
            continue;
        }
        while waiting
            .last()
            .is_some_and(|above| matches!(above.key, Key::Group(_)) && above.depth >= row.depth)
        {
            waiting.pop();
        }
        if whole.is_some_and(|depth| row.depth > depth) {
            out.push(row.clone());
            continue;
        }
        whole = None;
        let group = matches!(row.key, Key::Group(_));
        if matches(row) {
            out.extend(waiting.drain(..).cloned());
            out.push(row.clone());
            whole = group.then_some(row.depth);
        } else if group {
            waiting.push(row);
        }
    }
    Cow::Owned(out)
}

/// [`matching`] over [`every`], for tests that need the listed rows alone.
#[cfg(test)]
pub fn rows(inputs: &Inputs, filter: &str) -> Vec<Row> {
    matching(&every(inputs), filter).into_owned()
}

/// What writing a drawing's row needs.
struct Writer {
    price: PriceFormat,
    /// A drawing from a newer version is numbered among those, by id.
    unreadable: Vec<u64>,
}

impl Writer {
    fn new(inputs: &Inputs) -> Self {
        let mut unreadable: Vec<u64> = inputs
            .drawings
            .iter()
            .filter(|drawing| matches!(drawing, Drawing::Unreadable(_)))
            .map(Drawing::stored_id)
            .collect();
        unreadable.sort_unstable();
        Self {
            price: inputs.price,
            unreadable,
        }
    }

    /// The row of a drawing; `None` for what is not an object (a ruler, or something stored
    /// that is not even a drawing). A drawing this version cannot read (a tool, or a field, from
    /// a newer build) is listed, so it is not just invisible: it can be deleted, nothing else.
    fn row(&self, drawing: &Drawing, depth: u8) -> Option<Row> {
        if let Drawing::Unreadable(_) = drawing {
            let id = drawing.stored_id();
            let number = self.unreadable.partition_point(|other| *other < id) + 1;
            return (id != 0).then(|| Row {
                detail: tr!("Update DegenView to see it").to_owned(),
                depth,
                ..Row::plain(
                    Key::Drawing(id),
                    tr!("From a newer version {number}", number = number),
                )
            });
        }
        let tool = drawing.tool().filter(|_| !drawing.is_ruler())?;
        let (label, detail) = self.words(drawing, tool);
        Some(Row {
            detail,
            name: drawing
                .filing()
                .map_or_else(String::new, |filing| filing.name.clone()),
            shown: Some(!drawing.hidden()),
            locked: Some(drawing.locked()),
            tool: Some(tool),
            reach: drawing.filing().and_then(|filing| filing.reach),
            depth,
            members: vec![drawing.id()],
            ..Row::plain(Key::Drawing(drawing.id()), label)
        })
    }

    /// What tells this drawing from another of its tool, and a quieter second thing: the name it
    /// was given, else its words, with its prices after; else its prices, with its date after.
    /// The tool itself is the row's icon.
    fn words(&self, drawing: &Drawing, tool: Tool) -> (String, String) {
        let name = drawing.filing().map_or("", |filing| filing.name.as_str());
        let own = if name.is_empty() {
            drawing
                .summary()
                .unwrap_or_else(|| drawing.text().to_owned())
        } else {
            name.to_owned()
        };
        let own = own
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_owned);

        let anchors = drawing.anchors();
        let (Some(first), Some(last)) = (anchors.first(), anchors.last()) else {
            return (
                own.unwrap_or_else(|| tool.label().to_owned()),
                String::new(),
            );
        };
        // A vertical line is a time, written as its tag on the axis is: its price is only where
        // it was clicked.
        let price = (tool != Tool::VerticalLine).then(|| {
            let from = self.price.format(first.price);
            let to = self.price.format(last.price);
            if from == to {
                from
            } else {
                format!("{from} → {to}")
            }
        });
        let time = crate::format::timestamp(first.time_ms);
        match (own, price) {
            (Some(own), price) => (own, price.unwrap_or(time)),
            (None, Some(price)) => (price, date_of(first.time_ms)),
            (None, None) => (time, String::new()),
        }
    }
}

/// `YYYY-MM-DD` in UTC, as the drawings' own time tags are.
fn date_of(time_ms: i64) -> String {
    let mut text = crate::format::timestamp(time_ms);
    text.truncate("YYYY-MM-DD".len());
    text
}

/// What a run of rows adds up to, for the row of the group holding it.
struct Held {
    /// The drawings among them and under them.
    total: usize,
    /// The ids of those the panel can change.
    members: Vec<u64>,
    /// Whether any of those shows, and whether all are locked.
    shown: bool,
    locked: bool,
    /// How many groups one inside another.
    height: u8,
    /// How far the furthest of them is shared: a group's are shared alike.
    reach: Option<Reach>,
}

/// Appends the rows of `nodes` to `out`, each group's before what it holds.
fn drawing_rows(nodes: &[Node], writer: &Writer, depth: u8, out: &mut Vec<Row>) -> Held {
    let mut held = Held {
        total: 0,
        members: Vec::new(),
        shown: false,
        locked: true,
        height: 0,
        reach: None,
    };
    for node in nodes {
        match node {
            Node::Drawing(drawing) => {
                let Some(row) = writer.row(drawing, depth) else {
                    continue;
                };
                held.total += 1;
                if row.tool.is_some() {
                    held.members.extend(&row.members);
                    held.shown |= row.shown == Some(true);
                    held.locked &= row.locked == Some(true);
                    held.reach = held.reach.max(row.reach);
                }
                out.push(row);
            }
            Node::Group(group) => {
                let at = out.len();
                out.push(Row {
                    name: group.name.clone(),
                    depth,
                    ..Row::plain(Key::Group(group.id), group.name.clone())
                });
                let inner = drawing_rows(&group.children, writer, depth + 1, out);
                held.total += inner.total;
                held.members.extend(&inner.members);
                held.shown |= inner.shown;
                held.locked &= inner.locked;
                held.height = held.height.max(inner.height + 1);
                held.reach = held.reach.max(inner.reach);
                let header = &mut out[at];
                // As on TradingView: hidden or locked only when all of it is.
                header.shown = Some(inner.shown);
                header.locked = Some(inner.locked);
                header.count = inner.total;
                header.height = inner.height + 1;
                header.members = inner.members;
                header.reach = inner.reach;
            }
        }
    }
    held
}

/// The rows to list: everything but what the folded sections and groups hold. A filter lists
/// every match whatever is folded, so a search never hides its own results.
pub fn unfolded<'a>(
    rows: &'a [Row],
    folded_sections: &HashSet<Section>,
    folded_groups: &HashSet<u64>,
    filtering: bool,
) -> Vec<&'a Row> {
    let mut section = None;
    // The depth of the folded group the walk is inside.
    let mut inside: Option<u8> = None;
    rows.iter()
        .filter(|row| {
            if let Key::Heading(heading) = row.key {
                section = Some(heading);
                inside = None;
                return true;
            }
            if filtering {
                return true;
            }
            if section.is_some_and(|section| folded_sections.contains(&section)) {
                return false;
            }
            if inside.is_some_and(|depth| row.depth > depth) {
                return false;
            }
            inside = match row.key {
                Key::Group(id) if folded_groups.contains(&id) => Some(row.depth),
                _ => None,
            };
            true
        })
        .collect()
}

// MARK: What is selected

/// What the selected drawings stand for when something is done to the tree's shape: what was
/// picked in the tree, a group picked by its own row as the group, while that still is the
/// selection; else the drawings themselves. A group never counts for being full of selected
/// drawings. `picked` that no longer is the selection is forgotten. Topmost first.
pub fn targets(every: &[Row], selected: &[u64], picked: &mut Vec<Item>) -> Vec<Item> {
    let selected: HashSet<u64> = selected.iter().copied().collect();
    if !picked.is_empty() {
        let chosen: HashSet<Item> = picked.iter().copied().collect();
        let (items, ids) = outermost(every, |row| {
            row.key.item().is_some_and(|item| chosen.contains(&item))
        });
        if !items.is_empty() && ids == selected {
            return items;
        }
        picked.clear();
    }
    outermost(
        every,
        |row| matches!(row.key, Key::Drawing(id) if selected.contains(&id)),
    )
    .0
}

/// The rows `wanted` that no other wanted row holds, and the drawings they stand for.
fn outermost(every: &[Row], wanted: impl Fn(&Row) -> bool) -> (Vec<Item>, HashSet<u64>) {
    let mut items = Vec::new();
    let mut ids = HashSet::new();
    // The depth of the group already taken that the walk is inside.
    let mut inside: Option<u8> = None;
    for row in every {
        let Some(item) = row.key.item() else {
            continue;
        };
        if inside.is_some_and(|depth| row.depth > depth) {
            continue;
        }
        inside = None;
        if wanted(row) {
            items.push(item);
            ids.extend(&row.members);
            inside = matches!(item, Item::Group(_)).then_some(row.depth);
        }
    }
    (items, ids)
}

/// The rows `targets` take along: their own and all they hold.
pub fn covered(every: &[Row], targets: &[Item]) -> HashSet<Key> {
    let targets: HashSet<Item> = targets.iter().copied().collect();
    let mut keys = HashSet::new();
    let mut inside: Option<u8> = None;
    for row in every {
        let Some(item) = row.key.item() else {
            continue;
        };
        if inside.is_none_or(|depth| row.depth <= depth) {
            inside = None;
            if !targets.contains(&item) {
                continue;
            }
            inside = Some(row.depth);
        }
        keys.insert(row.key);
    }
    keys
}

/// The rows under the group row at `index`.
fn inside(every: &[Row], index: usize) -> impl Iterator<Item = (usize, &Row)> {
    let depth = every[index].depth;
    every
        .iter()
        .enumerate()
        .skip(index + 1)
        .take_while(move |(_, row)| row.key.item().is_some() && row.depth > depth)
}

/// `targets` without the row `key`: a group holding it gives way to the rest of what it holds,
/// its own groups still groups.
pub fn without(every: &[Row], targets: &[Item], key: Key) -> Vec<Item> {
    let held = covered(every, targets);
    let removed = every.iter().position(|row| row.key == key);
    let gone: HashSet<Key> = removed
        .map(|index| {
            std::iter::once(key)
                .chain(inside(every, index).map(|(_, row)| row.key))
                .collect()
        })
        .unwrap_or_default();
    let holds_it: HashSet<Key> = (0..every.len())
        .filter(|index| inside(every, *index).any(|(_, row)| row.key == key))
        .map(|index| every[index].key)
        .collect();
    outermost(every, |row| {
        held.contains(&row.key) && !gone.contains(&row.key) && !holds_it.contains(&row.key)
    })
    .0
}

/// Whether the rows `taken` include all of the group row at `index`: itself and, unless it is
/// folded, everything it holds.
pub fn wholly_in(every: &[Row], index: usize, taken: &HashSet<Key>, folded: &HashSet<u64>) -> bool {
    let row = &every[index];
    if !taken.contains(&row.key) {
        return false;
    }
    if matches!(row.key, Key::Group(id) if folded.contains(&id)) {
        return true;
    }
    inside(every, index)
        .filter(|(_, child)| child.depth == row.depth + 1)
        .all(|(at, child)| match child.key {
            Key::Group(_) => wholly_in(every, at, taken, folded),
            _ => taken.contains(&child.key),
        })
}

// MARK: Moving drawings and groups

/// Where on screen a carried drawing or group would go, as the panel draws it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mark {
    /// A line above list row `index` (`list.len()` is below the last), indented `depth` groups.
    Line { index: usize, depth: u8 },
    /// The group of list row `index` lit: it lands inside.
    Into { index: usize },
}

/// The groups list row `index` is inside, and the row itself when it is one.
fn chain(list: &[&Row], index: usize) -> impl Iterator<Item = Item> {
    let mut depth = u16::from(list[index].depth) + 1;
    list[..=index].iter().rev().filter_map(move |row| {
        if u16::from(row.depth) < depth {
            depth = u16::from(row.depth);
            row.key.item()
        } else {
            None
        }
    })
}

/// Where `carried` lands with the pointer `fraction` of the way down list row `index`
/// (`list.len()` or past it is below the list). As on TradingView, a drop on a group's header
/// puts it at the top of the group, folded or not. `None` where there is nothing to land on: a
/// row that is not a drawing's or a group's, one of the carried ones or inside it, or a place so
/// deep that the `height` groups carried would pass the limit.
pub fn landing(
    list: &[&Row],
    index: usize,
    fraction: f32,
    carried: &HashSet<Item>,
    height: u8,
    folded: &HashSet<u64>,
) -> Option<(Place, Mark)> {
    let first = list.iter().position(|row| row.key.item().is_some())?;
    if index >= list.len() {
        return Some((
            Place::Bottom,
            Mark::Line {
                index: list.len(),
                depth: 0,
            },
        ));
    }
    // Over what is above the drawings, the top of them.
    let (index, fraction) = if index < first {
        (first, 0.0)
    } else {
        (index, fraction)
    };
    let row = list[index];
    let item = row.key.item()?;
    if chain(list, index).any(|held| carried.contains(&held)) {
        return None;
    }
    let above = (
        Place::Above(item),
        Mark::Line {
            index,
            depth: row.depth,
        },
    );
    // Past everything the row holds, which a folded group does not show.
    let below = (
        Place::Below(item),
        Mark::Line {
            index: index + 1,
            depth: row.depth,
        },
    );
    let place = match item {
        Item::Drawing(_) if fraction < 0.5 => above,
        Item::Drawing(_) => below,
        Item::Group(_) if fraction < 0.3 => above,
        Item::Group(id) if fraction > 0.7 && folded.contains(&id) => below,
        Item::Group(id) => (Place::Into(id), Mark::Into { index }),
    };
    let depth = match place.1 {
        Mark::Line { depth, .. } => depth,
        Mark::Into { .. } => row.depth + 1,
    };
    (usize::from(depth) + usize::from(height) <= MAX_GROUP_DEPTH).then_some(place)
}

/// What a row can be moved among: rows of one kind are one stack. Built-in indicators have a fixed
/// order, so they are in none, and drawings move through the tree (`landing`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stack {
    Overlays,
    Scripts,
}

fn stack_of(key: Key) -> Option<Stack> {
    match key {
        Key::Overlay(_) => Some(Stack::Overlays),
        Key::Indicator(IndicatorKey::Script(_)) => Some(Stack::Scripts),
        Key::Heading(_)
        | Key::Symbol
        | Key::Broker(_)
        | Key::Drawing(_)
        | Key::Group(_)
        | Key::Indicator(IndicatorKey::BuiltIn(_)) => None,
    }
}

/// Whether the user can pick the row up to reorder it. A drawing from a newer version (it has no
/// tool) stays where it is, as in the row menu.
pub fn draggable(row: &Row) -> bool {
    match row.key {
        Key::Drawing(_) => row.tool.is_some(),
        Key::Group(_) => true,
        key => stack_of(key).is_some(),
    }
}

/// The rows `key` can be dropped among, in the order the tree shows them (itself included).
pub fn siblings(rows: &[Row], key: Key) -> Vec<Key> {
    let Some(stack) = stack_of(key) else {
        return Vec::new();
    };
    rows.iter()
        .map(|row| row.key)
        .filter(|candidate| stack_of(*candidate) == Some(stack))
        .collect()
}

/// The row `from` takes the place of when it is dropped into insertion gap `gap` (0 is above the
/// first sibling, `siblings.len()` below the last; a larger gap counts as the last). `None` when
/// the drop leaves it where it is: its own two gaps, or a row that is not among `siblings`.
pub fn drop_over(siblings: &[Key], from: Key, gap: usize) -> Option<Key> {
    let from_index = siblings.iter().position(|key| *key == from)?;
    let gap = gap.min(siblings.len());
    let to = if gap > from_index { gap - 1 } else { gap };
    (to != from_index).then(|| siblings[to])
}

#[cfg(test)]
mod tests;
