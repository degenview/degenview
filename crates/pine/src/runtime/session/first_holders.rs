//! Whose an object, array, map or matrix is that both a `varip` and a name that rolls back lead to:
//! on TradingView whoever held it first (measured 2026-12-03 and 2026-12-27, #1027). One a `var`
//! held keeps nothing from tick to tick because a tick also put it in something `varip` keeps; one
//! a `varip` collection held stays kept wherever a tick copies or moves it.
//!
//! It is read off the live bars as they begin, not off every write. An object that was there as a
//! bar began while `varip` did not keep it is a name's from then on, also when `varip` had held it
//! before. What both held when the script first ran live could be either's, and what one bar made
//! and gave to both too: they count as the `varip`'s (#984).

use super::bookkeeping::push_references;
use super::{IntrabarObject, Session};
use crate::runtime::arrays::Array;
use crate::runtime::fast_hash::{FastMap, FastSet};
use crate::runtime::value::{RefKind, RuntimeValue};

#[derive(Default)]
pub(super) struct FirstHolders {
    /// Worked out for the running bar.
    settled: bool,
    /// The last handle given out before the last bar settled.
    up_to: Option<usize>,
    /// The objects `varip` keeps that are a name's.
    names: FastSet<usize>,
    /// What `varip` kept as the running bar began, but for what is under an object of a name's.
    kept: FastSet<usize>,
    /// What the names that roll back led to as the running bar began, once that was needed.
    named: Option<FastSet<usize>>,
}

impl FirstHolders {
    pub(super) fn enter_bar(&mut self) {
        self.settled = false;
    }
}

impl Session {
    /// Works out whose the objects are that `varip` keeps as the running bar begins. Runs on the
    /// state as the last bar left it, on every live bar, also one that has a single execution. For
    /// a script without `varip` it only notes how far the handles go.
    pub(super) fn settle_first_holders(&mut self) {
        if self.first_holders.settled {
            return;
        }
        let mut holders = std::mem::take(&mut self.first_holders);
        holders.settled = true;
        holders.named = None;
        let before = std::mem::take(&mut holders.kept);
        if self.has_varip() {
            let instances = &self.working.instances;
            holders.names.retain(|id| instances.contains_key(id));
            self.follow_varip(self.varip_references(), |kind, id, held| {
                self.keep_for_varip(&mut holders, &before, kind, id, held);
            });
        }
        holders.up_to = Some(self.working.committed_reference());
        self.first_holders = holders;
    }

    fn has_varip(&self) -> bool {
        self.slice_claims.has_varip() || !self.varip_fields.is_empty()
    }

    /// Takes `id` as something `varip` keeps, with what it holds added to `held`, unless it is an
    /// object of a name's. `before` is what `varip` kept as the last bar settled began.
    fn keep_for_varip(
        &self,
        holders: &mut FirstHolders,
        before: &FastSet<usize>,
        kind: RefKind,
        id: usize,
        held: &mut Vec<(RefKind, usize)>,
    ) {
        if kind == RefKind::Object {
            if holders.up_to.is_some_and(|up_to| id <= up_to) && !before.contains(&id) {
                holders.names.insert(id);
            }
            // One its name let go of is kept.
            if holders.names.contains(&id) && self.is_named(holders, id) {
                return;
            }
        }
        holders.kept.insert(id);
        self.push_held(kind, id, held);
    }

    fn is_named(&self, holders: &mut FirstHolders, id: usize) -> bool {
        holders
            .named
            .get_or_insert_with(|| self.led_to_by_names())
            .contains(&id)
    }

    /// `captured`, what the last tick left `varip`, without what a name that rolls back held first:
    /// the name has that back as the last bar left it. An object is one and the same for all who
    /// hold it, so they see it roll back. An array, map or matrix is not: what holds it directly
    /// goes on with one of its own, as the tick left it, which the name's no longer follows.
    ///
    /// Runs before the tick puts anything back, on the state as the last bar left it.
    pub(super) fn without_what_names_own(
        &mut self,
        captured: Vec<IntrabarObject>,
    ) -> Vec<IntrabarObject> {
        self.settle_first_holders();
        if !self.has_varip() {
            return captured;
        }
        let mut holders = std::mem::take(&mut self.first_holders);
        let owned = self.owned_by_names(&captured, &mut holders);
        self.first_holders = holders;
        if owned.is_empty() {
            return captured;
        }
        let (names, kept) = captured
            .into_iter()
            .partition(|object| object.whole().is_some_and(|id| owned.contains(&id)));
        self.with_copies_of(names, kept)
    }

