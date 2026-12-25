//! Running statements: the statement loop, declarations and assignments, `varip`, and the
//! control flow (`if`, `once`, `for`, `for ... in`, `while`, `switch`).

use super::{FirstPass, INTERNAL_PREFIX, Session, Step};
use crate::builtins::array;
use crate::compiler::registry;
use crate::runtime::operators;
use crate::runtime::types::{Flow, RuntimeContext};
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::ast::{
    AssignmentOperator, BinaryOperator, DeclarationMode, Expression, Statement, SwitchArm,
};
use crate::{Diagnostic, DiagnosticCategory, SourceRange};

/// What a `for` loop counts through. Its start and step are values; its end is an expression,
/// which TradingView v6 evaluates again before every pass.
#[derive(Clone, Copy)]
struct Counting<'s> {
    /// Where the loop starts in the source.
    at: usize,
    variable: &'s str,
    start: f64,
    /// The end as written.
    to: &'s Expression,
    /// The end's value before the first pass, which fixes the direction.
    first_stop: f64,
    stride: f64,
    integral: bool,
}

impl Session {
    /// Runs a list of statements: the script's top level, a function body or a block. Its value is
    /// the last statement's, and no value when that one has none (a trailing `if` that did not run),
    /// whatever the lines before it gave.
    pub(crate) fn run(
        &mut self,
        statements: &[Statement],
        context: &mut RuntimeContext,
    ) -> Result<(Flow, RuntimeValue), Diagnostic> {
        let mut last = RuntimeValue::Void;
        for statement in statements {
            self.budget()
                .map_err(|error| self.hook_failed(statement, context, error, false))?;
            let hooked = self.hooks.is_some();
            if hooked {
                self.hook_before(statement, context)?;
            }
            let step = match self.run_statement(statement, context) {
                Ok(step) => {
                    if hooked {
                        self.hook_after(statement, context);
                    }
                    step
                }
                // Cut short by a `break` or `continue` in a value it holds: what was left of it,
                // an assignment included, does not happen, and the flow is now the statement's.
                Err(error) => match self.leaving.take() {
                    Some(flow) => {
                        if hooked {
                            self.hook_cut();
                        }
                        Step {
                            flow,
                            value: RuntimeValue::Void,
                        }
                    }
                    None => return Err(self.hook_failed(statement, context, error, true)),
                },
            };
            last = step.value;
            if step.flow != Flow::Normal {
                return Ok((step.flow, last));
            }
        }
        Ok((Flow::Normal, last))
    }

    /// Takes a `break` or `continue` out of a structure used for its value (`x = if …`) towards
    /// its loop, as TradingView does. An expression has no flow to hand back, so it goes the way an
    /// error does, up to the [`Session::run`] of the statement holding the structure.
    pub(super) fn leave_value(&mut self, flow: Flow, range: SourceRange) -> Diagnostic {
        self.leaving = Some(flow);
        // Seen by a script only if nothing took the flow, which the validator rules out.
        Diagnostic::error(
            "PINE4041",
            DiagnosticCategory::Runtime,
            "break and continue are only allowed inside a loop.",
            range,
        )
    }

    fn run_statement(
        &mut self,
        statement: &Statement,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        match statement {
            Statement::Declaration {
                name, mode, value, ..
            } => self.run_declaration(name, *mode, value, context),
            Statement::Assignment {
                name, op, value, ..
            } => self.run_assignment(name, *op, value, context),
            Statement::Expression(expression) => Ok(Step::normal(self.eval(expression, context)?)),
            Statement::Conditional {
                condition,
                when_true,
                when_false,
                ..
            } => self.run_conditional(condition, when_true, when_false, context),
            Statement::ForRange {
                variable,
                from,
                to,
                step,
                body,
                range,
                ..
            } => self.run_for_range(variable, from, to, step.as_ref(), body, *range, context),
            Statement::ForIn {
                index,
                value,
                collection,
                body,
                range,
                ..
            } => self.run_for_in(index.as_deref(), value, collection, body, *range, context),
            Statement::WhileLoop {
                condition,
                body,
                range,
                ..
            } => self.run_while(condition, body, *range, context),
            Statement::Once {
                condition,
                body,
                range,
            } => self.run_once(condition.as_ref(), body, *range, context),
            Statement::Switch {
                subject,
                arms,
                range,
                ..
            } => self.run_switch(subject.as_ref(), arms, *range, context),
            Statement::TupleDeclaration { names, value, .. } => {
                self.run_tuple_declaration(names, value, context)
            }
            Statement::LoopControl(control, _) => Ok(Step {
                flow: if *control == crate::syntax::ast::LoopControl::Break {
                    Flow::Break
                } else {
                    Flow::Continue
                },
                value: RuntimeValue::Void,
            }),
            Statement::FieldAssignment {
                target,
                op,
                value,
                range,
            } => self.run_field_assignment(target, *op, value, *range, context),
            Statement::Function { .. }
            | Statement::TypeDeclaration { .. }
            | Statement::EnumDeclaration { .. } => Ok(Step {
                flow: Flow::Normal,
                value: RuntimeValue::Void,
            }),
        }
    }

