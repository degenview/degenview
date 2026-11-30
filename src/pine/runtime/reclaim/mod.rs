//! Frees the arrays, maps, matrices and objects of a run that nothing can reach any more.
//!
//! A state owns them by handle (`RuntimeState::arrays`, `maps`, `matrices`, `instances`) and a
//! script keeps only handles, so a collection is garbage once no handle to it is left in a place the
//! run can still read. This is a mark and sweep over those places, run on a state **between bars**,
//! when no handle is on the interpreter's stack (a `for ... in` iterable, a call's saved locals, a
//! request's results waiting to be packed into an array all live there during a bar):
//!
//! - the variables, `var`, `varip` and the call-site stashes among them;
//! - the bar's `expression[n]` values;
//! - the histories, as far back as the program can read each one (`HistoryReads`);
//! - what `ta.valuewhen` kept;
//! - what each `request.security` site of the state remembers of its result;
//! - and everything those reach through other collections and objects.
//!
//! Handle numbers are never reused, so a history entry that still names a freed collection (one
//! further back than the program reads) can never come to mean another.
//!
//! A chart state is collected after each confirmed bar, a request's own state after each candle it
//! commits. Drawings are not collections: they have limits and `*.delete()` of their own. A
//! debugging session keeps everything, since the debugger can look at any earlier bar.

mod history_reads;
#[cfg(test)]
mod tests;

use history_reads::HistoryReads;

use super::containers::{Map, Matrix, Object};
use super::fast_hash::{FastMap, FastSet};
use super::state::{RuntimeState, SecuritySite};
use super::value::{RefKind, RuntimeValue};
use crate::pine::compiler::program::CompiledProgram;

/// Handles a state makes before it is first looked at.
const FIRST_COLLECTION: usize = 16;

/// The weight of live collections below which a state is not worth looking at again, in elements.
/// At 32 bytes an element this lets about a megabyte of garbage build up between collections.
const SPARE_WEIGHT: usize = 32_768;

/// The most handles made between two collections of a state with little alive. The wait is worked
/// out from the sizes seen last time, so this bounds what a script can pile up when the next ones
/// are far bigger.
const MOST_SPARE_HANDLES: usize = 1_024;

/// What a collection costs besides its elements, in elements.
const CONTAINER_WEIGHT: usize = 4;

pub(crate) struct Reclaimer {
    reads: HistoryReads,
    /// The series (history keys) that have held a handle, so a history of plain numbers is never
    /// walked. It only grows: a name a rolled-back bar added costs a walk, nothing else.
    referencing: FastSet<String>,
    /// Off in a debugging session.
    enabled: bool,
    /// Tests only: look after every bar, however little there is to free, so a place that was not
    /// traced shows up on the first bar that reads it.
    #[cfg(test)]
    eager: bool,
}

impl Reclaimer {
    /// For `program` as the session runs it: after its locals are renamed and its calls bound.
    pub(crate) fn new(program: &CompiledProgram) -> Self {
        Self {
            reads: HistoryReads::of(program),
            referencing: FastSet::default(),
            enabled: true,
            #[cfg(test)]
            eager: false,
        }
    }

    pub(crate) fn keep_everything(&mut self) {
        self.enabled = false;
    }

    #[cfg(test)]
    pub(crate) fn collect_every_time(&mut self) {
        self.eager = true;
    }

    /// Tells that `value` was appended to the history `series`.
    pub(crate) fn note(&mut self, series: &str, value: &RuntimeValue) {
        if value.holds_reference() && !self.referencing.contains(series) {
            self.referencing.insert(series.to_owned());
        }
    }

    /// Frees what `state` can no longer reach, once it has made enough handles since the last time.
    /// Only for a state no evaluation is running on.
    pub(crate) fn collect(&self, state: &mut RuntimeState) {
        if !self.enabled || !self.is_due(state) {
            return;
        }
        // Every field is named, so a new place a handle can live does not compile until it is
        // either traced here or said to hold none.
        let RuntimeState {
            variables,
            histories,
            local_history_bar: _,
            expression_values,
            ta_states,
            once_finished: _,
            plots: _,
            hlines: _,
            markers: _,
            arrows: _,
            backgrounds: _,
            bar_colors: _,
            fills: _,
            arrays,
            maps,
            matrices,
            instances,
            securities,
            // Drawings hold numbers, text and other drawings, never a collection: a polyline
            // copies its points.
            lines: _,
            labels: _,
            boxes: _,
            linefills: _,
            polylines: _,
            tables: _,
            candles: _,
            alerts: _,
            broker: _,
            next_reference,
            collect_at,
            bar_index: _,
            instructions: _,
        } = state;
        let mut heap = Heap {
            arrays,
            maps,
            matrices,
            instances,
        };
        let containers = heap.len();
        if containers == 0 {
            // Only drawings so far.
            *collect_at = *next_reference + FIRST_COLLECTION;
            return;
        }

        let mut marks = Marks::default();
        for value in variables.values().chain(expression_values.values()) {
            marks.add(value);
        }
        self.mark_histories(histories, &mut marks);
        for ta in ta_states.values() {
            if ta.holds_references {
                marks.add_all(&ta.seconds);
            }
        }
        for site in securities.values() {
            mark_site(site, &mut marks);
        }

        let total_weight = heap.weight();
        let live_weight = heap.trace(&mut marks);
        heap.retain(&marks.reached);

        // Wait until about as much garbage as is alive has built up, so looking costs a constant
        // amount per element made.
        let average_weight = (total_weight / containers).max(1);
        let spare = live_weight.max(SPARE_WEIGHT) / average_weight;
        *collect_at = *next_reference + spare.clamp(1, MOST_SPARE_HANDLES.max(marks.reached.len()));
    }

