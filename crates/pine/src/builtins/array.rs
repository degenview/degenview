//! `array.*`, ported from `PineRuntimeSession+Arrays.swift`. Pure over the run's `RuntimeState`
//! (arrays live in `state.arrays`, by handle, see `runtime::arrays`), so the session only has to evaluate and bind the
//! call's arguments: `parameters(name)` lists the names to bind, in positional order, and
//! `call` does the rest.

use std::cmp::Ordering;

use super::number_format;
use crate::runtime::arrays::{Array, MAX_SLICE_DEPTH, OutOfBounds, Removal, Window};
use crate::runtime::fast_hash::FastMap;
use crate::runtime::state::RuntimeState;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

/// The most parameters a builtin binds by name (`ta.alma`).
const BOUND_CAPACITY: usize = 6;

/// Evaluated arguments by parameter name. A builtin has a handful of parameters with static names,
/// so this is a short list searched in order: binding a call allocates nothing, where a table of
/// owned names cost an allocation per argument on every `array.get` in a loop.
pub struct Bound {
    entries: [(&'static str, RuntimeValue); BOUND_CAPACITY],
    len: usize,
}

impl Default for Bound {
    fn default() -> Self {
        Self {
            entries: [const { ("", RuntimeValue::Na) }; BOUND_CAPACITY],
            len: 0,
        }
    }
}

impl Bound {
    pub fn get(&self, name: &str) -> Option<&RuntimeValue> {
        self.entries[..self.len]
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, value)| value)
    }

    /// Binds `name`, replacing an earlier binding of it.
    pub fn insert(&mut self, name: &'static str, value: RuntimeValue) {
        if let Some(entry) = self.entries[..self.len]
            .iter_mut()
            .find(|(candidate, _)| *candidate == name)
        {
            entry.1 = value;
            return;
        }
        assert!(
            self.len < BOUND_CAPACITY,
            "a builtin binds at most {BOUND_CAPACITY} parameters"
        );
        self.entries[self.len] = (name, value);
        self.len += 1;
    }
}

impl FromIterator<(&'static str, RuntimeValue)> for Bound {
    fn from_iter<I: IntoIterator<Item = (&'static str, RuntimeValue)>>(pairs: I) -> Self {
        let mut bound = Self::default();
        for (name, value) in pairs {
            bound.insert(name, value);
        }
        bound
    }
}

/// Parameter names per operation, in positional order. Operations not listed take `id`.
pub fn parameters(name: &str) -> &'static [&'static str] {
    if name == "array.new" || name.starts_with("array.new_") {
        return &["size", "initial_value"];
    }
    match name {
        "array.push" | "array.unshift" | "array.includes" | "array.indexof"
        | "array.lastindexof" => &["id", "value"],
        "array.binary_search"
        | "array.binary_search_leftmost"
        | "array.binary_search_rightmost" => &["id", "val", "sort_field"],
        "array.max" | "array.min" => &["id", "nth"],
        "array.fill" => &["id", "value", "index_from", "index_to"],
        "array.get" | "array.remove" => &["id", "index"],
        "array.set" | "array.insert" => &["id", "index", "value"],
        "array.sort" | "array.sort_indices" => &["id", "order", "sort_field"],
        "array.join" => &["id", "separator"],
        "array.concat" => &["id1", "id2"],
        "array.slice" => &["id", "index_from", "index_to"],
        "array.variance" | "array.stdev" => &["id", "biased"],
        "array.percentile_nearest_rank" | "array.percentile_linear_interpolation" => {
            &["id", "percentage"]
        }
        "array.covariance" => &["id1", "id2", "biased"],
        "array.percentrank" => &["id", "index"],
        _ => &["id"],
    }
}

/// Whether `name` is an `array.*` function this module handles.
pub fn handles(name: &str) -> bool {
    // Every known name has the prefix, so a `map.*` or `matrix.*` call skips the scan of `KNOWN`.
    name.starts_with("array.")
        && (name.starts_with("array.new_") || name == "array.from" || KNOWN.contains(&name))
}

/// Every `array.*` name this module handles besides the `array.new_<type>` family it matches by
/// prefix. The editor offers exactly these.
pub const KNOWN: [&str; 50] = [
    "array.fill",
    "array.lastindexof",
    "array.abs",
    "array.standardize",
    "array.binary_search",
    "array.binary_search_leftmost",
    "array.binary_search_rightmost",
    "array.push",
    "array.unshift",
    "array.set",
    "array.insert",
    "array.remove",
    "array.shift",
    "array.pop",
    "array.clear",
    "array.reverse",
    "array.sort",
    "array.concat",
    "array.get",
    "array.size",
    "array.sort_indices",
    "array.first",
    "array.last",
    "array.includes",
    "array.indexof",
    "array.join",
    "array.copy",
    "array.slice",
    "array.sum",
    "array.avg",
    "array.max",
    "array.min",
    "array.median",
    "array.mode",
    "array.range",
    "array.variance",
    "array.stdev",
    "array.percentile_nearest_rank",
    "array.percentile_linear_interpolation",
    "array.covariance",
    "array.percentrank",
    "array.every",
    "array.some",
    // The two constructors are matched by prefix and name above; kept here so `handles` is total.
    "array.from",
    "array.new",
    "array.new_float",
    "array.new_int",
    "array.new_bool",
    "array.new_string",
    "array.new_color",
];

fn runtime_error(code: &str, message: String, range: SourceRange) -> Diagnostic {
    Diagnostic::error(code, DiagnosticCategory::Runtime, message, range)
}

/// A fresh array holding `items`; the handle value a script keeps.
pub fn new_array(state: &mut RuntimeState, items: Vec<RuntimeValue>) -> RuntimeValue {
    allocate(state, Array::Own(items))
}

fn allocate(state: &mut RuntimeState, array: Array) -> RuntimeValue {
    RuntimeValue::Ref(RefKind::Array, insert(state, array))
}

fn insert(state: &mut RuntimeState, array: Array) -> usize {
    state.next_reference += 1;
    let id = state.next_reference;
    state.arrays.insert(id, array);
    id
}

/// Run as an execution ends, before what it made is kept or committed: of the slices it took
/// (numbered after `before`), marks those that took an array after a `var` had claimed it
/// (`claimed`: the array, and the last handle given out when it was claimed).
pub fn mark_parted_slices(
    state: &mut RuntimeState,
    before: usize,
    claimed: &FastMap<usize, usize>,
) {
    if claimed.is_empty() {
        return;
    }
    for id in before + 1..=state.next_reference {
        let Some(&Array::Window(window)) = state.arrays.get(&id) else {
            continue;
        };
        if matches!(state.arrays.get(&window.parent), Some(Array::Own(_)))
            && claimed.get(&window.parent).is_some_and(|&mark| id > mark)
        {
            let parted = Window {
                parted: true,
                ..window
            };
            state.arrays.insert(id, Array::Window(parted));
        }
    }
}

/// Run as a bar confirms, for the slices made on it: `since` is the last handle given out before
/// it. Two kinds stop looking through what they were taken from, each by being re-pointed at a copy
/// nothing else names:
///
/// - a slice of a slice stays linked to it only on the bar that took it: from then on TradingView
///   lets whatever names the first slice hold a window of its own, and the second keeps looking
///   through the one as it was;
/// - a slice of an array taken after a `var` had claimed that array (`Window::parted`) looks at a
///   copy of the elements from then on.
///
/// Slices detached from the same thing keep sharing the one copy.
pub fn detach_slices(state: &mut RuntimeState, since: usize) {
    let mut copies: FastMap<usize, usize> = FastMap::default();
    // Handles grow, so a slice is reached after the one it was taken from.
    for id in since + 1..=state.next_reference {
        let Some(&Array::Window(window)) = state.arrays.get(&id) else {
            continue;
        };
        match state.arrays.get(&window.parent) {
            Some(Array::Window(_)) => {}
            Some(Array::Own(_)) if window.parted => {}
            _ => continue,
        }
        let copy = match copies.get(&window.parent) {
            Some(&copy) => copy,
            None => {
                // The window or the elements, as they are as the bar ends.
                let Some(kept) = state.arrays.get(&window.parent).cloned() else {
                    continue;
                };
                let copy = insert(state, kept);
                state.detached_copies.push(copy);
                copies.insert(window.parent, copy);
                copy
            }
        };
        let detached = Window {
            parent: copy,
            parted: false,
            ..window
        };
        state.arrays.insert(id, Array::Window(detached));
    }
}

/// The operations that only look at one element or the length. A loop over an array runs them on
/// every pass, so they answer from where the array is in the table, without lending it out, and a
/// call with positional arguments does not bind them by name either.
#[derive(Clone, Copy)]
pub enum Read {
    Get,
    Size,
}

