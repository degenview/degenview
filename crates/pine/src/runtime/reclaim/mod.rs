//! Frees the arrays, maps, matrices, objects and deleted tables of a run that nothing can reach
//! any more.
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
//! - and everything those reach through other collections and objects.
//!
//! Handle numbers only repeat after a rewind, which takes back everything that could name the old
//! ones, so a history entry that still names a freed collection (one further back than the program
//! reads) can never come to mean another.
//!
//! A checkpointed state (`runtime::rewind`) is never swept: its checkpoint holds values aside that
//! name collections the state as it stands no longer reaches, and the evaluation it belongs to is
//! thrown away, garbage and all. A nested request commits on such a state.
//!
//! A chart state is looked at after each confirmed bar, a request's own state after each candle it
//! commits, and swept when due (`Schedule`): once it has made as much as the last sweep walked, so
//! sweeping costs a constant amount per element made; after a number of bars in any case, since
//! dropping a reference makes nothing; and all of it when a history has been loaded. A debugging
//! session keeps what any history names, since the debugger can look at any earlier bar.
//!
//! Drawings are not collections: they have limits and `*.delete()` of their own. Of a deleted table
//! only what its handle can still ask is kept (`DeletedTable`), and only while a handle is left.
//! They weigh nothing in the schedule, so they go with the next sweep due by bars.

mod history_reads;
#[cfg(test)]
mod tests;

use history_reads::HistoryReads;

use super::arrays::Array;
use super::collection_history::{self, is_collection};
use super::containers::{Map, Matrix, Object};
use super::fast_hash::{FastMap, FastSet};
use super::rewind::{Log, Table};
use super::state::RuntimeState;
use super::value::{RefKind, RuntimeValue};
use crate::compiler::program::CompiledProgram;

/// The least a state makes between two sweeps for what it made, in elements. At 32 bytes an element
/// this lets about a megabyte of garbage build up.
const SPARE_WEIGHT: usize = 32_768;

/// What a collection costs besides its elements, in elements.
const CONTAINER_WEIGHT: usize = 4;

/// The least bars between two sweeps of a state that makes nothing.
const QUIET_BARS: usize = 128;

/// The most a sweep of a state that makes nothing walks for each bar since the last one. Low enough
/// that a state which does make things is swept for those first.
const ELEMENTS_PER_BAR: usize = 128;

/// When a state is next swept. Part of the state, so a rolled-back tick leaves no trace in it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Schedule {
    /// The handles up to this number have been weighed.
    weighed_to: usize,
    /// What the collections made since the last sweep weigh, in elements.
    made: usize,
    /// What the last sweep walked, in elements: as much may be made before the next.
    walked: usize,
    /// The elements of the collections made since the state was last weighed that are another's too:
    /// a history's snapshots and the copies its reads give out share their storage.
    lent: usize,
    /// The bar from which the state is swept whatever it made.
    due_bar: i64,
}

impl Schedule {
    /// Tells that a collection was made whose `elements` are stored with another's.
    pub(crate) fn lend(&mut self, elements: usize) {
        self.lent += elements;
    }

    /// Tells that a collection is about to be written to and gets `elements` of its own for it, which
    /// it had shared until now.
    pub(crate) fn copied(&mut self, elements: usize) {
        self.made += elements;
    }
}

pub(crate) struct Reclaimer {
    reads: HistoryReads,
    /// The series (history keys) that have held a handle, so a history of plain numbers is never
    /// walked. It only grows: a name a rolled-back bar added costs a walk, nothing else.
    referencing: FastSet<String>,
    /// Set in a debugging session: every history is kept from its first bar on, read by the program
    /// or not.
    all_histories: bool,
    /// The most elements one history keeps in its snapshots of collections.
    pub(crate) most_elements: usize,
    /// Tests only: nothing is freed.
    #[cfg(test)]
    keeps_everything: bool,
    /// Tests only: look after every bar, however little there is to free, so a place that was not
    /// traced shows up on the first bar that reads it.
    #[cfg(test)]
    eager: bool,
    /// Tests only: the values all sweeps have looked at.
    #[cfg(test)]
    pub(crate) walked: usize,
    /// Tests only: how often a checkpointed state was left alone.
    #[cfg(test)]
    pub(crate) left_checkpointed: usize,
}

impl Reclaimer {
    /// For `program` as the session runs it: after its locals are renamed and its calls bound.
    /// `inputs` are the whole numbers its input variables are set to.
    pub(crate) fn new(program: &CompiledProgram, inputs: FastMap<String, i64>) -> Self {
        Self {
            reads: HistoryReads::of(program, inputs),
            referencing: FastSet::default(),
            all_histories: false,
            most_elements: collection_history::MOST_ELEMENTS,
            #[cfg(test)]
            keeps_everything: false,
            #[cfg(test)]
            eager: false,
            #[cfg(test)]
            walked: 0,
            #[cfg(test)]
            left_checkpointed: 0,
        }
    }

