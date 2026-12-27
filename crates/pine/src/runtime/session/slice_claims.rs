//! Which arrays a `var` or `varip` name has claimed in the running execution. TradingView keeps one
//! line of slices linked to an array once a bar confirms: after such a name has taken a slice of
//! it, a slice made later in the same execution ends up on a copy (`builtins::array::detach_slices`).
//! A field or a collection that holds a slice claims nothing.
//!
//! Also which names last at all, and what becomes of an array that only slices look at.

use super::Session;
use crate::runtime::arrays::Array;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::security_slice;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::ast::{DeclarationMode, Expression};

#[derive(Default)]
pub(crate) struct SliceClaims {
    /// The `var` and `varip` names declared so far, by the key a `varip` is kept under
    /// (`fill_intrabar_key`), so a function's local is not mistaken for another name, and which of
    /// the two each is.
    lasting: FastMap<String, DeclarationMode>,
    /// Whether one of them is a `varip`.
    varip: bool,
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
    /// The arrays of which a `var` took a slice, that nothing else can hold (`nameless_arrays`).
    nameless: Vec<usize>,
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
                nameless: Vec::new(),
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

    /// Whether the variable under `key` is a `var` or a `varip`; `None` for an ordinary one.
    pub(super) fn mode_of(&self, key: &str) -> Option<DeclarationMode> {
        self.lasting.get(key).copied()
    }

    pub(super) fn has_varip(&self) -> bool {
        self.varip
    }

    pub(super) fn bar(&self) -> &BarClaims {
        &self.bar
    }
}

impl Session {
    /// A `var` or `varip` declaration of `name` (which of them, `mode` tells) has given it `value`,
    /// what `expression` gave.
    pub(super) fn declared_lasting(
        &mut self,
        name: &str,
        mode: DeclarationMode,
        value: &RuntimeValue,
        expression: &Expression,
        context: &RuntimeContext,
    ) {
        self.fill_intrabar_key(name, context);
        if !self.slice_claims.lasting.contains_key(&self.intrabar_key) {
            self.slice_claims
                .lasting
                .insert(self.intrabar_key.clone(), mode);
        }
        self.slice_claims.varip |= mode == DeclarationMode::Intrabar;
        self.claim_slice(value);
        if mode == DeclarationMode::Variable {
            self.note_nameless(value, expression, context);
        }
    }

    /// `name` has been assigned `value`, what `expression` gave.
    pub(super) fn assigned_slice(
        &mut self,
        name: &str,
        value: &RuntimeValue,
        expression: &Expression,
        context: &RuntimeContext,
    ) {
        if !self.is_slice(value) {
            return;
        }
        self.fill_intrabar_key(name, context);
        let mode = self.slice_claims.mode_of(&self.intrabar_key);
        if mode.is_some() {
            self.claim_slice(value);
        }
        if mode == Some(DeclarationMode::Variable) {
            self.note_nameless(value, expression, context);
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

    /// Notes the array under the slice `value` where nothing but slices can come to hold it, as the
    /// `expression` that took it tells (`runtime::nameless_arrays`).
    fn note_nameless(
        &mut self,
        value: &RuntimeValue,
        expression: &Expression,
        context: &RuntimeContext,
    ) {
        // A library's own statements are not looked at, and may start where one of these does.
        if context.scope.is_some()
            || !self.is_slice(value)
            || !self
                .nameless_slices
                .contains(&security_slice::key(expression))
        {
            return;
        }
        if let RuntimeValue::Ref(_, id) = value
            && let Some(span) = self.working.arrays.span(*id)
        {
            self.slice_claims.bar.nameless.push(span.root);
        }
    }

    /// Run as a bar confirms. A tick rolls back what a name leads to, and a slice does not lead to
    /// its array: one that only a `var` slice looks at keeps what the ticks write (TradingView,
    /// #982), as the copies slices come apart onto do.
    pub(super) fn leave_nameless_arrays(&mut self) {
        let bar = &mut self.slice_claims.bar;
        if bar.nameless.is_empty() {
            return;
        }
        let mut nameless = std::mem::take(&mut bar.nameless);
        // One from an earlier bar is there already.
        nameless.retain(|id| *id > bar.since);
        nameless.sort_unstable();
        nameless.dedup();
        self.working.detached_copies.extend(nameless);
    }
}