    fn run_declaration(
        &mut self,
        name: &str,
        mode: DeclarationMode,
        expression: &Expression,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        if mode != DeclarationMode::Ordinary
            && let Expression::Statement(held, _) = expression
            && held.is_loop()
        {
            let loop_at = held.range();
            return self.run_loop_initializer(name, mode, expression, loop_at, context);
        }
        if mode == DeclarationMode::Variable
            && let Some(existing) = self.working.variables.get(name)
        {
            return Ok(Step::normal(existing.clone()));
        }
        if mode == DeclarationMode::Intrabar {
            self.fill_intrabar_key(name, context);
            let kept = self
                .intrabar
                .get(self.intrabar_key.as_str())
                .or_else(|| self.working.variables.get(name))
                .cloned();
            let value = match kept {
                Some(value) => value,
                None => self.eval(expression, context)?,
            };
            // `eval` may run a function that reuses the scratch key.
            self.fill_intrabar_key(name, context);
            self.set_variable(name, value.clone());
            self.keep_intrabar(value.clone());
            context.record(mode, &self.intrabar_key);
            self.declared_lasting(name, &value, context);
            return Ok(Step::normal(value));
        }
        let value = self.eval(expression, context)?;
        self.set_variable(name, value.clone());
        context.record(mode, name);
        if mode == DeclarationMode::Variable {
            self.declared_lasting(name, &value, context);
        }
        Ok(Step::normal(value))
    }

    /// `var x = for …` (or `while`, `for … in`), as TradingView runs it: the loop stops at its first
    /// pass that reaches the end of the body, which fills the variable for good. Until a pass does,
    /// the variable holds the loop's empty value and the loop runs again on the next bar, unless the
    /// script reassigns it first ([`Session::fill_by_assignment`]).
    fn run_loop_initializer(
        &mut self,
        name: &str,
        mode: DeclarationMode,
        expression: &Expression,
        loop_at: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let intrabar = mode == DeclarationMode::Intrabar;
        if intrabar {
            self.fill_intrabar_key(name, context);
            if let Some(kept) = self.intrabar.get(self.intrabar_key.as_str()).cloned() {
                self.set_variable(name, kept.clone());
                context.record(mode, &self.intrabar_key);
                return Ok(Step::normal(kept));
            }
        }
        // Whether it is filled is kept as for `once`: per call site, and rolled back with a tick.
        let site = self.site_key(loop_at.start.offset, context);
        let filled = self.working.once_finished.contains(&site);
        let (value, fills) = if filled {
            let existing = self.working.variables.get(name).cloned();
            (existing.unwrap_or(RuntimeValue::Na), true)
        } else {
            let outer = self.first_pass.replace(FirstPass {
                loop_at: loop_at.start.offset,
                depth: context.depth,
                ended: false,
            });
            let value = self.eval(expression, context);
            let ran = std::mem::replace(&mut self.first_pass, outer);
            let ended = ran.is_some_and(|pass| pass.ended);
            let value = value?;
            if ended {
                self.working.once_finished.push(site);
            }
            (value, ended)
        };
        self.set_variable(name, value.clone());
        self.declared_lasting(name, &value, context);
        if intrabar {
            // `eval` may run a function that reuses the scratch key.
            self.fill_intrabar_key(name, context);
            if fills {
                self.keep_intrabar(value.clone());
            }
            context.record(mode, &self.intrabar_key);
        } else {
            context.record(mode, name);
        }
        Ok(Step::normal(value))
    }