impl Read {
    /// The read `member` names: `size` in `array.size(a)` and in `a.size()`.
    pub fn of(member: &str) -> Option<Self> {
        match member {
            "get" => Some(Self::Get),
            "size" => Some(Self::Size),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Get => "array.get",
            Self::Size => "array.size",
        }
    }

    /// How many operands it takes: the array, then `index`.
    pub fn operands(self) -> usize {
        match self {
            Self::Get => 2,
            Self::Size => 1,
        }
    }

    /// `operands` are the array and, for `get`, the index.
    pub fn run(
        self,
        operands: &[Option<&RuntimeValue>],
        state: &RuntimeState,
        range: SourceRange,
    ) -> Result<RuntimeValue, Diagnostic> {
        let items = match operands.first().copied().flatten() {
            Some(RuntimeValue::Ref(RefKind::Array, id)) => state.arrays.items(*id),
            _ => None,
        }
        .ok_or_else(|| not_an_array(self.name(), range))?;
        Ok(match self {
            Self::Size => RuntimeValue::Int(items.len() as i64),
            Self::Get => {
                let index = operands.get(1).copied().flatten();
                match position(self.name(), index, items.len(), false, range)? {
                    Some(at) => items[at].clone(),
                    None => no_value(items),
                }
            }
        })
    }
}

fn not_an_array(name: &str, range: SourceRange) -> Diagnostic {
    runtime_error(
        "PINE4011",
        format!("{name} requires an array; got na."),
        range,
    )
}

/// The whole number an argument means: none when it is left out or `na`. A fraction means no
/// element or size (TradingView does not compile one), so it stops the script rather than pass
/// for `na`.
pub(crate) fn whole(
    name: &str,
    value: Option<&RuntimeValue>,
    range: SourceRange,
) -> Result<Option<i64>, Diagnostic> {
    let Some(value) = value.filter(|value| !value.is_na()) else {
        return Ok(None);
    };
    value.int_value().map(Some).ok_or_else(|| {
        let shown = value
            .number()
            .map_or_else(String::new, |n| format!(" ({n})"));
        runtime_error(
            "PINE4010",
            format!("{name} needs a whole number, not a fraction{shown}."),
            range,
        )
    })
}

/// The element `get`, `set`, `insert` and `remove` mean by `index`: a negative one counts from the
/// end (-1 is the last), and a `na` one names none, which is not an error. `allow_end` admits the
/// place after the last element (`insert`).
fn position(
    name: &str,
    value: Option<&RuntimeValue>,
    count: usize,
    allow_end: bool,
    range: SourceRange,
) -> Result<Option<usize>, Diagnostic> {
    let Some(index) = whole(name, value, range)? else {
        return Ok(None);
    };
    let from_start = if index < 0 {
        index + count as i64
    } else {
        index
    };
    match usize::try_from(from_start) {
        Ok(at) if at < count + usize::from(allow_end) => Ok(Some(at)),
        _ => Err(out_of_bounds(name, &index.to_string(), count, range)),
    }
}

/// What a read that names no element gives: `false` from an array of bools, which have no `na`.
fn no_value(items: &[RuntimeValue]) -> RuntimeValue {
    match items.first() {
        Some(RuntimeValue::Bool(_)) => RuntimeValue::Bool(false),
        _ => RuntimeValue::Na,
    }
}

/// An index the other functions take, which counts from the start only.
fn element_index(
    name: &str,
    index: i64,
    count: usize,
    range: SourceRange,
) -> Result<usize, Diagnostic> {
    match usize::try_from(index) {
        Ok(at) if at < count => Ok(at),
        _ => Err(out_of_bounds(name, &index.to_string(), count, range)),
    }
}

fn out_of_bounds(name: &str, index: &str, size: usize, range: SourceRange) -> Diagnostic {
    runtime_error(
        "PINE4010",
        format!("{name} index {index} is out of bounds (size {size})."),
        range,
    )
}

/// `array.pop`, `shift`, `first` and `last` need an element to give: TradingView stops the script
/// on an empty array, where a `na` would pass for an element.
fn no_element(name: &str, range: SourceRange) -> Diagnostic {
    runtime_error(
        "PINE4010",
        format!("{name} cannot be called on an empty array."),
        range,
    )
}

/// Runs one `array.*` call. `all_arguments` is every evaluated argument in order (for
/// `array.from`).
pub fn call(
    name: &str,
    bound: &Bound,
    all_arguments: &[RuntimeValue],
    state: &mut RuntimeState,
    mintick: f64,
    range: SourceRange,
) -> Result<RuntimeValue, Diagnostic> {
    if name.starts_with("array.new_") {
        let size = whole(name, bound.get("size"), range)?.unwrap_or(0);
        let size = usize::try_from(size).map_err(|_| {
            runtime_error(
                "PINE4010",
                format!("{name}: cannot create an array with a negative size ({size})."),
                range,
            )
        })?;
        // An element nothing set is `na`, or `false` in a bool array: v6 has no `na` bool.
        let initial = match bound.get("initial_value") {
            None | Some(RuntimeValue::Na) if name == "array.new_bool" => RuntimeValue::Bool(false),
            given => given.cloned().unwrap_or(RuntimeValue::Na),
        };
        return Ok(new_array(state, vec![initial; size]));
    }
    if name == "array.from" {
        return Ok(new_array(state, all_arguments.to_vec()));
    }
    if let Some(read) = name.strip_prefix("array.").and_then(Read::of) {
        return read.run(&[bound.get("id"), bound.get("index")], state, range);
    }
    // The two-array functions name their first array `id1`.
    let Some(RuntimeValue::Ref(RefKind::Array, id)) = bound.get("id").or_else(|| bound.get("id1"))
    else {
        return Err(not_an_array(name, range));
    };
    let id = *id;
    let missing = || not_an_array(name, range);
    let span = state.arrays.span(id).ok_or_else(missing)?;
    let context = Context {
        name,
        id,
        size: span.len,
        past_parent: name == "array.copy" && state.arrays.starts_past_parent(id),
        overhang: state.arrays.overhang(id),
        sliced: state.arrays.depth(id) > 0,
        bound,
        mintick,
        range,
    };
    if let Some(mutated) = context.mutate(state)? {
        return Ok(mutated);
    }
    // The elements leave the table while a query runs, so an `array.get` in a loop does not copy the
    // array and a query may make a new one. `array.covariance` reads a second array, which may have
    // the same elements, so it works on a copy.
    let outcome = if name == "array.covariance" {
        let items = state.arrays.items(id).ok_or_else(missing)?.to_vec();
        context.query(state, &items)
    } else {
        let root = state.arrays.lend(&span.root).ok_or_else(missing)?;
        let outcome = context.query(state, span.of(root.own()));
        state.arrays.give_back(span.root, root);
        outcome
    };
    outcome?.ok_or_else(|| {
        runtime_error(
            "PINE4007",
            format!("Unknown or unsupported function '{name}'."),
            range,
        )
    })
}

struct Context<'a> {
    name: &'a str,
    /// The array the call works on.
    id: usize,
    /// The elements it holds as the call begins.
    size: usize,
    /// Whether it is a slice that begins after its parent ends. Asked before a query lends the
    /// elements out.
    past_parent: bool,
    /// Where a slice's stored end points when its parent has shrunk under it (`Table::overhang`).
    overhang: Option<(usize, usize)>,
    /// Whether it is a slice, asked before the elements are lent out.
    sliced: bool,
    bound: &'a Bound,
    mintick: f64,
    range: SourceRange,
}

