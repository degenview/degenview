//! Evaluating expressions: literals, identifiers and the builtin variables they name, market
//! and symbol values, operators and `[]` history.

use super::{INTERNAL_PREFIX, LOCAL_PREFIX, Session, VARIABLE_NAMESPACES};
use crate::check::builtin_overloads;
use crate::compiler::registry;
use crate::runtime::collection_history::{self, is_collection};
use crate::runtime::fast_hash::FastMap;
use crate::runtime::operators;
use crate::runtime::types::{Flow, RuntimeContext};
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::ast::{
    BinaryOperator, Blank, Expression, Literal, Statement, UnaryOperator, history_bars,
};
use crate::syntax::rename;
use crate::{Diagnostic, DiagnosticCategory, SourceRange};
use crate::{builtins::array, builtins::market_values, strategy::builtins};

/// `(minmove, pricescale)` with `minmove / pricescale = mintick`: the scale is the smallest power of
/// ten that makes the tick a whole number of units. None while the tick is not a positive number,
/// or is finer than twelve decimals.
pub(super) fn price_scale(mintick: f64) -> Option<(i64, i64)> {
    if !(mintick.is_finite() && mintick > 0.0) {
        return None;
    }
    let mut scale = 1_i64;
    for _ in 0..=12 {
        let units = mintick * scale as f64;
        if units >= 0.5 && (units - units.round()).abs() <= 1e-9 * units {
            return Some((units.round() as i64, scale));
        }
        scale *= 10;
    }
    None
}

