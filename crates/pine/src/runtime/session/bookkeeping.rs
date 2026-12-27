//! Bookkeeping between ticks and bars: what `varip` keeps across an unconfirmed tick, the
//! histories a confirmed bar commits, and the instruction budget and deadline.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::{INTERNAL_PREFIX, IntrabarObject, RunError, STRATEGY_SERIES, Session};
use crate::builtins::array;
use crate::outputs::drawings::CHART_POINT_TYPE;
use crate::runtime::arrays::Array;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::strategy::builtins;
use crate::syntax::ast::DeclarationMode;
use crate::{Diagnostic, DiagnosticCategory, SourceRange};
use degenview_market_core::Kline;

impl Session {
    /// Keeps what a `varip` variable points at, the `varip` fields of every object, and what is
    /// reachable from either through arrays, maps, matrices and objects, so the next tick of this
    /// bar can have it back after the rollback. Also keeps every copy a slice came apart onto,
    /// whichever names the slice. Costs nothing for a script with none of these.
    ///
    /// `varip` keeps which object a variable or field names, not that object's own fields
    /// (TradingView, #967): see `is_left_to_rollback`. A collection keeps its elements whole.
    pub(super) fn capture_intrabar_objects(&mut self) {
        let mut captured = std::mem::take(&mut self.intrabar_objects);
        captured.clear();
        let mut pending: Vec<(RefKind, usize)> = Vec::new();
        for value in self.intrabar.values() {
            if let RuntimeValue::Ref(kind, id) = value {
                pending.push((*kind, *id));
            }
        }
        if !self.varip_fields.is_empty() {
            for (id, object) in &self.working.instances {
                let Some((_, names)) = self
                    .varip_fields
                    .iter()
                    .find(|(type_name, _)| *type_name == object.type_name)
                else {
                    continue;
                };
                let fields: Vec<(String, RuntimeValue)> = names
                    .iter()
                    .filter_map(|name| Some((name.clone(), object.fields.get(name)?.clone())))
                    .collect();
                for (_, value) in &fields {
                    if let RuntimeValue::Ref(kind, target) = value {
                        pending.push((*kind, *target));
                    }
                }
                captured.push(IntrabarObject::Fields {
                    id: *id,
                    type_name: object.type_name.clone(),
                    fields,
                });
            }
        }
        let seen = self.follow_varip(pending, |kind, id, held| {
            captured.extend(self.capture(kind, id, held));
        });
        captured.extend(self.detached_copies_written(&seen));
        self.intrabar_objects = captured;
    }

    /// Goes through what `varip` keeps, from `pending`, what its variables and fields name: calls
    /// `keep` with each, which adds the references it holds to those still to follow. Returns what
    /// it came by, the slices whose end is not kept among it.
    pub(super) fn follow_varip(
        &self,
        mut pending: Vec<(RefKind, usize)>,
        mut keep: impl FnMut(RefKind, usize, &mut Vec<(RefKind, usize)>),
    ) -> HashSet<(RefKind, usize)> {
        // What a `varip` variable or field names itself: of the slices, only these keep their end.
        let named: HashSet<(RefKind, usize)> = pending.iter().copied().collect();
        // The objects among them that are not walked into: the rollback takes their fields.
        let mut left: Vec<usize> = Vec::new();
        pending.retain(|&(kind, id)| {
            let leave = kind == RefKind::Object && self.is_left_to_rollback(id);
            if leave {
                left.push(id);
            }
            !leave
        });
        pending.extend(self.sliced_under(&left));
        // Keeps a cycle from being followed twice.
        let mut seen: HashSet<(RefKind, usize)> = HashSet::new();
        // Worked out for the first slice met, which most scripts never are.
        let mut ordinary: Option<HashSet<usize>> = None;
        while let Some((kind, id)) = pending.pop() {
            if !seen.insert((kind, id)) {
                continue;
            }
            if kind == RefKind::Array
                && let Some(&Array::Window(window)) = self.working.arrays.get(&id)
            {
                // The elements are the parent's, and survive the tick as the parent does: not
                // where an ordinary variable holds it. A parent made on this tick is kept in any
                // case, or the slice would be left looking at nothing.
                let held = ordinary.get_or_insert_with(|| self.held_ordinarily());
                if !held.contains(&window.parent)
                    || window.parent > self.working.committed_reference()
                {
                    pending.push((RefKind::Array, window.parent));
                }
                // Its end is its own: a `var` slice's rolls back, also where only a `varip`
                // object leads to it. One made on this tick is kept, as the committed state has
                // none.
                if !named.contains(&(kind, id)) && id <= self.working.committed_reference() {
                    continue;
                }
            }
            keep(kind, id, &mut pending);
        }
        seen
    }