impl Context<'_> {
    fn value(&self) -> RuntimeValue {
        // `binary_search*` calls its parameter `val`.
        self.bound
            .get("value")
            .or_else(|| self.bound.get("val"))
            .cloned()
            .unwrap_or(RuntimeValue::Na)
    }

    fn descending(&self) -> bool {
        self.bound.get("order").and_then(RuntimeValue::text_value) == Some("order.descending")
    }

    /// The `index` argument of `set`, `insert` and `remove`.
    fn position(&self, count: usize, allow_end: bool) -> Result<Option<usize>, Diagnostic> {
        position(
            self.name,
            self.bound.get("index"),
            count,
            allow_end,
            self.range,
        )
    }

    /// The [`whole`] number bound to `key`.
    fn whole(&self, key: &str) -> Result<Option<i64>, Diagnostic> {
        whole(self.name, self.bound.get(key), self.range)
    }

    fn require_array(
        &self,
        state: &RuntimeState,
        value: Option<&RuntimeValue>,
    ) -> Result<Vec<RuntimeValue>, Diagnostic> {
        match value {
            Some(RuntimeValue::Ref(RefKind::Array, id)) => {
                state.arrays.items(*id).map(<[_]>::to_vec)
            }
            _ => None,
        }
        .ok_or_else(|| {
            runtime_error(
                "PINE4011",
                format!("{} requires two arrays.", self.name),
                self.range,
            )
        })
    }

    /// Operations that change the array. None when the call is not one of them.
    fn mutate(&self, state: &mut RuntimeState) -> Result<Option<RuntimeValue>, Diagnostic> {
        let (id, size) = (self.id, self.size);
        let refused = |error: OutOfBounds| {
            out_of_bounds(self.name, &error.index.to_string(), error.size, self.range)
        };
        match self.name {
            "array.push" => state
                .arrays
                .insert_at(id, size, [self.value()])
                .map_err(refused)?,
            "array.unshift" => state
                .arrays
                .insert_at(id, 0, [self.value()])
                .map_err(refused)?,
            // A `na` index writes nothing, appends on `insert` and removes nothing.
            "array.set" => {
                if let Some(index) = self.position(size, false)? {
                    if let Some(items) = state.arrays.items_mut(id) {
                        items[index] = self.value();
                    }
                    state.arrays.clamp_ends(id);
                }
            }
            "array.insert" => {
                let index = self.position(size, true)?.unwrap_or(size);
                state
                    .arrays
                    .insert_at(id, index, [self.value()])
                    .map_err(refused)?;
            }
            "array.remove" => {
                return Ok(match self.position(size, false)? {
                    Some(index) => state.arrays.remove_at(id, index, 1, Removal::Index),
                    None => state.arrays.items(id).map(no_value),
                });
            }
            "array.shift" | "array.pop" => {
                if size == 0 {
                    return Err(no_element(self.name, self.range));
                }
                let index = if self.name == "array.pop" {
                    size - 1
                } else {
                    0
                };
                return Ok(state.arrays.remove_at(id, index, 1, Removal::End));
            }
            "array.clear" => state.arrays.clear_array(id),
            // `index_from` has to name an element, so an empty array cannot be filled; an
            // `index_to` at or before it fills nothing.
            "array.fill" => {
                let from = self.whole("index_from")?.unwrap_or(0);
                let from = element_index(self.name, from, size, self.range)?;
                let to = self.whole("index_to")?.unwrap_or(size as i64);
                let to = usize::try_from(to)
                    .ok()
                    .filter(|to| *to <= size)
                    .ok_or_else(|| out_of_bounds(self.name, &to.to_string(), size, self.range))?;
                if to > from {
                    if let Some(items) = state.arrays.items_mut(id) {
                        items[from..to].fill(self.value());
                    }
                    state.arrays.clamp_ends(id);
                }
            }
            "array.reverse" => {
                let id = state.arrays.reordered(id);
                if let Some(items) = state.arrays.items_mut(id) {
                    items.reverse();
                }
            }
            "array.sort" => {
                let id = state.arrays.reordered(id);
                if let Some(items) = state.arrays.items_mut(id) {
                    sort(items, self.descending(), self.mintick);
                }
            }
            "array.concat" => {
                let added = self.require_array(state, self.bound.get("id2"))?;
                let Some(&RuntimeValue::Ref(_, other)) = self.bound.get("id2") else {
                    return Ok(None);
                };
                let root = |id| state.arrays.span(id).map(|span| span.root);
                if root(id) != root(other) {
                    let end = state.arrays.end(id);
                    state.arrays.insert_at(id, end, added).map_err(refused)?;
                } else {
                    // Both look at the same elements: TradingView reads each one as it gets to
                    // it, with those already added in place.
                    let count = added.len();
                    for at in 0..count {
                        let Some(item) = state.arrays.items(other).and_then(|items| items.get(at))
                        else {
                            break;
                        };
                        let item = item.clone();
                        let end = state.arrays.end(id);
                        state.arrays.insert_at(id, end, [item]).map_err(refused)?;
                    }
                }
                return Ok(Some(RuntimeValue::Ref(RefKind::Array, id)));
            }
            _ => return Ok(None),
        }
        Ok(Some(RuntimeValue::Void))
    }

    /// Operations that only read `items`. None when the call is not one of them.
    fn query(
        &self,
        state: &mut RuntimeState,
        items: &[RuntimeValue],
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        let value = self.value();
        Ok(Some(match self.name {
            "array.sort_indices" => {
                let indices = sorted_indices(items, self.descending(), self.mintick);
                new_array(state, indices)
            }
            "array.first" | "array.last" => {
                if let ("array.last", Some((index, size)), false) =
                    (self.name, self.overhang, items.is_empty())
                {
                    return Err(out_of_bounds(
                        self.name,
                        &index.to_string(),
                        size,
                        self.range,
                    ));
                }
                let end = if self.name == "array.first" {
                    items.first()
                } else {
                    items.last()
                };
                end.cloned()
                    .ok_or_else(|| no_element(self.name, self.range))?
            }
            "array.includes" => RuntimeValue::Bool(matches_in(items, &value).any(|found| found)),
            "array.indexof" => RuntimeValue::Int(
                matches_in(items, &value)
                    .position(|found| found)
                    .map_or(-1, |i| i as i64),
            ),
            "array.lastindexof" => RuntimeValue::Int(
                matches_in(items, &value)
                    .rposition(|found| found)
                    .map_or(-1, |i| i as i64),
            ),
            "array.binary_search"
            | "array.binary_search_leftmost"
            | "array.binary_search_rightmost" => binary_search(self.name, items, &value),
            "array.abs" => {
                let absolute = items
                    .iter()
                    .map(|item| match item {
                        RuntimeValue::Int(x) => RuntimeValue::Int(x.saturating_abs()),
                        RuntimeValue::Float(x) => RuntimeValue::Float(x.abs()),
                        other => other.clone(),
                    })
                    .collect();
                new_array(state, absolute)
            }
            "array.standardize" => {
                let numbers: Vec<f64> = items.iter().filter_map(RuntimeValue::number).collect();
                let count = numbers.len() as f64;
                let mean = numbers.iter().sum::<f64>() / count;
                let deviation =
                    (numbers.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / count).sqrt();
                let scaled = items
                    .iter()
                    .map(|item| match item.number() {
                        Some(x) if deviation > 0.0 => RuntimeValue::Float((x - mean) / deviation),
                        Some(_) => RuntimeValue::Float(0.0),
                        None => RuntimeValue::Na,
                    })
                    .collect();
                new_array(state, scaled)
            }
            "array.join" => {
                let separator = self
                    .bound
                    .get("separator")
                    .and_then(RuntimeValue::text_value)
                    .unwrap_or("");
                RuntimeValue::String(
                    items
                        .iter()
                        .map(number_format::message_item)
                        .collect::<Vec<_>>()
                        .join(separator),
                )
            }
            "array.copy" => {
                if self.past_parent {
                    return Err(runtime_error(
                        "PINE4010",
                        "Slice is out of bounds of the parent array.".to_owned(),
                        self.range,
                    ));
                }
                new_array(state, items.to_vec())
            }
            "array.slice" => self.slice(state, items.len())?,
            // An empty slice sums to 0; an empty array of its own has no sum.
            "array.sum" if self.sliced && items.is_empty() => RuntimeValue::Int(0),
            "array.sum" | "array.avg" => aggregate(self.name, items),
            "array.max" | "array.min" => self.extreme(items)?,
            "array.median" | "array.mode" | "array.range" | "array.variance" | "array.stdev" => {
                statistic(self.name, self.bound, items)
            }
            "array.percentile_nearest_rank" | "array.percentile_linear_interpolation" => {
                self.percentile(items)?
            }
            "array.covariance" => self.covariance(state, items)?,
            "array.percentrank" => self.percentrank(items)?,
            "array.every" => RuntimeValue::Bool(items.iter().all(is_truthy)),
            "array.some" => RuntimeValue::Bool(items.iter().any(is_truthy)),
            _ => return Ok(None),
        }))
    }

    /// `array.max(id, nth)` / `array.min(id, nth)`: the greatest (smallest) number, or the `nth`
    /// greatest (smallest) counting from 0. `nth` has to be below the array's size; `na` entries
    /// are left out, so an `nth` past the last number gives that number. `na` when there is none.
    /// A slice checks nothing (TradingView): a negative `nth` is 0, one past the end the last.
    fn extreme(&self, items: &[RuntimeValue]) -> Result<RuntimeValue, Diagnostic> {
        let nth = self.whole("nth")?.unwrap_or(0);
        let nth = if self.sliced || items.is_empty() {
            usize::try_from(nth).unwrap_or(0)
        } else {
            element_index(self.name, nth, items.len(), self.range)?
        };
        let mut numbers: Vec<f64> = items.iter().filter_map(RuntimeValue::number).collect();
        numbers.sort_by(f64::total_cmp);
        if self.name == "array.max" {
            numbers.reverse();
        }
        Ok(numbers
            .get(nth)
            .or(numbers.last())
            .map_or(RuntimeValue::Na, |number| RuntimeValue::Float(*number)))
    }

    /// `array.percentile_nearest_rank` / `array.percentile_linear_interpolation`. Unlike the other
    /// statistics, `na` entries count towards the size and sort last, so a rank that lands on one
    /// is `na`. A `na` percentage is 0 for the nearest rank and `na` for the interpolation. A slice
    /// holds a percentage outside 0..100 at the end it passed, but still refuses a nearest rank
    /// above 100 (TradingView).
    fn percentile(&self, items: &[RuntimeValue]) -> Result<RuntimeValue, Diagnostic> {
        let percentage = self.bound.get("percentage").and_then(RuntimeValue::number);
        let nearest = self.name == "array.percentile_nearest_rank";
        if let Some(outside) = percentage
            .filter(|p| !(0.0..=100.0).contains(p))
            .filter(|p| !self.sliced || (nearest && *p > 100.0))
        {
            return Err(runtime_error(
                "PINE4010",
                format!("{}: percentage {outside} is not in 0..100.", self.name),
                self.range,
            ));
        }
        let mut numbers: Vec<f64> = items.iter().filter_map(RuntimeValue::number).collect();
        numbers.sort_by(f64::total_cmp);
        if numbers.is_empty() {
            return Ok(RuntimeValue::Na);
        }
        let size = items.len() as f64;
        let at = |index: usize| {
            numbers
                .get(index)
                .map_or(RuntimeValue::Na, |number| RuntimeValue::Float(*number))
        };
        if nearest {
            let rank = (percentage.unwrap_or(0.0) * size / 100.0).ceil().max(1.0) as usize;
            return Ok(at(rank - 1));
        }
        let Some(percentage) = percentage else {
            return Ok(RuntimeValue::Na);
        };
        // Hazen's position, `p * n - 0.5` counting from 0, held inside the array (TradingView).
        let position = (percentage * size / 100.0 - 0.5).clamp(0.0, size - 1.0);
        let lower = position.floor() as usize;
        let between = position - lower as f64;
        Ok(if between == 0.0 {
            at(lower)
        } else if numbers.len() < items.len() {
            // With a `na` in the array only a position on an element has a value.
            RuntimeValue::Na
        } else {
            let upper = (numbers.len() - 1).min(lower + 1);
            RuntimeValue::Float(numbers[lower] + (numbers[upper] - numbers[lower]) * between)
        })
    }

    /// `array.slice(id, index_from, index_to)`: a window onto the array. `index_from` has to name
    /// an element, so an empty array cannot be sliced.
    fn slice(&self, state: &mut RuntimeState, size: usize) -> Result<RuntimeValue, Diagnostic> {
        let from = self.whole("index_from")?.unwrap_or(0);
        let from = element_index(self.name, from, size, self.range)?;
        let to = self.whole("index_to")?.unwrap_or(size as i64);
        if to < from as i64 {
            return Err(runtime_error(
                "PINE4010",
                "array.slice: index 'from' should be less than index 'to'.".to_owned(),
                self.range,
            ));
        }
        if to as usize > size {
            return Err(out_of_bounds(self.name, &to.to_string(), size, self.range));
        }
        if state.arrays.depth(self.id) >= MAX_SLICE_DEPTH {
            return Err(runtime_error(
                "PINE4010",
                "array.slice: cannot perform a slice operation on an array more than 10 times."
                    .to_owned(),
                self.range,
            ));
        }
        let window = Window {
            parent: self.id,
            from,
            len: to as usize - from,
            parted: false,
        };
        Ok(allocate(state, Array::Window(window)))
    }

    /// `array.percentrank(id, index)`: the share of the other elements that are at most the one
    /// at `index`, as a percentage. `na` for an empty array, a single element or a `na` element;
    /// other `na` entries are elements that are not at most it.
    fn percentrank(&self, items: &[RuntimeValue]) -> Result<RuntimeValue, Diagnostic> {
        if items.is_empty() {
            return Ok(RuntimeValue::Na);
        }
        // TradingView gives 0 for a `na` index.
        let Some(index) = self.whole("index")? else {
            return Ok(RuntimeValue::Float(0.0));
        };
        let index = element_index(self.name, index, items.len(), self.range)?;
        let others = items.len() - 1;
        let Some(reference) = items[index].number().filter(|_| others > 0) else {
            return Ok(RuntimeValue::Na);
        };
        // The element itself is one of those counted.
        let at_most = items
            .iter()
            .filter_map(RuntimeValue::number)
            .filter(|number| *number <= reference)
            .count()
            - 1;
        Ok(RuntimeValue::Float(at_most as f64 / others as f64 * 100.0))
    }

    /// `array.covariance(id1, id2, biased)` of two arrays of one size, over the pairs that are
    /// both numbers.
    fn covariance(
        &self,
        state: &RuntimeState,
        items: &[RuntimeValue],
    ) -> Result<RuntimeValue, Diagnostic> {
        let other = self.require_array(state, self.bound.get("id2"))?;
        if other.len() != items.len() {
            return Err(runtime_error(
                "PINE4010",
                format!(
                    "array.covariance: the arrays differ in size ({} and {}).",
                    items.len(),
                    other.len()
                ),
                self.range,
            ));
        }
        let pairs: Vec<(f64, f64)> = items
            .iter()
            .zip(&other)
            .filter_map(|(x, y)| Some((x.number()?, y.number()?)))
            .collect();
        let biased = self
            .bound
            .get("biased")
            .and_then(RuntimeValue::bool)
            .unwrap_or(true);
        if !(pairs.len() > 1 || (pairs.len() == 1 && biased)) {
            return Ok(RuntimeValue::Na);
        }
        let count = pairs.len() as f64;
        let mean_x = pairs.iter().map(|p| p.0).sum::<f64>() / count;
        let mean_y = pairs.iter().map(|p| p.1).sum::<f64>() / count;
        let total: f64 = pairs.iter().map(|p| (p.0 - mean_x) * (p.1 - mean_y)).sum();
        Ok(RuntimeValue::Float(
            total / if biased { count } else { count - 1.0 },
        ))
    }
}