    fn is_due(&self, state: &RuntimeState) -> bool {
        #[cfg(test)]
        if self.eager {
            return true;
        }
        state.next_reference >= state.collect_at.max(FIRST_COLLECTION)
    }

    fn mark_histories(&self, histories: &FastMap<String, Vec<RuntimeValue>>, marks: &mut Marks) {
        for series in &self.referencing {
            let Some(history) = histories.get(series) else {
                continue;
            };
            let Some(depth) = self.reads.depth(series) else {
                continue;
            };
            // `series[depth]` is `depth` entries back from the end, which may already hold the
            // running bar's.
            let first = history.len().saturating_sub(depth.saturating_add(1));
            marks.add_all(&history[first..]);
        }
    }
}

/// What a site remembers of its result is a handle into the state that owns the site. Its own
/// state is collected when it commits a candle.
fn mark_site(site: &SecuritySite, marks: &mut Marks) {
    let SecuritySite {
        bucket: _,
        accumulated: _,
        has_pending_bars: _,
        is_warmed_up: _,
        completed_candles: _,
        state: _,
        bars: _,
        last_result,
        processed_bar: _,
        bar_result,
    } = site;
    marks.add(last_result);
    marks.add(bar_result);
}

/// The collections of one state.
struct Heap<'a> {
    arrays: &'a mut FastMap<usize, Vec<RuntimeValue>>,
    maps: &'a mut FastMap<usize, Map>,
    matrices: &'a mut FastMap<usize, Matrix>,
    instances: &'a mut FastMap<usize, Object>,
}

impl Heap<'_> {
    fn len(&self) -> usize {
        self.arrays.len() + self.maps.len() + self.matrices.len() + self.instances.len()
    }

    /// What all of it costs, in elements.
    fn weight(&self) -> usize {
        let arrays: usize = self.arrays.values().map(Vec::len).sum();
        let maps: usize = self.maps.values().map(Map::count).sum();
        let matrices: usize = self.matrices.values().map(Matrix::count).sum();
        let objects: usize = self.instances.values().map(|o| o.fields.len()).sum();
        arrays + maps + matrices + objects + self.len() * CONTAINER_WEIGHT
    }

    /// Follows the marked handles through the collections they name, and returns what the ones
    /// reached weigh.
    fn trace(&self, marks: &mut Marks) -> usize {
        let mut weight = 0;
        while let Some((kind, id)) = marks.pending.pop() {
            // Handles are numbered across the kinds, so the number alone names one.
            if !marks.reached.insert(id) {
                continue;
            }
            weight += CONTAINER_WEIGHT;
            match kind {
                RefKind::Array => {
                    if let Some(items) = self.arrays.get(&id) {
                        weight += items.len();
                        marks.add_all(items);
                    }
                }
                RefKind::Map => {
                    if let Some(map) = self.maps.get(&id) {
                        weight += map.count();
                        for value in map.stored_values() {
                            marks.add(value);
                        }
                    }
                }
                RefKind::Matrix => {
                    if let Some(matrix) = self.matrices.get(&id) {
                        weight += matrix.count();
                        marks.add_all(matrix.all_elements());
                    }
                }
                RefKind::Object => {
                    if let Some(object) = self.instances.get(&id) {
                        weight += object.fields.len();
                        for value in object.fields.values() {
                            marks.add(value);
                        }
                    }
                }
                _ => {}
            }
        }
        weight
    }

    fn retain(&mut self, reached: &FastSet<usize>) {
        self.arrays.retain(|id, _| reached.contains(id));
        self.maps.retain(|id, _| reached.contains(id));
        self.matrices.retain(|id, _| reached.contains(id));
        self.instances.retain(|id, _| reached.contains(id));
    }
}

/// The collections found reachable, and those still to look into.
#[derive(Default)]
struct Marks {
    reached: FastSet<usize>,
    pending: Vec<(RefKind, usize)>,
}

impl Marks {
    fn add(&mut self, value: &RuntimeValue) {
        match value {
            RuntimeValue::Ref(
                kind @ (RefKind::Array | RefKind::Map | RefKind::Matrix | RefKind::Object),
                id,
            ) => self.pending.push((*kind, *id)),
            RuntimeValue::Tuple(items) => self.add_all(items),
            _ => {}
        }
    }

    fn add_all(&mut self, values: &[RuntimeValue]) {
        for value in values {
            self.add(value);
        }
    }
}