    /// What `kind` and `id` name, as it is now, with the references it holds added to `held`. What
    /// a slice looks through is the caller's to follow.
    fn capture(
        &self,
        kind: RefKind,
        id: usize,
        held: &mut Vec<(RefKind, usize)>,
    ) -> Option<IntrabarObject> {
        match kind {
            RefKind::Array => self.working.arrays.get(&id).map(|array| {
                if let Array::Own(items) = array {
                    push_references(items.iter(), held);
                }
                IntrabarObject::Array(id, array.clone())
            }),
            RefKind::Map => self.working.maps.get(&id).map(|map| {
                push_references(map.values().iter(), held);
                IntrabarObject::Map(id, map.clone())
            }),
            RefKind::Matrix => self.working.matrices.get(&id).map(|matrix| {
                push_references(matrix.all_elements().iter(), held);
                IntrabarObject::Matrix(id, matrix.clone())
            }),
            RefKind::Object => self.working.instances.get(&id).map(|object| {
                push_references(object.fields.values(), held);
                IntrabarObject::Object(id, object.clone())
            }),
            _ => None,
        }
    }

    /// What only slices look at (`RuntimeState::detached_copies`) is never rolled back, whichever
    /// names the slice. An object the tick made and put there stays, blank: its fields read `na`,
    /// all but the `varip` ones, and what those hold that the tick made stays as well. `kept` (what
    /// `varip` keeps) is left out.
    pub(crate) fn detached_copies_written(
        &self,
        kept: &HashSet<(RefKind, usize)>,
    ) -> Vec<IntrabarObject> {
        let committed = self.working.committed_reference();
        let mut captured = Vec::new();
        // What the `varip` fields of the blanked objects hold, and the blanked objects themselves.
        let mut held: Vec<(RefKind, usize)> = Vec::new();
        let mut seen: HashSet<(RefKind, usize)> = HashSet::new();
        for &id in &self.working.detached_copies {
            // What the tick did not write, the rollback leaves alone: nothing to keep, and a copy
            // of a long array is not made on every tick.
            if id > committed || !self.working.arrays.changed(id) {
                continue;
            }
            let Some(array) = self.working.arrays.get(&id) else {
                continue;
            };
            // A window there is in any case still to keep: `varip` keeps the elements it looks at,
            // not its end.
            if matches!(array, Array::Own(_)) && kept.contains(&(RefKind::Array, id)) {
                continue;
            }
            for item in array.own() {
                if let &RuntimeValue::Ref(RefKind::Object, target) = item
                    && target > committed
                    && !kept.contains(&(RefKind::Object, target))
                    && let Some(object) = self.working.instances.get(&target)
                {
                    let mut blank = object.clone();
                    let lasting = self
                        .varip_fields
                        .iter()
                        .find(|(type_name, _)| *type_name == object.type_name);
                    for (name, value) in blank.fields.iter_mut() {
                        if lasting.is_some_and(|(_, names)| names.contains(name)) {
                            push_references(std::iter::once(&*value), &mut held);
                            continue;
                        }
                        *value = match value {
                            // A `bool` is never `na`.
                            RuntimeValue::Bool(_) => RuntimeValue::Bool(false),
                            _ => RuntimeValue::Na,
                        };
                    }
                    seen.insert((RefKind::Object, target));
                    captured.push(IntrabarObject::Object(target, blank));
                }
            }
            captured.push(IntrabarObject::Array(id, array.clone()));
        }
        while let Some((kind, id)) = held.pop() {
            if id <= committed || kept.contains(&(kind, id)) || !seen.insert((kind, id)) {
                continue;
            }
            if kind == RefKind::Array
                && let Some(Array::Window(window)) = self.working.arrays.get(&id)
            {
                held.push((RefKind::Array, window.parent));
            }
            captured.extend(self.capture(kind, id, &mut held));
        }
        captured
    }

    /// Whether the object `id`, named by a `varip` variable or field, keeps its own fields no
    /// longer than any other: not one this bar made, which has nothing to go back to, and not a
    /// `chart.point`, whose fields `varip` keeps as if each were declared `varip`.
    pub(super) fn is_left_to_rollback(&self, id: usize) -> bool {
        id <= self.working.committed_reference()
            && self
                .working
                .instances
                .get(&id)
                .is_some_and(|object| object.type_name != CHART_POINT_TYPE)
    }