impl Session {
    pub(crate) fn eval(
        &mut self,
        expression: &Expression,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.budget()?;
        match expression {
            Expression::Literal(value, _) => Ok(match value {
                Literal::Int(n) => RuntimeValue::Int(*n),
                Literal::Float(n) => RuntimeValue::Float(*n),
                Literal::Bool(b) => RuntimeValue::Bool(*b),
                Literal::String(s) => RuntimeValue::String(s.clone()),
                Literal::Color(c) => RuntimeValue::Color(*c),
                Literal::Na => RuntimeValue::Na,
            }),
            Expression::Identifier(name, range) => self.resolve_identifier(name, *range, context),
            Expression::Unary { op, operand, range } => {
                self.eval_unary(*op, operand, *range, context)
            }
            Expression::Binary {
                lhs,
                op,
                rhs,
                range,
            } => self.eval_binary(lhs, *op, rhs, *range, context),
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                range,
            } => {
                let test = Self::truth(self.eval(condition, context)?).ok_or_else(|| {
                    Diagnostic::error(
                        "PINE4005",
                        DiagnosticCategory::Runtime,
                        "Ternary condition must be bool.",
                        *range,
                    )
                })?;
                self.eval(if test { when_true } else { when_false }, context)
            }
            Expression::History {
                base,
                offset,
                range,
            } => self.eval_history(base, offset, *range, context),
            Expression::Tuple(expressions, _) => {
                let mut values = Vec::with_capacity(expressions.len());
                for e in expressions {
                    values.push(self.eval(e, context)?);
                }
                Ok(RuntimeValue::Tuple(values))
            }
            Expression::MethodCall {
                receiver,
                name,
                arguments,
                site,
                range,
                target,
            } => {
                #[cfg(any(test, feature = "corpus"))]
                let target = if self.ignore_routes { &None } else { target };
                if let Some(id) = target {
                    return self.method_call_target(
                        *id, receiver, name, arguments, *site, *range, context,
                    );
                }
                self.method_call_on_value(receiver, name, arguments, *site, *range, context)
            }
            Expression::Member { base, name, range } => {
                let value = self.eval(base, context)?;
                self.read_field(name, value, *range)
            }
            Expression::Statement(statement, range) => {
                let (flow, value) = self.run(std::slice::from_ref(statement.as_ref()), context)?;
                if flow != Flow::Normal {
                    return Err(self.leave_value(flow, *range));
                }
                let blocks = std::slice::from_ref(statement.as_ref());
                Ok(self.finish_empty(value, statement.blank(), blocks))
            }
            Expression::Call {
                name,
                arguments,
                type_arguments,
                site,
                range,
                route,
                target,
            } => {
                if let Some([key, value]) = type_arguments.as_deref() {
                    return Ok(crate::builtins::map::construct(
                        &mut self.working,
                        [key.kind, value.kind],
                    ));
                }
                #[cfg(any(test, feature = "corpus"))]
                let target = if self.ignore_routes { &None } else { target };
                if let Some(id) = target {
                    return self.call_target(*id, name, arguments, *site, *range, context);
                }
                if route.is_none()
                    && builtin_overloads::split(name).1
                    && let Some(overload) = self.overload_at(*site, context)
                {
                    return self.call_overload(&overload, name, arguments, *site, *range, context);
                }
                self.call(name, arguments, *route, *site, *range, context)
            }
        }
    }

    pub(crate) fn resolve_identifier(
        &mut self,
        name: &str,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let sees = Self::sees(name, context);
        if sees && let Some(value) = self.working.variables.get(name) {
            return Ok(value.clone());
        }
        // A variable, or a field of one, is found by the name the interpreter holds it under.
        if sees
            && name.contains('.')
            && let Some(value) = self.field_path(name, range)?
        {
            return Ok(value);
        }
        // What is not one is a builtin, looked up by the name the script wrote: a variable that
        // hides a namespace (`color = 2` in a function) is held as `color#…`, and `color.red` still
        // means the constant when the variable has no such field.
        let written = rename::display_text(name);
        let written = written.as_ref();
        // The names below are all dotted; a plain `close` skips straight to the market values.
        if name.contains('.') {
            if let Some(value) = self.cumulative_variable(written, context) {
                return Ok(value);
            }
            if let Some(value) = self.all_drawings(written) {
                return Ok(value);
            }
        }
        if sees && let Some(value) = self.security_globals.as_ref().and_then(|g| g.get(name)) {
            return Ok(value.clone());
        }
        if let Some(value) = self.market(written, context) {
            return Ok(value);
        }
        if let Some(flag) = context.flags.value(written) {
            return Ok(RuntimeValue::Bool(flag));
        }
        if let Some(color) = crate::builtins::color(written) {
            return Ok(RuntimeValue::Color(color));
        }
        if let Some(constant) = crate::builtins::constant(written) {
            return Ok(constant);
        }
        // A library constant or enum member (via an import alias).
        if let Some(value) = self.library_identifier(written, range, context)? {
            return Ok(value);
        }
        // A dotted name that matches nothing is a named constant (`size.small`) and stands for itself.
        if written.contains('.') && crate::compiler::is_named_constant(written) {
            return Ok(RuntimeValue::String(written.to_owned()));
        }
        if let Some((enum_name, member)) = written.split_once('.')
            && let Some(members) = self.enums.get(enum_name)
        {
            if !members.iter().any(|m| m.name == member) {
                return Err(Diagnostic::error(
                    "PINE4025",
                    DiagnosticCategory::Runtime,
                    format!("Enum '{enum_name}' has no member '{member}'."),
                    range,
                ));
            }
            return Ok(RuntimeValue::String(written.to_owned()));
        }
        // A dotted name no table knows is a named constant (`label.style_label_up`) unless its
        // namespace holds variables: there an unknown member is a feature this engine lacks, and
        // handing the script a string would hide that.
        if let Some((namespace, _)) = written.split_once('.')
            && !VARIABLE_NAMESPACES.contains(&namespace)
        {
            return Ok(RuntimeValue::String(written.to_owned()));
        }
        Err(Diagnostic::error(
            "PINE4008",
            DiagnosticCategory::Runtime,
            format!("Undefined variable '{written}'."),
            range,
        ))
    }

    /// `line.all`, `label.all`, `box.all`, `table.all`, `linefill.all`, `polyline.all`: an array of the
    /// handles of every drawing of that kind the script has alive, oldest first.
    fn all_drawings(&mut self, name: &str) -> Option<RuntimeValue> {
        fn handles<T>(kind: RefKind, objects: &FastMap<usize, T>) -> Vec<RuntimeValue> {
            let mut ids: Vec<usize> = objects.keys().copied().collect();
            ids.sort_unstable();
            ids.into_iter()
                .map(|id| RuntimeValue::Ref(kind, id))
                .collect()
        }
        let items = match name {
            "line.all" => handles(RefKind::Line, &self.working.lines),
            "label.all" => handles(RefKind::Label, &self.working.labels),
            "box.all" => handles(RefKind::Box, &self.working.boxes),
            "table.all" => handles(RefKind::Table, &self.working.tables),
            "linefill.all" => handles(RefKind::Linefill, &self.working.linefills),
            "polyline.all" => handles(RefKind::Polyline, &self.working.polylines),
            _ => return None,
        };
        Some(array::new_array(&mut self.working, items))
    }

    /// The drawing list `name` as it was `back` bars ago; None when `name` is no drawing list or
    /// has no history that far back. Like `line.all`, every read is a new array, so a write to it
    /// leaves what that bar ended with. It is kept no longer than any collection: further back the
    /// read is refused like one of those, however much a sweep has freed by then.
    fn past_drawing_list(&mut self, name: &str, back: usize) -> Option<RuntimeValue> {
        if !registry::DRAWING_COLLECTIONS.contains(&name) || back > collection_history::LONGEST {
            return None;
        }
        let history = self.working.histories.get(name)?;
        let RuntimeValue::Ref(RefKind::Array, id) = history[history.len().checked_sub(back)?]
        else {
            return None;
        };
        let items = self.working.arrays.items(id)?.to_vec();
        Some(array::new_array(&mut self.working, items))
    }

    /// `object.field.field`: the parser folds a dotted chain on a plain name into one identifier, so
    /// a chain whose head is a variable is read here, field by field. None when the head is no variable.
    fn field_path(
        &self,
        name: &str,
        range: SourceRange,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        let Some((head, rest)) = name.split_once('.') else {
            return Ok(None);
        };
        // A variable that is not an object (`font = ...` shadowing the `font.*` constants) leaves the
        // name to the namespace lookup.
        let Some(mut value) = self
            .working
            .variables
            .get(head)
            .filter(|value| {
                matches!(
                    value,
                    RuntimeValue::Ref(RefKind::Object, _) | RuntimeValue::Na
                )
            })
            .cloned()
        else {
            return Ok(None);
        };
        for field in rest.split('.') {
            value = self.read_field(field, value, range)?;
        }
        Ok(Some(value))
    }

    /// What a structure or a function gives: `value`, or where that is nothing, what `blank` says.
    /// For a last line the checker could not type, the names that end `blocks` say: a bool among
    /// them, as it is now, makes it a bool.
    pub(crate) fn finish_empty(
        &self,
        value: RuntimeValue,
        blank: Blank,
        blocks: &[Statement],
    ) -> RuntimeValue {
        if matches!(blank, Blank::Dynamic { .. })
            && matches!(value, RuntimeValue::Void | RuntimeValue::Na)
            && self.names_hold_bool(blocks)
        {
            return RuntimeValue::Bool(false);
        }
        value.or_blank(blank)
    }

    /// Whether a name that ends `statements`, or a block of a structure that does, holds a bool.
    fn names_hold_bool(&self, statements: &[Statement]) -> bool {
        let named = |name: &String| {
            matches!(
                self.working.variables.get(name),
                Some(RuntimeValue::Bool(_))
            )
        };
        match statements.last() {
            Some(Statement::Expression(Expression::Identifier(name, _)))
            | Some(Statement::Declaration { name, .. })
            | Some(Statement::Assignment { name, .. }) => named(name),
            Some(Statement::Conditional {
                when_true,
                when_false,
                ..
            }) => self.names_hold_bool(when_true) || self.names_hold_bool(when_false),
            Some(Statement::Switch { arms, .. }) => {
                arms.iter().any(|arm| self.names_hold_bool(&arm.body))
            }
            Some(
                Statement::ForRange { body, .. }
                | Statement::ForIn { body, .. }
                | Statement::WhileLoop { body, .. },
            ) => self.names_hold_bool(body),
            _ => false,
        }
    }

    pub(crate) fn market(&self, name: &str, context: &RuntimeContext) -> Option<RuntimeValue> {
        let bar = &context.bar;
        match name {
            "open" => Some(RuntimeValue::Float(bar.open)),
            "high" => Some(RuntimeValue::Float(bar.high)),
            "low" => Some(RuntimeValue::Float(bar.low)),
            "close" => Some(RuntimeValue::Float(bar.close)),
            "volume" => Some(RuntimeValue::Float(bar.volume)),
            "hl2" => Some(RuntimeValue::Float((bar.high + bar.low) / 2.0)),
            "hlc3" => Some(RuntimeValue::Float((bar.high + bar.low + bar.close) / 3.0)),
            "ohlc4" => Some(RuntimeValue::Float(
                (bar.open + bar.high + bar.low + bar.close) / 4.0,
            )),
            "hlcc4" => Some(RuntimeValue::Float(
                (bar.high + bar.low + 2.0 * bar.close) / 4.0,
            )),
            "time" => Some(RuntimeValue::Int(context.time)),
            "time_close" => Some(RuntimeValue::Int(self.bar_end(bar))),
            "bar_index" => Some(RuntimeValue::Int(self.working.bar_index)),
            "last_bar_index" => Some(RuntimeValue::Int(self.last_bar_index)),
            "last_bar_time" => self
                .last_bar_time
                .map(|open| RuntimeValue::Int(self.chart_opens(open)))
                .or(Some(RuntimeValue::Na)),
            "year" | "month" | "dayofmonth" | "hour" | "minute" | "second" | "dayofweek"
            | "weekofyear" => Some(crate::time::part(name, context.time, 0)),
            _ => {
                if let Some(value) = builtins::strategy_value(name, &self.working.broker, bar.close)
                {
                    return Some(value);
                }
                if let Some(value) = market_values::read(
                    name,
                    &market_values::MarketContext {
                        state: &self.working,
                        bar: &context.bar,
                        symbol: &self.symbol,
                        bar_seconds: self.bar_seconds,
                        visible_range: self
                            .visible_range
                            .map(|(left, right)| (self.chart_opens(left), self.chart_opens(right))),
                        first_bar_time: self.first_bar_time.map(|open| self.chart_opens(open)),
                        last_bar_time: self.last_bar_time.map(|open| self.chart_opens(open)),
                        theme: self.theme,
                        chart_bar_seconds: self.chart_bar_seconds.unwrap_or(self.bar_seconds),
                        alert_mode: self.alert_mode,
                    },
                ) {
                    return Some(value);
                }
                self.symbol_value(name)
            }
        }
    }

    fn symbol_value(&self, name: &str) -> Option<RuntimeValue> {
        match name {
            "syminfo.mintick" => Some(RuntimeValue::Float(self.mintick)),
            "syminfo.mincontract" => Some(
                self.symbol
                    .min_contract
                    .map_or(RuntimeValue::Na, RuntimeValue::Float),
            ),
            // The currency the results are in: the strategy's own, else the symbol's.
            "strategy.account_currency" => Some(RuntimeValue::String(
                self.working
                    .broker
                    .settings
                    .account_currency(&self.symbol.currency)
                    .to_owned(),
            )),
            "syminfo.minmove" | "syminfo.pricescale" => Some(
                price_scale(self.mintick)
                    .map(|(minmove, pricescale)| {
                        RuntimeValue::Int(if name == "syminfo.minmove" {
                            minmove
                        } else {
                            pricescale
                        })
                    })
                    .unwrap_or(RuntimeValue::Na),
            ),
            "syminfo.ticker" => Some(RuntimeValue::String(self.symbol.ticker.clone())),
            "syminfo.tickerid" => Some(RuntimeValue::String(self.symbol.ticker_id.clone())),
            "syminfo.currency" => Some(RuntimeValue::String(self.symbol.currency.clone())),
            "syminfo.root" => Some(RuntimeValue::String(self.symbol.ticker.clone())),
            "syminfo.pointvalue" => Some(RuntimeValue::Float(self.symbol.point_value)),
            "syminfo.type" => Some(RuntimeValue::String(self.symbol.kind.clone())),
            "syminfo.basecurrency" => self
                .symbol
                .base_currency
                .clone()
                .map(RuntimeValue::String)
                .or(Some(RuntimeValue::Na)),
            _ => None,
        }
    }

    fn eval_unary(
        &mut self,
        op: UnaryOperator,
        operand: &Expression,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let value = self.eval(operand, context)?;
        match op {
            UnaryOperator::Negate => Ok(operators::negate(&value)),
            UnaryOperator::Plus => Ok(value),
            UnaryOperator::Not => {
                let b = Self::truth(value).ok_or_else(|| {
                    Diagnostic::error(
                        "PINE4002",
                        DiagnosticCategory::Runtime,
                        "not requires bool.",
                        range,
                    )
                })?;
                Ok(RuntimeValue::Bool(!b))
            }
        }
    }

    fn eval_binary(
        &mut self,
        left: &Expression,
        op: BinaryOperator,
        right: &Expression,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let lhs = self.eval(left, context)?;
        match op {
            BinaryOperator::And => self.eval_logical(true, lhs, right, range, context),
            BinaryOperator::Or => self.eval_logical(false, lhs, right, range, context),
            _ => Ok(operators::apply(op, &lhs, &self.eval(right, context)?)),
        }
    }

    fn eval_logical(
        &mut self,
        is_and: bool,
        lhs: RuntimeValue,
        right: &Expression,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let word = if is_and { "and" } else { "or" };
        let code = if is_and { "PINE4003" } else { "PINE4004" };
        let error = |r: SourceRange| {
            Diagnostic::error(
                code,
                DiagnosticCategory::Runtime,
                format!("{word} requires bool operands."),
                r,
            )
        };
        let left = Self::truth(lhs).ok_or_else(|| error(range))?;
        if left != is_and {
            return Ok(RuntimeValue::Bool(left));
        }
        let rhs = Self::truth(self.eval(right, context)?).ok_or_else(|| error(range))?;
        Ok(RuntimeValue::Bool(rhs))
    }

    /// How many bars back `offset` says, or none where it is `na` (or not a finite number) and
    /// so reaches no bar. A negative one is an error.
    pub(super) fn history_offset(
        &mut self,
        offset: &Expression,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<i64>, Diagnostic> {
        let Some(n) = self
            .eval(offset, context)?
            .number()
            .filter(|n| n.is_finite())
        else {
            return Ok(None);
        };
        let bars = history_bars(n);
        if bars < 0 {
            return Err(Diagnostic::error(
                "PINE4006",
                DiagnosticCategory::Runtime,
                "History offset cannot be negative.",
                range,
            ));
        }
        Ok(Some(bars))
    }

    fn eval_history(
        &mut self,
        base: &Expression,
        offset: &Expression,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let Some(i) = self.history_offset(offset, range, context)? else {
            return Ok(RuntimeValue::Na);
        };
        if i == 0 {
            return self.eval(base, context);
        }
        // The variable whose own series `base` reads. A builtin's is the chart's, whoever reads it,
        // unless the script declares the name for itself. Anything else, a library's constant
        // included, keeps a series of the values this call site has seen.
        let series = match base {
            Expression::Identifier(name, _)
                if Self::sees(name, context)
                    || (crate::compiler::symbol_catalog::is_variable(name)
                        && !self.working.variables.contains_key(name)) =>
            {
                Some(name)
            }
            _ => None,
        };
        let key = match series {
            // A local of the running function that the body reads a history of keeps one series per
            // call site, because the local itself is gone between calls.
            Some(name)
                if context
                    .history_locals
                    .as_ref()
                    .is_some_and(|locals| locals.contains(name)) =>
            {
                format!("{LOCAL_PREFIX}{}:{name}", context.site_prefix)
            }
            Some(name) => name.clone(),
            None => {
                let key = format!(
                    "{INTERNAL_PREFIX}expr:{}",
                    self.site_key(range.start.offset, context)
                );
                let value = self.eval(base, context)?;
                self.reclaim.name_expression(&key, range.start.offset);
                self.working.expression_values.insert(key.clone(), value);
                key
            }
        };
        let i = i as usize;
        if let Some(list) = self.past_drawing_list(&key, i) {
            return Ok(list);
        }
        let past = match self.working.histories.get(&key) {
            Some(history) if i <= history.len() => history[history.len() - i].clone(),
            _ => RuntimeValue::Na,
        };
        if let Some(past) = self.past_collection(&key, i, &past) {
            return if self.working.historical.is_inspecting()
                && !self.reclaim.is_read_back(&key)
                && self.working.variables.get(&key) == Some(&past)
            {
                Err(Diagnostic::error(
                    "PINE4006",
                    DiagnosticCategory::Runtime,
                    format!(
                        "The script reads no earlier value of {}, so what it held then was not kept.",
                        rename::display_text(&key)
                    ),
                    range,
                ))
            } else {
                self.working.read_snapshot(&past, i).map_err(|message| {
                    Diagnostic::error("PINE4006", DiagnosticCategory::Runtime, message, range)
                })
            };
        }
        if past != RuntimeValue::Na {
            return Ok(past);
        }
        // Where a bool has no history it reads `false`: v6 has no `na` bool. What it holds now
        // says whether it is one.
        let now = match series {
            // Looked at, never worked out: a name not declared yet, or a field of an `na`
            // object, would fail where a history does not.
            Some(name) => match self.working.variables.get(name) {
                Some(value) => value.clone(),
                None if registry::is_value(name) => self.eval(base, context)?,
                None => RuntimeValue::Na,
            },
            None => self
                .working
                .expression_values
                .get(&key)
                .cloned()
                .unwrap_or(RuntimeValue::Na),
        };
        Ok(match now {
            RuntimeValue::Bool(_) => RuntimeValue::Bool(false),
            _ => RuntimeValue::Na,
        })
    }

    /// The collection the series `key` held `back` bars ago, `entry` being what is that far from the
    /// end of its history; None for a series of anything else.
    ///
    /// A function called again on one bar, as in a loop, finds what its last call left already added.
    /// That is this bar's, and may be the live collection: the bar before is one entry further.
    fn past_collection(
        &self,
        key: &str,
        back: usize,
        entry: &RuntimeValue,
    ) -> Option<RuntimeValue> {
        if !is_collection(entry) && *entry != RuntimeValue::Na {
            return None;
        }
        let working = &self.working;
        if working.local_history_bar.get(key) != Some(&working.bar_index) {
            return is_collection(entry).then(|| entry.clone());
        }
        let history = working.histories.get(key)?;
        let before = history
            .len()
            .checked_sub(back + 1)
            .map_or(&RuntimeValue::Na, |index| &history[index]);
        (is_collection(entry) || is_collection(before)).then(|| before.clone())
    }
}