    /// The inputs of `program` were set to something else.
    pub(crate) fn inputs_changed(
        &mut self,
        program: &CompiledProgram,
        inputs: FastMap<String, i64>,
    ) {
        self.reads = HistoryReads::of(program, inputs);
    }

    pub(crate) fn keep_all_histories(&mut self) {
        self.all_histories = true;
    }

    #[cfg(test)]
    pub(crate) fn keep_everything(&mut self) {
        self.keeps_everything = true;
    }

    #[cfg(test)]
    fn frees(&self) -> bool {
        !self.keeps_everything
    }

    #[cfg(not(test))]
    fn frees(&self) -> bool {
        true
    }

    #[cfg(test)]
    pub(crate) fn collect_every_time(&mut self) {
        self.eager = true;
    }

    /// Tells that the history `key` is of the `expression[n]` written at `offset`.
    pub(crate) fn name_expression(&mut self, key: &str, offset: usize) {
        self.reads.name_expression(key, offset);
    }

    /// The series that have held a handle and that the program reads a past value of, with how many
    /// bars back it can be read.
    pub(crate) fn read_back(&self) -> impl Iterator<Item = (&String, usize)> {
        self.referencing.iter().filter_map(|series| {
            let depth = self.reads.depth(series).filter(|depth| *depth > 0)?;
            Some((
                series,
                if self.all_histories {
                    usize::MAX
                } else {
                    depth
                },
            ))
        })
    }

    /// Whether the program reads a past value of `series`.
    pub(crate) fn is_read_back(&self, series: &str) -> bool {
        self.reads.depth(series).is_some_and(|depth| depth > 0)
    }

    /// Tells that `value` was appended to the history `series`.
    pub(crate) fn note(&mut self, series: &str, value: &RuntimeValue) {
        if value.holds_reference() && !self.referencing.contains(series) {
            self.referencing.insert(series.to_owned());
        }
    }

    /// Weighs what `state` and the states of its requests made since they were last looked at, and
    /// sweeps those where that is due. Only for a state no evaluation is running on.
    ///
    /// A request's state is also looked at when it commits a candle, which keeps a long catch-up
    /// within one bar from piling up. That is not enough on its own: a commit inside a checkpoint
    /// of the state that owns the site is skipped, so the owner looks again once it has no
    /// checkpoint.
    pub(crate) fn collect(&mut self, state: &mut RuntimeState) {
        if !self.frees() {
            return;
        }
        if !state.marks.is_empty() {
            #[cfg(test)]
            {
                self.left_checkpointed += 1;
            }
            return;
        }
        weigh_new(state);
        if self.is_due(state) {
            self.sweep(state);
        }
        for site in state.securities.values_mut() {
            self.collect(&mut site.state);
        }
    }

    /// Frees all that `state` and the states of its requests can no longer reach: what a loaded
    /// history leaves behind, which may be all the script ever runs.
    pub(crate) fn collect_all(&mut self, state: &mut RuntimeState) {
        if !self.frees() || !state.marks.is_empty() {
            return;
        }
        weigh_new(state);
        self.sweep(state);
        for site in state.securities.values_mut() {
            self.collect_all(&mut site.state);
        }
    }

    fn sweep(&mut self, state: &mut RuntimeState) {
        // Every field is named, so a new place a handle can live does not compile until it is
        // either traced here or said to hold none.
        let RuntimeState {
            variables,
            histories,
            local_history_bar: _,
            expression_values,
            ta_states,
            random: _,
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
            // A site keeps what its requests returned in heaps of their own (`SiteValue`), and
            // sweeps its state when it commits: nothing in it names a collection of this one.
            securities: _,
            // Drawings hold numbers, text and other drawings, never a collection: a polyline
            // copies its points.
            lines: _,
            labels: _,
            boxes: _,
            linefills: _,
            polylines: _,
            tables: _,
            deleted_tables,
            candles: _,
            alerts: _,
            broker: _,
            next_reference: _,
            // Holds nothing alive: what is freed leaves it below.
            detached_copies,
            // Of the bar that ran: a confirmed one has left it empty.
            historical: _,
            sweep,
            bar_index,
            instructions: _,
            // Empty: `collect` and `collect_all` leave a checkpointed state be.
            marks: _,
        } = state;
        let mut heap = Heap {
            arrays,
            maps,
            matrices,
            instances,
        };

        // A state with nothing to free has nothing to walk for.
        let mut marks = Marks::default();
        if heap.len() > 0 || !deleted_tables.is_empty() {
            for value in variables.values().chain(expression_values.values()) {
                marks.add(value);
            }
            self.mark_histories(histories, &mut marks);
            for ta in ta_states.values() {
                if ta.holds_references {
                    marks.add_all(&ta.seconds);
                }
            }
            heap.trace(&mut marks);
            heap.retain(&marks.reached);
            detached_copies.retain(|id| marks.reached.contains(id));
            deleted_tables.retain(|id, _| marks.reached.contains(id));
        }

        #[cfg(test)]
        {
            self.walked += marks.walked;
        }
        sweep.made = 0;
        sweep.walked = marks.walked + marks.reached.len() * CONTAINER_WEIGHT;
        let bars = (sweep.walked / ELEMENTS_PER_BAR).max(QUIET_BARS);
        sweep.due_bar = *bar_index + bars as i64;
    }