    /// The arrays under the plain fields of the objects in `named` that a slice from before this
    /// bar still looks at. TradingView keeps what is written through such a slice, so they are
    /// kept although their object is not. A slice made anew on each execution does not count.
    fn sliced_under(&self, named: &[usize]) -> Vec<(RefKind, usize)> {
        if named.is_empty() {
            return Vec::new();
        }
        let mut seeds = Vec::new();
        for object in named.iter().filter_map(|id| self.working.instances.get(id)) {
            let varip = self
                .varip_fields
                .iter()
                .find(|(type_name, _)| *type_name == object.type_name);
            let plain = object
                .fields
                .iter()
                .filter(|(field, _)| !varip.is_some_and(|(_, names)| names.contains(field)))
                .map(|(_, value)| value);
            push_references(plain, &mut seeds);
        }
        let under = self.reachable(seeds);
        if under.is_empty() {
            return Vec::new();
        }
        // The slices first: walking what the variables reach costs as much as the script holds,
        // and most scripts that get here have no slice over these arrays.
        let slices: Vec<(usize, usize)> = self
            .working
            .arrays
            .iter()
            .filter(|(id, _)| **id <= self.working.committed_reference())
            .filter_map(|(id, array)| {
                let Array::Window(window) = array else {
                    return None;
                };
                // Down through the slices it looks through, to the array an object holds.
                let mut parent = window.parent;
                while !under.contains(&parent) {
                    let Some(Array::Window(below)) = self.working.arrays.get(&parent) else {
                        return None;
                    };
                    parent = below.parent;
                }
                Some((*id, window.parent))
            })
            .collect();
        if slices.is_empty() {
            return Vec::new();
        }
        let held = self.slices_held(slices.iter().map(|(id, _)| *id).collect());
        slices
            .into_iter()
            .filter(|(id, _)| held.contains(id))
            .map(|(_, parent)| (RefKind::Array, parent))
            .collect()
    }

    /// Which of `slices` a variable names, itself or in a field of an object it leads to field by
    /// field. Only what the variables reach counts: an object nothing holds any more is still in
    /// the state until it is swept, and when that happens must not change a value. Collections are
    /// not walked, as that costs as much as the script holds, so a slice kept only by an object
    /// inside one rolls back.
    fn slices_held(&self, slices: HashSet<usize>) -> HashSet<usize> {
        let mut held = HashSet::new();
        let mut values: Vec<&RuntimeValue> = self.working.variables.values().collect();
        let mut seen = HashSet::new();
        while let Some(value) = values.pop() {
            match value {
                RuntimeValue::Ref(RefKind::Array, id) if slices.contains(id) => {
                    held.insert(*id);
                }
                RuntimeValue::Ref(RefKind::Object, id) if seen.insert(*id) => {
                    if let Some(object) = self.working.instances.get(id) {
                        values.extend(object.fields.values());
                    }
                }
                _ => {}
            }
        }
        held
    }

    /// The handles a variable that is not `varip` holds, itself or inside a collection or an
    /// object. A slice of one does not hold it.
    fn held_ordinarily(&self) -> HashSet<usize> {
        let mut pending: Vec<(RefKind, usize)> = Vec::new();
        let ordinary = self
            .working
            .variables
            .iter()
            .filter(|(name, _)| self.slice_claims.mode_of(name) != Some(DeclarationMode::Intrabar))
            .map(|(_, value)| value);
        push_references(ordinary, &mut pending);
        self.reachable(pending)
    }

    /// What the `var` names hold, and what the `varip` ones do.
    pub(super) fn lasting_references(&self) -> [Vec<(RefKind, usize)>; 2] {
        let [mut by_var, mut by_varip] = [Vec::new(), Vec::new()];
        for (name, value) in &self.working.variables {
            // Most variables hold a number: asked first, as it takes no lookup.
            let Some((kind, id)) = held_reference(value) else {
                continue;
            };
            match self.slice_claims.mode_of(name) {
                Some(DeclarationMode::Intrabar) => by_varip.push((kind, id)),
                Some(_) => by_var.push((kind, id)),
                None => {}
            }
        }
        [by_var, by_varip]
    }

    /// The handles `pending` leads to, its own included. A slice does not lead to its array.
    pub(super) fn reachable(&self, mut pending: Vec<(RefKind, usize)>) -> HashSet<usize> {
        let mut held = HashSet::new();
        while let Some((kind, id)) = pending.pop() {
            if !held.insert(id) {
                continue;
            }
            self.push_held(kind, id, &mut pending);
        }
        held
    }