/// Ascending: numbers first, then everything else by its printed text (`na` prints as "NaN", but
/// a `na` string is `""`). A descending sort is the ascending one backwards, `na` and ties too.
fn compare(lhs: &RuntimeValue, rhs: &RuntimeValue, mintick: f64) -> Ordering {
    match (lhs.number(), rhs.number()) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (None, None) => match (lhs, rhs) {
            (RuntimeValue::Na, RuntimeValue::String(text)) => "".cmp(&**text),
            (RuntimeValue::String(text), RuntimeValue::Na) => (**text).cmp(""),
            _ => number_format::text(lhs, mintick).cmp(&number_format::text(rhs, mintick)),
        },
    }
}

fn sort(items: &mut [RuntimeValue], descending: bool, mintick: f64) {
    items.sort_by(|a, b| compare(a, b, mintick));
    if descending {
        items.reverse();
    }
}

/// `array.sort_indices`: the indexes that would sort `items`.
pub(crate) fn sorted_indices(
    items: &[RuntimeValue],
    descending: bool,
    mintick: f64,
) -> Vec<RuntimeValue> {
    let mut indices: Vec<usize> = (0..items.len()).collect();
    indices.sort_by(|a, b| compare(&items[*a], &items[*b], mintick).then(a.cmp(b)));
    if descending {
        indices.reverse();
    }
    indices
        .into_iter()
        .map(|i| RuntimeValue::Int(i as i64))
        .collect()
}

/// Which `items` are `value`, for `indexof`, `lastindexof` and `includes`. A `na` number or color
/// is no value at all, so it is never found; a `na` string is `""`. An array of nothing but `na`
/// does not say what it holds, and there `na` is found.
fn matches_in<'a>(
    items: &'a [RuntimeValue],
    value: &'a RuntimeValue,
) -> impl DoubleEndedIterator<Item = bool> + ExactSizeIterator + 'a {
    let strings = matches!(value, RuntimeValue::String(_))
        || items
            .iter()
            .any(|item| matches!(item, RuntimeValue::String(_)));
    let unfindable = items
        .iter()
        .any(|item| item.number().is_some() || matches!(item, RuntimeValue::Color(_)));
    items.iter().map(move |item| {
        let text = |v: &'a RuntimeValue| v.text_value().or(v.is_na().then_some(""));
        match (strings, text(item), text(value)) {
            (true, Some(item), Some(value)) => item == value,
            _ => !(value.is_na() && unfindable) && item == value,
        }
    })
}

