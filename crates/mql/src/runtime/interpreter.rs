//! Stage 3 interpreter: evaluates the lowered resolved tree using slots and direct call targets.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::check::const_eval::ConstValue;
use crate::check::table::FunctionKind;
use crate::check::types::{FunctionId, GlobalId, LocalId, Type, TypeDefId};
use crate::diagnostic::{Code, Diagnostic};
use crate::indicator::CalculateKind;
use crate::lower::{CallTarget, LoweredProgram};
use crate::scope::{Binding, LocalKind};
use crate::span::Span;
use crate::syntax::ast::*;

use super::builtins;
use super::chart::ChartState;
use super::host::{Bar, Host};
use super::indicator::{BufferBinding, IndicatorBuffer, IndicatorResult, IndicatorState};
use super::value::*;

#[derive(Clone, Debug)]
pub enum RuntimeOutput {
    Print(String),
    Alert(String),
    Comment(String),
    ChartRedraw,
    ChartObjectChanged(String),
    ChartObjectDeleted(String),
    Warning(Diagnostic),
}

#[derive(Clone, Debug)]
pub struct CallArg {
    pub value: Value,
    pub lvalue: Option<LValue>,
}

enum Flow {
    Normal,
    Break,
    Continue,
    Return(Value),
}

struct Frame {
    locals: HashMap<LocalId, Rc<RefCell<Value>>>,
    refs: HashMap<LocalId, LValue>,
    this_target: Option<LValue>,
    return_type: Type,
}

enum HostRef<'a> {
    Borrowed(&'a dyn Host),
    Owned(Box<dyn Host>),
}

pub struct Interpreter<'a> {
    pub(crate) lowered: LoweredProgram,
    host: HostRef<'a>,
    pub(crate) limits: crate::Limits,
    pub(crate) steps: u64,
    pub(crate) globals: Vec<Rc<RefCell<Value>>>,
    pub(crate) statics: HashMap<LocalId, Rc<RefCell<Value>>>,
    frames: Vec<Frame>,
    pub(crate) outputs: Vec<RuntimeOutput>,
    pub(crate) last_error: i32,
    pub(crate) rng: u64,
    globals_initialized: bool,
    pub(crate) indicator: IndicatorState,
    pub(crate) chart: ChartState,
}

pub fn runtime_error(code: Code, span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(code, span, message)
}

impl<'a> Interpreter<'a> {
    pub fn new(lowered: LoweredProgram, host: &'a dyn Host, limits: crate::Limits) -> Self {
        Self::with_host(lowered, HostRef::Borrowed(host), limits)
    }

    /// Interpreter that owns its host, for embedding hosts that keep no separate borrow across
    /// calls (the host can be replaced with [`Self::set_host`] between calls).
    pub fn new_owned(lowered: LoweredProgram, host: Box<dyn Host>, limits: crate::Limits) -> Self {
        Self::with_host(lowered, HostRef::Owned(host), limits)
    }

    /// Replaces an owned host (the bars/clock/cancellation of the next call).
    pub fn set_host(&mut self, host: Box<dyn Host>) -> bool {
        match &mut self.host {
            HostRef::Owned(slot) => {
                *slot = host;
                true
            }
            HostRef::Borrowed(_) => false,
        }
    }

    fn with_host(lowered: LoweredProgram, host: HostRef<'a>, limits: crate::Limits) -> Self {
        let count = lowered.program.table.globals.len();
        let indicator_metadata = lowered.indicator.clone();
        let mut globals = Vec::with_capacity(count);
        let mut default_interp = Interpreter {
            lowered,
            host,
            limits,
            steps: 0,
            globals: Vec::new(),
            statics: HashMap::new(),
            frames: Vec::new(),
            outputs: Vec::new(),
            last_error: 0,
            rng: 0x1234_5678_9ABC_DEF0,
            globals_initialized: false,
            indicator: IndicatorState::new(indicator_metadata),
            chart: ChartState::default(),
        };
        for index in 0..count {
            let (ty, dims) = default_interp
                .lowered
                .program
                .table
                .globals
                .get(index)
                .map(|global| (global.type_.clone(), global.dims_exprs.clone()))
                .unwrap_or((Type::Int, Vec::new()));
            let value = default_interp.default_for_decl(&ty, &dims);
            globals.push(Rc::new(RefCell::new(value)));
        }
        default_interp.globals = globals;
        default_interp
    }

    pub(crate) fn host_ref(&self) -> &dyn Host {
        match &self.host {
            HostRef::Borrowed(host) => *host,
            HostRef::Owned(host) => host.as_ref(),
        }
    }

    pub fn outputs(&self) -> &[RuntimeOutput] {
        &self.outputs
    }

    /// Current indicator metadata including `PlotIndexSet*`/`IndicatorSet*` updates.
    pub fn indicator_metadata(&self) -> &crate::indicator::IndicatorMetadata {
        &self.indicator.metadata
    }

    /// `OnInit`/`OnCalculate` bindings seen so far (None for unbound buffer slots).
    pub fn indicator_buffer_kinds(&self) -> Vec<Option<i32>> {
        self.indicator
            .buffers
            .iter()
            .map(|binding| binding.as_ref().map(|binding| binding.kind))
            .collect()
    }

    /// True when the lowered program declares a free function with this name.
    pub fn lowered_free_function_exists(&self, name: &str) -> bool {
        self.lowered.free_functions.contains_key(name)
    }

    /// Current neutral chart objects (for the application adapter).
    pub fn chart_objects(&self) -> &[crate::runtime::chart::ChartObject] {
        &self.chart.objects
    }

    /// Current chart-property/redraw state.
    pub fn chart_state(&self) -> &crate::runtime::chart::ChartState {
        &self.chart
    }

    pub fn take_outputs(&mut self) -> Vec<RuntimeOutput> {
        std::mem::take(&mut self.outputs)
    }

    pub fn last_error(&self) -> i32 {
        self.last_error
    }

    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Run a free function by name with already typed arguments. Globals are initialised first.
    pub fn run(&mut self, name: &str, args: Vec<Value>) -> Result<Value, Diagnostic> {
        self.ensure_globals()?;
        let candidates = self
            .lowered
            .free_functions
            .get(name)
            .cloned()
            .unwrap_or_default();
        let chosen = candidates
            .iter()
            .copied()
            .find(|id| {
                self.lowered
                    .program
                    .table
                    .functions
                    .get(*id as usize)
                    .is_some_and(|func| {
                        args.len() >= func.required_params() && args.len() <= func.params.len()
                    })
            })
            .or_else(|| candidates.first().copied())
            .ok_or_else(|| {
                runtime_error(
                    Code::RuntimeError,
                    Span::dummy(),
                    format!("function '{name}' not found"),
                )
            })?;
        let call_args = args
            .into_iter()
            .map(|value| CallArg {
                value,
                lvalue: None,
            })
            .collect();
        self.invoke_user(chosen, call_args, None, Span::dummy())
    }

    pub fn run_function(&mut self, id: FunctionId, args: Vec<Value>) -> Result<Value, Diagnostic> {
        self.ensure_globals()?;
        let call_args = args
            .into_iter()
            .map(|value| CallArg {
                value,
                lvalue: None,
            })
            .collect();
        self.invoke_user(id, call_args, None, Span::dummy())
    }

    pub(crate) fn tick(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.steps = self.steps.saturating_add(1);
        if self.steps > self.limits.max_instructions {
            return Err(runtime_error(
                Code::RuntimeLimitExceeded,
                span,
                format!(
                    "instruction limit of {} exceeded",
                    self.limits.max_instructions
                ),
            ));
        }
        if self.steps.is_multiple_of(1024) && self.host_ref().is_stopped() {
            return Err(runtime_error(
                Code::RuntimeStopped,
                span,
                "script stopped by the host",
            ));
        }
        Ok(())
    }

    fn ensure_globals(&mut self) -> Result<(), Diagnostic> {
        if self.globals_initialized {
            return Ok(());
        }
        self.globals_initialized = true;
        self.frames.push(Frame {
            locals: HashMap::new(),
            refs: HashMap::new(),
            this_target: None,
            return_type: Type::Void,
        });
        let count = self.lowered.program.table.globals.len();
        let mut result = Ok(());
        for index in 0..count {
            let Some(global) = self.lowered.program.table.globals.get(index).cloned() else {
                continue;
            };
            let default = self.default_for_global(&global);
            if let Some(slot) = self.globals.get(index) {
                *slot.borrow_mut() = default;
            }
            if let Some(init) = global.init {
                let value = match self.eval_initializer(init, &global.type_, &global.dims_exprs) {
                    Ok(value) => value,
                    Err(error) => {
                        result = Err(error);
                        break;
                    }
                };
                if let Some(slot) = self.globals.get(index) {
                    *slot.borrow_mut() = value;
                }
            }
        }
        self.frames.pop();
        result
    }

    fn default_for_global(&self, global: &crate::check::table::GlobalDef) -> Value {
        let mut base = global.type_.clone();
        for _ in 0..global.dims_exprs.len() {
            if let Type::Array(inner) = base {
                base = *inner;
            }
        }
        self.default_for_decl(&base, &global.dims_exprs)
    }

    /// Default value for a declaration with the given resolved base type and dimension list.
    pub(crate) fn default_for_decl(&self, base: &Type, dims_exprs: &[Option<ExprId>]) -> Value {
        if dims_exprs.is_empty() {
            return self.default_for_type(base);
        }
        let sizes: Vec<Option<i64>> = dims_exprs
            .iter()
            .map(|expr| expr.and_then(|id| self.const_int(id)))
            .collect();
        self.make_array(&sizes, base)
    }

    fn make_array(&self, dims: &[Option<i64>], element_ty: &Type) -> Value {
        let dynamic = dims.iter().any(Option::is_none);
        let Some((first, rest)) = dims.split_first() else {
            return self.default_for_type(element_ty);
        };
        let default_element = if rest.is_empty() {
            self.default_for_type(element_ty)
        } else {
            self.make_array(rest, element_ty)
        };
        let Some(size) = first else {
            return Value::array_with_default(Vec::new(), true, default_element);
        };
        if *size <= 0 || *size > 10_000_000 {
            return Value::array_with_default(Vec::new(), dynamic, default_element);
        }
        let mut elements = Vec::new();
        for _ in 0..*size {
            elements.push(self.make_array(rest, element_ty));
        }
        Value::array_with_default(elements, dynamic, default_element)
    }

    pub(crate) fn default_for_type(&self, ty: &Type) -> Value {
        match ty {
            Type::Struct(id) => {
                if self
                    .lowered
                    .program
                    .table
                    .type_defs
                    .get(*id as usize)
                    .is_some_and(|def| def.is_class())
                {
                    Value::Null
                } else {
                    let fields = self
                        .lowered
                        .fields(*id)
                        .iter()
                        .map(|(_, field_ty)| self.default_for_type(field_ty))
                        .collect();
                    Value::Struct(*id, fields)
                }
            }
            Type::Array(element) => {
                Value::array_with_default(Vec::new(), true, self.default_for_type(element))
            }
            other => default_value(other, &HashMap::new(), 0),
        }
    }