    /// A reassignment of a `var` whose loop has not filled it fills it, with `na` too, as on
    /// TradingView: the loop does not run again. A `varip` keeps the value as any assignment does.
    fn fill_by_assignment(&mut self, name: &str, context: &RuntimeContext) {
        // Cloned only for the few names a loop initializes.
        let Some(loops) = self.loop_initialized.get(name).cloned() else {
            return;
        };
        for loop_at in loops {
            let site = self.site_key(loop_at, context);
            if !self.working.once_finished.contains(&site) {
                self.working.once_finished.push(site);
            }
        }
    }

    /// A pass of the loop at `loop_at` reached the end of its body. True when that is all the loop
    /// is to do ([`Session::run_loop_initializer`]).
    fn ends_with_this_pass(&mut self, loop_at: usize, context: &RuntimeContext) -> bool {
        match &mut self.first_pass {
            Some(pass) if pass.loop_at == loop_at && pass.depth == context.depth => {
                pass.ended = true;
                true
            }
            _ => false,
        }
    }

    /// Writes into `intrabar_key` where a `varip` name keeps its value between ticks. A global is its
    /// own name. A local of a user function is one per call site, in the place `invoke_with` keeps a
    /// persistent local between calls, so two calls (and a global of the same name) never share it.
    pub(super) fn fill_intrabar_key(&mut self, name: &str, context: &RuntimeContext) {
        use std::fmt::Write;
        self.intrabar_key.clear();
        if context.depth == 0 {
            self.intrabar_key.push_str(name);
        } else {
            let _ = write!(
                self.intrabar_key,
                "{INTERNAL_PREFIX}fn:{}:{name}",
                context.site_prefix
            );
        }
    }

    /// Stores `value` under `intrabar_key`, allocating the key only the first time.
    fn keep_intrabar(&mut self, value: RuntimeValue) {
        match self.intrabar.get_mut(self.intrabar_key.as_str()) {
            Some(slot) => *slot = value,
            None => {
                self.intrabar.insert(self.intrabar_key.clone(), value);
            }
        }
    }

    /// Sets a variable, allocating its name only the first time it is seen.
    fn set_variable(&mut self, name: &str, value: RuntimeValue) {
        match self.working.variables.get_mut(name) {
            Some(slot) => *slot = value,
            None => {
                self.working.variables.insert(name.to_owned(), value);
            }
        }
    }

    fn run_assignment(
        &mut self,
        name: &str,
        op: AssignmentOperator,
        expression: &Expression,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let rhs = self.eval(expression, context)?;
        let old = self
            .working
            .variables
            .get(name)
            .cloned()
            .unwrap_or(RuntimeValue::Na);
        let value = operators::apply_assignment(op, &old, &rhs);
        self.set_variable(name, value.clone());
        self.assigned_slice(name, &value, context);
        if !self.loop_initialized.is_empty() {
            self.fill_by_assignment(name, context);
        }
        if !context.intrabar_names.is_empty() || !self.intrabar.is_empty() {
            self.fill_intrabar_key(name, context);
            if context.intrabar_names.contains(self.intrabar_key.as_str())
                || self.intrabar.contains_key(self.intrabar_key.as_str())
            {
                self.keep_intrabar(value.clone());
            }
        }
        Ok(Step::normal(value))
    }

    fn run_tuple_declaration(
        &mut self,
        names: &[String],
        expression: &Expression,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let value = self.eval(expression, context)?;
        let items = match &value {
            RuntimeValue::Tuple(items) => items.clone(),
            _ => Vec::new(),
        };
        for (i, name) in names.iter().enumerate() {
            if name != "_" {
                self.set_variable(name, items.get(i).cloned().unwrap_or(RuntimeValue::Na));
            }
        }
        Ok(Step::normal(value))
    }

    fn run_conditional(
        &mut self,
        condition: &Expression,
        when_true: &[Statement],
        when_false: &[Statement],
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let value = self.eval(condition, context)?;
        let test = self.require_bool(
            value,
            "if condition must be bool; numeric-to-bool coercion is not allowed in v6.",
            condition.range(),
        )?;
        let (flow, value) = self.run(if test { when_true } else { when_false }, context)?;
        Ok(Step { flow, value })
    }