    fn is_due(&self, state: &RuntimeState) -> bool {
        #[cfg(test)]
        if self.eager {
            return true;
        }
        state.sweep.made >= state.sweep.walked.max(SPARE_WEIGHT)
            || state.bar_index >= state.sweep.due_bar
    }

    fn mark_histories(&self, histories: &FastMap<String, Log<RuntimeValue>>, marks: &mut Marks) {
        for series in &self.referencing {
            let Some(history) = histories.get(series) else {
                continue;
            };
            let depth = match self.reads.depth(series) {
                Some(_) if self.all_histories => usize::MAX,
                Some(depth) => depth,
                // No snapshots: what the debugger shows of it is the collections themselves.
                None if self.all_histories => {
                    marks.add_all(history);
                    continue;
                }
                None => continue,
            };
            // `series[depth]` is `depth` entries back from the end, which may already hold the
            // running bar's.
            let since = |depth: usize| history.len().saturating_sub(depth.saturating_add(1));
            let (first, kept) = (since(depth), since(depth.min(collection_history::LONGEST)));
            // Further back than `kept` no collection is read any more.
            for value in history[first..kept].iter().filter(|v| !is_collection(v)) {
                marks.add(value);
            }
            marks.add_all(&history[kept..]);
        }
    }
}

/// Adds what the collections made since the last look weigh, as they stand now.
fn weigh_new(state: &mut RuntimeState) {
    let mut made = 0;
    // Handles are numbered in order, drawings and alerts among them.
    for id in state.sweep.weighed_to + 1..=state.next_reference {
        let elements = state
            .arrays
            .get(&id)
            .map(|array| array.own().len())
            .or_else(|| state.maps.get(&id).map(Map::count))
            .or_else(|| state.matrices.get(&id).map(Matrix::count))
            .or_else(|| state.instances.get(&id).map(|o| o.fields.len()));
        if let Some(elements) = elements {
            made += elements + CONTAINER_WEIGHT;
        }
    }
    let sweep = &mut state.sweep;
    sweep.made += made.saturating_sub(std::mem::take(&mut sweep.lent));
    sweep.weighed_to = state.next_reference;
}

/// The collections of one state.
struct Heap<'a> {
    arrays: &'a mut Table<Array>,
    maps: &'a mut Table<Map>,
    matrices: &'a mut Table<Matrix>,
    instances: &'a mut Table<Object>,
}

impl Heap<'_> {
    fn len(&self) -> usize {
        self.arrays.len() + self.maps.len() + self.matrices.len() + self.instances.len()
    }

    /// Follows the marked handles through the collections they name.
    fn trace(&self, marks: &mut Marks) {
        while let Some((kind, id)) = marks.pending.pop() {
            match kind {
                RefKind::Array => match self.arrays.get(&id) {
                    Some(Array::Own(items)) => marks.add_all(items),
                    // A window keeps its parent, whose elements it shows.
                    Some(Array::Window(window)) => {
                        marks.add(&RuntimeValue::Ref(RefKind::Array, window.parent))
                    }
                    None => {}
                },
                RefKind::Map => {
                    if let Some(map) = self.maps.get(&id) {
                        for value in map.stored_values() {
                            marks.add(value);
                        }
                    }
                }
                RefKind::Matrix => {
                    if let Some(matrix) = self.matrices.get(&id) {
                        marks.add_all(matrix.all_elements());
                    }
                }
                RefKind::Object => {
                    if let Some(object) = self.instances.get(&id) {
                        for value in object.fields.values() {
                            marks.add(value);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn retain(&mut self, reached: &FastSet<usize>) {
        self.arrays.retain(|id, _| reached.contains(id));
        self.maps.retain(|id, _| reached.contains(id));
        self.matrices.retain(|id, _| reached.contains(id));
        self.instances.retain(|id, _| reached.contains(id));
    }
}

/// The handles found reachable, and those still to look into. A table holds none, so looking into
/// one does nothing: it shares the collections' arm because a second one slowed `add`, which a
/// sweep calls for every value it walks.
#[derive(Default)]
struct Marks {
    /// Of collections and tables. Handles are numbered across the kinds, so the number alone names
    /// one.
    reached: FastSet<usize>,
    pending: Vec<(RefKind, usize)>,
    /// The values looked at.
    walked: usize,
}

impl Marks {
    fn add(&mut self, value: &RuntimeValue) {
        self.walked += 1;
        match value {
            RuntimeValue::Ref(
                kind @ (RefKind::Array
                | RefKind::Map
                | RefKind::Matrix
                | RefKind::Object
                | RefKind::Table),
                id,
            ) => {
                // A history can name one collection on every bar: it is queued once.
                if self.reached.insert(*id) {
                    self.pending.push((*kind, *id));
                }
            }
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