/// `array.binary_search*` over a sorted array. Plain: the index of a match or -1. Leftmost: the first
/// match, else the index of the next smaller element (0 when none is smaller). Rightmost: the last
/// match, else the index of the next larger element (the size when none is larger). A `na` value
/// is larger than every number and matches none.
fn binary_search(name: &str, items: &[RuntimeValue], target: &RuntimeValue) -> RuntimeValue {
    let target = match target.number() {
        Some(target) => target,
        None if target.is_na() => f64::INFINITY,
        None => return RuntimeValue::Int(-1),
    };
    let values: Vec<f64> = items
        .iter()
        .map(|item| item.number().unwrap_or(f64::NAN))
        .collect();
    let first_not_below = values.partition_point(|value| *value < target);
    let first_above = values.partition_point(|value| *value <= target);
    let found = first_not_below < first_above;
    RuntimeValue::Int(match name {
        "array.binary_search" => {
            if found {
                first_not_below as i64
            } else {
                -1
            }
        }
        "array.binary_search_leftmost" => {
            if found {
                first_not_below as i64
            } else {
                first_not_below.saturating_sub(1) as i64
            }
        }
        _ => {
            if found {
                first_above as i64 - 1
            } else {
                first_above as i64
            }
        }
    })
}

/// What `array.every` / `array.some` take an element to be: a bool as it is, a number by being
/// non-zero, and `na` as false.
fn is_truthy(item: &RuntimeValue) -> bool {
    match item {
        RuntimeValue::Bool(value) => *value,
        other => other.number().is_some_and(|number| number != 0.0),
    }
}

fn aggregate(name: &str, items: &[RuntimeValue]) -> RuntimeValue {
    let numbers: Vec<f64> = items.iter().filter_map(RuntimeValue::number).collect();
    match name {
        "array.sum" if numbers.is_empty() => RuntimeValue::Na,
        "array.sum" => {
            let total: f64 = numbers.iter().sum();
            let integral = items
                .iter()
                .all(|item| item.is_int() || *item == RuntimeValue::Na);
            if integral {
                RuntimeValue::integral(total)
            } else {
                RuntimeValue::Float(total)
            }
        }
        "array.avg" => {
            if numbers.is_empty() {
                RuntimeValue::Na
            } else {
                RuntimeValue::Float(numbers.iter().sum::<f64>() / numbers.len() as f64)
            }
        }
        _ => RuntimeValue::Na,
    }
}