    fn const_int(&self, expr: ExprId) -> Option<i64> {
        self.lowered
            .program
            .info
            .const_values
            .get(&expr)
            .and_then(ConstValue::as_int)
            .and_then(|value| i64::try_from(value).ok())
    }

    pub(crate) fn const_value(&self, expr: ExprId) -> Option<Value> {
        let value = self.lowered.program.info.const_values.get(&expr)?;
        Some(self.const_to_value(value))
    }

    pub(crate) fn const_to_value(&self, value: &ConstValue) -> Value {
        match value {
            ConstValue::Int(v) => Value::Int(i64::try_from(*v).unwrap_or(i64::MAX)),
            ConstValue::Float(v) => Value::Float(*v),
            ConstValue::Bool(v) => Value::Bool(*v),
            ConstValue::String(symbol) => {
                Value::String(self.lowered.program.interner.resolve(*symbol).to_owned())
            }
            ConstValue::Char(v) => Value::Int(i64::from(*v)),
            ConstValue::Date(v) => Value::Datetime(*v),
            ConstValue::Color(v) => Value::Color(*v),
            ConstValue::Null => Value::Null,
        }
    }

    // ------------------------------------------------------------------ lvalues

    fn read_local(&self, id: LocalId) -> Result<Value, Diagnostic> {
        let frame = self
            .frames
            .last()
            .ok_or_else(|| runtime_error(Code::RuntimeError, Span::dummy(), "no active frame"))?;
        if let Some(lvalue) = frame.refs.get(&id) {
            return self.read_lvalue(lvalue, Span::dummy());
        }
        let slot = frame.locals.get(&id).ok_or_else(|| {
            runtime_error(
                Code::RuntimeError,
                Span::dummy(),
                format!("local variable {id} is not initialized"),
            )
        })?;
        Ok(slot.borrow().clone())
    }

    fn local_rc(&self, id: LocalId, span: Span) -> Result<Rc<RefCell<Value>>, Diagnostic> {
        let frame = self
            .frames
            .last()
            .ok_or_else(|| runtime_error(Code::RuntimeError, span, "no active frame"))?;
        frame.locals.get(&id).cloned().ok_or_else(|| {
            runtime_error(
                Code::RuntimeError,
                span,
                format!("local variable {id} is not initialized"),
            )
        })
    }

    fn read_global(&self, id: GlobalId, span: Span) -> Result<Value, Diagnostic> {
        self.globals
            .get(id as usize)
            .map(|slot| slot.borrow().clone())
            .ok_or_else(|| runtime_error(Code::RuntimeError, span, format!("unknown global {id}")))
    }