    /// Adds the references that `kind` and `id` hold to `out`. A slice holds none.
    pub(super) fn push_held(&self, kind: RefKind, id: usize, out: &mut Vec<(RefKind, usize)>) {
        match kind {
            RefKind::Array => {
                if let Some(array) = self.working.arrays.get(&id) {
                    push_references(array.own().iter(), out);
                }
            }
            RefKind::Map => {
                if let Some(map) = self.working.maps.get(&id) {
                    push_references(map.values().iter(), out);
                }
            }
            RefKind::Matrix => {
                if let Some(matrix) = self.working.matrices.get(&id) {
                    push_references(matrix.all_elements().iter(), out);
                }
            }
            RefKind::Object => {
                if let Some(object) = self.working.instances.get(&id) {
                    push_references(object.fields.values(), out);
                }
            }
            _ => {}
        }
    }

    /// Gives this execution what the one before it on the same bar left: the values of the `varip`
    /// variables, and what `capture_intrabar_objects` kept, but for what belongs to a name that
    /// rolls back (`first_holders`). The fields of an object only go back into an object the
    /// committed state has: one made on the tick that was rolled back is gone, as it is in
    /// TradingView, and its handle may by now belong to another object.
    pub(super) fn restore_intrabar_objects(&mut self) {
        let captured = std::mem::take(&mut self.intrabar_objects);
        // While the state is still the committed one.
        let captured = self.without_what_names_own(captured);
        for (key, value) in &self.intrabar {
            self.working.variables.insert(key.clone(), value.clone());
        }
        self.put_back(captured);
    }

    /// Puts `captured` into the series now running, the chart's or a request's.
    pub(crate) fn put_back(&mut self, captured: Vec<IntrabarObject>) {
        for captured in captured {
            match captured {
                IntrabarObject::Array(id, items) => {
                    self.working.arrays.insert(id, items);
                    self.working.next_reference = self.working.next_reference.max(id + 1);
                }
                IntrabarObject::Map(id, map) => {
                    self.working.maps.insert(id, map);
                    self.working.next_reference = self.working.next_reference.max(id + 1);
                }
                IntrabarObject::Matrix(id, matrix) => {
                    self.working.matrices.insert(id, matrix);
                    self.working.next_reference = self.working.next_reference.max(id + 1);
                }
                IntrabarObject::Object(id, object) => {
                    self.working.instances.insert(id, object);
                    self.working.next_reference = self.working.next_reference.max(id + 1);
                }
                IntrabarObject::Fields {
                    id,
                    type_name,
                    fields,
                } => {
                    if let Some(object) = self.working.instances.get_mut(&id)
                        && object.type_name == type_name
                    {
                        for (name, value) in fields {
                            object.fields.insert(name, value);
                        }
                    }
                }
            }
        }
    }

    /// The value of each builtin variable the script reads a history of, as this bar left it. A name
    /// the script declares itself is a variable and is recorded with the others.
    pub(crate) fn read_history_builtins(
        &mut self,
        context: &mut RuntimeContext,
    ) -> Vec<(String, RuntimeValue)> {
        if self.history_builtins.is_empty() {
            return Vec::new();
        }
        let names = std::mem::take(&mut self.history_builtins);
        let mut values = Vec::with_capacity(names.len());
        for name in &names {
            if self.working.variables.contains_key(name) {
                continue;
            }
            let value = self
                .resolve_identifier(name, SourceRange::ZERO, context)
                .unwrap_or(RuntimeValue::Na);
            values.push((name.clone(), value));
        }
        self.history_builtins = names;
        values
    }

    /// Settles, as an execution ends, which of its slices come apart when the bar confirms.
    pub(super) fn mark_parted_slices(&mut self) {
        let claims = self.slice_claims.bar();
        array::mark_parted_slices(&mut self.working, claims.before, &claims.claimed);
    }