/// The statistics over the numbers in the array (`na` entries are ignored); `na` when there are
/// none. `variance`, `stdev` and `covariance` are the population figures unless `biased = false`.
pub(crate) fn statistic(name: &str, bound: &Bound, items: &[RuntimeValue]) -> RuntimeValue {
    let mut numbers: Vec<f64> = items.iter().filter_map(RuntimeValue::number).collect();
    numbers.sort_by(f64::total_cmp);
    if numbers.is_empty() {
        return RuntimeValue::Na;
    }
    let count = numbers.len() as f64;
    let float = RuntimeValue::Float;
    match name {
        "array.median" => {
            let middle = numbers.len() / 2;
            float(if numbers.len() % 2 == 1 {
                numbers[middle]
            } else {
                (numbers[middle - 1] + numbers[middle]) / 2.0
            })
        }
        "array.mode" => {
            let (mut best, mut best_count, mut run) = (numbers[0], 0, 0);
            for (index, value) in numbers.iter().enumerate() {
                run = if index > 0 && numbers[index - 1] == *value {
                    run + 1
                } else {
                    1
                };
                if run > best_count {
                    best = *value;
                    best_count = run;
                }
            }
            float(best)
        }
        "array.range" => float(numbers[numbers.len() - 1] - numbers[0]),
        // `array.variance` and `array.stdev`.
        _ => {
            let mean = numbers.iter().sum::<f64>() / count;
            let squares: f64 = numbers.iter().map(|x| (x - mean) * (x - mean)).sum();
            let biased = bound
                .get("biased")
                .and_then(RuntimeValue::bool)
                .unwrap_or(true);
            if !(biased || numbers.len() > 1) {
                return RuntimeValue::Na;
            }
            let variance = squares / if biased { count } else { count - 1.0 };
            float(if name == "array.variance" {
                variance
            } else {
                variance.sqrt()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuntimeValue::{Bool, Float, Int, Na};

    struct Fixture {
        state: RuntimeState,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                state: RuntimeState::default(),
            }
        }

        /// Runs `name`, binding `arguments` to its parameter names positionally and by `named`.
        fn run(
            &mut self,
            name: &str,
            arguments: &[RuntimeValue],
        ) -> Result<RuntimeValue, Diagnostic> {
            let bound: Bound = parameters(name)
                .iter()
                .zip(arguments)
                .map(|(parameter, value)| (*parameter, value.clone()))
                .collect();
            call(
                name,
                &bound,
                arguments,
                &mut self.state,
                0.01,
                SourceRange::ZERO,
            )
        }

        fn ok(&mut self, name: &str, arguments: &[RuntimeValue]) -> RuntimeValue {
            self.run(name, arguments)
                .unwrap_or_else(|e| panic!("{name}: {}", e.message))
        }

        fn array(&mut self, items: &[RuntimeValue]) -> RuntimeValue {
            new_array(&mut self.state, items.to_vec())
        }

        fn items(&self, array: &RuntimeValue) -> Vec<RuntimeValue> {
            match array {
                RuntimeValue::Ref(RefKind::Array, id) => {
                    self.state.arrays.items(*id).expect("array").to_vec()
                }
                other => panic!("not an array: {other:?}"),
            }
        }
    }

    fn s(text: &str) -> RuntimeValue {
        RuntimeValue::String(text.to_owned())
    }

    fn ints(values: &[i64]) -> Vec<RuntimeValue> {
        values.iter().map(|v| Int(*v)).collect()
    }

    #[test]
    fn constructors_make_sized_and_literal_arrays() {
        let mut f = Fixture::new();
        let filled = f.ok("array.new_float", &[Int(3), Float(1.5)]);
        assert_eq!(f.items(&filled), [Float(1.5), Float(1.5), Float(1.5)]);
        let empty = f.ok("array.new_int", &[]);
        assert_eq!(f.items(&empty), []);
        let negative = f.run("array.new_int", &[Int(-4), Int(1)]);
        assert_eq!(negative.unwrap_err().code, "PINE4010");
        let from = f.ok("array.from", &ints(&[3, 1, 2]));
        assert_eq!(f.items(&from), ints(&[3, 1, 2]));
        assert_ne!(filled, from, "each array has its own handle");
        assert!(handles("array.new_color") && handles("array.from") && handles("array.push"));
        assert!(!handles("array.nope") && !handles("map.get"));
    }

    #[test]
    fn mutation_changes_the_array_in_place() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[1, 2]));
        assert_eq!(f.ok("array.push", &[a.clone(), Int(3)]), RuntimeValue::Void);
        f.ok("array.unshift", &[a.clone(), Int(0)]);
        assert_eq!(f.items(&a), ints(&[0, 1, 2, 3]));
        f.ok("array.set", &[a.clone(), Int(1), Int(9)]);
        f.ok("array.insert", &[a.clone(), Int(4), Int(7)]);
        assert_eq!(
            f.items(&a),
            ints(&[0, 9, 2, 3, 7]),
            "insert may append at the end"
        );
        assert_eq!(
            f.ok("array.remove", &[a.clone(), Int(1)]),
            Int(9),
            "remove returns the element"
        );
        assert_eq!(f.ok("array.shift", std::slice::from_ref(&a)), Int(0));
        assert_eq!(f.ok("array.pop", std::slice::from_ref(&a)), Int(7));
        assert_eq!(f.items(&a), ints(&[2, 3]));
        f.ok("array.reverse", std::slice::from_ref(&a));
        assert_eq!(f.items(&a), ints(&[3, 2]));
        f.ok("array.clear", std::slice::from_ref(&a));
        assert_eq!(f.items(&a), []);
    }

    #[test]
    fn an_empty_array_has_no_element_to_give() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[1, 2]));
        // An empty window onto an array that has elements is as empty.
        let window = f.ok("array.slice", &[a.clone(), Int(0), Int(1)]);
        f.ok("array.pop", std::slice::from_ref(&window));
        let empty = f.array(&[]);
        for name in ["array.pop", "array.shift", "array.first", "array.last"] {
            for array in [&empty, &window] {
                let error = f.run(name, std::slice::from_ref(array)).unwrap_err();
                assert_eq!(
                    (error.code.as_str(), error.message),
                    (
                        "PINE4010",
                        format!("{name} cannot be called on an empty array.")
                    )
                );
            }
        }
        assert_eq!(f.items(&a), ints(&[2]), "nothing was taken");
    }

    #[test]
    fn bad_indexes_are_runtime_errors_naming_the_size() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[1, 2]));
        for (name, arguments) in [
            ("array.get", vec![a.clone(), Int(2)]),
            ("array.get", vec![a.clone(), Int(-3)]),
            ("array.set", vec![a.clone(), Int(5), Int(0)]),
            ("array.insert", vec![a.clone(), Int(3), Int(0)]),
            ("array.remove", vec![a.clone(), Int(2)]),
        ] {
            let error = f.run(name, &arguments).unwrap_err();
            assert_eq!(error.code, "PINE4010", "{name} {arguments:?}");
            assert!(
                error.message.contains("out of bounds (size 2)"),
                "{}",
                error.message
            );
        }
    }

    /// Expected values measured on TradingView (2026-12-24, v6).
    #[test]
    fn a_negative_index_counts_from_the_end() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[10, 20, 30]));
        assert_eq!(f.ok("array.get", &[a.clone(), Int(-1)]), Int(30));
        assert_eq!(f.ok("array.get", &[a.clone(), Int(-3)]), Int(10));
        f.ok("array.set", &[a.clone(), Int(-1), Int(7)]);
        assert_eq!(f.items(&a), ints(&[10, 20, 7]));
        f.ok("array.insert", &[a.clone(), Int(-1), Int(8)]);
        assert_eq!(f.items(&a), ints(&[10, 20, 8, 7]));
        f.ok("array.insert", &[a.clone(), Int(-4), Int(9)]);
        assert_eq!(f.items(&a), ints(&[9, 10, 20, 8, 7]));
        assert_eq!(f.ok("array.remove", &[a.clone(), Int(-2)]), Int(8));
        assert_eq!(f.items(&a), ints(&[9, 10, 20, 7]));

        let empty = f.array(&[]);
        for name in ["array.get", "array.insert", "array.remove"] {
            let error = f.run(name, &[empty.clone(), Int(-1), Int(1)]).unwrap_err();
            assert!(error.message.contains("index -1 is out of bounds (size 0)"));
        }
        // The other functions count from the start only.
        for (name, arguments) in [
            ("array.slice", vec![a.clone(), Int(-2)]),
            ("array.fill", vec![a.clone(), Int(0), Int(-2)]),
            ("array.percentrank", vec![a, Int(-1)]),
        ] {
            assert_eq!(f.run(name, &arguments).unwrap_err().code, "PINE4010");
        }
    }

    /// Expected values measured on TradingView (2026-12-24, v6).
    #[test]
    fn a_na_index_names_no_element() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[10, 20, 30]));
        assert_eq!(f.ok("array.get", &[a.clone(), Na]), Na);
        f.ok("array.set", &[a.clone(), Na, Int(7)]);
        assert_eq!(f.ok("array.remove", &[a.clone(), Na]), Na);
        assert_eq!(f.items(&a), ints(&[10, 20, 30]));
        f.ok("array.insert", &[a.clone(), Na, Int(7)]);
        assert_eq!(f.items(&a), ints(&[10, 20, 30, 7]));
        assert_eq!(f.ok("array.percentrank", &[a.clone(), Na]), Float(0.0));
        let front = f.ok("array.slice", &[a.clone(), Na, Int(2)]);
        assert_eq!(f.items(&front), ints(&[10, 20]));

        let bools = f.array(&[Bool(true)]);
        assert_eq!(f.ok("array.get", &[bools.clone(), Na]), Bool(false));
        assert_eq!(f.ok("array.remove", &[bools, Na]), Bool(false));
        let empty = f.array(&[]);
        assert_eq!(f.ok("array.get", &[empty.clone(), Na]), Na);
        f.ok("array.set", &[empty.clone(), Na, Int(7)]);
        assert_eq!(f.items(&empty), []);
    }

    #[test]
    fn a_non_array_is_pine4011_and_unknown_names_pine4007() {
        let mut f = Fixture::new();
        let error = f.run("array.size", &[Na]).unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("PINE4011", "array.size requires an array; got na.")
        );
        assert_eq!(f.run("array.size", &[Int(3)]).unwrap_err().code, "PINE4011");
        let a = f.array(&[]);
        assert_eq!(
            f.run("array.nope", std::slice::from_ref(&a))
                .unwrap_err()
                .code,
            "PINE4007"
        );
        assert_eq!(
            f.run("array.concat", &[a, Na]).unwrap_err().code,
            "PINE4011"
        );
    }

    #[test]
    fn queries_read_without_changing() {
        let mut f = Fixture::new();
        let a = f.array(&[Int(5), Float(2.5), s("x"), Na]);
        assert_eq!(f.ok("array.size", std::slice::from_ref(&a)), Int(4));
        assert_eq!(f.ok("array.get", &[a.clone(), Int(1)]), Float(2.5));
        assert_eq!(f.ok("array.first", std::slice::from_ref(&a)), Int(5));
        assert_eq!(f.ok("array.last", std::slice::from_ref(&a)), Na);
        assert_eq!(f.ok("array.includes", &[a.clone(), s("x")]), Bool(true));
        assert_eq!(
            f.ok("array.includes", &[a.clone(), Float(5.0)]),
            Bool(false),
            "int 5 is not float 5.0"
        );
        assert_eq!(f.ok("array.indexof", &[a.clone(), s("x")]), Int(2));
        assert_eq!(f.ok("array.indexof", &[a.clone(), s("y")]), Int(-1));
        assert_eq!(f.ok("array.join", std::slice::from_ref(&a)), s("52.5xNaN"));
        assert_eq!(
            f.ok("array.join", &[a.clone(), s(" | ")]),
            s("5 | 2.5 | x | NaN")
        );
        assert_eq!(f.items(&a).len(), 4);
    }

    #[test]
    fn a_copy_is_its_own_array_and_a_slice_is_not() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[1, 2, 3, 4]));
        let copy = f.ok("array.copy", std::slice::from_ref(&a));
        f.ok("array.push", &[copy.clone(), Int(5)]);
        assert_eq!(f.items(&a).len(), 4, "a copy is independent");
        assert_eq!(f.items(&copy).len(), 5);
        let middle = f.ok("array.slice", &[a.clone(), Int(1), Int(3)]);
        assert_eq!(f.items(&middle), ints(&[2, 3]));
        let tail = f.ok("array.slice", &[a.clone(), Int(2)]);
        assert_eq!(f.items(&tail), ints(&[3, 4]));
        f.ok("array.set", &[middle.clone(), Int(0), Int(20)]);
        assert_eq!(f.items(&a), ints(&[1, 20, 3, 4]), "a slice is a window");
        assert_eq!(
            f.run("array.slice", &[a.clone(), Int(4)]).unwrap_err().code,
            "PINE4010",
            "the start has to name an element"
        );
        assert!(
            f.run("array.slice", &[a.clone(), Int(3), Int(2)])
                .unwrap_err()
                .message
                .contains("less than index 'to'")
        );
        assert!(f.run("array.slice", &[a, Int(0), Int(9)]).is_err());
    }

    #[test]
    fn concat_appends_and_returns_the_same_array() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[1]));
        let b = f.array(&ints(&[2, 3]));
        assert_eq!(f.ok("array.concat", &[a.clone(), b.clone()]), a);
        assert_eq!(f.items(&a), ints(&[1, 2, 3]));
        assert_eq!(f.items(&b), ints(&[2, 3]));
        f.ok("array.concat", &[a.clone(), a.clone()]);
        assert_eq!(f.items(&a).len(), 6, "an array can be appended to itself");
    }

    #[test]
    fn sorting_puts_numbers_first_then_the_rest_by_printed_text() {
        let mut f = Fixture::new();
        let a = f.array(&[s("b"), Int(3), Na, Float(1.5), s("a"), Int(2)]);
        f.ok("array.sort", std::slice::from_ref(&a));
        // Non-numbers compare by their printed text, and `na` prints as "NaN" — which sorts before
        // lowercase words, exactly as the Swift comparator does.
        assert_eq!(
            f.items(&a),
            [Float(1.5), Int(2), Int(3), Na, s("a"), s("b")]
        );
        f.ok("array.sort", &[a.clone(), s("order.descending")]);
        assert_eq!(
            f.items(&a),
            [s("b"), s("a"), Na, Int(3), Int(2), Float(1.5)],
            "the ascending order backwards"
        );
    }

    #[test]
    fn sort_indices_are_stable_and_leave_the_array_alone() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[30, 10, 20, 10]));
        let order = f.ok("array.sort_indices", std::slice::from_ref(&a));
        assert_eq!(
            f.items(&order),
            ints(&[1, 3, 2, 0]),
            "equal values keep their order"
        );
        let descending = f.ok("array.sort_indices", &[a.clone(), s("order.descending")]);
        assert_eq!(
            f.items(&descending),
            ints(&[0, 2, 3, 1]),
            "equal values too come out backwards"
        );
        assert_eq!(f.items(&a), ints(&[30, 10, 20, 10]));
    }

    #[test]
    fn aggregates_ignore_na() {
        let mut f = Fixture::new();
        let whole = f.array(&[Int(1), Na, Int(3)]);
        assert_eq!(
            f.ok("array.sum", std::slice::from_ref(&whole)),
            Int(4),
            "all ints: an int"
        );
        assert_eq!(f.ok("array.avg", std::slice::from_ref(&whole)), Float(2.0));
        assert_eq!(f.ok("array.max", std::slice::from_ref(&whole)), Float(3.0));
        assert_eq!(f.ok("array.min", &[whole]), Float(1.0));
        let mixed = f.array(&[Int(1), Float(2.5)]);
        assert_eq!(f.ok("array.sum", &[mixed]), Float(3.5));
        let empty = f.array(&[]);
        assert_eq!(f.ok("array.sum", std::slice::from_ref(&empty)), Na);
        assert_eq!(f.ok("array.avg", std::slice::from_ref(&empty)), Na);
        assert_eq!(f.ok("array.max", &[empty]), Na);
    }

    #[test]
    fn fill_search_and_normalising_follow_the_reference() {
        let mut f = Fixture::new();
        let a = f.array(&[Int(1), Int(3), Int(3), Int(5), Int(3)]);
        f.ok("array.fill", &[a.clone(), Int(9), Int(1), Int(3)]);
        assert_eq!(f.ok("array.get", &[a.clone(), Int(0)]), Int(1));
        assert_eq!(f.ok("array.get", &[a.clone(), Int(2)]), Int(9));
        assert_eq!(f.ok("array.get", &[a.clone(), Int(3)]), Int(5));
        f.ok("array.fill", &[a.clone(), Int(0)]);
        assert_eq!(f.ok("array.sum", std::slice::from_ref(&a)), Int(0));
        // An end at or before the start fills nothing; the start has to name an element.
        f.ok("array.fill", &[a.clone(), Int(8), Int(3), Int(1)]);
        assert_eq!(f.ok("array.sum", std::slice::from_ref(&a)), Int(0));
        let past = f.run("array.fill", &[a.clone(), Int(8), Int(5)]);
        assert_eq!(past.unwrap_err().code, "PINE4010");
        let end = f.run("array.fill", &[a.clone(), Int(8), Int(0), Int(9)]);
        assert!(
            end.unwrap_err()
                .message
                .contains("index 9 is out of bounds (size 5)")
        );
        let empty = f.array(&[]);
        let nothing = f.run("array.fill", &[empty, Int(8)]);
        assert_eq!(nothing.unwrap_err().code, "PINE4010");
        let repeated = f.array(&[Int(2), Int(7), Int(2)]);
        assert_eq!(
            f.ok("array.lastindexof", &[repeated.clone(), Int(2)]),
            Int(2)
        );
        assert_eq!(f.ok("array.lastindexof", &[repeated, Int(4)]), Int(-1));
        let sorted = f.array(&[Int(1), Int(3), Int(3), Int(5)]);
        let search =
            |f: &mut Fixture, name: &str, target: i64| f.ok(name, &[sorted.clone(), Int(target)]);
        assert!(
            search(&mut f, "array.binary_search", 3)
                .int_value()
                .is_some_and(|i| i == 1 || i == 2)
        );
        assert_eq!(search(&mut f, "array.binary_search", 4), Int(-1));
        assert_eq!(search(&mut f, "array.binary_search_leftmost", 3), Int(1));
        assert_eq!(search(&mut f, "array.binary_search_rightmost", 3), Int(2));
        assert_eq!(search(&mut f, "array.binary_search_leftmost", 4), Int(2));
        assert_eq!(search(&mut f, "array.binary_search_rightmost", 4), Int(3));
        assert_eq!(search(&mut f, "array.binary_search_leftmost", 0), Int(0));
        // `na` is above every number and is none of them.
        let na = |f: &mut Fixture, name: &str| f.ok(name, &[sorted.clone(), Na]);
        assert_eq!(na(&mut f, "array.binary_search"), Int(-1));
        assert_eq!(na(&mut f, "array.binary_search_leftmost"), Int(3));
        assert_eq!(na(&mut f, "array.binary_search_rightmost"), Int(4));
        let gappy = f.array(&[Int(1), Na, Int(2)]);
        assert_eq!(f.ok("array.indexof", &[gappy.clone(), Na]), Int(-1));
        assert_eq!(f.ok("array.includes", &[gappy, Na]), Bool(false));
        let words = f.array(&[s("b"), Na]);
        assert_eq!(f.ok("array.indexof", &[words.clone(), s("")]), Int(1));
        assert_eq!(f.ok("array.indexof", &[words, Na]), Int(1));
        assert_eq!(search(&mut f, "array.binary_search_rightmost", 9), Int(4));
        let signed = f.array(&[Int(-2), Float(1.5), Float(-0.5)]);
        let absolute = f.ok("array.abs", &[signed]);
        assert_eq!(f.ok("array.get", &[absolute.clone(), Int(0)]), Int(2));
        assert_eq!(f.ok("array.get", &[absolute, Int(2)]), Float(0.5));
        let spread = f.array(&[Int(2), Int(4), Int(6)]);
        let scaled = f.ok("array.standardize", &[spread]);
        let first = f
            .ok("array.get", &[scaled.clone(), Int(0)])
            .number()
            .unwrap();
        assert!((first + 1.224_744_871_391_589).abs() < 1e-12, "{first}");
        assert_eq!(f.ok("array.get", &[scaled, Int(1)]), Float(0.0));
    }

    #[test]
    fn statistics_follow_pines_population_defaults() {
        let mut f = Fixture::new();
        let a = f.array(&[
            Int(2),
            Int(4),
            Int(4),
            Int(4),
            Int(5),
            Int(5),
            Int(7),
            Int(9),
        ]);
        assert_eq!(f.ok("array.median", std::slice::from_ref(&a)), Float(4.5));
        assert_eq!(f.ok("array.mode", std::slice::from_ref(&a)), Float(4.0));
        assert_eq!(f.ok("array.range", std::slice::from_ref(&a)), Float(7.0));
        assert_eq!(f.ok("array.variance", std::slice::from_ref(&a)), Float(4.0));
        assert_eq!(f.ok("array.stdev", std::slice::from_ref(&a)), Float(2.0));
        let sample = f.ok("array.variance", &[a.clone(), Bool(false)]);
        assert!(
            (sample.number().unwrap() - 32.0 / 7.0).abs() < 1e-12,
            "{sample:?}"
        );
        assert_eq!(
            f.ok("array.percentile_nearest_rank", &[a.clone(), Int(50)]),
            Float(4.0)
        );
        assert_eq!(
            f.ok("array.percentile_nearest_rank", &[a.clone(), Int(100)]),
            Float(9.0)
        );
        assert_eq!(
            f.ok("array.percentile_nearest_rank", &[a.clone(), Int(0)]),
            Float(2.0),
            "rank 1 at the least"
        );
        assert_eq!(
            f.ok(
                "array.percentile_linear_interpolation",
                &[a.clone(), Int(50)]
            ),
            Float(4.5)
        );
        assert_eq!(
            f.ok(
                "array.percentile_linear_interpolation",
                &[a.clone(), Int(0)]
            ),
            Float(2.0)
        );
        for name in [
            "array.percentile_linear_interpolation",
            "array.percentile_nearest_rank",
        ] {
            let outside = f.run(name, &[a.clone(), Int(150)]);
            assert_eq!(outside.unwrap_err().code, "PINE4010", "{name}");
        }
        assert_eq!(
            f.ok("array.percentile_linear_interpolation", &[a.clone(), Na]),
            Na
        );
        assert_eq!(
            f.ok("array.percentile_nearest_rank", &[a, Na]),
            Float(2.0),
            "a `na` percentage is 0"
        );
        // `na` entries count towards the size and sort last.
        let gappy = f.array(&[Int(10), Na, Int(30), Int(20), Na]);
        let rank = |f: &mut Fixture, percentage| {
            f.ok(
                "array.percentile_nearest_rank",
                &[gappy.clone(), Int(percentage)],
            )
        };
        assert_eq!(rank(&mut f, 50), Float(30.0));
        assert_eq!(rank(&mut f, 75), Na);
        let between = |f: &mut Fixture, percentage| {
            f.ok(
                "array.percentile_linear_interpolation",
                &[gappy.clone(), Int(percentage)],
            )
        };
        assert_eq!(between(&mut f, 50), Float(30.0));
        assert_eq!(between(&mut f, 25), Na, "between two elements");
        let one = f.array(&[Int(5)]);
        assert_eq!(
            f.ok("array.variance", &[one, Bool(false)]),
            Na,
            "sample variance needs two"
        );
        let nothing = f.array(&[Na]);
        assert_eq!(f.ok("array.median", &[nothing]), Na);
    }

    #[test]
    fn a_slice_holds_an_nth_and_a_percentage_at_the_ends() {
        let mut f = Fixture::new();
        let whole = f.array(&ints(&[1, 2, 3, 4, 5]));
        let slice = f.ok("array.slice", &[whole, Int(1), Int(4)]);
        for (name, argument, expected) in [
            ("array.max", -1, 4.0),
            ("array.max", 99, 2.0),
            ("array.min", -4, 2.0),
            ("array.min", 3, 4.0),
            ("array.percentile_nearest_rank", -1, 2.0),
            ("array.percentile_linear_interpolation", -1, 2.0),
            ("array.percentile_linear_interpolation", 101, 4.0),
        ] {
            let got = f.ok(name, &[slice.clone(), Int(argument)]);
            assert_eq!(got, Float(expected), "{name} {argument}");
        }
        let past = f.run("array.percentile_nearest_rank", &[slice.clone(), Int(101)]);
        assert_eq!(past.unwrap_err().code, "PINE4010");
        let copy = f.ok("array.copy", &[slice]);
        let outside = f.run("array.max", &[copy, Int(3)]);
        assert_eq!(outside.unwrap_err().code, "PINE4010", "a copy checks again");
    }

    #[test]
    fn covariance_pairs_up_the_numbers() {
        let mut f = Fixture::new();
        let x = f.array(&ints(&[1, 2, 3, 4]));
        let y = f.array(&ints(&[2, 4, 6, 8]));
        // Population covariance of a line y = 2x: 2 × var(x) = 2 × 1.25.
        assert_eq!(
            f.ok("array.covariance", &[x.clone(), y.clone()]),
            Float(2.5)
        );
        let sample = f.ok("array.covariance", &[x.clone(), y.clone(), Bool(false)]);
        assert!((sample.number().unwrap() - 10.0 / 3.0).abs() < 1e-12);
        let single = f.array(&ints(&[1]));
        assert_eq!(
            f.ok(
                "array.covariance",
                &[single.clone(), single.clone(), Bool(false)]
            ),
            Na
        );
        assert_eq!(
            f.ok("array.covariance", &[single.clone(), single]),
            Float(0.0)
        );
        let short = f.array(&ints(&[1, 2]));
        let unequal = f.run("array.covariance", &[x.clone(), short]);
        assert_eq!(unequal.unwrap_err().code, "PINE4010");
        assert_eq!(
            f.run("array.covariance", &[x, Na]).unwrap_err().code,
            "PINE4011"
        );
    }

    #[test]
    fn percentrank_is_the_share_of_the_other_elements_at_most_it() {
        let mut f = Fixture::new();
        let a = f.array(&ints(&[30, 10, 20]));
        for (index, rank) in [(0, 100.0), (1, 0.0), (2, 50.0)] {
            let got = f.ok("array.percentrank", &[a.clone(), Int(index)]);
            assert_eq!(got, Float(rank), "{index}");
        }
        // A `na` entry is one of the others, never at most the element.
        let gappy = f.array(&[Int(10), Na, Int(20)]);
        assert_eq!(
            f.ok("array.percentrank", &[gappy.clone(), Int(2)]),
            Float(50.0)
        );
        assert_eq!(f.ok("array.percentrank", &[gappy, Int(1)]), Na);
        for none in [f.array(&[]), f.array(&[Int(5)])] {
            assert_eq!(f.ok("array.percentrank", &[none, Int(0)]), Na);
        }
        assert_eq!(
            f.run("array.percentrank", &[a, Int(3)]).unwrap_err().code,
            "PINE4010"
        );
    }

    #[test]
    fn every_and_some_test_the_elements_as_bools() {
        let mut f = Fixture::new();
        let all = f.array(&[Bool(true), Bool(true)]);
        let mixed = f.array(&[Bool(true), Bool(false)]);
        let none = f.array(&[Bool(false), Na]);
        assert_eq!(f.ok("array.every", std::slice::from_ref(&all)), Bool(true));
        assert_eq!(
            f.ok("array.every", std::slice::from_ref(&mixed)),
            Bool(false)
        );
        assert_eq!(f.ok("array.some", &[mixed]), Bool(true));
        assert_eq!(f.ok("array.some", std::slice::from_ref(&none)), Bool(false));
        assert_eq!(f.ok("array.every", &[none]), Bool(false));
        // Numbers: zero is false, anything else true.
        let numbers = f.array(&[Int(3), Float(0.5)]);
        let zeroed = f.array(&[Int(3), Int(0)]);
        assert_eq!(f.ok("array.every", &[numbers]), Bool(true));
        assert_eq!(
            f.ok("array.every", std::slice::from_ref(&zeroed)),
            Bool(false)
        );
        assert_eq!(f.ok("array.some", &[zeroed]), Bool(true));
        // An empty array: every element qualifies, none does.
        let empty = f.array(&[]);
        assert_eq!(
            f.ok("array.every", std::slice::from_ref(&empty)),
            Bool(true)
        );
        assert_eq!(f.ok("array.some", &[empty]), Bool(false));
        assert_eq!(f.run("array.some", &[Na]).unwrap_err().code, "PINE4011");
    }

    #[test]
    fn bound_arguments_are_found_by_name_and_replaced_on_rebind() {
        let mut bound = Bound::default();
        assert_eq!(bound.get("id"), None);
        bound.insert("id", Int(1));
        bound.insert("index", Int(2));
        bound.insert("id", Int(3));
        assert_eq!(bound.get("id"), Some(&Int(3)));
        assert_eq!(bound.get("index"), Some(&Int(2)));
        assert_eq!(bound.get("value"), None);
        let collected: Bound = [("a", Int(1)), ("b", Na)].into_iter().collect();
        assert_eq!(collected.get("b"), Some(&Na));
        let mut full = Bound::default();
        for name in ["a", "b", "c", "d", "e"] {
            full.insert(name, Int(0));
        }
        assert_eq!(full.get("e"), Some(&Int(0)), "five parameters fit");
        full.insert("f", Int(1));
        assert_eq!(full.get("f"), Some(&Int(1)), "so do six (matrix.fill)");
    }

    #[test]
    fn max_and_min_take_an_nth_counting_from_the_extreme() {
        let mut f = Fixture::new();
        let a = f.array(&[Int(5), Int(9), Na, Int(1), Int(9), Int(3)]);
        assert_eq!(f.ok("array.max", std::slice::from_ref(&a)), Float(9.0));
        assert_eq!(f.ok("array.max", &[a.clone(), Int(0)]), Float(9.0));
        assert_eq!(
            f.ok("array.max", &[a.clone(), Int(1)]),
            Float(9.0),
            "equal values count each"
        );
        assert_eq!(f.ok("array.max", &[a.clone(), Int(2)]), Float(5.0));
        assert_eq!(f.ok("array.max", &[a.clone(), Int(4)]), Float(1.0));
        assert_eq!(
            f.ok("array.max", &[a.clone(), Int(5)]),
            Float(1.0),
            "past the last number: that number"
        );
        for nth in [-1, 6] {
            let outside = f.run("array.max", &[a.clone(), Int(nth)]);
            assert_eq!(outside.unwrap_err().code, "PINE4010", "{nth}");
        }
        assert_eq!(f.ok("array.min", &[a.clone(), Int(0)]), Float(1.0));
        assert_eq!(f.ok("array.min", &[a.clone(), Int(2)]), Float(5.0));
        assert_eq!(
            f.ok("array.min", &[a, Na]),
            Float(1.0),
            "na is the default 0"
        );
        let empty = f.array(&[]);
        assert_eq!(f.ok("array.max", &[empty]), Na);
    }

    #[test]
    fn the_reference_names_bind_binary_search_concat_and_covariance() {
        assert_eq!(
            parameters("array.binary_search"),
            ["id", "val", "sort_field"]
        );
        assert_eq!(
            parameters("array.binary_search_leftmost"),
            ["id", "val", "sort_field"]
        );
        assert_eq!(parameters("array.concat"), ["id1", "id2"]);
        assert_eq!(parameters("array.covariance"), ["id1", "id2", "biased"]);
        let mut f = Fixture::new();
        let a = f.array(&[Int(1), Int(3), Int(5)]);
        let b = f.array(&[Int(7)]);
        assert_eq!(f.ok("array.binary_search", &[a.clone(), Int(3)]), Int(1));
        f.ok("array.concat", &[a.clone(), b]);
        assert_eq!(f.items(&a), ints(&[1, 3, 5, 7]));
        let x = f.array(&[Int(1), Int(2), Int(3)]);
        let y = f.array(&[Int(2), Int(4), Int(6)]);
        assert!(matches!(f.ok("array.covariance", &[x, y]), Float(c) if c > 0.0));
    }
}