    pub(crate) fn eval_lvalue(&mut self, id: ExprId) -> Result<LValue, Diagnostic> {
        let expr = self.lowered.program.tree.expr(id).cloned().ok_or_else(|| {
            runtime_error(Code::RuntimeError, Span::dummy(), "missing expression")
        })?;
        let span = expr.span;
        self.tick(span)?;
        match expr.kind {
            ExprKind::Ident(_) | ExprKind::Qualified(_) => {
                let binding = self
                    .lowered
                    .program
                    .bindings
                    .uses
                    .get(&span)
                    .cloned()
                    .unwrap_or(Binding::Error);
                match binding {
                    Binding::Local(local) => {
                        let frame = self.frames.last().ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "no active frame")
                        })?;
                        if let Some(lvalue) = frame.refs.get(&local) {
                            return Ok(lvalue.clone());
                        }
                        let slot = self.local_rc_view(local, span)?;
                        Ok(LValue::Slot(slot))
                    }
                    Binding::Global(global) => {
                        let slot = self.globals.get(global as usize).cloned().ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "unknown global")
                        })?;
                        Ok(LValue::Slot(slot))
                    }
                    Binding::Field { owner, name } => self.this_field_lvalue(owner, name, span),
                    _ => Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "expression is not assignable",
                    )),
                }
            }
            ExprKind::Member { target, name } => {
                let target_ty = self
                    .lowered
                    .program
                    .info
                    .expr_types
                    .get(&target)
                    .cloned()
                    .unwrap_or(Type::Error);
                match target_ty {
                    Type::Struct(class_id) => {
                        if let Some(slot) = self.lowered.field_slot(class_id, name) {
                            match self.eval_lvalue(target) {
                                Ok(lvalue) => Ok(match self.read_lvalue(&lvalue, span)? {
                                    Value::Object(object) => LValue::ObjectField(object, slot),
                                    _ => LValue::StructField(Box::new(lvalue), slot),
                                }),
                                Err(_) => match self.eval_expr(target)? {
                                    Value::Object(object) => Ok(LValue::ObjectField(object, slot)),
                                    _ => Err(runtime_error(
                                        Code::RuntimeError,
                                        span,
                                        "struct field target is not assignable",
                                    )),
                                },
                            }
                        } else {
                            Err(runtime_error(Code::RuntimeError, span, "unknown field"))
                        }
                    }
                    Type::BuiltinStruct(builtin) => {
                        let index = builtin_struct_field_index(builtin, self.interner_text(name))
                            .ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "unknown field")
                        })?;
                        let lvalue = self.eval_lvalue(target)?;
                        Ok(LValue::StructField(Box::new(lvalue), index))
                    }
                    _ => Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "member is not assignable",
                    )),
                }
            }
            ExprKind::Index { target, index } => {
                let target_lv = self.eval_lvalue(target)?;
                let index_value = self.eval_expr(index)?;
                let raw = index_value.as_i64().ok_or_else(|| {
                    runtime_error(Code::RuntimeError, span, "array index must be an integer")
                })?;
                let container = self.read_lvalue(&target_lv, span)?;
                let physical = match container {
                    Value::Array(array) => {
                        map_array_index(array.as_series, array.elements.len(), raw)
                    }
                    _ => {
                        return Err(runtime_error(
                            Code::RuntimeError,
                            span,
                            "indexing a non-array",
                        ));
                    }
                };
                let physical = physical.ok_or_else(|| {
                    runtime_error(
                        Code::RuntimeArrayOutOfBounds,
                        span,
                        "array index out of range",
                    )
                })?;
                Ok(LValue::Index(Box::new(target_lv), physical))
            }
            _ => Err(runtime_error(
                Code::RuntimeError,
                span,
                "expression is not assignable",
            )),
        }
    }

    fn local_rc_view(&self, local: LocalId, span: Span) -> Result<Rc<RefCell<Value>>, Diagnostic> {
        self.local_rc(local, span)
    }

    fn interner_text(&self, symbol: crate::intern::Symbol) -> &str {
        self.lowered.program.interner.resolve(symbol)
    }

    fn this_field_lvalue(
        &mut self,
        owner: TypeDefId,
        name: crate::intern::Symbol,
        span: Span,
    ) -> Result<LValue, Diagnostic> {
        let this_target = self
            .frames
            .last()
            .and_then(|frame| frame.this_target.clone())
            .ok_or_else(|| {
                runtime_error(Code::RuntimeError, span, "'this' used outside a method")
            })?;
        let this_value = self.read_lvalue(&this_target, span)?;
        let class_id = match &this_value {
            Value::Object(object) => object.borrow().class_id,
            Value::Struct(id, _) => *id,
            Value::Null => {
                return Err(runtime_error(
                    Code::RuntimeNullObject,
                    span,
                    "method called on NULL object",
                ));
            }
            _ => owner,
        };
        let slot = self
            .lowered
            .field_slot(class_id, name)
            .or_else(|| self.lowered.field_slot(owner, name));
        let slot = slot.ok_or_else(|| runtime_error(Code::RuntimeError, span, "unknown field"))?;
        match this_value {
            Value::Object(object) => Ok(LValue::ObjectField(object, slot)),
            Value::Struct(_, _) => Ok(LValue::StructField(Box::new(this_target), slot)),
            _ => Err(runtime_error(
                Code::RuntimeError,
                span,
                "'this' has no fields",
            )),
        }
    }

    pub(crate) fn read_lvalue(&self, lvalue: &LValue, span: Span) -> Result<Value, Diagnostic> {
        match lvalue {
            LValue::Slot(slot) => Ok(slot.borrow().clone()),
            LValue::ObjectField(object, index) => {
                let instance = object.borrow();
                if !instance.alive {
                    return Err(runtime_error(
                        Code::RuntimeInvalidPointer,
                        span,
                        "object has been deleted",
                    ));
                }
                instance
                    .fields
                    .get(*index)
                    .cloned()
                    .ok_or_else(|| runtime_error(Code::RuntimeError, span, "invalid object field"))
            }
            LValue::StructField(inner, index) => match self.read_lvalue(inner, span)? {
                Value::Struct(_, fields) => fields
                    .get(*index)
                    .cloned()
                    .ok_or_else(|| runtime_error(Code::RuntimeError, span, "invalid struct field")),
                Value::Object(object) => {
                    let instance = object.borrow();
                    if !instance.alive {
                        return Err(runtime_error(
                            Code::RuntimeInvalidPointer,
                            span,
                            "object has been deleted",
                        ));
                    }
                    instance.fields.get(*index).cloned().ok_or_else(|| {
                        runtime_error(Code::RuntimeError, span, "invalid object field")
                    })
                }
                Value::Null => Err(runtime_error(Code::RuntimeNullObject, span, "NULL pointer")),
                _ => Err(runtime_error(Code::RuntimeError, span, "not a struct")),
            },
            LValue::Index(inner, index) => match self.read_lvalue(inner, span)? {
                Value::Array(array) => array.elements.get(*index).cloned().ok_or_else(|| {
                    runtime_error(
                        Code::RuntimeArrayOutOfBounds,
                        span,
                        "array index out of range",
                    )
                }),
                Value::Null => Err(runtime_error(Code::RuntimeNullObject, span, "NULL pointer")),
                _ => Err(runtime_error(Code::RuntimeError, span, "not an array")),
            },
        }
    }

    pub(crate) fn write_lvalue(
        &mut self,
        lvalue: &LValue,
        value: Value,
        span: Span,
    ) -> Result<(), Diagnostic> {
        match lvalue {
            LValue::Slot(slot) => {
                *slot.borrow_mut() = value;
                Ok(())
            }
            LValue::ObjectField(object, index) => {
                let mut instance = object.borrow_mut();
                if !instance.alive {
                    return Err(runtime_error(
                        Code::RuntimeInvalidPointer,
                        span,
                        "object has been deleted",
                    ));
                }
                if let Some(field) = instance.fields.get_mut(*index) {
                    *field = value;
                    Ok(())
                } else {
                    Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "invalid object field",
                    ))
                }
            }
            LValue::StructField(inner, index) => {
                let mut parent = self.read_lvalue(inner, span)?;
                match &mut parent {
                    Value::Struct(_, fields) => {
                        if let Some(field) = fields.get_mut(*index) {
                            *field = value;
                        } else {
                            return Err(runtime_error(
                                Code::RuntimeError,
                                span,
                                "invalid struct field",
                            ));
                        }
                    }
                    Value::Object(object) => {
                        let mut instance = object.borrow_mut();
                        if !instance.alive {
                            return Err(runtime_error(
                                Code::RuntimeInvalidPointer,
                                span,
                                "object has been deleted",
                            ));
                        }
                        if let Some(field) = instance.fields.get_mut(*index) {
                            *field = value;
                        } else {
                            return Err(runtime_error(
                                Code::RuntimeError,
                                span,
                                "invalid object field",
                            ));
                        }
                        return Ok(());
                    }
                    Value::Null => {
                        return Err(runtime_error(Code::RuntimeNullObject, span, "NULL pointer"));
                    }
                    _ => return Err(runtime_error(Code::RuntimeError, span, "not a struct")),
                }
                self.write_lvalue(inner, parent, span)
            }
            LValue::Index(inner, index) => {
                let mut parent = self.read_lvalue(inner, span)?;
                match &mut parent {
                    Value::Array(array) => {
                        if let Some(element) = array.elements.get_mut(*index) {
                            *element = value;
                        } else {
                            return Err(runtime_error(
                                Code::RuntimeArrayOutOfBounds,
                                span,
                                "array index out of range",
                            ));
                        }
                    }
                    Value::Null => {
                        return Err(runtime_error(Code::RuntimeNullObject, span, "NULL pointer"));
                    }
                    _ => return Err(runtime_error(Code::RuntimeError, span, "not an array")),
                }
                self.write_lvalue(inner, parent, span)
            }
        }
    }

    // ------------------------------------------------------------------ expressions

    pub(crate) fn eval_expr(&mut self, id: ExprId) -> Result<Value, Diagnostic> {
        let expr = self.lowered.program.tree.expr(id).cloned().ok_or_else(|| {
            runtime_error(Code::RuntimeError, Span::dummy(), "missing expression")
        })?;
        let span = expr.span;
        self.tick(span)?;
        let result_type = self
            .lowered
            .program
            .info
            .expr_types
            .get(&id)
            .cloned()
            .unwrap_or(Type::Error);
        match expr.kind {
            ExprKind::Error => Err(runtime_error(
                Code::RuntimeError,
                span,
                "invalid expression",
            )),
            ExprKind::Int(value) => Ok(if value > i64::MAX as u64 {
                Value::Uint(value)
            } else {
                Value::Int(value as i64)
            }),
            ExprKind::Float(value) => Ok(Value::Float(value)),
            ExprKind::String(symbol) => Ok(Value::String(
                self.lowered.program.interner.resolve(symbol).to_owned(),
            )),
            ExprKind::Char(value) => Ok(Value::Int(i64::from(value))),
            ExprKind::Date(value) => Ok(Value::Datetime(value)),
            ExprKind::Color(value) => Ok(Value::Color(value)),
            ExprKind::Bool(value) => Ok(Value::Bool(value)),
            ExprKind::Null => Ok(Value::Null),
            ExprKind::This => {
                let target = self
                    .frames
                    .last()
                    .and_then(|frame| frame.this_target.clone())
                    .ok_or_else(|| {
                        runtime_error(Code::RuntimeError, span, "'this' outside a method")
                    })?;
                self.read_lvalue(&target, span)
            }
            ExprKind::Ident(_) | ExprKind::Qualified(_) => {
                let binding = self
                    .lowered
                    .program
                    .bindings
                    .uses
                    .get(&span)
                    .cloned()
                    .unwrap_or(Binding::Error);
                match binding {
                    Binding::Local(local) => self.read_local(local),
                    Binding::Global(global) => self.read_global(global, span),
                    Binding::Field { owner, name } => {
                        let lvalue = self.this_field_lvalue(owner, name, span)?;
                        self.read_lvalue(&lvalue, span)
                    }
                    Binding::EnumMember { type_def, name } => self
                        .lowered
                        .program
                        .table
                        .enum_value(type_def, name)
                        .map(|value| self.const_to_value(&value))
                        .ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "unknown enum member")
                        }),
                    Binding::BuiltinConstant(symbol) | Binding::BuiltinVariable(symbol) => {
                        let name = self.lowered.program.interner.resolve(symbol).to_owned();
                        if name == "_LastError" {
                            return Ok(Value::Int(i64::from(self.last_error)));
                        }
                        if name == "_Symbol" {
                            return Ok(Value::String(self.host_ref().symbol().to_owned()));
                        }
                        if name == "_Digits" {
                            return Ok(Value::Int(i64::from(self.host_ref().digits())));
                        }
                        if name == "_Point" {
                            return Ok(Value::Float(self.host_ref().point()));
                        }
                        if name == "_Period" {
                            return Ok(Value::Int(i64::from(self.host_ref().period())));
                        }
                        if name == "_Bars" {
                            let len = self
                                .host_ref()
                                .bars(self.host_ref().symbol(), self.host_ref().period())
                                .map_or(0, |bars| bars.len() as i64);
                            return Ok(Value::Int(len));
                        }
                        if name == "_RandomSeed" {
                            return Ok(Value::Int(self.rng as i64));
                        }
                        if name == "_StopFlag" {
                            return Ok(Value::Bool(self.host_ref().is_stopped()));
                        }
                        if name == "_UninitReason" {
                            return Ok(Value::Int(self.indicator.uninit_reason));
                        }
                        if name == "_AppliedTo" {
                            let applied = if self.indicator.applied_to != 0 {
                                self.indicator.applied_to
                            } else {
                                i64::from(self.indicator.metadata.applied_price)
                            };
                            return Ok(Value::Int(applied));
                        }
                        if name == "_IsX64" {
                            return Ok(Value::Bool(true));
                        }
                        if let Some((_, value)) =
                            self.lowered.program.table.builtin_values.get(name.as_str())
                        {
                            return Ok(self.const_to_value(value));
                        }
                        Err(runtime_error(
                            Code::RuntimeError,
                            span,
                            format!("unknown built-in value '{name}'"),
                        ))
                    }
                    Binding::Function(fid) => Ok(Value::Function(fid)),
                    _ => Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "unresolved identifier",
                    )),
                }
            }
            ExprKind::Template { .. } => Err(runtime_error(
                Code::RuntimeError,
                span,
                "template used as value",
            )),
            ExprKind::Unary { op, operand } => match op {
                UnaryOp::PreIncrement
                | UnaryOp::PreDecrement
                | UnaryOp::PostIncrement
                | UnaryOp::PostDecrement => {
                    let lvalue = self.eval_lvalue(operand)?;
                    let old = self.read_lvalue(&lvalue, span)?;
                    let operand_type = self
                        .lowered
                        .program
                        .info
                        .expr_types
                        .get(&operand)
                        .cloned()
                        .unwrap_or(Type::Int);
                    let delta = Value::Int(
                        if matches!(op, UnaryOp::PreDecrement | UnaryOp::PostDecrement) {
                            -1
                        } else {
                            1
                        },
                    );
                    let new_value =
                        self.eval_binary(BinaryOp::Add, old.clone(), delta, &operand_type, span)?;
                    self.write_lvalue(&lvalue, new_value.clone(), span)?;
                    if op.is_postfix() {
                        Ok(old)
                    } else {
                        Ok(new_value)
                    }
                }
                _ => {
                    let value = self.eval_expr(operand)?;
                    match op {
                        UnaryOp::Plus => coerce(value, &result_type)
                            .map_err(|message| runtime_error(Code::RuntimeError, span, message)),
                        UnaryOp::Minus => {
                            let result = match value {
                                Value::Float(float) => Value::Float(-float),
                                Value::Int(int) => Value::Int(int.wrapping_neg()),
                                Value::Uint(uint) => {
                                    Value::Int((uint as i128).wrapping_neg() as i64)
                                }
                                other => Value::Int(-other.as_i128().unwrap_or(0) as i64),
                            };
                            coerce(result, &result_type)
                                .map_err(|message| runtime_error(Code::RuntimeError, span, message))
                        }
                        UnaryOp::Not => Ok(Value::Bool(!value.truthy())),
                        UnaryOp::BitNot => {
                            let int = value.as_i128().unwrap_or(0);
                            coerce(Value::Int(!(int as i64)), &result_type)
                                .map_err(|message| runtime_error(Code::RuntimeError, span, message))
                        }
                        _ => Ok(value),
                    }
                }
            },
            ExprKind::Binary { op, lhs, rhs } => {
                if matches!(op, BinaryOp::LogAnd | BinaryOp::LogOr) {
                    let left = self.eval_expr(lhs)?;
                    let left_bool = left.truthy();
                    if matches!(op, BinaryOp::LogAnd) && !left_bool {
                        return Ok(Value::Bool(false));
                    }
                    if matches!(op, BinaryOp::LogOr) && left_bool {
                        return Ok(Value::Bool(true));
                    }
                    let right = self.eval_expr(rhs)?;
                    return Ok(Value::Bool(right.truthy()));
                }
                let left = self.eval_expr(lhs)?;
                let right = self.eval_expr(rhs)?;
                if let Some(chosen) = self.lowered.program.info.resolutions.get(&span).copied() {
                    let left_ty = self
                        .lowered
                        .program
                        .info
                        .expr_types
                        .get(&lhs)
                        .cloned()
                        .unwrap_or(Type::Error);
                    let left_is_class = matches!(&left_ty, Type::Struct(id) if self
                        .lowered
                        .program
                        .table
                        .type_defs
                        .get(*id as usize)
                        .is_some_and(|def| def.is_class()));
                    let (receiver, argument) = if left_is_class {
                        (left, right)
                    } else {
                        let right_ty = self
                            .lowered
                            .program
                            .info
                            .expr_types
                            .get(&rhs)
                            .cloned()
                            .unwrap_or(Type::Error);
                        let right_is_class = matches!(&right_ty, Type::Struct(id) if self
                            .lowered
                            .program
                            .table
                            .type_defs
                            .get(*id as usize)
                            .is_some_and(|def| def.is_class()));
                        if right_is_class {
                            (right, left)
                        } else {
                            (left, right)
                        }
                    };
                    let receiver_lv = LValue::Slot(Rc::new(RefCell::new(receiver)));
                    let args = vec![CallArg {
                        value: argument,
                        lvalue: None,
                    }];
                    return self.invoke_user(chosen, args, Some(receiver_lv), span);
                }
                self.eval_binary(op, left, right, &result_type, span)
            }
            ExprKind::Assign { op, target, value } => {
                let target_type = self
                    .lowered
                    .program
                    .info
                    .expr_types
                    .get(&target)
                    .cloned()
                    .unwrap_or(Type::Error);
                let lvalue = self.eval_lvalue(target)?;
                if matches!(op, AssignOp::Assign) {
                    let new_value = self.eval_initializer(value, &target_type, &[])?;
                    self.write_lvalue(&lvalue, new_value.clone(), span)?;
                    Ok(new_value)
                } else {
                    let old = self.read_lvalue(&lvalue, span)?;
                    let right = self.eval_expr(value)?;
                    let binary = match op {
                        AssignOp::Add => BinaryOp::Add,
                        AssignOp::Sub => BinaryOp::Sub,
                        AssignOp::Mul => BinaryOp::Mul,
                        AssignOp::Div => BinaryOp::Div,
                        AssignOp::Mod => BinaryOp::Mod,
                        AssignOp::And => BinaryOp::BitAnd,
                        AssignOp::Or => BinaryOp::BitOr,
                        AssignOp::Xor => BinaryOp::BitXor,
                        AssignOp::Shl => BinaryOp::Shl,
                        AssignOp::Shr => BinaryOp::Shr,
                        AssignOp::Assign => unreachable_op(),
                    };
                    let new_value = self.eval_binary(binary, old, right, &target_type, span)?;
                    self.write_lvalue(&lvalue, new_value.clone(), span)?;
                    Ok(new_value)
                }
            }
            ExprKind::Ternary {
                condition,
                then_value,
                else_value,
            } => {
                let condition_value = self.eval_expr(condition)?;
                if condition_value.truthy() {
                    let value = self.eval_expr(then_value)?;
                    coerce(value, &result_type)
                        .map_err(|message| runtime_error(Code::RuntimeError, span, message))
                } else {
                    let value = self.eval_expr(else_value)?;
                    coerce(value, &result_type)
                        .map_err(|message| runtime_error(Code::RuntimeError, span, message))
                }
            }
            ExprKind::Call { callee, args } => self.eval_call(id, callee, &args, span),
            ExprKind::Index { .. } => {
                let lvalue = self.eval_lvalue(id)?;
                self.read_lvalue(&lvalue, span)
            }
            ExprKind::Member { target, name } => {
                let target_value = self.eval_expr(target)?;
                let target_type = self
                    .lowered
                    .program
                    .info
                    .expr_types
                    .get(&target)
                    .cloned()
                    .unwrap_or(Type::Error);
                if let Type::BuiltinStruct(builtin) = &target_type {
                    let index = builtin_struct_field_index(*builtin, self.interner_text(name))
                        .ok_or_else(|| runtime_error(Code::RuntimeError, span, "unknown field"))?;
                    return match &target_value {
                        Value::Struct(_, fields) => fields.get(index).cloned().ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "invalid built-in struct field")
                        }),
                        Value::Null => Err(runtime_error(
                            Code::RuntimeNullObject,
                            span,
                            "member access on NULL",
                        )),
                        other => Err(runtime_error(
                            Code::RuntimeError,
                            span,
                            format!("member access on {}", other.type_name()),
                        )),
                    };
                }
                match target_value {
                    Value::Object(object) => {
                        let instance = object.borrow();
                        if !instance.alive {
                            return Err(runtime_error(
                                Code::RuntimeInvalidPointer,
                                span,
                                "object has been deleted",
                            ));
                        }
                        let slot = self
                            .lowered
                            .field_slot(instance.class_id, name)
                            .or_else(|| match &target_type {
                                Type::Struct(id) => self.lowered.field_slot(*id, name),
                                _ => None,
                            })
                            .ok_or_else(|| {
                                runtime_error(Code::RuntimeError, span, "unknown field")
                            })?;
                        instance.fields.get(slot).cloned().ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "invalid object field")
                        })
                    }
                    Value::Struct(id, fields) => {
                        let slot = self.lowered.field_slot(id, name).ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "unknown field")
                        })?;
                        fields.get(slot).cloned().ok_or_else(|| {
                            runtime_error(Code::RuntimeError, span, "invalid struct field")
                        })
                    }
                    Value::Null => Err(runtime_error(
                        Code::RuntimeNullObject,
                        span,
                        "member access on NULL",
                    )),
                    other => {
                        if let Type::BuiltinStruct(builtin) = target_type {
                            let index =
                                builtin_struct_field_index(builtin, self.interner_text(name))
                                    .ok_or_else(|| {
                                        runtime_error(Code::RuntimeError, span, "unknown field")
                                    })?;
                            if let Value::Struct(_, fields) = &other {
                                return fields.get(index).cloned().ok_or_else(|| {
                                    runtime_error(
                                        Code::RuntimeError,
                                        span,
                                        "invalid built-in struct field",
                                    )
                                });
                            }
                        }
                        Err(runtime_error(
                            Code::RuntimeError,
                            span,
                            format!("member access on {}", other.type_name()),
                        ))
                    }
                }
            }
            ExprKind::New {
                type_id,
                args,
                dims,
            } => self.eval_new(id, type_id, &args, &dims, span),
            ExprKind::Cast { value, .. } => {
                let value = self.eval_expr(value)?;
                coerce(value, &result_type)
                    .map_err(|message| runtime_error(Code::RuntimeError, span, message))
            }
            ExprKind::SizeofType(type_id) => {
                if let Some(constant) = self.const_value(id) {
                    return Ok(constant);
                }
                let ty = self
                    .lowered
                    .program
                    .table
                    .type_cache
                    .get(&type_id)
                    .cloned()
                    .unwrap_or(Type::Error);
                let size = crate::check::checker::type_size(
                    &ty,
                    &self.lowered.program.table,
                    &self.lowered.program.info.layouts,
                )
                .unwrap_or(0);
                Ok(Value::Int(size as i64))
            }
            ExprKind::SizeofExpr(value) => {
                if let Some(constant) = self.const_value(id) {
                    return Ok(constant);
                }
                let _ = self.eval_expr(value)?;
                Ok(Value::Int(0))
            }
            ExprKind::InitList(_) => self.eval_initializer(id, &result_type, &[]),
        }
    }

    pub(crate) fn eval_initializer(
        &mut self,
        id: ExprId,
        target: &Type,
        dims_exprs: &[Option<ExprId>],
    ) -> Result<Value, Diagnostic> {
        let Some(expr) = self.lowered.program.tree.expr(id).cloned() else {
            return Err(runtime_error(
                Code::RuntimeError,
                Span::dummy(),
                "missing initializer",
            ));
        };
        if let ExprKind::InitList(items) = expr.kind {
            return self.eval_init_list(&items, target, dims_exprs, expr.span);
        }
        let value = self.eval_expr(id)?;
        coerce(value, target)
            .map_err(|message| runtime_error(Code::RuntimeError, expr.span, message))
    }

    fn eval_init_list(
        &mut self,
        items: &[ExprId],
        target: &Type,
        dims_exprs: &[Option<ExprId>],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match target {
            Type::Array(element) => {
                let mut base = (**element).clone();
                for _ in 0..dims_exprs.len().saturating_sub(1) {
                    if let Type::Array(inner) = base {
                        base = *inner;
                    }
                }
                let sizes: Vec<Option<i64>> = dims_exprs
                    .iter()
                    .map(|expr| expr.and_then(|id| self.const_int(id)))
                    .collect();
                let mut elements =
                    if !sizes.is_empty() && sizes.first().is_some_and(Option::is_some) {
                        match self.make_array(&sizes, &base) {
                            Value::Array(array) => array.elements,
                            _ => Vec::new(),
                        }
                    } else {
                        Vec::new()
                    };
                if dimensions_unknown(dims_exprs) && elements.is_empty() {
                    for item in items {
                        let value = self.eval_initializer(*item, element, &[])?;
                        elements.push(value);
                    }
                } else {
                    for (index, item) in items.iter().enumerate() {
                        if let Some(slot) = elements.get_mut(index) {
                            *slot = self.eval_initializer(*item, element, &[])?;
                        }
                    }
                }
                Ok(Value::array(elements))
            }
            Type::Struct(id) => {
                let field_types: Vec<Type> = self
                    .lowered
                    .fields(*id)
                    .iter()
                    .map(|(_, ty)| ty.clone())
                    .collect();
                let mut fields: Vec<Value> = field_types
                    .iter()
                    .map(|ty| self.default_for_type(ty))
                    .collect();
                for (index, item) in items.iter().enumerate() {
                    if let (Some(slot), Some(field_ty)) =
                        (fields.get_mut(index), field_types.get(index))
                    {
                        *slot = self.eval_initializer(*item, field_ty, &[])?;
                    }
                }
                Ok(Value::Struct(*id, fields))
            }
            Type::Error | Type::Template(_) => {
                let mut elements = Vec::new();
                for item in items {
                    elements.push(self.eval_expr(*item)?);
                }
                Ok(Value::array(elements))
            }
            _ => {
                if let Some(first) = items.first() {
                    let value = self.eval_expr(*first)?;
                    coerce(value, target)
                        .map_err(|message| runtime_error(Code::RuntimeError, span, message))
                } else {
                    Ok(self.default_for_type(target))
                }
            }
        }
    }

    fn eval_binary(
        &mut self,
        op: BinaryOp,
        left: Value,
        right: Value,
        result_type: &Type,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let value = match op {
            BinaryOp::Add
                if matches!(left, Value::String(_)) || matches!(right, Value::String(_)) =>
            {
                let left_text = self.value_to_string(&left)?;
                let right_text = self.value_to_string(&right)?;
                Value::String(format!("{left_text}{right_text}"))
            }
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => {
                let result = self.compare_values(op, &left, &right, span)?;
                Value::Bool(result)
            }
            op if op_is_arithmetic(op) => self.arithmetic(op, left, right, result_type, span)?,
            _ => {
                return Err(runtime_error(
                    Code::RuntimeError,
                    span,
                    "unsupported binary operator",
                ));
            }
        };
        coerce(value, result_type)
            .map_err(|message| runtime_error(Code::RuntimeError, span, message))
    }

    pub(crate) fn value_to_string(&self, value: &Value) -> Result<String, Diagnostic> {
        Ok(match value {
            Value::String(text) => text.clone(),
            Value::Bool(flag) => if *flag { "true" } else { "false" }.to_owned(),
            Value::Int(number) => number.to_string(),
            Value::Uint(number) => number.to_string(),
            Value::Float(number) => format_double_default(*number),
            Value::Color(color) => crate::colors::color_to_string(*color, true),
            Value::Datetime(time) => time.to_string(),
            Value::Null | Value::Void => String::new(),
            other => {
                return Err(runtime_error(
                    Code::RuntimeError,
                    Span::dummy(),
                    format!("cannot convert {} to string", other.type_name()),
                ));
            }
        })
    }

    fn compare_values(
        &mut self,
        op: BinaryOp,
        left: &Value,
        right: &Value,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        let ordering = match (left, right) {
            (Value::String(a), Value::String(b)) => match op {
                BinaryOp::Eq => Some(a == b),
                BinaryOp::Ne => Some(a != b),
                BinaryOp::Lt => Some(a < b),
                BinaryOp::Le => Some(a <= b),
                BinaryOp::Gt => Some(a > b),
                BinaryOp::Ge => Some(a >= b),
                _ => None,
            },
            (Value::Null, Value::Null) => {
                Some(matches!(op, BinaryOp::Eq | BinaryOp::Le | BinaryOp::Ge))
            }
            (Value::Null, _) | (_, Value::Null) => match op {
                BinaryOp::Eq => Some(false),
                BinaryOp::Ne => Some(true),
                _ => Some(false),
            },
            (Value::Function(a), Value::Function(b)) => match op {
                BinaryOp::Eq => Some(a == b),
                BinaryOp::Ne => Some(a != b),
                _ => Some(false),
            },
            (Value::Object(a), Value::Object(b)) => match op {
                BinaryOp::Eq => Some(Rc::ptr_eq(a, b)),
                BinaryOp::Ne => Some(!Rc::ptr_eq(a, b)),
                _ => Some(false),
            },
            _ => {
                if let (Some(a), Some(b)) = (left.as_f64(), right.as_f64()) {
                    let both_integer = left.as_i128().is_some()
                        && right.as_i128().is_some()
                        && !matches!(left, Value::Float(_))
                        && !matches!(right, Value::Float(_));
                    if both_integer {
                        let a = left.as_i128().unwrap_or(0);
                        let b = right.as_i128().unwrap_or(0);
                        match op {
                            BinaryOp::Eq => Some(a == b),
                            BinaryOp::Ne => Some(a != b),
                            BinaryOp::Lt => Some(a < b),
                            BinaryOp::Le => Some(a <= b),
                            BinaryOp::Gt => Some(a > b),
                            BinaryOp::Ge => Some(a >= b),
                            _ => None,
                        }
                    } else {
                        match op {
                            BinaryOp::Eq => Some(a == b),
                            BinaryOp::Ne => Some(a != b),
                            BinaryOp::Lt => Some(a < b),
                            BinaryOp::Le => Some(a <= b),
                            BinaryOp::Gt => Some(a > b),
                            BinaryOp::Ge => Some(a >= b),
                            _ => None,
                        }
                    }
                } else {
                    None
                }
            }
        };
        ordering.ok_or_else(|| runtime_error(Code::RuntimeError, span, "values are not comparable"))
    }

    fn arithmetic(
        &mut self,
        op: BinaryOp,
        left: Value,
        right: Value,
        result_type: &Type,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if matches!(result_type, Type::Float | Type::Double)
            || matches!(left, Value::Float(_))
            || matches!(right, Value::Float(_))
        {
            let a = left
                .as_f64()
                .ok_or_else(|| runtime_error(Code::RuntimeError, span, "non-numeric operand"))?;
            let b = right
                .as_f64()
                .ok_or_else(|| runtime_error(Code::RuntimeError, span, "non-numeric operand"))?;
            let result = match op {
                BinaryOp::Add => a + b,
                BinaryOp::Sub => a - b,
                BinaryOp::Mul => a * b,
                BinaryOp::Div => a / b,
                BinaryOp::Mod => a % b,
                _ => {
                    return Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "unsupported numeric operator",
                    ));
                }
            };
            return Ok(Value::Float(result));
        }
        let unsigned_target = matches!(
            result_type,
            Type::Uint | Type::Ulong | Type::Uchar | Type::Ushort
        );
        match op {
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                let a = left.as_i128().ok_or_else(|| {
                    runtime_error(Code::RuntimeError, span, "non-integer operand")
                })?;
                let b = right.as_i128().ok_or_else(|| {
                    runtime_error(Code::RuntimeError, span, "non-integer operand")
                })?;
                let result = match op {
                    BinaryOp::Add => a.wrapping_add(b),
                    BinaryOp::Sub => a.wrapping_sub(b),
                    BinaryOp::Mul => a.wrapping_mul(b),
                    BinaryOp::Div => {
                        if b == 0 {
                            return Err(runtime_error(
                                Code::RuntimeDivisionByZero,
                                span,
                                "division by zero",
                            ));
                        }
                        a.wrapping_div(b)
                    }
                    BinaryOp::Mod => {
                        if b == 0 {
                            return Err(runtime_error(
                                Code::RuntimeDivisionByZero,
                                span,
                                "division by zero",
                            ));
                        }
                        a.wrapping_rem(b)
                    }
                    _ => {
                        return Err(runtime_error(
                            Code::RuntimeError,
                            span,
                            "unsupported integer operator",
                        ));
                    }
                };
                if unsigned_target {
                    Ok(Value::Uint(result as u64))
                } else {
                    Ok(Value::Int(result as i64))
                }
            }
            BinaryOp::Shl
            | BinaryOp::Shr
            | BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor => {
                let a = left.as_i128().unwrap_or(0);
                let b = right.as_i128().unwrap_or(0);
                let shift = u32::try_from((b as u64) & 63).unwrap_or(0);
                let result: i64 = match op {
                    BinaryOp::Shl => (a as u64).wrapping_shl(shift) as i64,
                    BinaryOp::Shr => {
                        if unsigned_target {
                            (a as u64).wrapping_shr(shift) as i64
                        } else {
                            (a as i64).wrapping_shr(shift)
                        }
                    }
                    BinaryOp::BitAnd => (a & b) as i64,
                    BinaryOp::BitOr => (a | b) as i64,
                    BinaryOp::BitXor => (a ^ b) as i64,
                    _ => 0,
                };
                if unsigned_target {
                    Ok(Value::Uint(result as u64))
                } else {
                    Ok(Value::Int(result))
                }
            }
            _ => Err(runtime_error(
                Code::RuntimeError,
                span,
                "unsupported operator",
            )),
        }
    }

    // ------------------------------------------------------------------ calls

    fn eval_new(
        &mut self,
        expr_id: ExprId,
        type_id: TypeId,
        args: &[ExprId],
        dims: &[ExprId],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let base = self
            .lowered
            .program
            .table
            .type_cache
            .get(&type_id)
            .cloned()
            .unwrap_or(Type::Error);
        if !dims.is_empty() {
            let mut sizes = Vec::with_capacity(dims.len());
            for dim in dims {
                let value = self.eval_expr(*dim)?;
                let size = value
                    .as_i64()
                    .ok_or_else(|| invalid_new(span, "array size must be an integer"))?;
                sizes.push(Some(size));
            }
            return Ok(self.make_array(&sizes, &base));
        }
        let Type::Struct(class_id) = base else {
            return Err(invalid_new(span, "new needs a class or struct type"));
        };
        let is_class = self
            .lowered
            .program
            .table
            .type_defs
            .get(class_id as usize)
            .is_some_and(|def| def.is_class());
        let fields: Vec<Value> = self
            .lowered
            .fields(class_id)
            .iter()
            .map(|(_, ty)| self.default_for_type(ty))
            .collect();
        let initial = if is_class {
            Value::Object(Rc::new(RefCell::new(ObjectInstance {
                class_id,
                fields,
                alive: true,
            })))
        } else {
            Value::Struct(class_id, fields)
        };
        let constructor = self.lowered.program.info.resolutions.get(&span).copied();
        if let Some(fid) = constructor {
            let call_args = self.eval_user_args(fid, args, span)?;
            let temp = LValue::Slot(Rc::new(RefCell::new(initial)));
            let _ = self.invoke_user(fid, call_args, Some(temp.clone()), span)?;
            let value = self.read_lvalue(&temp, span)?;
            let _ = expr_id;
            return Ok(value);
        }
        if !args.is_empty() {
            return Err(invalid_new(span, "no constructor matches arguments"));
        }
        Ok(initial)
    }

    fn eval_call(
        &mut self,
        call_id: ExprId,
        callee: ExprId,
        args: &[ExprId],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        let target = self
            .lowered
            .call_targets
            .get(&call_id)
            .cloned()
            .unwrap_or(CallTarget::Indirect);
        match target {
            CallTarget::User(fid) => {
                let call_args = self.eval_user_args(fid, args, span)?;
                self.invoke_user(fid, call_args, None, span)
            }
            CallTarget::Method(fid) => {
                let Some(Expr {
                    kind: ExprKind::Member { target, .. },
                    ..
                }) = self.lowered.program.tree.expr(callee).cloned()
                else {
                    return Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "malformed method call",
                    ));
                };
                let receiver = match self.eval_lvalue(target) {
                    Ok(lvalue) => lvalue,
                    Err(_) => {
                        let value = self.eval_expr(target)?;
                        LValue::Slot(Rc::new(RefCell::new(value)))
                    }
                };
                let receiver_value = self.read_lvalue(&receiver, span)?;
                if matches!(receiver_value, Value::Null) {
                    return Err(runtime_error(
                        Code::RuntimeNullObject,
                        span,
                        "method called on NULL object",
                    ));
                }
                let call_args = self.eval_user_args(fid, args, span)?;
                self.invoke_user(fid, call_args, Some(receiver), span)
            }
            CallTarget::Builtin(id) => {
                let refs = builtins::ref_args(id);
                let mut call_args = Vec::with_capacity(args.len());
                for (index, arg) in args.iter().enumerate() {
                    if refs.contains(&index) {
                        let lvalue = self.eval_lvalue(*arg)?;
                        let value = self.read_lvalue(&lvalue, span)?;
                        call_args.push(CallArg {
                            value,
                            lvalue: Some(lvalue),
                        });
                    } else {
                        call_args.push(CallArg {
                            value: self.eval_expr(*arg)?,
                            lvalue: None,
                        });
                    }
                }
                let result = builtins::invoke(self, id, &mut call_args, span)?;
                for arg in &call_args {
                    if let Some(lvalue) = &arg.lvalue {
                        self.write_lvalue(lvalue, arg.value.clone(), span)?;
                    }
                }
                Ok(result)
            }
            CallTarget::ArraySize => {
                let Some(Expr {
                    kind: ExprKind::Member { target, .. },
                    ..
                }) = self.lowered.program.tree.expr(callee).cloned()
                else {
                    return Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "malformed array size call",
                    ));
                };
                let value = match self.eval_lvalue(target) {
                    Ok(lvalue) => self.read_lvalue(&lvalue, span)?,
                    Err(_) => self.eval_expr(target)?,
                };
                match value {
                    Value::Array(array) => Ok(Value::Int(array.elements.len() as i64)),
                    other => Err(runtime_error(
                        Code::RuntimeInvalidArguments,
                        span,
                        format!("array.Size() called on {}", other.type_name()),
                    )),
                }
            }
            CallTarget::StringMethod(method) => {
                let Some(Expr {
                    kind: ExprKind::Member { target, .. },
                    ..
                }) = self.lowered.program.tree.expr(callee).cloned()
                else {
                    return Err(runtime_error(
                        Code::RuntimeError,
                        span,
                        "malformed string method call",
                    ));
                };
                let receiver_lvalue = self.eval_lvalue(target).ok();
                let receiver = if let Some(lvalue) = &receiver_lvalue {
                    self.read_lvalue(lvalue, span)?
                } else {
                    self.eval_expr(target)?
                };
                let mut text = match receiver {
                    Value::String(text) => text,
                    other => {
                        return Err(runtime_error(
                            Code::RuntimeInvalidArguments,
                            span,
                            format!("string method called on {}", other.type_name()),
                        ));
                    }
                };
                let refs = builtins::string_method_ref_args(method);
                let mut call_args = Vec::with_capacity(args.len());
                for (index, arg) in args.iter().enumerate() {
                    if refs.contains(&index) {
                        let lvalue = self.eval_lvalue(*arg)?;
                        let value = self.read_lvalue(&lvalue, span)?;
                        call_args.push(CallArg {
                            value,
                            lvalue: Some(lvalue),
                        });
                    } else {
                        call_args.push(CallArg {
                            value: self.eval_expr(*arg)?,
                            lvalue: None,
                        });
                    }
                }
                let result =
                    builtins::string_method(self, method, &mut text, &mut call_args, span)?;
                for arg in &call_args {
                    if let Some(lvalue) = &arg.lvalue {
                        self.write_lvalue(lvalue, arg.value.clone(), span)?;
                    }
                }
                if builtins::string_method_mutates_receiver(method)
                    && let Some(lvalue) = &receiver_lvalue
                {
                    self.write_lvalue(lvalue, Value::String(text), span)?;
                }
                Ok(result)
            }
            CallTarget::Unsupported(name) => {
                let _ = self.eval_arg_values(args)?;
                Err(runtime_error(
                    Code::RuntimeUnsupported,
                    span,
                    format!("built-in '{name}' is not implemented in stage 3"),
                ))
            }
            CallTarget::Indirect => {
                let function_id = self.resolve_indirect_function(callee, span)?;
                let call_args = self.eval_user_args(function_id, args, span)?;
                self.invoke_user(function_id, call_args, None, span)
            }
        }
    }

    fn resolve_indirect_function(
        &mut self,
        callee: ExprId,
        span: Span,
    ) -> Result<FunctionId, Diagnostic> {
        let value = self.eval_expr(callee)?;
        match value {
            Value::Function(id) => Ok(id),
            Value::Null => Err(runtime_error(
                Code::RuntimeNullObject,
                span,
                "NULL function pointer",
            )),
            other => Err(runtime_error(
                Code::RuntimeError,
                span,
                format!("{} is not callable", other.type_name()),
            )),
        }
    }

    pub(crate) fn eval_arg_values(&mut self, args: &[ExprId]) -> Result<Vec<Value>, Diagnostic> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval_expr(*arg)?);
        }
        Ok(values)
    }

    fn eval_user_args(
        &mut self,
        fid: FunctionId,
        args: &[ExprId],
        span: Span,
    ) -> Result<Vec<CallArg>, Diagnostic> {
        let params: Vec<(bool, Type)> = self
            .lowered
            .program
            .table
            .functions
            .get(fid as usize)
            .map(|func| {
                func.params
                    .iter()
                    .map(|param| (param.is_reference, param.type_.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let mut result = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            let is_ref = params
                .get(index)
                .is_some_and(|(is_ref, ty)| *is_ref || matches!(ty, Type::Array(_)));
            if is_ref {
                let lvalue = self.eval_lvalue(*arg)?;
                let value = self.read_lvalue(&lvalue, span)?;
                result.push(CallArg {
                    value,
                    lvalue: Some(lvalue),
                });
            } else {
                result.push(CallArg {
                    value: self.eval_expr(*arg)?,
                    lvalue: None,
                });
            }
        }
        Ok(result)
    }

    fn invoke_user(
        &mut self,
        fid: FunctionId,
        mut args: Vec<CallArg>,
        receiver: Option<LValue>,
        span: Span,
    ) -> Result<Value, Diagnostic> {
        if self.frames.len() >= self.limits.max_call_depth {
            return Err(runtime_error(
                Code::RuntimeCallDepth,
                span,
                format!(
                    "call depth limit of {} exceeded",
                    self.limits.max_call_depth
                ),
            ));
        }
        let Some(mut func) = self
            .lowered
            .program
            .table
            .functions
            .get(fid as usize)
            .cloned()
        else {
            return Err(runtime_error(Code::RuntimeError, span, "unknown function"));
        };
        let inherited_this = if receiver.is_none()
            && func.owner.is_some()
            && !matches!(func.kind, FunctionKind::Free)
        {
            self.frames
                .last()
                .and_then(|frame| frame.this_target.clone())
        } else {
            None
        };
        let this_target = receiver.or(inherited_this);
        if func.kind == FunctionKind::Method
            && let Some(target) = &this_target
            && let Ok(Value::Object(object)) = self.read_lvalue(target, span)
        {
            let actual_class = object.borrow().class_id;
            if func.owner != Some(actual_class) {
                let candidates = self
                    .lowered
                    .program
                    .table
                    .lookup_methods(actual_class, func.name);
                for candidate_id in candidates {
                    if let Some(candidate) = self
                        .lowered
                        .program
                        .table
                        .functions
                        .get(candidate_id as usize)
                    {
                        let same_signature = candidate.params.len() == func.params.len()
                            && candidate
                                .params
                                .iter()
                                .zip(func.params.iter())
                                .all(|(a, b)| a.type_ == b.type_);
                        if same_signature
                            && (candidate.modifiers.is_override || candidate.is_virtual)
                            && candidate.owner != func.owner
                        {
                            let chosen = candidate.clone();
                            func = chosen;
                            break;
                        }
                    }
                }
            }
        }
        if let Some(target) = &this_target {
            let value = self.read_lvalue(target, span)?;
            match &value {
                Value::Null => {
                    return Err(runtime_error(
                        Code::RuntimeNullObject,
                        span,
                        "method called on NULL object",
                    ));
                }
                Value::Object(object) if !object.borrow().alive => {
                    return Err(runtime_error(
                        Code::RuntimeInvalidPointer,
                        span,
                        "method called on a deleted object",
                    ));
                }
                _ => {}
            }
        }
        self.frames.push(Frame {
            locals: HashMap::new(),
            refs: HashMap::new(),
            this_target,
            return_type: func.ret.clone(),
        });
        let preparation = self.bind_parameters(&func, &mut args, span).and_then(|_| {
            if func.kind == FunctionKind::Constructor {
                self.run_constructor_initializers(&func, span)
            } else {
                Ok(())
            }
        });
        let outcome = match preparation {
            Ok(()) => {
                if let Some(body) = &func.body {
                    let mut last = Flow::Normal;
                    let mut error = None;
                    for stmt in body {
                        match self.exec_stmt(*stmt) {
                            Ok(Flow::Return(value)) => {
                                last = Flow::Return(value);
                                break;
                            }
                            Ok(Flow::Normal) => {}
                            Ok(Flow::Break | Flow::Continue) => {}
                            Err(found) => {
                                error = Some(found);
                                break;
                            }
                        }
                    }
                    match error {
                        Some(error) => Err(error),
                        None => match last {
                            Flow::Return(value) => coerce(value, &func.ret).map_err(|message| {
                                runtime_error(Code::RuntimeError, span, message)
                            }),
                            _ => {
                                if func.ret.is_void() {
                                    Ok(Value::Void)
                                } else {
                                    Ok(self.default_for_type(&func.ret))
                                }
                            }
                        },
                    }
                } else if func.ret.is_void() {
                    Ok(Value::Void)
                } else {
                    Ok(self.default_for_type(&func.ret))
                }
            }
            Err(error) => Err(error),
        };
        self.frames.pop();
        outcome
    }

    fn run_constructor_initializers(
        &mut self,
        func: &crate::check::table::FuncDef,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some(owner) = func.owner else {
            return Ok(());
        };
        let Some(initializers) = self
            .lowered
            .program
            .table
            .functions
            .get(func.id as usize)
            .map(|f| f.initializers.clone())
        else {
            return Ok(());
        };
        for initializer in initializers {
            let name = initializer.name;
            // A member initializer assigns a field of this object.
            if let Some(slot) = self.lowered.field_slot(owner, name).or_else(|| {
                self.frames
                    .last()
                    .and_then(|frame| frame.this_target.clone())
                    .and_then(|target| {
                        let value = self.read_lvalue(&target, span).ok()?;
                        match value {
                            Value::Object(object) => {
                                let class_id = object.borrow().class_id;
                                self.lowered.field_slot(class_id, name)
                            }
                            _ => None,
                        }
                    })
            }) {
                let field_type = self
                    .lowered
                    .fields(owner)
                    .get(slot)
                    .map(|(_, ty)| ty.clone())
                    .unwrap_or(Type::Int);
                let value = if let Some(expr) = initializer.value {
                    self.eval_initializer(expr, &field_type, &[])?
                } else {
                    let args = self.eval_arg_values(&initializer.args)?;
                    let first = args
                        .first()
                        .cloned()
                        .unwrap_or(self.default_for_type(&field_type));
                    coerce(first, &field_type)
                        .map_err(|message| runtime_error(Code::RuntimeError, span, message))?
                };
                let lvalue = self.this_field_lvalue(owner, name, span)?;
                self.write_lvalue(&lvalue, value, span)?;
                continue;
            }
            // Otherwise it names a base class constructor (or a delegated constructor).
            let args = self.eval_arg_values(&initializer.args)?;
            let call_args: Vec<CallArg> = args
                .into_iter()
                .map(|value| CallArg {
                    value,
                    lvalue: None,
                })
                .collect();
            let target_class = self
                .lowered
                .program
                .table
                .type_defs
                .iter()
                .find(|def| def.name == name)
                .map(|def| def.id)
                .unwrap_or(owner);
            let constructors = self.lowered.program.table.lookup_constructors(target_class);
            if let Some((chosen, _)) = self.pick_overload(constructors, &call_args, span) {
                let this_target = self
                    .frames
                    .last()
                    .and_then(|frame| frame.this_target.clone());
                if let Some(this_target) = this_target {
                    self.invoke_user(chosen, call_args, Some(this_target), span)?;
                }
            }
        }
        Ok(())
    }

    fn pick_overload(
        &self,
        candidates: Vec<FunctionId>,
        args: &[CallArg],
        span: Span,
    ) -> Option<(FunctionId, Type)> {
        let mut best: Option<FunctionId> = None;
        for fid in candidates {
            let Some(func) = self.lowered.program.table.functions.get(fid as usize) else {
                continue;
            };
            if args.len() < func.required_params() || args.len() > func.params.len() {
                continue;
            }
            let ok = args.iter().enumerate().all(|(index, arg)| {
                func.params
                    .get(index)
                    .is_some_and(|param| self.assignable_runtime(&arg.value, &param.type_))
            });
            if ok {
                best = Some(fid);
                break;
            }
        }
        let _ = span;
        best.map(|fid| {
            let ret = self
                .lowered
                .program
                .table
                .functions
                .get(fid as usize)
                .map_or(Type::Void, |func| func.ret.clone());
            (fid, ret)
        })
    }

    fn assignable_runtime(&self, value: &Value, target: &Type) -> bool {
        match (value, target) {
            (_, Type::Error | Type::Template(_)) => true,
            (
                Value::Int(_)
                | Value::Uint(_)
                | Value::Float(_)
                | Value::Bool(_)
                | Value::Color(_)
                | Value::Datetime(_),
                ty,
            ) if ty.is_numeric() => true,
            (Value::String(_), Type::String) => true,
            (Value::Object(_) | Value::Null, Type::Struct(_)) => true,
            (Value::Array(_), Type::Array(_)) => true,
            _ => false,
        }
    }

    fn bind_parameters(
        &mut self,
        func: &crate::check::table::FuncDef,
        args: &mut [CallArg],
        span: Span,
    ) -> Result<(), Diagnostic> {
        let param_count = func.params.len();
        for index in 0..param_count {
            let Some(param) = func.params.get(index).cloned() else {
                continue;
            };
            let Some(local_id) = self
                .lowered
                .program
                .bindings
                .declarations
                .get(&param.span)
                .copied()
            else {
                continue;
            };
            if let Some(arg) = args.get_mut(index) {
                if (param.is_reference || matches!(param.type_, Type::Array(_)))
                    && arg.lvalue.is_some()
                {
                    if let Some(lvalue) = &arg.lvalue
                        && let Some(frame) = self.frames.last_mut()
                    {
                        frame.refs.insert(local_id, lvalue.clone());
                    }
                    // Keep the slot bound too so static type defaults exist if needed.
                    let slot = Rc::new(RefCell::new(arg.value.clone()));
                    if let Some(frame) = self.frames.last_mut() {
                        frame.locals.insert(local_id, slot);
                    }
                } else {
                    let value = coerce(arg.value.clone(), &param.type_)
                        .map_err(|message| runtime_error(Code::RuntimeError, span, message))?;
                    let slot = Rc::new(RefCell::new(value));
                    if let Some(frame) = self.frames.last_mut() {
                        frame.locals.insert(local_id, slot);
                    }
                }
            } else if let Some(default) = param.default_expr {
                let value = self.eval_initializer(default, &param.type_, &[])?;
                let slot = Rc::new(RefCell::new(value));
                if let Some(frame) = self.frames.last_mut() {
                    frame.locals.insert(local_id, slot);
                }
            } else {
                return Err(runtime_error(
                    Code::RuntimeInvalidArguments,
                    span,
                    format!("missing argument {} for function call", index + 1),
                ));
            }
        }
        let _ = span;
        Ok(())
    }

    // ------------------------------------------------------------------ statements

    fn exec_stmt(&mut self, id: StmtId) -> Result<Flow, Diagnostic> {
        let stmt =
            self.lowered.program.tree.stmt(id).cloned().ok_or_else(|| {
                runtime_error(Code::RuntimeError, Span::dummy(), "missing statement")
            })?;
        let span = stmt.span;
        self.tick(span)?;
        match stmt.kind {
            StmtKind::Error | StmtKind::Empty => Ok(Flow::Normal),
            StmtKind::Expr(expr) => {
                let _ = self.eval_expr(expr)?;
                Ok(Flow::Normal)
            }
            StmtKind::Decl(var) => {
                self.exec_var_decl(&var, span)?;
                Ok(Flow::Normal)
            }
            StmtKind::Block(stmts) => {
                for child in stmts {
                    let flow = self.exec_stmt(child)?;
                    if !matches!(flow, Flow::Normal) {
                        return Ok(flow);
                    }
                }
                Ok(Flow::Normal)
            }
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition_value = self.eval_expr(condition)?;
                if condition_value.truthy() {
                    self.exec_stmt(then_branch)
                } else if let Some(else_branch) = else_branch {
                    self.exec_stmt(else_branch)
                } else {
                    Ok(Flow::Normal)
                }
            }
            StmtKind::While { condition, body } => {
                loop {
                    self.tick(span)?;
                    let condition_value = self.eval_expr(condition)?;
                    if !condition_value.truthy() {
                        break;
                    }
                    match self.exec_stmt(body)? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                    }
                }
                Ok(Flow::Normal)
            }
            StmtKind::DoWhile { body, condition } => {
                loop {
                    self.tick(span)?;
                    match self.exec_stmt(body)? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                    }
                    let condition_value = self.eval_expr(condition)?;
                    if !condition_value.truthy() {
                        break;
                    }
                }
                Ok(Flow::Normal)
            }
            StmtKind::For {
                init,
                condition,
                step,
                body,
            } => {
                match init {
                    Some(ForInit::Expr(expr)) => {
                        let _ = self.eval_expr(expr)?;
                    }
                    Some(ForInit::Decl(var)) => {
                        self.exec_var_decl(&var, span)?;
                    }
                    None => {}
                }
                loop {
                    self.tick(span)?;
                    if let Some(condition) = condition {
                        let condition_value = self.eval_expr(condition)?;
                        if !condition_value.truthy() {
                            break;
                        }
                    }
                    match self.exec_stmt(body)? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                    }
                    if let Some(step) = step {
                        let _ = self.eval_expr(step)?;
                    }
                }
                Ok(Flow::Normal)
            }
            StmtKind::Switch { value, cases } => {
                let switch_value = self.eval_expr(value)?;
                let mut start: Option<usize> = None;
                let mut default_index: Option<usize> = None;
                for (index, case) in cases.iter().enumerate() {
                    if let Some(label) = case.label {
                        let label_value = self.eval_expr(label)?;
                        if values_equal(&switch_value, &label_value) {
                            start = Some(index);
                            break;
                        }
                    } else {
                        default_index = Some(index);
                    }
                }
                if let Some(first) = start.or(default_index) {
                    for case in cases.iter().skip(first) {
                        for child in &case.stmts {
                            match self.exec_stmt(*child)? {
                                Flow::Normal => {}
                                Flow::Break => return Ok(Flow::Normal),
                                Flow::Continue => return Ok(Flow::Continue),
                                Flow::Return(value) => return Ok(Flow::Return(value)),
                            }
                        }
                    }
                }
                Ok(Flow::Normal)
            }
            StmtKind::Break => Ok(Flow::Break),
            StmtKind::Continue => Ok(Flow::Continue),
            StmtKind::Return(value) => {
                let result = if let Some(value) = value {
                    let value = self.eval_expr(value)?;
                    let return_type = self
                        .frames
                        .last()
                        .map(|frame| frame.return_type.clone())
                        .unwrap_or(Type::Void);
                    coerce(value, &return_type)
                        .map_err(|message| runtime_error(Code::RuntimeError, span, message))?
                } else {
                    Value::Void
                };
                Ok(Flow::Return(result))
            }
            StmtKind::Delete(target) => {
                let lvalue = self.eval_lvalue(target).ok();
                let value = if let Some(lvalue) = &lvalue {
                    self.read_lvalue(lvalue, span)?
                } else {
                    self.eval_expr(target)?
                };
                match value {
                    Value::Object(object) => {
                        let mut instance = object.borrow_mut();
                        if instance.alive {
                            instance.alive = false;
                            instance.fields.clear();
                        }
                    }
                    Value::Array(_) => {
                        if let Some(lvalue) = lvalue {
                            self.write_lvalue(&lvalue, Value::dynamic_array(Vec::new()), span)?;
                        }
                    }
                    Value::Null => {}
                    other => {
                        return Err(runtime_error(
                            Code::RuntimeInvalidPointer,
                            span,
                            format!("cannot delete {}", other.type_name()),
                        ));
                    }
                }
                Ok(Flow::Normal)
            }
        }
    }

    fn exec_var_decl(&mut self, var: &VarDecl, span: Span) -> Result<(), Diagnostic> {
        let base = self
            .lowered
            .program
            .table
            .type_cache
            .get(&var.type_id)
            .cloned()
            .unwrap_or(Type::Int);
        for decl in &var.decls {
            let dims_exprs: Vec<Option<ExprId>> = decl.dims.iter().map(|dim| dim.size).collect();
            let mut target = base.clone();
            for _ in &dims_exprs {
                target = Type::Array(Box::new(target));
            }
            let local_id = self
                .lowered
                .program
                .bindings
                .declarations
                .get(&decl.span)
                .copied();
            let local_info = local_id.and_then(|id| {
                self.lowered
                    .program
                    .bindings
                    .locals
                    .get(id as usize)
                    .cloned()
            });
            let is_static = local_info.as_ref().is_some_and(|info| info.is_static);
            let kind = local_info.as_ref().map(|info| info.kind);
            if matches!(kind, Some(LocalKind::Parameter)) {
                // Parameters are bound at call entry; nothing to execute here.
                continue;
            }
            let Some(local_id) = local_id else {
                continue;
            };
            if is_static && let Some(existing) = self.statics.get(&local_id).cloned() {
                if let Some(frame) = self.frames.last_mut() {
                    frame.locals.insert(local_id, existing);
                }
                continue;
            }
            let value = if let Some(init) = decl.init {
                self.eval_initializer(init, &target, &dims_exprs)?
            } else {
                self.default_for_decl(&base, &dims_exprs)
            };
            let slot = Rc::new(RefCell::new(value));
            if is_static {
                self.statics.insert(local_id, slot.clone());
            }
            if let Some(frame) = self.frames.last_mut() {
                frame.locals.insert(local_id, slot);
            }
        }
        let _ = span;
        Ok(())
    }

    // ------------------------------------------------------------------ indicator lifecycle

    fn host_bars(&self) -> Vec<Bar> {
        self.host_ref()
            .bars(self.host_ref().symbol(), self.host_ref().period())
            .map(|bars| bars.to_vec())
            .unwrap_or_default()
    }

    fn array_from_values(values: Vec<Value>, default: Value) -> Value {
        Value::array_with_default(values, true, default)
    }

    fn prepare_indicator_buffers(
        &mut self,
        rates_total: usize,
        previous: &[IndicatorBuffer],
    ) -> Result<(), Diagnostic> {
        let bindings: Vec<(usize, BufferBinding)> = self
            .indicator
            .buffers
            .iter()
            .enumerate()
            .filter_map(|(index, binding)| binding.clone().map(|binding| (index, binding)))
            .collect();
        for (buffer_index, binding) in bindings {
            let old = previous
                .iter()
                .find(|buffer| buffer.index == buffer_index)
                .map(|buffer| buffer.values.as_slice())
                .unwrap_or(&[]);
            let elements: Vec<Value> = (0..rates_total)
                .map(|index| Value::Float(old.get(index).copied().unwrap_or(0.0)))
                .collect();
            let array = Value::Array(super::value::ArrayValue {
                elements,
                as_series: false,
                dynamic: true,
                is_buffer: true,
                default_element: Box::new(Value::Float(0.0)),
            });
            self.write_lvalue(&binding.lvalue, array, Span::dummy())?;
        }
        Ok(())
    }

    fn read_indicator_buffers(&self) -> Result<Vec<IndicatorBuffer>, Diagnostic> {
        let mut out = Vec::new();
        for (index, binding) in self.indicator.buffers.iter().enumerate() {
            let Some(binding) = binding else {
                continue;
            };
            let value = self.read_lvalue(&binding.lvalue, Span::dummy())?;
            let values = match value {
                Value::Array(array) => array
                    .elements
                    .iter()
                    .map(|element| element.as_f64().unwrap_or(f64::NAN))
                    .collect(),
                _ => Vec::new(),
            };
            out.push(IndicatorBuffer {
                index,
                kind: binding.kind,
                values,
            });
        }
        Ok(out)
    }

    fn applied_price_array(bars: &[Bar], applied_price: i32) -> Vec<Value> {
        bars.iter()
            .map(|bar| {
                let price = match applied_price {
                    2 => bar.open,
                    3 => bar.high,
                    4 => bar.low,
                    5 => (bar.high + bar.low) / 2.0,
                    6 => (bar.high + bar.low + bar.close) / 3.0,
                    7 => (bar.high + bar.low + 2.0 * bar.close) / 4.0,
                    _ => bar.close,
                };
                Value::Float(price)
            })
            .collect()
    }

    /// Sets a named global (used for `iCustom` input overrides after globals are initialised).
    pub fn set_global_by_name(&mut self, name: &str, value: Value) -> bool {
        if self.ensure_globals().is_err() {
            return false;
        }
        for (index, global) in self.lowered.program.table.globals.iter().enumerate() {
            if self.lowered.program.interner.resolve(global.name) == name {
                let Ok(coerced) = coerce(value, &global.type_) else {
                    return false;
                };
                if let Some(slot) = self.globals.get(index) {
                    *slot.borrow_mut() = coerced;
                    return true;
                }
                return false;
            }
        }
        false
    }

    /// Runs `OnInit`, returning its integer result (`0` = INIT_SUCCEEDED when absent).
    pub fn run_on_init(&mut self) -> Result<i64, Diagnostic> {
        self.ensure_globals()?;
        let Some(function) = self.lowered.indicator.on_init else {
            return Ok(0);
        };
        let value = self.invoke_user(function, Vec::new(), None, Span::dummy())?;
        Ok(value.as_i64().unwrap_or(0))
    }

    /// Runs `OnTimer` if the program defines it.
    pub fn run_on_timer(&mut self) -> Result<(), Diagnostic> {
        self.ensure_globals()?;
        let Some(function) = self.lowered.indicator.on_timer else {
            return Ok(());
        };
        let _ = self.invoke_user(function, Vec::new(), None, Span::dummy())?;
        Ok(())
    }

    /// Runs `OnChartEvent(id, lparam, dparam, sparam)` if defined.
    pub fn run_on_chart_event(
        &mut self,
        id: i64,
        lparam: i64,
        dparam: f64,
        sparam: &str,
    ) -> Result<(), Diagnostic> {
        self.ensure_globals()?;
        let Some(function) = self.lowered.indicator.on_chart_event else {
            return Ok(());
        };
        let args = vec![
            CallArg {
                value: Value::Int(id),
                lvalue: None,
            },
            CallArg {
                value: Value::Int(lparam),
                lvalue: None,
            },
            CallArg {
                value: Value::Float(dparam),
                lvalue: None,
            },
            CallArg {
                value: Value::String(sparam.to_owned()),
                lvalue: None,
            },
        ];
        let _ = self.invoke_user(function, args, None, Span::dummy())?;
        Ok(())
    }

    /// Pops the next queued `EventChartCustom` callback (id `CHARTEVENT_CUSTOM + custom_id`).
    pub fn take_chart_custom_event(&mut self) -> Option<(i64, i64, f64, String)> {
        if self.indicator.custom_events.is_empty() {
            None
        } else {
            Some(self.indicator.custom_events.remove(0))
        }
    }

    /// Configured timer interval in milliseconds (set by EventSetTimer/EventSetMillisecondTimer).
    pub fn timer_interval_ms(&self) -> Option<i64> {
        self.indicator.timer_ms
    }

    /// True when the current timer was created by EventSetMillisecondTimer.
    pub fn timer_is_millisecond(&self) -> bool {
        self.indicator.timer_millisecond
    }

    /// Runs `OnDeinit(reason)` after setting `_UninitReason`.
    pub fn run_on_deinit(&mut self, reason: i64) -> Result<(), Diagnostic> {
        self.indicator.uninit_reason = reason;
        let Some(function) = self.lowered.indicator.on_deinit else {
            return Ok(());
        };
        let args = vec![CallArg {
            value: Value::Int(reason),
            lvalue: None,
        }];
        let _ = self.invoke_user(function, args, None, Span::dummy())?;
        Ok(())
    }

    /// Runs one `OnCalculate` pass using the host's current bars (`symbol()`/`period()`).
    /// Bound buffers are resized and zero-filled before the call; after the call their values
    /// are returned as oldest-first snapshots. The caller supplies `prev_calculated` and stores
    /// the returned value for the next call.
    pub fn run_on_calculate(
        &mut self,
        prev_calculated: i64,
    ) -> Result<IndicatorResult, Diagnostic> {
        self.ensure_globals()?;
        let Some(function) = self.lowered.indicator.on_calculate else {
            return Err(runtime_error(
                Code::RuntimeError,
                Span::dummy(),
                "indicator has no OnCalculate handler",
            ));
        };
        let bars = self.host_bars();
        let rates_total = bars.len() as i64;
        let previous = self.read_indicator_buffers().unwrap_or_default();
        self.prepare_indicator_buffers(bars.len(), &previous)?;
        let kind = self.lowered.indicator.calculate_kind;
        let args: Vec<CallArg> = match kind {
            CalculateKind::SingleSeries => {
                let price: Vec<Value> =
                    Self::applied_price_array(&bars, self.lowered.indicator.applied_price);
                let begin = 0i64;
                vec![
                    CallArg {
                        value: Value::Int(rates_total),
                        lvalue: None,
                    },
                    CallArg {
                        value: Value::Int(prev_calculated),
                        lvalue: None,
                    },
                    CallArg {
                        value: Value::Int(begin),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(price, Value::Float(0.0)),
                        lvalue: None,
                    },
                ]
            }
            CalculateKind::Full => {
                let times = bars.iter().map(|bar| Value::Datetime(bar.time)).collect();
                let opens = bars.iter().map(|bar| Value::Float(bar.open)).collect();
                let highs = bars.iter().map(|bar| Value::Float(bar.high)).collect();
                let lows = bars.iter().map(|bar| Value::Float(bar.low)).collect();
                let closes = bars.iter().map(|bar| Value::Float(bar.close)).collect();
                let tick_volumes = bars.iter().map(|bar| Value::Int(bar.tick_volume)).collect();
                let real_volumes = bars.iter().map(|bar| Value::Int(bar.real_volume)).collect();
                let spreads = bars
                    .iter()
                    .map(|bar| Value::Int(i64::from(bar.spread)))
                    .collect();
                vec![
                    CallArg {
                        value: Value::Int(rates_total),
                        lvalue: None,
                    },
                    CallArg {
                        value: Value::Int(prev_calculated),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(times, Value::Datetime(0)),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(opens, Value::Float(0.0)),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(highs, Value::Float(0.0)),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(lows, Value::Float(0.0)),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(closes, Value::Float(0.0)),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(tick_volumes, Value::Int(0)),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(real_volumes, Value::Int(0)),
                        lvalue: None,
                    },
                    CallArg {
                        value: Self::array_from_values(spreads, Value::Int(0)),
                        lvalue: None,
                    },
                ]
            }
        };
        let result = self.invoke_user(function, args, None, Span::dummy())?;
        let return_value = result.as_i64().unwrap_or(0);
        let buffers = self.read_indicator_buffers()?;
        Ok(IndicatorResult {
            return_value,
            buffers,
            metadata: self.indicator.metadata.clone(),
        })
    }

    pub(crate) fn set_last_error(&mut self, value: i32) {
        self.last_error = value;
    }

    pub(crate) fn push_output(&mut self, output: RuntimeOutput) {
        self.outputs.push(output);
    }

    pub(crate) fn host_now_ms(&self) -> i64 {
        self.host_ref().now_ms()
    }

    pub(crate) fn host_tick_ms(&self) -> i64 {
        self.host_ref().tick_ms()
    }

    pub(crate) fn host_microseconds(&self) -> u64 {
        self.host_ref().microsecond_count()
    }

    pub(crate) fn host_stopped(&self) -> bool {
        self.host_ref().is_stopped()
    }

    pub(crate) fn next_random(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    pub(crate) fn set_random_seed(&mut self, seed: u64) {
        self.rng = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    }

    pub(crate) fn interner_resolve(&self, symbol: crate::intern::Symbol) -> &str {
        self.lowered.program.interner.resolve(symbol)
    }
}

fn dimensions_unknown(dims_exprs: &[Option<ExprId>]) -> bool {
    dims_exprs.is_empty() || dims_exprs.iter().any(Option::is_none)
}

fn map_array_index(as_series: bool, len: usize, raw: i64) -> Option<usize> {
    if raw < 0 {
        return None;
    }
    let index = usize::try_from(raw).ok()?;
    if as_series {
        len.checked_sub(index.saturating_add(1))
    } else if index < len {
        Some(index)
    } else {
        None
    }
}

fn op_is_arithmetic(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Mod
            | BinaryOp::Shl
            | BinaryOp::Shr
            | BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
    )
}

fn unreachable_op() -> BinaryOp {
    BinaryOp::Add
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Null, Value::Null) => true,
        _ => match (a.as_i128(), b.as_i128()) {
            (Some(x), Some(y))
                if !matches!(a, Value::Float(_)) && !matches!(b, Value::Float(_)) =>
            {
                x == y
            }
            _ => match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => x == y,
                _ => false,
            },
        },
    }
}

fn invalid_new(span: Span, message: &str) -> Diagnostic {
    runtime_error(Code::RuntimeError, span, message)
}