    /// Which of `captured` are a name's. Walks what the names lead to, which costs as much as the
    /// script holds, at most once a bar and only where a tick kept something that may be theirs.
    fn owned_by_names(
        &self,
        captured: &[IntrabarObject],
        holders: &mut FirstHolders,
    ) -> FastSet<usize> {
        let committed = self.working.committed_reference();
        let mut owned: FastSet<usize> = captured
            .iter()
            .filter(|object| !matches!(object, IntrabarObject::Array(_, Array::Window(_))))
            .filter_map(IntrabarObject::whole)
            .filter(|id| *id <= committed && !holders.kept.contains(id))
            .collect();
        // Nothing names those, so there is no need to look.
        for id in &self.working.detached_copies {
            owned.remove(id);
        }
        if owned.is_empty() {
            return owned;
        }
        owned.retain(|id| self.is_named(holders, *id));
        if owned.is_empty() {
            return owned;
        }
        // The arrays a kept slice looks at: they go by the slice, but where a `var` holds them.
        let sliced: FastSet<usize> = captured
            .iter()
            .filter_map(|object| match object {
                IntrabarObject::Array(_, Array::Window(window)) => Some(window.parent),
                _ => None,
            })
            .collect();
        if owned.iter().any(|id| sliced.contains(id)) {
            let [by_var, _] = self.lasting_references();
            let by_var = self.reachable(by_var);
            owned.retain(|id| !sliced.contains(id) || by_var.contains(id));
        }
        owned
    }

    /// `kept`, with a copy of its own wherever it directly holds a collection among `names`.
    fn with_copies_of(
        &mut self,
        names: Vec<IntrabarObject>,
        mut kept: Vec<IntrabarObject>,
    ) -> Vec<IntrabarObject> {
        let mut last = names
            .iter()
            .chain(&kept)
            .filter_map(IntrabarObject::whole)
            .fold(self.working.next_reference, usize::max);
        let mut collections: FastMap<usize, IntrabarObject> = names
            .into_iter()
            .filter(|object| !matches!(object, IntrabarObject::Object(..)))
            .filter_map(|object| Some((object.whole()?, object)))
            .collect();
        // All who held the same one go on sharing one copy.
        let mut copies: Vec<(usize, usize)> = Vec::new();
        let mut point_at_copy = |value: &mut RuntimeValue| {
            let RuntimeValue::Ref(RefKind::Array | RefKind::Map | RefKind::Matrix, id) = value
            else {
                return;
            };
            if !collections.contains_key(&*id) {
                return;
            }
            let known = copies
                .iter()
                .find(|(from, _)| *from == *id)
                .map(|(_, copy)| *copy);
            let copy = known.unwrap_or_else(|| {
                last += 1;
                copies.push((*id, last));
                last
            });
            *id = copy;
        };
        self.intrabar.values_mut().for_each(&mut point_at_copy);
        for object in &mut kept {
            // Nothing but a field holds a collection: Pine has no arrays of arrays.
            match object {
                IntrabarObject::Object(_, object) => {
                    object.fields.values_mut().for_each(&mut point_at_copy);
                }
                IntrabarObject::Fields { fields, .. } => {
                    let values = fields.iter_mut().map(|(_, value)| value);
                    values.for_each(&mut point_at_copy);
                }
                _ => {}
            }
        }
        for (from, copy) in copies {
            kept.extend(collections.remove(&from).map(|object| match object {
                IntrabarObject::Array(_, array) => IntrabarObject::Array(copy, array),
                IntrabarObject::Map(_, map) => IntrabarObject::Map(copy, map),
                IntrabarObject::Matrix(_, matrix) => IntrabarObject::Matrix(copy, matrix),
                other => other,
            }));
        }
        kept
    }

    /// What the `varip` variables name, and the `varip` fields of the objects a lasting name leads
    /// to. Not of the others: when those are swept must change nothing.
    fn varip_references(&self) -> Vec<(RefKind, usize)> {
        let [by_var, mut by_varip] = self.lasting_references();
        if self.varip_fields.is_empty() {
            return by_varip;
        }
        let live = self.led_to([by_var, by_varip.clone()].concat());
        for (id, object) in &self.working.instances {
            let Some((_, names)) = self
                .varip_fields
                .iter()
                .find(|(type_name, _)| *type_name == object.type_name)
            else {
                continue;
            };
            if live.contains(id) {
                let values = names.iter().filter_map(|name| object.fields.get(name));
                push_references(values, &mut by_varip);
            }
        }
        by_varip
    }

    /// What rolls back with a name: what the `var` names lead to, and an object a `varip` variable
    /// names with what is under it.
    fn led_to_by_names(&self) -> FastSet<usize> {
        let [mut names, by_varip] = self.lasting_references();
        names.extend(
            by_varip
                .into_iter()
                .filter(|(kind, id)| *kind == RefKind::Object && self.is_left_to_rollback(*id)),
        );
        self.led_to(names)
    }

    /// What `pending` leads to, its own handles included. A slice leads to the elements it can
    /// show, not to the array they are in: that rolls back only with a name of its own.
    fn led_to(&self, mut pending: Vec<(RefKind, usize)>) -> FastSet<usize> {
        let mut found: FastSet<usize> = FastSet::default();
        while let Some((kind, id)) = pending.pop() {
            if !found.insert(id) {
                continue;
            }
            self.push_held(kind, id, &mut pending);
            if kind == RefKind::Array
                && matches!(self.working.arrays.get(&id), Some(Array::Window(_)))
                && let Some(span) = self.working.arrays.span(id)
            {
                self.push_held(RefKind::Array, span.root, &mut pending);
            }
        }
        found
    }
}