    /// `once [condition]`. The condition is evaluated on every bar, like an `if`'s, so the `ta.*`
    /// calls in it keep their history; the block runs only until it has run once. The finished
    /// flag lives in the working state, so an unconfirmed realtime tick that ran the block leaves
    /// the structure active, as TradingView's rollback does.
    fn run_once(
        &mut self,
        condition: Option<&Expression>,
        body: &[Statement],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        if let Some(condition) = condition {
            let value = self.eval(condition, context)?;
            let test = self.require_bool(
                value,
                "once condition must be bool; numeric-to-bool coercion is not allowed in v6.",
                condition.range(),
            )?;
            if !test {
                return Ok(Step::normal(RuntimeValue::Void));
            }
        }
        let key = self.site_key(range.start.offset, context);
        if self.working.once_finished.contains(&key) {
            return Ok(Step::normal(RuntimeValue::Void));
        }
        let (flow, _) = self.run(body, context)?;
        self.working.once_finished.push(key);
        Ok(Step {
            flow,
            value: RuntimeValue::Void,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn run_for_range(
        &mut self,
        variable: &str,
        from: &Expression,
        to: &Expression,
        step_expression: Option<&Expression>,
        body: &[Statement],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let start_value = self.eval(from, context)?;
        let Some(start) = start_value.number() else {
            return Ok(Step {
                flow: Flow::Normal,
                value: RuntimeValue::Void,
            });
        };
        // Evaluated here for the direction, then before every pass (see `count`).
        let Some(first_stop) = self.eval(to, context)?.number() else {
            return Ok(Step {
                flow: Flow::Normal,
                value: RuntimeValue::Void,
            });
        };
        let mut stride = 1.0;
        let mut integral = start_value.is_int();
        if let Some(step_expression) = step_expression {
            let step_value = self.eval(step_expression, context)?;
            let Some(size) = step_value.number() else {
                return Err(Diagnostic::error(
                    "PINE4014",
                    DiagnosticCategory::Runtime,
                    "for loop step must be a non-zero number.",
                    range,
                ));
            };
            if size == 0.0 || !size.is_finite() {
                return Err(Diagnostic::error(
                    "PINE4014",
                    DiagnosticCategory::Runtime,
                    "for loop step must be a non-zero number.",
                    range,
                ));
            }
            stride = size.abs();
            if !step_value.is_int() {
                integral = false;
            }
        }
        let counting = Counting {
            at: range.start.offset,
            variable,
            start,
            to,
            first_stop,
            stride,
            integral,
        };
        let result = self.count(&counting, body, context);
        Ok(Step {
            flow: Flow::Normal,
            value: result?,
        })
    }

    /// The iterations of a `for` loop. As for every loop, its value is that of the last pass which
    /// ran to the end of the body: one cut short by `break` or `continue` gives none.
    ///
    /// The end is read before each pass, so a body that changes it lengthens or shortens the loop.
    /// The direction stays the one the first value set, and an `na` end stops the loop (measured on
    /// TradingView, 2026-12-03; start and step are read once).
    fn count(
        &mut self,
        counting: &Counting<'_>,
        body: &[Statement],
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let Counting {
            at,
            variable,
            start,
            to,
            first_stop,
            stride,
            integral,
        } = *counting;
        let direction = if first_stop >= start { 1.0 } else { -1.0 };
        let mut last = RuntimeValue::Void;
        let mut i = start;
        // A number written in the source cannot change, and is not worth evaluating again.
        let written = matches!(to, Expression::Literal(..));
        while let Some(stop) = if written {
            Some(first_stop)
        } else {
            self.eval(to, context)?.number()
        } {
            let within = if direction > 0.0 {
                i <= stop
            } else {
                i >= stop
            };
            if !within {
                break;
            }
            self.budget()?;
            self.set_variable(
                variable,
                if integral {
                    RuntimeValue::integral(i)
                } else {
                    RuntimeValue::Float(i)
                },
            );
            let (flow, value) = self.run(body, context)?;
            if flow == Flow::Normal {
                last = value;
                if self.ends_with_this_pass(at, context) {
                    break;
                }
            }
            if flow == Flow::Break {
                break;
            }
            i += direction * stride;
        }
        Ok(last)
    }

    #[allow(clippy::too_many_arguments)]
    /// What `for … in` walks. TradingView ignores a `[n]` written there and walks the
    /// collection as it is now: `for v in a[1]` is `for v in a`. That is so for a call's result
    /// and a built-in such as `line.all`,
    /// for any variable outside a function, and inside one for a name its body declares. A
    /// function's parameter and a global read inside a function keep their `[n]`, and so does a
    /// past collection that reaches the loop any other way (`past = a[1]`, `c ? a[1] : b`).
    /// Measured 2026-12-24 on BINANCE:BTCUSDT 1h; `docs/agent-guides/pine.md`.
    fn looped_collection<'a>(
        &mut self,
        collection: &'a Expression,
        context: &mut RuntimeContext,
    ) -> Result<&'a Expression, Diagnostic> {
        let Expression::History {
            base,
            offset,
            range,
        } = collection
        else {
            return Ok(collection);
        };
        if let Expression::Identifier(name, _) = base.as_ref()
            && context
                .declared_locals
                .as_ref()
                .is_some_and(|locals| !locals.contains(name) && !registry::is_value(name))
        {
            return Ok(collection);
        }
        self.history_offset(offset, *range, context)?;
        Ok(base)
    }

    fn run_for_in(
        &mut self,
        index_name: Option<&str>,
        value_name: &str,
        collection: &Expression,
        body: &[Statement],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let collection = self.looped_collection(collection, context)?;
        let target = self.eval(collection, context)?;
        if target == RuntimeValue::Na {
            return Ok(Step {
                flow: Flow::Normal,
                value: RuntimeValue::Void,
            });
        }
        let value = match target {
            RuntimeValue::Ref(RefKind::Array, id) => {
                // TradingView walks the live array: the length is read again before every
                // step, so an element removed ahead of the cursor shifts the rest down (and is
                // skipped), an element pushed meanwhile is visited, and `clear()` ends the loop.
                // Measured 2026-12-02 on BINANCE:BTCUSDT 1W; `docs/agent-guides/pine.md`.
                let mut cursor = 0usize;
                self.iterate(
                    range.start.offset,
                    index_name,
                    value_name,
                    body,
                    context,
                    |session, stopped| {
                        if stopped {
                            return Ok(None);
                        }
                        let item = session
                            .working
                            .arrays
                            .items(id)
                            .and_then(|items| items.get(cursor))
                            .cloned();
                        let index = cursor as i64;
                        cursor += 1;
                        Ok(item.map(|item| (RuntimeValue::Int(index), item)))
                    },
                )
            }
            RuntimeValue::Ref(RefKind::Matrix, id) => {
                // Like an array, the live matrix is walked: the row count is read again before
                // every step and each row as its step starts, into an array of its own.
                let mut cursor = 0usize;
                self.iterate(
                    range.start.offset,
                    index_name,
                    value_name,
                    body,
                    context,
                    |session, stopped| {
                        if stopped {
                            return Ok(None);
                        }
                        let row = session
                            .working
                            .matrices
                            .get(&id)
                            .filter(|matrix| cursor < matrix.rows())
                            .map(|matrix| matrix.row(cursor));
                        let index = cursor as i64;
                        cursor += 1;
                        Ok(row.map(|row| {
                            let row = array::new_array(&mut session.working, row);
                            (RuntimeValue::Int(index), row)
                        }))
                    },
                )
            }
            RuntimeValue::Ref(RefKind::Map, id) => {
                let Some(index_name) = index_name else {
                    return Err(Diagnostic::error(
                        "PINE4011",
                        DiagnosticCategory::Runtime,
                        "Iterating a map requires `for [key, value] in map`.",
                        range,
                    ));
                };
                let revision = self
                    .working
                    .maps
                    .get(&id)
                    .ok_or_else(|| {
                        Diagnostic::error(
                            "PINE4011",
                            DiagnosticCategory::Runtime,
                            "for...in cannot iterate a missing map.",
                            range,
                        )
                    })?
                    .key_revision();
                let mut offset = 0;
                self.iterate(
                    range.start.offset,
                    Some(index_name),
                    value_name,
                    body,
                    context,
                    |session, stopped| {
                        let map = session
                            .working
                            .maps
                            .get(&id)
                            .filter(|map| map.key_revision() == revision)
                            .ok_or_else(|| {
                                Diagnostic::error(
                                    "PINE4039",
                                    DiagnosticCategory::Runtime,
                                    "Cannot add or remove map entries while iterating it.",
                                    range,
                                )
                            })?;
                        if stopped {
                            return Ok(None);
                        }
                        let pair = map.pair_at(offset);
                        offset += 1;
                        Ok(pair)
                    },
                )
            }
            _ => {
                return Err(Diagnostic::error(
                    "PINE4011",
                    DiagnosticCategory::Runtime,
                    "for...in requires an array, a map or a matrix.",
                    range,
                ));
            }
        }?;
        Ok(Step::normal(value))
    }

    /// After a `break`, the pair source still validates the final iteration but returns no item.
    fn iterate(
        &mut self,
        loop_at: usize,
        first_name: Option<&str>,
        value_name: &str,
        body: &[Statement],
        context: &mut RuntimeContext,
        mut next_pair: impl FnMut(
            &mut Self,
            bool,
        ) -> Result<Option<(RuntimeValue, RuntimeValue)>, Diagnostic>,
    ) -> Result<RuntimeValue, Diagnostic> {
        let mut last = RuntimeValue::Void;
        let mut stopped = false;
        while let Some((first, item)) = next_pair(self, stopped)? {
            self.budget()?;
            if let Some(first_name) = first_name {
                self.set_variable(first_name, first);
            }
            self.set_variable(value_name, item);
            let (flow, value) = self.run(body, context)?;
            stopped = flow == Flow::Break;
            if flow == Flow::Normal {
                last = value;
                stopped = self.ends_with_this_pass(loop_at, context);
            }
        }
        Ok(last)
    }

    fn run_while(
        &mut self,
        condition: &Expression,
        body: &[Statement],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let mut last = RuntimeValue::Void;
        loop {
            self.budget()?;
            let value = self.eval(condition, context)?;
            let test =
                self.require_bool(value, "while condition must be bool.", condition.range())?;
            if !test {
                break;
            }
            let (flow, value) = self.run(body, context)?;
            if flow == Flow::Normal {
                last = value;
                if self.ends_with_this_pass(range.start.offset, context) {
                    break;
                }
            }
            if flow == Flow::Break {
                break;
            }
        }
        Ok(Step {
            flow: Flow::Normal,
            value: last,
        })
    }

    fn run_switch(
        &mut self,
        subject: Option<&Expression>,
        arms: &[SwitchArm],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Step, Diagnostic> {
        let target = match subject {
            Some(subject) => Some(self.eval(subject, context)?),
            None => None,
        };
        let Some(chosen) = self.choose_arm(arms, target.as_ref(), range, context)? else {
            return Ok(Step {
                flow: Flow::Normal,
                value: RuntimeValue::Na,
            });
        };
        let (flow, value) = self.run(&arms[chosen].body, context)?;
        Ok(Step { flow, value })
    }

    fn choose_arm(
        &mut self,
        arms: &[SwitchArm],
        target: Option<&RuntimeValue>,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<usize>, Diagnostic> {
        let mut fallback = None;
        for (index, arm) in arms.iter().enumerate() {
            let Some(condition) = &arm.condition else {
                fallback = fallback.or(Some(index));
                continue;
            };
            let value = self.eval(condition, context)?;
            let matches = if let Some(target) = target {
                operators::apply(BinaryOperator::Equal, target, &value) == RuntimeValue::Bool(true)
            } else {
                self.require_bool(value, "switch arm condition must be bool.", range)?
            };
            if matches {
                return Ok(Some(index));
            }
        }
        Ok(fallback)
    }

    fn require_bool(
        &self,
        value: RuntimeValue,
        message: &str,
        range: SourceRange,
    ) -> Result<bool, Diagnostic> {
        Self::truth(value).ok_or_else(|| {
            Diagnostic::error("PINE4001", DiagnosticCategory::Runtime, message, range)
        })
    }

    pub fn truth(value: RuntimeValue) -> Option<bool> {
        match value {
            RuntimeValue::Bool(b) => Some(b),
            RuntimeValue::Na => Some(false),
            _ => None,
        }
    }
}
