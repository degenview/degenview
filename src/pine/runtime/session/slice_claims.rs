//! Which arrays a `var` or `varip` name has claimed in the running execution. TradingView keeps one
//! line of slices linked to an array once a bar confirms: after such a name has taken a slice of
//! it, a slice made later in the same execution ends up on a copy (`builtins::array::detach_slices`).
//! A field or a collection that holds a slice claims nothing.

use std::collections::HashSet;

use super::Session;
use crate::pine::runtime::arrays::Array;
use crate::pine::runtime::fast_hash::FastMap;
use crate::pine::runtime::types::RuntimeContext;
use crate::pine::runtime::value::{RefKind, RuntimeValue};

#[derive(Default)]
pub(crate) struct SliceClaims {
    /// The `var` and `varip` names declared so far, by the key a `varip` is kept under
    /// (`fill_intrabar_key`), so a function's local is not mistaken for another name.
    lasting: HashSet<String>,
    /// Of the running bar: the chart's, or the one a request is running.
    bar: BarClaims,
}

#[derive(Default)]
pub(crate) struct BarClaims {
    /// For each claimed array, the last handle given out when it was claimed.
    pub(super) claimed: FastMap<usize, usize>,
    /// The last handle given out before the bar.
    pub(super) since: usize,
    /// The last handle given out before the running execution: `since`, or past what earlier
    /// ticks of the bar made and this one has back.
    pub(super) before: usize,
}

impl SliceClaims {
    /// A bar begins, `since` being the last handle its state has given out. A request's bar runs
    /// inside the chart's, on a state of its own: it puts back what this returns when it ends
    /// (`leave_bar`).
    pub(crate) fn enter_bar(&mut self, since: usize) -> BarClaims {
        std::mem::replace(
            &mut self.bar,
            BarClaims {
                claimed: FastMap::default(),
                since,
                before: since,
            },
        )
    }

    /// An execution after the bar's first has back what the earlier ones made, up to `before`:
    /// the claims are its own, and only what it takes itself counts.
    pub(crate) fn resumed(&mut self, before: usize) {
        self.bar.before = before;
    }

    pub(crate) fn leave_bar(&mut self, outer: BarClaims) {
        self.bar = outer;
    }

    pub(super) fn bar(&self) -> &BarClaims {
        &self.bar
    }
}

impl Session {
    /// A `var` or `varip` declaration of `name` has given it `value`.
    pub(super) fn declared_lasting(
        &mut self,
        name: &str,
        value: &RuntimeValue,
        context: &RuntimeContext,
    ) {
        self.fill_intrabar_key(name, context);
        if !self.slice_claims.lasting.contains(&self.intrabar_key) {
            self.slice_claims.lasting.insert(self.intrabar_key.clone());
        }
        self.claim_slice(value);
    }

    /// `name` has been assigned `value`.
    pub(super) fn assigned_slice(
        &mut self,
        name: &str,
        value: &RuntimeValue,
        context: &RuntimeContext,
    ) {
        if !self.is_slice(value) {
            return;
        }
        self.fill_intrabar_key(name, context);
        if self.slice_claims.lasting.contains(&self.intrabar_key) {
            self.claim_slice(value);
        }
    }

    fn is_slice(&self, value: &RuntimeValue) -> bool {
        matches!(value, RuntimeValue::Ref(RefKind::Array, id)
            if matches!(self.working.arrays.get(id), Some(Array::Window(_))))
    }

    /// Claims the array under the slice `value`, if this execution took that slice from it.
    fn claim_slice(&mut self, value: &RuntimeValue) {
        let &RuntimeValue::Ref(RefKind::Array, mut id) = value else {
            return;
        };
        // Down through the slices of slices, to the one taken from the array itself.
        while let Some(&Array::Window(window)) = self.working.arrays.get(&id) {
            if matches!(self.working.arrays.get(&window.parent), Some(Array::Own(_))) {
                if id > self.slice_claims.bar.before {
                    self.slice_claims
                        .bar
                        .claimed
                        .entry(window.parent)
                        .or_insert(self.working.next_reference);
                }
                return;
            }
            id = window.parent;
        }
    }
}