    /// Confirms the bar, the chart's or a request's own: takes apart the slices it made that stop
    /// looking through what they were taken from (`array::detach_slices`) and records it in every
    /// history. `builtins` are values of builtin variables the script indexes (see
    /// `read_history_builtins`); a plain call from elsewhere passes none.
    pub(crate) fn commit_histories(
        &mut self,
        bar: Kline,
        time: i64,
        builtins: Vec<(String, RuntimeValue)>,
    ) {
        self.mark_parted_slices();
        array::detach_slices(&mut self.working, self.slice_claims.bar().since);
        self.leave_nameless_arrays();
        let mut series: FastMap<String, RuntimeValue> = FastMap::default();
        series.insert("open".to_owned(), RuntimeValue::Float(bar.open));
        series.insert("high".to_owned(), RuntimeValue::Float(bar.high));
        series.insert("low".to_owned(), RuntimeValue::Float(bar.low));
        series.insert("close".to_owned(), RuntimeValue::Float(bar.close));
        series.insert("volume".to_owned(), RuntimeValue::Float(bar.volume));
        series.insert(
            "hl2".to_owned(),
            RuntimeValue::Float((bar.high + bar.low) / 2.0),
        );
        series.insert(
            "hlc3".to_owned(),
            RuntimeValue::Float((bar.high + bar.low + bar.close) / 3.0),
        );
        series.insert(
            "ohlc4".to_owned(),
            RuntimeValue::Float((bar.open + bar.high + bar.low + bar.close) / 4.0),
        );
        series.insert("time".to_owned(), RuntimeValue::Int(time));
        series.insert(
            "time_close".to_owned(),
            RuntimeValue::Int(self.bar_end(&bar)),
        );
        series.insert(
            "bar_index".to_owned(),
            RuntimeValue::Int(self.working.bar_index),
        );
        if self.program.declaration.script_type == crate::compiler::program::ScriptType::Strategy {
            for name in STRATEGY_SERIES {
                if let Some(value) = builtins::strategy_value(name, &self.working.broker, bar.close)
                {
                    series.insert(name.to_owned(), value);
                }
            }
        }

        let mut histories = std::mem::take(&mut self.working.histories);
        let builtin: HashSet<String> = series.keys().cloned().collect();
        let own = self
            .working
            .variables
            .iter()
            .filter(|(name, _)| !builtin.contains(*name))
            .map(|(name, value)| (name.clone(), value.clone()));
        for (name, value) in series.into_iter().chain(builtins).chain(own) {
            if !name.starts_with(INTERNAL_PREFIX) {
                self.reclaim.note(&name, &value);
                histories.entry(name).or_default().push(value);
            }
        }
        let expression_keys: HashSet<String> = histories
            .keys()
            .filter(|k| k.starts_with(INTERNAL_PREFIX))
            .cloned()
            .chain(self.working.expression_values.keys().cloned())
            .collect();
        for key in expression_keys {
            let value = self
                .working
                .expression_values
                .get(&key)
                .cloned()
                .unwrap_or(RuntimeValue::Na);
            self.reclaim.note(&key, &value);
            histories.entry(key).or_default().push(value);
        }
        self.working.histories = histories;
        self.working.expression_values.clear();
    }

    pub(super) fn budget(&mut self) -> Result<(), Diagnostic> {
        self.working.instructions += 1;
        if self.working.instructions == 1 || self.working.instructions.is_multiple_of(1024) {
            self.check_interruption().map_err(|error| match error {
                RunError::Script(diagnostic) => diagnostic,
                RunError::Rejection => unreachable!("interruption is always a diagnostic"),
            })?;
        }
        if self.working.instructions > self.limits.instructions_per_bar {
            return Err(Diagnostic::error(
                "PINE8004",
                DiagnosticCategory::Resource,
                "Per-bar instruction limit exceeded.",
                SourceRange::ZERO,
            ));
        }
        Ok(())
    }

    pub(super) fn start_deadline(&mut self) {
        let seconds = if self.limits.deadline_seconds.is_finite() {
            self.limits.deadline_seconds.max(0.0)
        } else {
            0.0
        };
        self.deadline_at = (self.clock)().checked_add(Duration::from_secs_f64(seconds));
    }

    pub(super) fn check_interruption(&self) -> Result<(), RunError> {
        if self
            .cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(RunError::Script(Diagnostic::error(
                "PINE8008",
                DiagnosticCategory::Cancellation,
                "Evaluation cancelled.",
                SourceRange::ZERO,
            )));
        }
        if self
            .deadline_at
            .is_some_and(|deadline| (self.clock)() >= deadline)
        {
            return Err(RunError::Script(Diagnostic::error(
                "PINE8007",
                DiagnosticCategory::Resource,
                "Evaluation deadline exceeded.",
                SourceRange::ZERO,
            )));
        }
        Ok(())
    }
}

/// Adds the references among `values` to `out`.
pub(super) fn push_references<'a>(
    values: impl Iterator<Item = &'a RuntimeValue>,
    out: &mut Vec<(RefKind, usize)>,
) {
    out.extend(values.filter_map(held_reference));
}

/// The collection or object `value` names. No other kind is followed: they hold neither, and a
/// footprint's handle is a bar's index, which may equal the number of an object.
fn held_reference(value: &RuntimeValue) -> Option<(RefKind, usize)> {
    match *value {
        RuntimeValue::Ref(
            kind @ (RefKind::Array | RefKind::Map | RefKind::Matrix | RefKind::Object),
            id,
        ) => Some((kind, id)),
        _ => None,
    }
}
