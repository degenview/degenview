//! Static type checker, run after parsing and before the script ever executes. Ported
//! from `PineTypeChecker.swift` + `PineTypeChecker+Expressions.swift`.

use std::collections::{HashMap, HashSet};

use super::builtin_overloads;
use super::builtin_types::{self, value_type_name};
use super::callables::{Callables, Given, NoFit, Resolution};
use super::constant_types;
use super::handed_parameters;
use super::name_check;
use super::series::builtin_call_varies;
use super::types::{Ty, TyId, Types, qualifier_fits};
use crate::compiler::{registry, symbol_catalog};
use crate::outputs::visuals::FillForm;
use crate::syntax::ast::{
    Argument, AssignmentOperator, BinaryOperator, Blank, DeclarationMode, Expression, FunctionKind,
    Literal, Qualifier, Statement, TypeAnnotation, TypeRef, UnaryOperator,
};
use crate::syntax::scopes;
use crate::syntax::traversal::children;
use crate::{Diagnostic, DiagnosticCategory, SourceRange, ValueType};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Inferred {
    /// A qualifier of None means the type is certain but the qualifier is not.
    Known(ValueType, Option<Qualifier>),
    /// A type with more to it than its kind (`array<float>`, a user type), by handle into the
    /// checker's [`Types`]. `kind` is what the checks that only know kinds see: None for types they
    /// have never judged (user types, enums, maps, matrices).
    Typed {
        ty: TyId,
        kind: Option<ValueType>,
        qualifier: Option<Qualifier>,
    },
    Na,
    /// What a builtin that returns a tuple evaluates to, by its number of values. Only
    /// [`TypeChecker::infer_result`] hands it out: [`TypeChecker::infer`], which every place that
    /// wants one value goes through, reports it.
    Tuple(usize),
    /// A type the checker does not know, with the qualifier where it does know that.
    Unknown(Option<Qualifier>),
}

impl Inferred {
    pub fn kind(self) -> Option<ValueType> {
        match self {
            Self::Known(kind, _) => Some(kind),
            Self::Typed { kind, .. } => kind,
            _ => None,
        }
    }

    /// The same value, `series`.
    fn series(self) -> Self {
        let series = Some(Qualifier::Series);
        match self {
            Self::Known(kind, _) => Self::Known(kind, series),
            Self::Typed { ty, kind, .. } => Self::Typed {
                ty,
                kind,
                qualifier: series,
            },
            Self::Unknown(_) | Self::Na => Self::Unknown(series),
            Self::Tuple(_) => self,
        }
    }

    pub fn qualifier(self) -> Option<Qualifier> {
        match self {
            Self::Known(_, qualifier) | Self::Typed { qualifier, .. } => qualifier,
            Self::Na => Some(Qualifier::Constant),
            Self::Tuple(_) => Some(Qualifier::Series),
            Self::Unknown(qualifier) => qualifier,
        }
    }
}

/// What checking a script found.
pub struct Checked {
    pub diagnostics: Vec<Diagnostic>,
    /// The callable each call site selected, by call-site number and by position among the script's
    /// top-level functions (see [`Callables`]). A call the checker could not settle is absent.
    pub resolutions: HashMap<usize, usize>,
    /// The builtin function each method-style call site means (`lbl.set_text("x")` is
    /// `label.set_text`), by call-site number, where the receiver's type is known. A call to a
    /// method the script declares is a `resolutions` entry instead.
    pub builtin_methods: HashMap<usize, String>,
    /// For a call site the checker could not settle, the script's callables that could take it, by
    /// position like `resolutions`. A method called on a value of unknown type that is not a
    /// parameter without a type has none if a builtin method has its name.
    pub candidates: HashMap<usize, Vec<usize>>,
    /// The call sites of `candidates` that may also run the builtin method of that name.
    pub maybe_builtin: HashSet<usize>,
    /// The calls of a builtin function's name that only the values can give to the script's own
    /// function or to the builtin (see `builtin_overloads`).
    pub either: HashSet<usize>,
    /// The calls the script's own function takes only with the builtin's parameter names read as
    /// places: for each, the arguments in the order of those places.
    pub by_place: HashMap<usize, Vec<usize>>,
    /// The names (by source offset) whose history is read while they hold a value of a user type,
    /// an object or an enum.
    pub user_type_histories: HashSet<usize>,
    /// The `fill()` call sites whose colours are all `const`.
    pub constant_fills: HashSet<usize>,
    /// The form of each `fill()` call site, which says what its positional arguments are.
    pub fill_forms: HashMap<usize, FillForm>,
    /// The `nz()` call sites that give an int, also where there is nothing to give it from.
    pub int_nz: HashSet<usize>,
    /// The structures and functions that give something other than `na` where their last line
    /// gives nothing, by the source offset they start at (see [`Blank`]).
    pub blanks: HashMap<usize, Blank>,
    /// The same for `request.security` calls, by call-site number: what one gives before its
    /// expression has a value.
    pub request_blanks: HashMap<usize, Blank>,
}

/// The names a block sees, each with its variable's place in [`TypeChecker::variables`]. A block
/// copies it, so its declarations stay its own while its assignments reach the variable.
type Scope = HashMap<String, usize>;

struct Variable {
    /// Its type, and its qualifier as far as the checker has read the script.
    value: Inferred,
    /// How many of [`TypeChecker::conditions`] were around its declaration.
    depth: usize,
    /// Declared with `var` or `varip`.
    persistent: bool,
    /// The qualifier it was declared with, which nothing assigned to it may pass.
    declared: Option<Qualifier>,
}

pub struct TypeChecker {
    diagnostics: Vec<Diagnostic>,
    variables: Vec<Variable>,
    /// The qualifiers of what decides whether the block being checked runs, outermost first.
    conditions: Vec<Option<Qualifier>>,
    /// The conditions and `switch` subjects that change from bar to bar, by the source offset
    /// they start at (see `constant_types`).
    series_conditions: HashSet<usize>,
    /// The names of `for [x, y] in` that mean an outer variable in the loop (`scopes::resolve`),
    /// by the loop's slot: whether that variable is a global.
    outer_reads: HashMap<scopes::Slot, bool>,
    /// What the function being checked saw before its parameters were added.
    function_globals: Scope,
    types: Types,
    enums: HashSet<String>,
    /// The fields of each user type the script declares, in order.
    udts: HashMap<String, Vec<(String, Ty)>>,
    /// Where each type and enum is declared: above that line its name is still the builtin's
    /// (`label.new`, `open`), if it is one.
    declared_at: HashMap<String, usize>,
    callables: Callables,
    /// What each callable's body evaluates to, once the body has been checked.
    returns: Vec<Inferred>,
    /// Whether each callable's body has been checked in some pass, so `returns` holds its result.
    settled: Vec<bool>,
    /// Whether this pass selected a callable whose body had not been checked yet.
    read_unsettled: bool,
    /// The callable whose body is being checked.
    current: Option<usize>,
    /// Calls between callables, for finding the ones that reach themselves.
    edges: Vec<(usize, usize, SourceRange)>,
    resolutions: HashMap<usize, usize>,
    builtin_methods: HashMap<usize, String>,
    candidates: HashMap<usize, Vec<usize>>,
    maybe_builtin: HashSet<usize>,
    either: HashSet<usize>,
    by_place: HashMap<usize, Vec<usize>>,
    user_type_histories: HashSet<usize>,
    constant_fills: HashSet<usize>,
    fill_forms: HashMap<usize, FillForm>,
    int_nz: HashSet<usize>,
    blanks: HashMap<usize, Blank>,
    request_blanks: HashMap<usize, Blank>,
    /// What each callable gives where its body's last line gives nothing, like `returns`.
    returns_blank: Vec<Blank>,
    /// The [`Blank`] of the statement just checked, which a block gives when it is the last.
    gives: Blank,
    /// The qualifier of what the statement just checked gives as a value, which for an `if`,
    /// `switch` or loop takes in what decides which of its lines runs.
    value_qualifier: Option<Qualifier>,
    /// Whether that value can only be `na`, which no condition makes more than `const`.
    value_is_na: bool,
    /// The enum that value is one of, and the highest qualifier of the lines that give it. An
    /// `if` or `switch` gives the enum any of its lines gives, the others being `na`, and so
    /// stays of a type `:=` never raises.
    value_enum: Option<(Ty, Option<Qualifier>)>,
    /// The parameters without a type of the function being checked.
    untyped_parameters: HashSet<String>,
    /// The names of the parameters of the function being checked, in order.
    parameter_names: Vec<String>,
    /// For a call site, the positional arguments that are bools, by position.
    bool_arguments: HashMap<usize, u32>,
    /// The value of the statement just checked, which a function returns when it is the last.
    last: Inferred,
    /// Whether the script imports a library, whose methods this checker cannot see.
    imports: bool,
}

impl TypeChecker {
    /// Checks `statements`; `imports` says the script imports libraries.
    pub fn check_program(statements: &[Statement], imports: bool) -> Checked {
        let enums: HashSet<String> = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::EnumDeclaration { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let udts = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::TypeDeclaration { name, fields, .. } => Some((
                    name.clone(),
                    fields
                        .iter()
                        .map(|field| {
                            let ty = field
                                .type_ref
                                .as_ref()
                                .map_or(Ty::Any, |reference| Ty::from_ref(reference, &enums));
                            (field.name.clone(), ty)
                        })
                        .collect(),
                )),
                _ => None,
            })
            .collect();
        let declared_at = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::TypeDeclaration { name, range, .. }
                | Statement::EnumDeclaration { name, range, .. } => {
                    Some((name.clone(), range.start.offset))
                }
                _ => None,
            })
            .collect();
        let callables = Callables::collect(statements, &enums);
        let callables_len = callables.len();
        let mut checker = Self {
            diagnostics: Vec::new(),
            variables: Vec::new(),
            conditions: Vec::new(),
            outer_reads: scopes::resolve(statements)
                .unread()
                .iter()
                .map(|(slot, variable)| (*slot, matches!(variable, scopes::Binding::Global(_))))
                .collect(),
            function_globals: Scope::new(),
            types: Types::default(),
            enums,
            udts,
            declared_at,
            returns: vec![Inferred::Unknown(None); callables.len()],
            settled: vec![false; callables.len()],
            read_unsettled: false,
            callables,
            current: None,
            edges: Vec::new(),
            resolutions: HashMap::new(),
            builtin_methods: HashMap::new(),
            candidates: HashMap::new(),
            maybe_builtin: HashSet::new(),
            either: HashSet::new(),
            by_place: HashMap::new(),
            user_type_histories: HashSet::new(),
            series_conditions: HashSet::new(),
            constant_fills: HashSet::new(),
            fill_forms: HashMap::new(),
            int_nz: HashSet::new(),
            blanks: HashMap::new(),
            request_blanks: HashMap::new(),
            returns_blank: vec![Blank::Na; callables_len],
            gives: Blank::Na,
            value_qualifier: None,
            value_is_na: false,
            value_enum: None,
            untyped_parameters: HashSet::new(),
            parameter_names: Vec::new(),
            bool_arguments: HashMap::new(),
            last: Inferred::Unknown(None),
            imports,
        };
        checker.check_statements(statements, &mut Scope::new());
        // A call to a function declared further down read its result before it was known. Run
        // again with the results found so far, until they stop changing: a call chain `n` deep
        // settles within `n` more passes, and recursion is refused, so the cap is only a backstop.
        let mut passes = 0;
        let mut again = checker.read_unsettled;
        while again && passes <= checker.returns.len() {
            passes += 1;
            let before = (checker.returns.clone(), checker.returns_blank.clone());
            checker.reset_pass();
            checker.check_statements(statements, &mut Scope::new());
            again = (&checker.returns, &checker.returns_blank) != (&before.0, &before.1);
        }
        checker.report_recursion();
        let constants = constant_types::check(statements, &checker.series_conditions);
        checker.diagnostics.extend(constants);
        Checked {
            diagnostics: checker.diagnostics,
            resolutions: checker.resolutions,
            builtin_methods: checker.builtin_methods,
            candidates: checker.candidates,
            maybe_builtin: checker.maybe_builtin,
            either: checker.either,
            by_place: checker.by_place,
            user_type_histories: checker.user_type_histories,
            constant_fills: checker.constant_fills,
            fill_forms: checker.fill_forms,
            int_nz: checker.int_nz,
            blanks: checker.blanks,
            request_blanks: checker.request_blanks,
        }
    }

    /// Forget what a pass reported, keeping the return types it found.
    fn reset_pass(&mut self) {
        self.diagnostics.clear();
        self.edges.clear();
        self.resolutions.clear();
        self.builtin_methods.clear();
        self.candidates.clear();
        self.maybe_builtin.clear();
        self.either.clear();
        self.by_place.clear();
        self.user_type_histories.clear();
        self.series_conditions.clear();
        self.int_nz.clear();
        self.blanks.clear();
        self.request_blanks.clear();
        self.bool_arguments.clear();
        self.gives = Blank::Na;
        self.last = Inferred::Unknown(None);
        self.current = None;
        self.variables.clear();
        self.conditions.clear();
        self.read_unsettled = false;
    }

    // MARK: Statements

    fn check_statements(&mut self, statements: &[Statement], scope: &mut Scope) {
        self.gives = Blank::Na;
        self.value_qualifier = Some(Qualifier::Constant);
        self.value_is_na = true;
        self.value_enum = None;
        for statement in statements {
            self.last = Inferred::Unknown(None);
            let mut gives = Blank::Na;
            let mut qualifier = None;
            let mut is_na = false;
            let mut given_enum = None;
            match statement {
                Statement::Declaration {
                    name,
                    annotation,
                    type_ref,
                    mode,
                    value,
                    ..
                } => {
                    self.declare(name, *annotation, type_ref.as_ref(), value, scope);
                    if let Some(&at) = scope.get(name) {
                        self.variables[at].persistent = *mode != DeclarationMode::Ordinary;
                    }
                    let declared = self
                        .value_of(scope, name)
                        .unwrap_or(Inferred::Unknown(None));
                    self.last = declared;
                    given_enum = self.enum_of(declared);
                    qualifier = self.qualifier_of(value, declared);
                    gives = self.last_line(declared, Some(name), false);
                }
                Statement::Assignment {
                    name, op, value, ..
                } => {
                    self.assign(name, *op, value, scope);
                    let held = self
                        .value_of(scope, name)
                        .unwrap_or(Inferred::Unknown(None));
                    qualifier = held.qualifier();
                    given_enum = self.enum_of(held);
                    gives = self.last_line(held, Some(name), false);
                }
                Statement::Expression(expression) => {
                    let value = self.infer_result(expression, scope);
                    self.last = value;
                    given_enum = self.enum_of(value);
                    qualifier = self.qualifier_of(expression, value);
                    is_na = match expression {
                        Expression::Statement(..) => self.value_is_na,
                        _ => value == Inferred::Na,
                    };
                    gives = match expression {
                        Expression::Identifier(name, _) => self.last_line(value, Some(name), true),
                        _ => self.value_blank(expression, value),
                    };
                }
                Statement::Conditional {
                    condition,
                    when_true,
                    when_false,
                    ..
                } => {
                    let value = self.infer(condition, scope);
                    self.require_bool(value, "if condition", condition.range());
                    let test = self.qualifier_of(condition, value);
                    self.note_condition(condition, test);
                    self.conditions.push(test);
                    self.block(when_true, scope);
                    let taken = std::mem::take(&mut self.gives);
                    let first = self.value_qualifier;
                    let first_is_na = self.value_is_na;
                    let first_enum = self.value_enum.take();
                    self.block(when_false, scope);
                    given_enum = either_enum(first_enum, self.value_enum.take());
                    self.conditions.pop();
                    qualifier = join_qualifiers(test, join_qualifiers(first, self.value_qualifier));
                    is_na = first_is_na && self.value_is_na;
                    qualifier = led_by(test, qualifier);
                    let both = taken.join(std::mem::take(&mut self.gives));
                    gives = self.record_blank(statement, both);
                }
                Statement::ForRange {
                    variable,
                    from,
                    to,
                    step,
                    body,
                    ..
                } => {
                    let mut operands = vec![self.infer(from, scope), self.infer(to, scope)];
                    if let Some(step) = step {
                        operands.push(self.infer(step, scope));
                    }
                    let mut inner = scope.clone();
                    let all_int = operands.iter().all(|o| o.kind() == Some(ValueType::Int));
                    let any_float = operands.iter().any(|o| o.kind() == Some(ValueType::Float));
                    self.bind(
                        &mut inner,
                        variable,
                        if all_int {
                            Inferred::Known(ValueType::Int, Some(Qualifier::Series))
                        } else if any_float {
                            Inferred::Known(ValueType::Float, Some(Qualifier::Series))
                        } else {
                            Inferred::Unknown(None)
                        },
                    );
                    // Also as a value, a `for` is `series`.
                    qualifier = Some(Qualifier::Series);
                    // TradingView takes a `for` body as run from bar to bar, whatever its bounds.
                    self.conditions.push(Some(Qualifier::Series));
                    self.check_statements(body, &mut inner);
                    self.conditions.pop();
                    let body_gives = std::mem::take(&mut self.gives);
                    is_na = self.value_is_na;
                    given_enum = self.value_enum.take();
                    gives = self.record_blank(statement, body_gives);
                }
                Statement::ForIn {
                    index,
                    value,
                    collection,
                    body,
                    range,
                    ..
                } => {
                    let collection = self.infer(collection, scope);
                    let (first, element) = match self.ty_of(collection) {
                        Ty::Array(element) => (Ty::Scalar(ValueType::Int), *element),
                        // A matrix is walked row by row, each row an array of its own.
                        Ty::Matrix(element) => (Ty::Scalar(ValueType::Int), Ty::Array(element)),
                        Ty::Map(key, element) => {
                            if index.is_none() {
                                self.error(
                                    "PINE3071",
                                    "Iterating a map requires `for [key, value] in map`.".into(),
                                    *range,
                                );
                            }
                            (*key, *element)
                        }
                        _ => (Ty::Any, Ty::Any),
                    };
                    let mut inner = scope.clone();
                    let series = Some(Qualifier::Series);
                    let names = [(index.as_ref(), first), (Some(value), element)];
                    for (slot, (name, ty)) in names.into_iter().enumerate() {
                        let Some(name) = name else {
                            continue;
                        };
                        match self.outer_reads.get(&(range.start.offset, slot)) {
                            // The body reads the outer variable, so the name has its type. A
                            // global wins over a parameter of its name.
                            Some(true) => {
                                if let Some(global) = self.function_globals.get(name) {
                                    inner.insert(name.clone(), *global);
                                }
                            }
                            Some(false) => {}
                            None => {
                                let value = self.inferred_of(&ty, series);
                                self.bind(&mut inner, name, value);
                            }
                        }
                    }
                    qualifier = series;
                    self.conditions.push(series);
                    self.check_statements(body, &mut inner);
                    self.conditions.pop();
                    let body_gives = std::mem::take(&mut self.gives);
                    is_na = self.value_is_na;
                    given_enum = self.value_enum.take();
                    gives = self.record_blank(statement, body_gives);
                }
                Statement::WhileLoop {
                    condition, body, ..
                } => {
                    let value = self.infer(condition, scope);
                    self.require_bool(value, "while condition", condition.range());
                    let test = self.qualifier_of(condition, value);
                    self.conditions.push(test);
                    self.block(body, scope);
                    self.conditions.pop();
                    // A `while` used as a value is at least `simple`.
                    qualifier = join_qualifiers(
                        Some(Qualifier::Simple),
                        join_qualifiers(test, self.value_qualifier),
                    );
                    let body_gives = std::mem::take(&mut self.gives);
                    is_na = self.value_is_na;
                    given_enum = self.value_enum.take();
                    gives = self.record_blank(statement, body_gives);
                }
                Statement::Once {
                    condition, body, ..
                } => {
                    let mut decides = Some(Qualifier::Constant);
                    if let Some(condition) = condition {
                        let value = self.infer(condition, scope);
                        self.require_bool(value, "once condition", condition.range());
                        decides = self.qualifier_of(condition, value);
                    }
                    self.conditions.push(decides);
                    self.block(body, scope);
                    self.conditions.pop();
                }
                Statement::Switch { subject, arms, .. } => {
                    // An arm is reached past the subject and every condition before it.
                    let mut decides = Some(Qualifier::Constant);
                    if let Some(subject) = subject {
                        let value = self.infer(subject, scope);
                        decides = self.qualifier_of(subject, value);
                        self.note_condition(subject, decides);
                    }
                    let mut taken = Blank::Na;
                    let mut arms_give = Some(Qualifier::Constant);
                    let mut arms_are_na = true;
                    // The subject and the first condition.
                    let mut first = None;
                    for arm in arms {
                        if let Some(condition) = &arm.condition {
                            let value = self.infer(condition, scope);
                            if subject.is_none() {
                                self.require_bool(value, "switch arm condition", condition.range());
                            }
                            let test = self.qualifier_of(condition, value);
                            self.note_condition(condition, test);
                            decides = join_qualifiers(decides, test);
                        }
                        first.get_or_insert(decides);
                        self.conditions.push(decides);
                        self.block(&arm.body, scope);
                        self.conditions.pop();
                        taken = taken.join(std::mem::take(&mut self.gives));
                        arms_give = join_qualifiers(arms_give, self.value_qualifier);
                        arms_are_na &= self.value_is_na;
                        given_enum = either_enum(given_enum, self.value_enum.take());
                    }
                    qualifier = led_by(first.flatten(), join_qualifiers(decides, arms_give));
                    is_na = arms_are_na;
                    gives = self.record_blank(statement, taken);
                }
                Statement::TupleDeclaration {
                    names,
                    value,
                    range,
                    ..
                } => {
                    if let Inferred::Tuple(arity) = self.infer_result(value, scope)
                        && arity != names.len()
                    {
                        self.error(
                            "PINE3070",
                            format!(
                                "{} returns {arity} values, but {} {} declared.",
                                callee(value),
                                names.len(),
                                if names.len() == 1 {
                                    "name is"
                                } else {
                                    "names are"
                                },
                            ),
                            *range,
                        );
                    }
                    gives = self.value_blank(value, Inferred::Unknown(None));
                    for (position, name) in names.iter().enumerate() {
                        let value = if gives.is_bool_at(position) {
                            Inferred::Known(ValueType::Bool, None)
                        } else {
                            Inferred::Unknown(None)
                        };
                        self.bind(scope, name, value);
                    }
                }
                Statement::Function {
                    name,
                    parameters,
                    body,
                    range,
                    ..
                } => {
                    self.function_globals.clone_from(scope);
                    let mut inner = scope.clone();
                    for parameter in parameters {
                        if let Some(default) = &parameter.default_value {
                            self.infer(default, scope);
                        }
                        let declared = parameter
                            .type_ref
                            .as_ref()
                            .map(|reference| Ty::from_ref(reference, &self.enums));
                        // A typed parameter with no qualifier takes `series` values, as
                        // TradingView's compiler reads it in the body, unless it is handed on.
                        let qualifier = parameter.qualifier.or_else(|| {
                            (!handed_parameters::is_handed_on(&parameter.name, body))
                                .then_some(Qualifier::Series)
                        });
                        let value = match declared {
                            Some(Ty::Scalar(kind)) => Inferred::Known(kind, qualifier),
                            Some(ty @ Ty::Enum(_)) => self.inferred_of(&ty, qualifier),
                            Some(ty) => self.inferred_of(&ty, None),
                            None => Inferred::Unknown(None),
                        };
                        self.bind(&mut inner, &parameter.name, value);
                    }
                    self.untyped_parameters = parameters
                        .iter()
                        .filter(|parameter| parameter.type_ref.is_none())
                        .map(|parameter| parameter.name.clone())
                        .collect();
                    self.parameter_names = parameters.iter().map(|p| p.name.clone()).collect();
                    let outer = self.current;
                    self.current = self.callables.at(range.start.offset);
                    self.check_statements(body, &mut inner);
                    self.untyped_parameters.clear();
                    self.parameter_names.clear();
                    let body_gives = std::mem::take(&mut self.gives);
                    let body_gives = self.record_blank(statement, body_gives);
                    if let Some(id) = self.current {
                        // A bool body is a bool call, whichever of its lines gives it.
                        self.returns[id] = if body_gives == Blank::False {
                            Inferred::Known(ValueType::Bool, None)
                        } else {
                            self.last
                        };
                        self.returns_blank[id] = body_gives;
                        self.settled[id] = true;
                    }
                    self.current = outer;
                    self.bind(scope, name, Inferred::Unknown(None));
                }
                Statement::FieldAssignment { target, value, .. } => {
                    let field = self.infer(target, scope);
                    self.infer(value, scope);
                    gives = blank_of(field);
                }
                Statement::LoopControl(_, _)
                | Statement::TypeDeclaration { .. }
                | Statement::EnumDeclaration { .. } => {}
            }
            // Only an expression or a declaration hands its value to the function around it.
            if !matches!(
                statement,
                Statement::Expression(_) | Statement::Declaration { .. }
            ) {
                self.last = Inferred::Unknown(None);
            }
            self.gives = gives;
            self.value_enum = given_enum;
            self.value_is_na = is_na;
            self.value_qualifier = if is_na {
                Some(Qualifier::Constant)
            } else {
                qualifier
            };
        }
    }

    /// Notes what `statement` gives where its last line gives nothing, and hands it back.
    fn record_blank(&mut self, statement: &Statement, blank: Blank) -> Blank {
        if blank != Blank::Na {
            self.blanks.insert(statement.range().start.offset, blank);
        }
        blank
    }

    /// The [`Blank`] of a last line that is the name `name` of a value inferred as `value`: a bool
    /// is one, a type the checker does not know is left to run time. `by_name` says the name is
    /// read (not declared) there, so it may be a parameter.
    fn last_line(&self, value: Inferred, name: Option<&str>, by_name: bool) -> Blank {
        if blank_of(value) == Blank::False {
            return Blank::False;
        }
        match (value, name) {
            (Inferred::Unknown(_), Some(name)) => {
                let params = by_name
                    .then(|| {
                        self.parameter_names
                            .iter()
                            .position(|parameter| parameter == name)
                            .filter(|at| *at < 32 && self.untyped_parameters.contains(name))
                    })
                    .flatten()
                    .map_or(0, |at| 1u32 << at);
                Blank::Dynamic { params }
            }
            _ => Blank::Na,
        }
    }

    /// The [`Blank`] of what `expression`, just inferred as `value`, gives.
    fn value_blank(&self, expression: &Expression, value: Inferred) -> Blank {
        let noted = |at: usize| self.blanks.get(&at).copied().unwrap_or_default();
        match expression {
            Expression::Statement(statement, _) => noted(statement.range().start.offset),
            Expression::Tuple(_, range) => noted(range.start.offset),
            Expression::Call { name, site, .. } if name == "request.security" => {
                self.request_blanks.get(site).copied().unwrap_or_default()
            }
            Expression::Call { site, .. } | Expression::MethodCall { site, .. } => {
                match self.resolutions.get(site) {
                    // What a call gives is a bool when the argument it hands to the parameter
                    // that is the callee's last line is one.
                    Some(id) => match self.returns_blank[*id] {
                        Blank::Dynamic { params } => {
                            let bools = self.bool_arguments.get(site).copied().unwrap_or(0);
                            if params & bools != 0 {
                                Blank::False
                            } else {
                                Blank::Na
                            }
                        }
                        known => known,
                    },
                    None => blank_of(value),
                }
            }
            _ => blank_of(value),
        }
    }

    fn note_condition(&mut self, condition: &Expression, qualifier: Option<Qualifier>) {
        if qualifier == Some(Qualifier::Series) {
            self.series_conditions
                .insert(condition.range().start.offset);
        }
    }

    /// Declares `name` in `scope`.
    fn bind(&mut self, scope: &mut Scope, name: &str, value: Inferred) {
        scope.insert(name.to_owned(), self.variables.len());
        self.variables.push(Variable {
            value,
            depth: self.conditions.len(),
            persistent: false,
            declared: None,
        });
    }

    /// What the variable `name` holds where the checker is reading.
    fn value_of(&self, scope: &Scope, name: &str) -> Option<Inferred> {
        scope.get(name).map(|&at| self.variables[at].value)
    }

    /// The qualifier of `expression`, just inferred as `value`.
    fn qualifier_of(&self, expression: &Expression, value: Inferred) -> Option<Qualifier> {
        match expression {
            Expression::Statement(..) => self.value_qualifier,
            _ if self.calls_a_varying_builtin(expression) => Some(Qualifier::Series),
            _ => value.qualifier(),
        }
    }

    /// Whether a builtin call in `expression` makes it `series`, also where the checker does not
    /// know the call's type (`int(math.random())`, `time("D")`).
    fn calls_a_varying_builtin(&self, expression: &Expression) -> bool {
        match expression {
            // A tuple is several values, which this does not tell apart.
            Expression::Tuple(..) => return false,
            // What the script's own function, or a library's, gives does not follow from what
            // its arguments do.
            Expression::Call { name, .. }
                if !self.callables.declared(name).is_empty()
                    || !name_check::is_builtin_call(name) =>
            {
                return false;
            }
            Expression::MethodCall { name, .. } if !self.callables.declared(name).is_empty() => {
                return false;
            }
            Expression::Call { name, .. }
                if name != "request.security" && builtin_call_varies(name) =>
            {
                return true;
            }
            _ => {}
        }
        children(expression)
            .into_iter()
            .any(|child| self.calls_a_varying_builtin(child))
    }

    /// Reading history makes a variable itself `series` from there on (TradingView), also a
    /// `const` or `simple` one, without a complaint: through operators, not through calls.
    fn raise_read_history(&mut self, read: &Expression, scope: &Scope) {
        match read {
            Expression::Identifier(name, _) => {
                if let Some(&at) = scope.get(name) {
                    let held = &mut self.variables[at].value;
                    *held = held.series();
                }
            }
            Expression::Unary { .. } | Expression::Binary { .. } | Expression::Ternary { .. } => {
                for part in children(read) {
                    self.raise_read_history(part, scope);
                }
            }
            _ => {}
        }
    }

    fn block(&mut self, statements: &[Statement], scope: &Scope) {
        let mut inner = scope.clone();
        self.check_statements(statements, &mut inner);
    }

    fn declare(
        &mut self,
        name: &str,
        annotation: TypeAnnotation,
        type_ref: Option<&TypeRef>,
        expression: &Expression,
        scope: &mut Scope,
    ) {
        // The runtime keeps a list a variable is given, so it is no error here.
        let value = if matches!(expression, Expression::Tuple(..)) {
            self.infer_result(expression, scope);
            Inferred::Unknown(None)
        } else {
            self.infer(expression, scope)
        };
        let mut given = self.qualifier_of(expression, value);
        // A scalar type written over nothing but `na` makes it `simple` (TradingView).
        let written_na = match expression {
            Expression::Literal(Literal::Na, _) => true,
            Expression::Statement(..) => self.value_is_na,
            _ => false,
        };
        if written_na
            && matches!(
                annotation.kind,
                Some(
                    ValueType::Int
                        | ValueType::Float
                        | ValueType::Bool
                        | ValueType::String
                        | ValueType::Color
                )
            )
        {
            given = Some(Qualifier::Simple);
        }
        if let Some(wanted) = annotation.qualifier {
            self.check_qualifier(name, wanted, given, expression.range());
        }
        let mismatched = self.annotation_mismatch(name, type_ref, value, expression.range());
        // A written collection type says what it holds, which its initializer may not show: a call
        // the checker does not type, or `na`.
        let collection = type_ref.filter(|reference| {
            reference.kind == ValueType::Map
                || (matches!(reference.kind, ValueType::Array | ValueType::Matrix)
                    && !reference.arguments.is_empty())
        });
        let enumeration = match type_ref.map(|reference| Ty::from_ref(reference, &self.enums)) {
            Some(ty @ Ty::Enum(_)) => Some(ty),
            _ => Some(self.ty_of(value)).filter(|ty| matches!(ty, Ty::Enum(_))),
        };
        if let Some(ty) = enumeration {
            // As a scalar declared over `na` alone, so an enum is `simple`.
            if written_na {
                given = Some(Qualifier::Simple);
            }
            let typed = self.inferred_of(&ty, annotation.qualifier.or(given));
            self.bind(scope, name, typed);
        } else if let Some(reference) = collection {
            let declared = Ty::from_ref(reference, &self.enums);
            let typed = self.inferred_of(&declared, Some(Qualifier::Series));
            self.bind(scope, name, typed);
        } else if annotation.kind == Some(ValueType::Object)
            || annotation.kind == Some(ValueType::Matrix)
        {
            // Whether a value fits the annotated type is not judged, but a value whose type is
            // known keeps it.
            let kept = match value {
                Inferred::Typed { ty, kind, .. } => Inferred::Typed {
                    ty,
                    kind,
                    qualifier: Some(Qualifier::Series),
                },
                _ => Inferred::Unknown(None),
            };
            self.bind(scope, name, kept);
        } else if let Inferred::Typed { ty, kind, .. } = value {
            let typed = Inferred::Typed {
                ty,
                kind,
                qualifier: Some(Qualifier::Series),
            };
            self.bind(scope, name, typed);
        } else if let Some(declared) = annotation.kind {
            if !mismatched && !fits(value, declared) {
                self.error(
                    "PINE3030",
                    format!(
                        "Cannot assign {} to {} variable '{name}'.",
                        describe(value),
                        value_type_name(declared)
                    ),
                    expression.range(),
                );
            }
            let qualifier = annotation.qualifier.or(given);
            self.bind(scope, name, Inferred::Known(declared, qualifier));
        } else if let Inferred::Known(kind, _) = value {
            let qualifier = annotation.qualifier.or(given);
            self.bind(scope, name, Inferred::Known(kind, qualifier));
        } else {
            let qualifier = annotation.qualifier.or(given);
            self.bind(scope, name, Inferred::Unknown(qualifier));
        }
        if let Some(&at) = scope.get(name) {
            self.variables[at].declared = annotation.qualifier;
        }
    }

    /// Reports a value whose known type cannot be the annotated one: an `array<float>` for an
    /// `int`, a map for an `array<int>`, one user type for another. Returns whether it did.
    /// A scalar for a scalar, and a scalar for an array, are judged by `declare` itself; a part the
    /// checker does not know (`Ty::Any`, an array's element) fits.
    fn annotation_mismatch(
        &mut self,
        name: &str,
        type_ref: Option<&TypeRef>,
        value: Inferred,
        range: SourceRange,
    ) -> bool {
        let Some(reference) = type_ref else {
            return false;
        };
        let declared = Ty::from_ref(reference, &self.enums);
        let judged = match value {
            Inferred::Typed { .. } => true,
            Inferred::Known(..) => matches!(
                declared,
                Ty::Udt(_) | Ty::Enum(_) | Ty::Map(..) | Ty::Matrix(_)
            ),
            Inferred::Na | Inferred::Tuple(_) | Inferred::Unknown(_) => false,
        };
        if !judged {
            return false;
        }
        let given = self.ty_of(value);
        if declared.assignable(&given) {
            return false;
        }
        self.error(
            "PINE3030",
            format!(
                "Cannot assign {} to {} variable '{name}'.",
                given.describe(),
                declared.describe()
            ),
            range,
        );
        true
    }

    fn assign(
        &mut self,
        name: &str,
        op: AssignmentOperator,
        expression: &Expression,
        scope: &Scope,
    ) {
        let value = self.infer(expression, scope);
        let value_qualifier = self.qualifier_of(expression, value);
        let Some(&at) = scope.get(name) else {
            return;
        };
        let target = self.variables[at].value;
        if let declared @ Ty::Map(..) = self.ty_of(target) {
            let given = self.ty_of(value);
            if !declared.assignable(&given) {
                self.error(
                    "PINE3032",
                    format!(
                        "Cannot assign {} to {} variable '{name}'.",
                        given.describe(),
                        declared.describe()
                    ),
                    expression.range(),
                );
            }
            return;
        }
        let (kind, held) = match target {
            Inferred::Known(kind, held) => (Some(kind), held),
            Inferred::Unknown(held) => (None, held),
            _ => return,
        };
        let mut result = value;
        if let AssignmentOperator::Compound(underlying) = op
            && kind.is_some()
        {
            result = self.binary(
                underlying,
                target,
                value,
                expression.range(),
                expression.range(),
                expression.range(),
            );
        }
        if let Some(kind) = kind
            && !fits(result, kind)
        {
            self.error(
                "PINE3032",
                format!(
                    "Cannot assign {} to {} variable '{name}'.",
                    describe(result),
                    value_type_name(kind)
                ),
                expression.range(),
            );
        }
        let variable = &self.variables[at];
        let raised = self.conditions[variable.depth..]
            .iter()
            .copied()
            .fold(value_qualifier, join_qualifiers);
        if let Some(wanted) = variable.declared {
            self.check_qualifier(name, wanted, raised, expression.range());
            return;
        }
        let mut qualifier = join_qualifiers(held, raised);
        // A `var` or `varip` that is assigned to is no longer `const`.
        if variable.persistent && qualifier == Some(Qualifier::Constant) {
            qualifier = Some(Qualifier::Simple);
        }
        self.variables[at].value = match kind {
            Some(kind) => Inferred::Known(kind, qualifier),
            None => Inferred::Unknown(qualifier),
        };
    }

    fn check_qualifier(
        &mut self,
        name: &str,
        wanted: Qualifier,
        given: Option<Qualifier>,
        range: SourceRange,
    ) {
        if let Some(actual) = given
            && actual > wanted
        {
            self.error(
                "PINE3031",
                format!(
                    "Cannot assign a {} value to a {} variable '{name}'.",
                    describe_qualifier(actual),
                    describe_qualifier(wanted)
                ),
                range,
            );
        }
    }

    fn error(&mut self, code: &str, message: String, range: SourceRange) {
        self.diagnostics.push(Diagnostic::error(
            code,
            DiagnosticCategory::Semantic,
            message,
            range,
        ));
    }

    // MARK: Expressions

    /// The value of `expression`, for a place that holds one value: an operand, an argument, a
    /// declaration. A builtin that returns a tuple is an error there, as it is on TradingView.
    fn infer(&mut self, expression: &Expression, scope: &Scope) -> Inferred {
        let value = self.infer_result(expression, scope);
        let Inferred::Tuple(arity) = value else {
            return value;
        };
        let message = if matches!(expression, Expression::Tuple(..)) {
            "A tuple is no value: `[…]` can only end a block whose names a tuple declaration takes."
                .to_owned()
        } else {
            let names = ["a", "b", "c", "d"][..arity.min(4)].join(", ");
            let callee = callee(expression);
            format!(
                "{callee} returns {arity} values, which one variable or operand cannot hold: bind them together, as in `[{names}] = {callee}(…)`."
            )
        };
        self.error("PINE3069", message, expression.range());
        Inferred::Unknown(None)
    }

    /// What `expression` evaluates to, a tuple included: for the places that take one, which are a
    /// tuple declaration, a statement of its own (a function's last one returns it) and the
    /// expression `request.security` evaluates.
    fn infer_result(&mut self, expression: &Expression, scope: &Scope) -> Inferred {
        match expression {
            Expression::Literal(value, _) => match value {
                Literal::Int(_) => Inferred::Known(ValueType::Int, Some(Qualifier::Constant)),
                Literal::Float(_) => Inferred::Known(ValueType::Float, Some(Qualifier::Constant)),
                Literal::Bool(_) => Inferred::Known(ValueType::Bool, Some(Qualifier::Constant)),
                Literal::String(_) => Inferred::Known(ValueType::String, Some(Qualifier::Constant)),
                Literal::Color(_) => Inferred::Known(ValueType::Color, Some(Qualifier::Constant)),
                Literal::Na => Inferred::Na,
            },
            Expression::Identifier(name, range) => {
                if let Some(value) = self.value_of(scope, name) {
                    value
                } else if let Some(value) = self.field_path(name, scope) {
                    value
                } else if self.is_type(name, *range) {
                    self.inferred_of(&Ty::Udt(name.clone()), None)
                } else if let Some(member) = self.enum_member(name, *range) {
                    member
                } else {
                    self.builtin_identifier(name)
                }
            }
            Expression::Unary { op, operand, range } => {
                let operand_inferred = self.infer(operand, scope);
                self.unary(*op, operand_inferred, *range)
            }
            Expression::Binary {
                lhs,
                op,
                rhs,
                range,
                ..
            } => {
                let a = self.infer(lhs, scope);
                let b = self.infer(rhs, scope);
                self.binary(*op, a, b, lhs.range(), rhs.range(), *range)
            }
            Expression::Ternary {
                condition,
                when_true,
                when_false,
                ..
            } => {
                let test = self.infer(condition, scope);
                let a = self.infer(when_true, scope);
                let b = self.infer(when_false, scope);
                self.require_bool(test, "Ternary condition", condition.range());
                if matches!(test, Inferred::Unknown(_)) {
                    let branches = max_qualifier(a.qualifier(), b.qualifier());
                    return Inferred::Unknown(max_qualifier(test.qualifier(), branches));
                }
                unify(a, b, test.qualifier())
            }
            Expression::Call {
                name,
                arguments,
                type_arguments,
                site,
                range,
                ..
            } => {
                if let Some([key, value]) = type_arguments.as_deref() {
                    for argument in arguments {
                        self.infer(&argument.value, scope);
                    }
                    if !arguments.is_empty() {
                        self.error(
                            "PINE3072",
                            "`map.new<K, V>()` takes no arguments.".into(),
                            *range,
                        );
                    }
                    let ty = Ty::Map(
                        Box::new(Ty::from_ref(key, &self.enums)),
                        Box::new(Ty::from_ref(value, &self.enums)),
                    );
                    self.inferred_of(&ty, Some(Qualifier::Series))
                } else {
                    let result = self.call(name, arguments, *site, scope, *range);
                    match type_arguments.as_deref() {
                        Some([element]) => {
                            let element = Ty::from_ref(element, &self.enums);
                            let ty = Ty::Matrix(Box::new(element));
                            self.inferred_of(&ty, Some(Qualifier::Series))
                        }
                        _ => result,
                    }
                }
            }
            Expression::History { base, offset, .. } => {
                let value = self.infer(base, scope);
                self.infer(offset, scope);
                if let Expression::Identifier(_, name) = base.as_ref()
                    && matches!(self.ty_of(value), Ty::Udt(_) | Ty::Enum(_))
                {
                    self.user_type_histories.insert(name.start.offset);
                }
                self.raise_read_history(base, scope);
                if let Inferred::Known(kind, _) = value {
                    return Inferred::Known(kind, Some(Qualifier::Series));
                }
                Inferred::Unknown(Some(Qualifier::Series))
            }
            Expression::Tuple(items, range) => {
                let values: Vec<Inferred> =
                    items.iter().map(|item| self.infer(item, scope)).collect();
                let blank =
                    Blank::tuple(values.iter().map(|value| blank_of(*value) == Blank::False));
                if blank != Blank::Na {
                    self.blanks.insert(range.start.offset, blank);
                }
                Inferred::Tuple(items.len())
            }
            Expression::Member { base, name, .. } => {
                let base = self.infer(base, scope);
                let ty = self.ty_of(base);
                match self.field_type(&ty, name) {
                    Some(field) => self.inferred_of(&field, Some(Qualifier::Series)),
                    None => Inferred::Unknown(None),
                }
            }
            Expression::MethodCall {
                receiver,
                name,
                arguments,
                site,
                range,
                ..
            } => {
                let receiver = self.infer(receiver, scope);
                let values: Vec<Inferred> = arguments
                    .iter()
                    .map(|argument| self.infer(&argument.value, scope))
                    .collect();
                self.method_call(receiver, false, name, arguments, &values, *site, *range)
            }
            Expression::Statement(statement, _) => {
                self.block(std::slice::from_ref(statement.as_ref()), scope);
                // An enum stays one, so that `:=` cannot raise what it lands in.
                if let Some((ty, lines)) = self.value_enum.take() {
                    // Lines that are not all `const` say the qualifier alone: what decides
                    // between them does not count (TradingView).
                    if lines != Some(Qualifier::Constant) {
                        self.value_qualifier = lines;
                    }
                    return self.inferred_of(&ty, self.value_qualifier);
                }
                // Only a bool is named here: it is what changes how an empty value reads.
                if self.gives == Blank::False {
                    Inferred::Known(ValueType::Bool, self.value_qualifier)
                } else {
                    Inferred::Unknown(self.value_qualifier)
                }
            }
        }
    }

    // MARK: Operators

    /// The type of a value that is a user type's object, an enum's field or a collection: what no
    /// condition takes, and no operator but an enum's `==` and `!=`.
    fn structured(&self, value: Inferred) -> Option<Ty> {
        let ty = match value {
            Inferred::Typed { ty, .. } => self.types.get(ty).clone(),
            Inferred::Known(ValueType::Array | ValueType::Matrix | ValueType::Map, _) => {
                self.ty_of(value)
            }
            _ => return None,
        };
        matches!(
            ty,
            Ty::Udt(_) | Ty::Enum(_) | Ty::Array(_) | Ty::Matrix(_) | Ty::Map(..)
        )
        .then_some(ty)
    }

    fn require_bool(&mut self, value: Inferred, what: &str, range: SourceRange) {
        if let Some(ty) = self.structured(value) {
            self.error(
                "PINE3033",
                format!("{what} must be bool, got {}.", ty.describe()),
                range,
            );
            return;
        }
        if let Inferred::Known(kind, _) = value
            && kind != ValueType::Bool
        {
            self.error(
                "PINE3033",
                format!("{what} must be bool, got {}.", value_type_name(kind)),
                range,
            );
        }
    }

    fn unary(&mut self, op: UnaryOperator, operand: Inferred, range: SourceRange) -> Inferred {
        // `not` gives a bool whatever it is applied to, also to what is not known yet.
        if op == UnaryOperator::Not {
            self.require_bool(operand, "Operand of 'not'", range);
            return Inferred::Known(ValueType::Bool, operand.qualifier());
        }
        if let Some(ty) = self.structured(operand) {
            let symbol = if op == UnaryOperator::Negate {
                "-"
            } else {
                "+"
            };
            self.error(
                "PINE3034",
                format!(
                    "Operator '{symbol}' cannot be applied to {}.",
                    ty.describe()
                ),
                range,
            );
            return Inferred::Unknown(None);
        }
        let Some(kind) = operand.kind() else {
            return Inferred::Unknown(operand.qualifier());
        };
        if !is_numeric(kind) {
            let symbol = if op == UnaryOperator::Negate {
                "-"
            } else {
                "+"
            };
            self.error(
                "PINE3034",
                format!(
                    "Operator '{symbol}' cannot be applied to {}.",
                    value_type_name(kind)
                ),
                range,
            );
            return Inferred::Unknown(None);
        }
        operand
    }

    fn binary(
        &mut self,
        op: BinaryOperator,
        a: Inferred,
        b: Inferred,
        left: SourceRange,
        right: SourceRange,
        range: SourceRange,
    ) -> Inferred {
        let equality = matches!(op, BinaryOperator::Equal | BinaryOperator::NotEqual);
        let refused = [a, b].into_iter().find_map(|value| {
            self.structured(value)
                .filter(|ty| !(equality && matches!(ty, Ty::Enum(_))))
        });
        if let Some(ty) = refused {
            self.error(
                "PINE3034",
                format!(
                    "Operator '{}' cannot be applied to {}.",
                    op.symbol(),
                    ty.describe()
                ),
                range,
            );
            return if op.is_comparison() || matches!(op, BinaryOperator::And | BinaryOperator::Or) {
                Inferred::Known(ValueType::Bool, None)
            } else {
                Inferred::Unknown(None)
            };
        }
        if op.is_comparison() && (a == Inferred::Na || b == Inferred::Na) {
            return Inferred::Known(ValueType::Bool, Some(Qualifier::Series));
        }
        let (Some(x), Some(y)) = (a.kind(), b.kind()) else {
            // A comparison, `and` and `or` give a bool whatever their operands are, also when one
            // is not known yet: it is what makes a last line of one read false, not na, when empty.
            if op.is_comparison() || matches!(op, BinaryOperator::And | BinaryOperator::Or) {
                if !op.is_comparison() {
                    let symbol = op.symbol();
                    self.require_bool(a, &format!("Operand of '{symbol}'"), left);
                    self.require_bool(b, &format!("Operand of '{symbol}'"), right);
                }
                return Inferred::Known(
                    ValueType::Bool,
                    max_qualifier(a.qualifier(), b.qualifier()),
                );
            }
            return Inferred::Unknown(max_qualifier(a.qualifier(), b.qualifier()));
        };
        let qualifier = max_qualifier(a.qualifier(), b.qualifier());

        match op {
            BinaryOperator::And | BinaryOperator::Or => {
                let symbol = op.symbol();
                self.require_bool(a, &format!("Operand of '{symbol}'"), left);
                self.require_bool(b, &format!("Operand of '{symbol}'"), right);
                return Inferred::Known(ValueType::Bool, qualifier);
            }
            BinaryOperator::Equal | BinaryOperator::NotEqual => {
                if x == y || (is_numeric(x) && is_numeric(y)) {
                    return Inferred::Known(ValueType::Bool, qualifier);
                }
            }
            BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => {
                if is_numeric(x) && is_numeric(y) {
                    return Inferred::Known(ValueType::Bool, qualifier);
                }
            }
            BinaryOperator::Add => {
                if x == ValueType::String && y == ValueType::String {
                    return Inferred::Known(ValueType::String, qualifier);
                }
                if is_numeric(x) && is_numeric(y) {
                    let kind = if x == ValueType::Int && y == ValueType::Int {
                        ValueType::Int
                    } else {
                        ValueType::Float
                    };
                    return Inferred::Known(kind, qualifier);
                }
            }
            BinaryOperator::Subtract | BinaryOperator::Multiply | BinaryOperator::Modulo => {
                if is_numeric(x) && is_numeric(y) {
                    let kind = if x == ValueType::Int && y == ValueType::Int {
                        ValueType::Int
                    } else {
                        ValueType::Float
                    };
                    return Inferred::Known(kind, qualifier);
                }
            }
            BinaryOperator::Divide => {
                if is_numeric(x) && is_numeric(y) {
                    // Two ints may divide to an int in what TradingView accepts.
                    return if x == ValueType::Int && y == ValueType::Int {
                        Inferred::Unknown(qualifier)
                    } else {
                        Inferred::Known(ValueType::Float, qualifier)
                    };
                }
            }
            BinaryOperator::Power => {
                if is_numeric(x) && is_numeric(y) {
                    return Inferred::Known(ValueType::Float, qualifier);
                }
            }
        }
        self.error(
            "PINE3034",
            format!(
                "Operator '{}' cannot be applied to {} and {}.",
                op.symbol(),
                value_type_name(x),
                value_type_name(y)
            ),
            range,
        );
        Inferred::Unknown(None)
    }

    // MARK: Calls

    fn call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        site: usize,
        scope: &Scope,
        range: SourceRange,
    ) -> Inferred {
        let values: Vec<Inferred> = arguments
            .iter()
            .enumerate()
            .map(|(position, argument)| {
                // A list in brackets (`options = […]`) is an argument's own syntax.
                if evaluates_expression(name, position, argument)
                    || matches!(argument.value, Expression::Tuple(..))
                {
                    self.infer_result(&argument.value, scope)
                } else {
                    self.infer(&argument.value, scope)
                }
            })
            .collect();
        for argument in arguments {
            if let Expression::Identifier(written, range) = &argument.value
                && !scope.contains_key(written)
                && self.is_type(written, *range)
            {
                let message = format!("'{written}' is a type, not a value to pass.");
                self.error("PINE3033", message, *range);
            }
        }
        self.note_bool_arguments(site, None, arguments, &values);
        // `levels.push(x)` reads as one dotted name: a variable (or a builtin series) and a method.
        if let Some((path, member)) = name.rsplit_once('.') {
            // A variable named like a namespace (`timeframe.change(timeframe)` with a `timeframe`
            // parameter) does not hide the namespace's function: a method it could be would have to
            // be declared by the script.
            let builtin = registry::is_function(name) && self.callables.declared(member).is_empty();
            // `T.new` is the type's constructor even where a variable is called `T` too.
            let constructs = matches!(member, "new" | "copy") && self.is_type(path, range);
            if !builtin
                && !constructs
                && let Some(receiver) = self.receiver_value(path, member, scope)
            {
                let parameter = self.untyped_parameters.contains(path);
                return self
                    .method_call(receiver, parameter, member, arguments, &values, site, range);
            }
            if !self.callables.declared(member).is_empty() {
                return Inferred::Unknown(None);
            }
        }
        let (written, marked) = builtin_overloads::split(name);
        if !self.callables.declared(written).is_empty() {
            if !marked && !symbol_catalog::is_function(written) {
                return self.plain_call(name, arguments, &values, site, range);
            }
            if let Some(result) = self.overload_of_builtin(written, arguments, &values, site, range)
            {
                return result;
            }
        }
        if let Some(object) = name.strip_suffix(".new")
            && self.is_type(object, range)
        {
            self.check_constructor(object, arguments, range);
            let ty = Ty::Udt(object.to_owned());
            return self.inferred_of(&ty, Some(Qualifier::Series));
        }
        if let Some(kind) = builtin_types::input_result(name) {
            if name != "input.source" {
                self.check_input_default(name, arguments, &values);
            }
            return Inferred::Known(
                kind,
                if name == "input.source" {
                    Some(Qualifier::Series)
                } else {
                    Some(Qualifier::Input)
                },
            );
        }
        if name == "input.enum" {
            let ty = builtin_types::given(arguments, &values, "defval", 0)
                .map_or(Ty::Any, |value| self.ty_of(*value));
            return match ty {
                Ty::Any => Inferred::Unknown(Some(Qualifier::Input)),
                ty => self.inferred_of(&ty, Some(Qualifier::Input)),
            };
        }
        if name == "request.security"
            && let Some((_, (argument, value))) = arguments
                .iter()
                .zip(&values)
                .enumerate()
                .find(|(position, (argument, _))| evaluates_expression(name, *position, argument))
        {
            let blank = self.value_blank(&argument.value, *value);
            if blank != Blank::Na {
                self.request_blanks.insert(site, blank);
            }
            if blank == Blank::False {
                let across = value.qualifier().map(|qualifier| match qualifier {
                    Qualifier::Constant => qualifier,
                    _ => Qualifier::Series,
                });
                return Inferred::Known(ValueType::Bool, across.or(Some(Qualifier::Series)));
            }
            // A `const` expression comes back `const`, anything else `series` (TradingView).
            if name == "request.security" && !matches!(value, Inferred::Tuple(_)) {
                return Inferred::Unknown(value.qualifier().map(|qualifier| match qualifier {
                    Qualifier::Constant => qualifier,
                    _ => Qualifier::Series,
                }));
            }
        }
        if name == "alert" || name == "alertcondition" {
            self.check_alert_message(name, arguments, &values, range);
        }
        let mut qualifier = Some(Qualifier::Constant);
        for value in &values {
            qualifier = max_qualifier(qualifier, value.qualifier());
        }
        // `ta.*`, `time()`, `math.random()` and the like change whatever they are given.
        if builtin_call_varies(name) {
            qualifier = Some(Qualifier::Series);
        }
        if let Some(arity) = builtin_types::tuple_arity(name) {
            return Inferred::Tuple(arity);
        }
        if name == "array.from" {
            self.check_array_elements(arguments, &values);
        }
        // A matrix built from a bool is typed, so what is read from it is a bool.
        if name == "matrix.new"
            && builtin_types::given(arguments, &values, "initial_value", 2)
                .and_then(|value| value.kind())
                == Some(ValueType::Bool)
        {
            let ty = Ty::Matrix(Box::new(Ty::Scalar(ValueType::Bool)));
            return self.inferred_of(&ty, Some(Qualifier::Series));
        }
        match name {
            "plot" => {
                self.check_plot_linestyle(arguments, &values);
                return self.inferred_of(&Ty::Plot, Some(Qualifier::Series));
            }
            "hline" => return self.inferred_of(&Ty::Hline, Some(Qualifier::Series)),
            "fill" => self.check_fill(arguments, &values, site),
            _ => {}
        }
        let result = builtin_types::call(name, arguments, &values, qualifier);
        if name == "nz" && result.kind() == Some(ValueType::Int) {
            self.int_nz.insert(site);
        }
        if let Some(member) = name.strip_prefix("map.")
            && let Some((map, written)) = values.split_first()
        {
            let receiver = self.ty_of(*map);
            self.check_map_write(&receiver, member, written, range);
        }
        self.refine_collection(name, &values, result)
    }

    // MARK: Types

    /// The type of an inferred value as a `Ty`; `Any` where the checker does not know it.
    fn ty_of(&self, value: Inferred) -> Ty {
        match value {
            Inferred::Known(ValueType::Array, _) => Ty::Array(Box::new(Ty::Any)),
            Inferred::Known(ValueType::Matrix, _) => Ty::Matrix(Box::new(Ty::Any)),
            Inferred::Known(ValueType::Map, _) => Ty::Map(Box::new(Ty::Any), Box::new(Ty::Any)),
            Inferred::Known(ValueType::Object, _) => Ty::Any,
            Inferred::Known(kind, _) => Ty::Scalar(kind),
            Inferred::Typed { ty, .. } => self.types.get(ty).clone(),
            Inferred::Na | Inferred::Tuple(_) | Inferred::Unknown(_) => Ty::Any,
        }
    }

    /// The inferred value of type `ty`. A scalar stays a plain `Known`, as it always was.
    fn inferred_of(&mut self, ty: &Ty, qualifier: Option<Qualifier>) -> Inferred {
        match ty {
            Ty::Any => Inferred::Unknown(None),
            Ty::Scalar(kind) => Inferred::Known(*kind, qualifier),
            Ty::Array(_) => Inferred::Typed {
                ty: self.types.intern(ty.clone()),
                kind: Some(ValueType::Array),
                qualifier,
            },
            Ty::Matrix(_) | Ty::Map(..) | Ty::Udt(_) | Ty::Enum(_) | Ty::Plot | Ty::Hline => {
                Inferred::Typed {
                    ty: self.types.intern(ty.clone()),
                    kind: None,
                    qualifier,
                }
            }
        }
    }

    /// The type of `field` in a user type the script declares.
    fn field_type(&self, ty: &Ty, field: &str) -> Option<Ty> {
        let Ty::Udt(name) = ty else {
            return None;
        };
        self.udts
            .get(name)?
            .iter()
            .find(|(candidate, _)| candidate == field)
            .map(|(_, ty)| ty.clone())
    }

    /// Whether `name` is the script's own type at `range`.
    fn is_type(&self, name: &str, range: SourceRange) -> bool {
        self.udts.contains_key(name) && self.is_declared(name, range)
    }

    /// Whether `name` is the script's own enum at `range`.
    fn is_enum(&self, name: &str, range: SourceRange) -> bool {
        self.enums.contains(name) && self.is_declared(name, range)
    }

    fn is_declared(&self, name: &str, range: SourceRange) -> bool {
        self.declared_at
            .get(name)
            .is_some_and(|at| *at <= range.start.offset)
    }

    /// `zone.top`, `this.items`: a variable and the fields read through it. None when the head of
    /// the path is not a variable.
    fn field_path(&mut self, path: &str, scope: &Scope) -> Option<Inferred> {
        let (head, rest) = path.split_once('.')?;
        let mut ty = self.ty_of(self.value_of(scope, head)?);
        for field in rest.split('.') {
            let Some(next) = self.field_type(&ty, field) else {
                return Some(Inferred::Unknown(None));
            };
            ty = next;
        }
        Some(self.inferred_of(&ty, Some(Qualifier::Series)))
    }

    /// What `Name.member` of one of the script's enums holds.
    fn enum_member(&mut self, path: &str, range: SourceRange) -> Option<Inferred> {
        let (name, _) = path.split_once('.')?;
        self.is_enum(name, range)
            .then(|| self.inferred_of(&Ty::Enum(name.to_owned()), Some(Qualifier::Constant)))
    }

    /// The enum `value` is one of, if it is, with its qualifier.
    fn enum_of(&self, value: Inferred) -> Option<(Ty, Option<Qualifier>)> {
        match value {
            Inferred::Typed { ty, qualifier, .. } => Some(self.types.get(ty))
                .filter(|ty| matches!(ty, Ty::Enum(_)))
                .map(|ty| (ty.clone(), qualifier)),
            _ => None,
        }
    }

    /// What a builtin variable holds.
    fn builtin_identifier(&mut self, name: &str) -> Inferred {
        match builtin_types::collection(name) {
            Some(ty) => self.inferred_of(&ty, Some(Qualifier::Series)),
            None => builtin_types::identifier(name),
        }
    }

    /// What a method is called on, given the path before the method name: a variable, a field path
    /// or a builtin variable such as `close` or `table.all`. None when the path is none of those (a namespace such
    /// as `ta`).
    fn receiver_value(&mut self, path: &str, member: &str, scope: &Scope) -> Option<Inferred> {
        if let Some(value) = self.value_of(scope, path) {
            return Some(value);
        }
        if let Some(value) = self.field_path(path, scope) {
            return Some(value);
        }
        // A dotted builtin such as `strategy.closedtrades` can also be a namespace of functions:
        // its members are not methods when the whole name is one of them.
        if path.contains('.') && registry::is_function(&format!("{path}.{member}")) {
            return None;
        }
        match self.builtin_identifier(path) {
            Inferred::Unknown(_) => None,
            known => Some(known),
        }
    }

    /// Checks a `fill()` call's handles and notes whether its colours are all `const`.
    ///
    /// The handles are two plots or two hlines, never one of each (CE10123 on TradingView). Which
    /// of the two it asks for follows the form the call is written in: the parameter names, else
    /// whether the handles agree, else the third argument (a gradient is a form of plots).
    ///
    /// The colours' qualifier decides how a band between hlines is drawn: a `const` one belongs to
    /// no bar, while an `input`, `simple` or `series` one is drawn bar by bar, even when it holds
    /// the same value throughout (measured on TradingView).
    fn check_fill(&mut self, arguments: &[Argument], values: &[Inferred], site: usize) {
        let named = |wanted: &[&str]| {
            arguments.iter().any(|argument| {
                argument
                    .name
                    .as_deref()
                    .is_some_and(|name| wanted.contains(&name))
            })
        };
        let positional = |index: usize| {
            arguments
                .iter()
                .zip(values)
                .filter(|(argument, _)| argument.name.is_none())
                .nth(index)
        };
        let handle = |slot: usize| {
            let names = [format!("plot{}", slot + 1), format!("hline{}", slot + 1)];
            arguments
                .iter()
                .zip(values)
                .find(|(argument, _)| {
                    argument
                        .name
                        .as_ref()
                        .is_some_and(|name| names.contains(name))
                })
                .or_else(|| positional(slot))
                .map(|(argument, value)| (self.ty_of(*value), argument.value.range()))
        };
        let gradient = named(&["top_value"])
            || positional(2).is_some_and(|(_, value)| {
                matches!(value.kind(), Some(ValueType::Int | ValueType::Float))
            });
        let handles = [handle(0), handle(1)];
        let hlines = named(&["hline1", "hline2"])
            || matches!(handles[0], Some((Ty::Hline, _)))
            || (!named(&["plot1", "plot2"]) && matches!(handles[1], Some((Ty::Hline, _))));
        self.fill_forms
            .insert(site, FillForm::new(gradient, hlines));
        // The colour (or a gradient's two values and two colours) by position, after the handles.
        let colors = if gradient { 2..6 } else { 2..3 };
        let constant = colors
            .filter_map(&positional)
            .chain(arguments.iter().zip(values).filter(|(argument, _)| {
                argument.name.as_deref().is_some_and(|name| {
                    [
                        "color",
                        "top_value",
                        "bottom_value",
                        "top_color",
                        "bottom_color",
                    ]
                    .contains(&name)
                })
            }))
            .all(|(_, value)| value.qualifier() == Some(Qualifier::Constant));
        if constant {
            self.constant_fills.insert(site);
        } else {
            self.constant_fills.remove(&site);
        }
        let expected = if named(&["hline1", "hline2"]) {
            Ty::Hline
        } else if named(&["plot1", "plot2", "show_last"]) {
            Ty::Plot
        } else {
            match &handles {
                [Some((first, _)), Some((second, _))] if first == second => return,
                _ => {}
            }
            if gradient { Ty::Plot } else { Ty::Hline }
        };
        let wrong = handles.into_iter().enumerate().find_map(|(slot, handle)| {
            let (given, range) = handle?;
            (matches!(given, Ty::Plot | Ty::Hline) && given != expected)
                .then_some((slot, given, range))
        });
        if let Some((slot, given, range)) = wrong {
            let (given, expected) = (given.describe(), expected.describe());
            let message = format!(
                "Cannot call \"fill\" with argument \"{expected}{}\". An argument of \"{given}\" type was used but a \"{expected}\" is expected.",
                slot + 1
            );
            self.error("CE10123", message, range);
        }
    }

    /// `array.from` takes its element type from its arguments, so no written template names it:
    /// refuses a collection there, as the parser does in one (TradingView refuses the argument's
    /// type).
    fn check_array_elements(&mut self, arguments: &[Argument], values: &[Inferred]) {
        for (index, (argument, value)) in arguments.iter().zip(values).enumerate() {
            let ty = self.ty_of(*value);
            if matches!(ty, Ty::Array(_) | Ty::Matrix(_) | Ty::Map(..)) {
                let message = format!(
                    "Cannot call \"array.from\" with argument \"arg_{index}\". An argument of \"{}\" type was used, and an array cannot hold a collection. Create a user-defined type with that collection as a field and use it instead.",
                    ty.describe()
                );
                self.error("CE10123", message, argument.value.range());
            }
        }
    }

    /// Gives `array.new_float` and `array.from` the element type they carry, and routes a builtin
    /// collection function (`array.copy(a)`, `map.copy(m)`) through the same result rule as its
    /// method form (`a.copy()`, `m.copy()`).
    fn refine_collection(&mut self, name: &str, values: &[Inferred], result: Inferred) -> Inferred {
        if let Some((namespace, member)) = name.split_once('.')
            && let Some(first) = values.first()
        {
            let receiver = self.ty_of(*first);
            if let Some(typed) = self.collection_result(namespace, member, &receiver, &values[1..])
            {
                return typed;
            }
        }
        let element = if let Some(element) = name.strip_prefix("array.new_") {
            Some(match element {
                "int" => Ty::Scalar(ValueType::Int),
                "float" => Ty::Scalar(ValueType::Float),
                "bool" => Ty::Scalar(ValueType::Bool),
                "string" => Ty::Scalar(ValueType::String),
                "color" => Ty::Scalar(ValueType::Color),
                "line" => Ty::Scalar(ValueType::Line),
                "label" => Ty::Scalar(ValueType::Label),
                "box" => Ty::Scalar(ValueType::Box),
                "table" => Ty::Scalar(ValueType::Table),
                "linefill" => Ty::Scalar(ValueType::Linefill),
                "polyline" => Ty::Scalar(ValueType::Polyline),
                object if self.udts.contains_key(object) => Ty::Udt(object.to_owned()),
                _ => Ty::Any,
            })
        } else if name == "array.from" {
            // One float among numbers makes a float array.
            let float = values
                .iter()
                .any(|value| value.kind() == Some(ValueType::Float));
            values.first().map(|first| match self.ty_of(*first) {
                Ty::Scalar(ValueType::Int) if float => Ty::Scalar(ValueType::Float),
                first => first,
            })
        } else if name == "str.split" {
            Some(Ty::Scalar(ValueType::String))
        } else {
            None
        };
        match element {
            Some(element) => {
                let qualifier = result.qualifier();
                self.inferred_of(&Ty::Array(Box::new(element)), qualifier)
            }
            None => result,
        }
    }

    /// What a builtin member of a collection returns, from the type of the collection it is called
    /// on: the one rule behind both `array.get(a, 0)` and `a.get(0)`. None when the checker does not
    /// type the result.
    fn collection_result(
        &mut self,
        namespace: &str,
        member: &str,
        receiver: &Ty,
        operands: &[Inferred],
    ) -> Option<Inferred> {
        let int = Ty::Scalar(ValueType::Int);
        let ty = match (namespace, receiver, member) {
            // The same members as `builtin_types` names, called on the collection.
            ("array", Ty::Array(_), "includes" | "every" | "some")
            | ("map", Ty::Map(..), "contains") => Ty::Scalar(ValueType::Bool),
            // Places in an array are ints, whatever it holds.
            (
                "array",
                Ty::Array(_),
                "indexof"
                | "lastindexof"
                | "binary_search"
                | "binary_search_leftmost"
                | "binary_search_rightmost",
            ) => int,
            // What is worked out from ints is an int to TradingView, an average too
            // (`translate_light`, 2026-12-30).
            (
                "array",
                Ty::Array(element),
                "sum"
                | "min"
                | "max"
                | "median"
                | "mode"
                | "range"
                | "avg"
                | "stdev"
                | "variance"
                | "percentile_nearest_rank"
                | "percentile_linear_interpolation"
                | "percentrank",
            )
            | (
                "matrix",
                Ty::Matrix(element),
                "min" | "max" | "avg" | "median" | "mode" | "trace" | "det",
            ) if **element == int => int,
            ("array", Ty::Array(element), "abs" | "standardize") if **element == int => {
                receiver.clone()
            }
            // With a second matrix, both must hold ints; a float scalar leaves an int matrix one.
            ("matrix", Ty::Matrix(element), "sum" | "diff" | "mult" | "pow")
                if **element == int =>
            {
                match self.ty_of(*operands.first()?) {
                    Ty::Matrix(other) if *other == int => receiver.clone(),
                    Ty::Scalar(ValueType::Int | ValueType::Float) => receiver.clone(),
                    Ty::Array(other) if member == "mult" && *other == int => Ty::Array(other),
                    _ => return None,
                }
            }
            ("matrix", Ty::Matrix(_), member) if member.starts_with("is_") => {
                Ty::Scalar(ValueType::Bool)
            }
            // A matrix or map gives what it holds, singly or as arrays and matrices of it.
            ("matrix", Ty::Matrix(element), "get")
            | ("map", Ty::Map(_, element), "get" | "put" | "remove") => (**element).clone(),
            ("matrix", Ty::Matrix(element), "row" | "col" | "remove_row" | "remove_col") => {
                Ty::Array(element.clone())
            }
            (
                "array",
                Ty::Array(element),
                "get" | "first" | "last" | "pop" | "shift" | "remove",
            ) => (**element).clone(),
            ("array", Ty::Array(_), "copy" | "slice")
            | ("map", Ty::Map(..), "copy")
            | ("matrix", Ty::Matrix(_), "copy" | "submatrix" | "transpose") => receiver.clone(),
            _ => return None,
        };
        Some(self.inferred_of(&ty, Some(Qualifier::Series)))
    }

    // MARK: User callables

    fn given(
        &self,
        receiver: Option<Inferred>,
        arguments: &[Argument],
        values: &[Inferred],
    ) -> Vec<Given> {
        receiver
            .into_iter()
            .map(|receiver| Given {
                label: None,
                ty: self.ty_of(receiver),
                qualifier: receiver.qualifier(),
            })
            .chain(arguments.iter().zip(values).map(|(argument, value)| Given {
                label: argument.name.clone(),
                ty: self.ty_of(*value),
                qualifier: value.qualifier(),
            }))
            .collect()
    }

    /// What a call to callable `id` evaluates to. A scalar's qualifier is not carried over: it
    /// depends on the arguments.
    fn select(&mut self, id: usize, site: usize, range: SourceRange) -> Inferred {
        self.resolutions.insert(site, id);
        if let Some(from) = self.current {
            self.edges.push((from, id, range));
        }
        self.read_unsettled |= !self.settled[id];
        match self.returns[id] {
            Inferred::Known(kind, _) => Inferred::Known(kind, None),
            other => other,
        }
    }

    /// `T.new(…)` gives each field of `T` at most one value, by position or by name.
    fn check_constructor(&mut self, object: &str, arguments: &[Argument], range: SourceRange) {
        let fields = &self.udts[object];
        let mut given = vec![false; fields.len()];
        let fits = arguments.iter().enumerate().all(|(position, argument)| {
            let slot = match &argument.name {
                Some(label) => fields.iter().position(|(name, _)| name == label),
                None => Some(position),
            };
            slot.and_then(|slot| given.get_mut(slot))
                .is_some_and(|taken| !std::mem::replace(taken, true))
        });
        if !fits {
            let message = format!("Wrong number or names of arguments for '{object}.new'.");
            self.error("PINE3066", message, range);
        }
    }

    /// `name(a, b)` where `name` is declared by the script.
    fn plain_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        values: &[Inferred],
        site: usize,
        range: SourceRange,
    ) -> Inferred {
        // A name declared once can only mean that declaration, so a call from its own body is
        // recursion whether or not its arguments fit.
        if let [only] = self.callables.declared(name)
            && let Some(from) = self.current
        {
            self.edges.push((from, *only, range));
        }
        let given = self.given(None, arguments, values);
        match self.callables.resolve(name, &given, false) {
            Resolution::Selected(id) => self.select(id, site, range),
            Resolution::Dynamic(ids) => {
                self.candidates.insert(site, ids);
                Inferred::Unknown(None)
            }
            Resolution::Ambiguous(ids) => {
                self.ambiguous(name, &ids, range);
                Inferred::Unknown(None)
            }
            Resolution::NoFit(reasons) => {
                let only_methods = !reasons.is_empty()
                    && reasons
                        .iter()
                        .all(|(id, _)| self.callables.get(*id).kind == FunctionKind::Method);
                // Arguments no declaration's parameters can hold are certain to be refused (a
                // type the checker judged may not be), unless a builtin of the name (`time`, the
                // cast `label`) may take them.
                let shape = !name_check::is_builtin_call(name)
                    && reasons
                        .iter()
                        .all(|(_, reason)| matches!(reason, NoFit::Arity | NoFit::Label(_)));
                if only_methods || shape {
                    self.refused(name, &reasons, arguments, false, range);
                } else {
                    // Not refused, so the run still calls one of them by name.
                    let declared = self.callables.declared(name).to_vec();
                    self.candidates.insert(site, declared);
                }
                Inferred::Unknown(None)
            }
        }
    }

    /// `name(a, b)` where the script declares a function with a builtin function's name: one more
    /// overload of it. The script's runs when it takes the call; None leaves the call to the
    /// builtin. Where that rests on a value of a type nothing here can tell, the run decides.
    ///
    /// The builtin's parameter names reach the script's function too, each as the place it has in
    /// the builtin: `nz(replacement = 2, source = 1)` calls an `nz(a, b)` with 1 and 2 (TradingView,
    /// measured 2026-12-25).
    fn overload_of_builtin(
        &mut self,
        name: &str,
        arguments: &[Argument],
        values: &[Inferred],
        site: usize,
        range: SourceRange,
    ) -> Option<Inferred> {
        let ids = self.callables.above(name, range.start.offset, self.current);
        let mut given = self.given(None, arguments, values);
        let mut resolution = self.callables.resolve_among(&ids, &given, false);
        if matches!(resolution, Resolution::NoFit(_))
            && let Some(order) = builtin_overloads::places(name, arguments)
        {
            let mut written: Vec<Option<Given>> = given.into_iter().map(Some).collect();
            given = (order.iter())
                .filter_map(|&at| written[at].take())
                .map(|given| Given {
                    label: None,
                    ..given
                })
                .collect();
            resolution = self.callables.resolve_among(&ids, &given, false);
            if !matches!(resolution, Resolution::NoFit(_)) {
                self.by_place.insert(site, order);
            }
        }
        let candidates = match resolution {
            Resolution::Selected(id) if self.callables.get(id).proves(&given) => {
                return Some(self.select(id, site, range));
            }
            Resolution::Selected(id) => vec![id],
            Resolution::Dynamic(ids) => ids,
            Resolution::Ambiguous(ids) => {
                self.ambiguous(name, &ids, range);
                return Some(Inferred::Unknown(None));
            }
            Resolution::NoFit(_) => return None,
        };
        if let Some(from) = self.current {
            self.edges
                .extend(candidates.iter().map(|&id| (from, id, range)));
        }
        self.either.insert(site);
        self.maybe_builtin.insert(site);
        self.candidates.insert(site, candidates);
        Some(Inferred::Unknown(None))
    }

    /// Notes which of the parameters the call at `site` gives a bool: the receiver of a method is
    /// its first parameter, so the arguments of a method call stand one place later than they are
    /// written. An argument given by name is left out.
    fn note_bool_arguments(
        &mut self,
        site: usize,
        receiver: Option<Inferred>,
        arguments: &[Argument],
        values: &[Inferred],
    ) {
        let shift = usize::from(receiver.is_some());
        let mut bools = 0u32;
        if receiver.is_some_and(|receiver| receiver.kind() == Some(ValueType::Bool)) {
            bools |= 1;
        }
        for (at, (value, argument)) in values.iter().zip(arguments).enumerate() {
            if argument.name.is_none() && value.kind() == Some(ValueType::Bool) && at + shift < 32 {
                bools |= 1 << (at + shift);
            }
        }
        if bools == 0 {
            self.bool_arguments.remove(&site);
        } else {
            self.bool_arguments.insert(site, bools);
        }
    }

    /// `receiver.member(a, b)`.
    /// `untyped_parameter`: the receiver is a parameter declared without a type.
    #[allow(clippy::too_many_arguments)]
    fn method_call(
        &mut self,
        receiver: Inferred,
        untyped_parameter: bool,
        member: &str,
        arguments: &[Argument],
        values: &[Inferred],
        site: usize,
        range: SourceRange,
    ) -> Inferred {
        self.note_bool_arguments(site, Some(receiver), arguments, values);
        let receiver_ty = self.ty_of(receiver);
        // Nothing is known of the receiver, so which method runs is for the run to say.
        if receiver_ty == Ty::Any {
            // Where a builtin method has the name too, TradingView takes the script's for a
            // parameter without a type, and the builtin where it knows the receiver's type.
            let builtin = registry::is_builtin_method(member);
            if !builtin || untyped_parameter {
                let given = self.given(Some(receiver), arguments, values);
                let ids = match self.callables.resolve(member, &given, true) {
                    Resolution::Selected(id) => vec![id],
                    Resolution::Dynamic(ids) | Resolution::Ambiguous(ids) => ids,
                    Resolution::NoFit(_) => Vec::new(),
                };
                self.candidates.insert(site, ids);
                if builtin {
                    self.maybe_builtin.insert(site);
                }
            }
            return Inferred::Unknown(None);
        }
        let given = self.given(Some(receiver), arguments, values);
        match self.callables.resolve(member, &given, true) {
            Resolution::Selected(id) => self.select(id, site, range),
            Resolution::Dynamic(ids) => {
                self.candidates.insert(site, ids);
                Inferred::Unknown(None)
            }
            Resolution::Ambiguous(ids) => {
                self.ambiguous(member, &ids, range);
                Inferred::Unknown(None)
            }
            Resolution::NoFit(reasons) => {
                // A builtin method of the same name takes the call when no declaration does.
                match self.builtin_method(&receiver_ty, receiver, member, values, site) {
                    Some(result) => {
                        self.check_map_write(&receiver_ty, member, values, range);
                        result
                    }
                    None => {
                        if reasons.is_empty() {
                            self.unknown_method(member, &receiver_ty, range);
                        } else {
                            self.refused(member, &reasons, arguments, true, range);
                        }
                        Inferred::Unknown(None)
                    }
                }
            }
        }
    }

    /// The result of a builtin method on a receiver of known type, or None when the type has no such
    /// method. A receiver the checker has no list of methods for always has it.
    fn builtin_method(
        &mut self,
        receiver: &Ty,
        value: Inferred,
        member: &str,
        values: &[Inferred],
        site: usize,
    ) -> Option<Inferred> {
        let namespace = match receiver {
            Ty::Array(_) => "array",
            Ty::Matrix(_) => "matrix",
            Ty::Map(..) => "map",
            Ty::Scalar(ValueType::Line) => "line",
            Ty::Scalar(ValueType::Label) => "label",
            Ty::Scalar(ValueType::Box) => "box",
            Ty::Scalar(ValueType::Table) => "table",
            Ty::Scalar(ValueType::Linefill) => "linefill",
            Ty::Scalar(ValueType::Polyline) => "polyline",
            Ty::Udt(name) => {
                // A library's types and methods are out of sight.
                let known = self.udts.contains_key(name) && !self.imports;
                return (!known || member == "copy").then(|| {
                    if member == "copy" {
                        value
                    } else {
                        Inferred::Unknown(None)
                    }
                });
            }
            Ty::Scalar(_) | Ty::Enum(_) | Ty::Plot | Ty::Hline => {
                return self.imports.then_some(Inferred::Unknown(None));
            }
            Ty::Any => return Some(Inferred::Unknown(None)),
        };
        let exists = !registry::is_closed(namespace)
            || self.imports
            || registry::is_method(namespace, member);
        if !exists {
            return None;
        }
        self.builtin_methods
            .insert(site, format!("{namespace}.{member}"));
        Some(
            self.collection_result(namespace, member, receiver, values)
                .unwrap_or(Inferred::Unknown(None)),
        )
    }

    /// A write to a map of known types (`put`, `put_all`) must bring what the map holds, as a script
    /// the checker cannot type is held to at run time.
    fn check_map_write(
        &mut self,
        receiver: &Ty,
        member: &str,
        written: &[Inferred],
        range: SourceRange,
    ) {
        let Ty::Map(key, value) = receiver else {
            return;
        };
        let expected: Vec<(&str, &Ty)> = match member {
            "put" => vec![("key", key), ("value", value)],
            "put_all" => vec![("map", receiver)],
            _ => return,
        };
        for ((role, declared), given) in expected.into_iter().zip(written) {
            let given = self.ty_of(*given);
            if declared.accepts(&given).is_none() {
                self.error(
                    "PINE3073",
                    format!(
                        "The {role} given to map.{member} must be {}, got {}.",
                        declared.describe(),
                        given.describe()
                    ),
                    range,
                );
            }
        }
    }

    fn unknown_method(&mut self, member: &str, receiver: &Ty, range: SourceRange) {
        self.error(
            "PINE3064",
            format!("There is no method '{member}' for {}.", receiver.describe()),
            range,
        );
    }

    fn ambiguous(&mut self, name: &str, ids: &[usize], range: SourceRange) {
        let signatures: Vec<String> = ids.iter().map(|id| self.signature(*id)).collect();
        self.error(
            "PINE3068",
            format!(
                "The call to '{name}' is ambiguous: {} fit equally well.",
                signatures.join(" and ")
            ),
            range,
        );
    }

    fn signature(&self, id: usize) -> String {
        let callable = self.callables.get(id);
        let parameters: Vec<String> = callable
            .params
            .iter()
            .map(|parameter| match &parameter.ty {
                Some(ty) => format!("{} {}", ty.describe(), parameter.name),
                None => parameter.name.clone(),
            })
            .collect();
        format!("{}({})", callable.name, parameters.join(", "))
    }

    /// Reports why no declaration of `name` takes the call. `method_syntax` says the first given is
    /// the receiver written before the dot.
    fn refused(
        &mut self,
        name: &str,
        reasons: &[(usize, NoFit)],
        arguments: &[Argument],
        method_syntax: bool,
        range: SourceRange,
    ) {
        // Where argument `index` of the given list is: the receiver has no range of its own.
        let at = |index: usize| {
            let position = if method_syntax {
                index.checked_sub(1)
            } else {
                Some(index)
            };
            position
                .and_then(|position| arguments.get(position))
                .map_or(range, |argument| argument.value.range())
        };
        let receiver_refused = method_syntax
            && reasons
                .iter()
                .all(|(_, reason)| matches!(reason, NoFit::Type { index: 0, .. }));
        if receiver_refused {
            let given = match &reasons[0].1 {
                NoFit::Type { given, .. } => given.describe(),
                _ => String::new(),
            };
            self.error(
                "PINE3065",
                format!("No method '{name}' takes a receiver of type {given}."),
                range,
            );
            return;
        }
        let (message, at) = match reasons {
            [(id, reason)] => match reason {
                NoFit::Arity => (
                    format!("Wrong number of arguments for '{}'.", self.signature(*id)),
                    range,
                ),
                NoFit::Label(label) => (
                    format!(
                        "'{}' has no parameter named '{label}'.",
                        self.signature(*id)
                    ),
                    range,
                ),
                NoFit::Type {
                    index,
                    expected,
                    given,
                } => (
                    format!(
                        "Argument {} of '{name}' must be {}, got {}.",
                        index + usize::from(!method_syntax),
                        expected.describe(),
                        given.describe()
                    ),
                    at(*index),
                ),
                NoFit::Qualifier { index, expected } => (
                    format!(
                        "Argument {} of '{name}' must be {} or lower, but it changes from bar to bar.",
                        index + usize::from(!method_syntax),
                        describe_qualifier(*expected),
                    ),
                    at(*index),
                ),
            },
            _ => (
                format!("No overload of '{name}' takes these arguments."),
                range,
            ),
        };
        let code = if matches!(reasons, [(_, NoFit::Qualifier { .. })]) {
            "PINE3067"
        } else {
            "PINE3066"
        };
        self.error(code, message, at);
    }

    /// Reports each callable that reaches itself through the calls the checker resolved.
    fn report_recursion(&mut self) {
        let mut out: Vec<Vec<(usize, SourceRange)>> = vec![Vec::new(); self.callables.len()];
        for (from, to, range) in &self.edges {
            out[*from].push((*to, *range));
        }
        let reaches = |from: usize, target: usize| {
            let mut seen = vec![false; out.len()];
            let mut pending = vec![from];
            while let Some(current) = pending.pop() {
                if current == target {
                    return true;
                }
                if !std::mem::replace(&mut seen[current], true) {
                    pending.extend(out[current].iter().map(|(next, _)| *next));
                }
            }
            false
        };
        let mut found = Vec::new();
        for (id, calls) in out.iter().enumerate() {
            if let Some((callee, range)) = calls.iter().find(|(callee, _)| reaches(*callee, id)) {
                found.push((id, *callee, *range));
            }
        }
        for (id, callee, range) in found {
            let callable = self.callables.get(id);
            let noun = match callable.kind {
                FunctionKind::Function => "function",
                FunctionKind::Method => "method",
            };
            let how = if callee == id {
                "itself".to_owned()
            } else {
                format!("itself through '{}'", self.callables.get(callee).name)
            };
            let message = format!(
                "The {noun} '{}' calls {how}: Pine functions and methods cannot be recursive, so use a loop.",
                callable.name
            );
            self.error("PINE3063", message, range);
        }
    }

    fn check_alert_message(
        &mut self,
        name: &str,
        arguments: &[crate::syntax::ast::Argument],
        values: &[Inferred],
        range: SourceRange,
    ) {
        let position = if name == "alert" { 0 } else { 2 };
        let positional: Vec<usize> = arguments
            .iter()
            .enumerate()
            .filter(|(_, argument)| argument.name.is_none())
            .map(|(index, _)| index)
            .collect();
        let index = arguments
            .iter()
            .position(|argument| argument.name.as_deref() == Some("message"))
            .or_else(|| positional.get(position).copied());
        let Some(index) = index else {
            return;
        };
        if let Inferred::Known(kind, _) = values[index]
            && kind != ValueType::String
        {
            self.error(
                "PINE3036",
                format!(
                    "{name}() message must be a string, not {}.",
                    value_type_name(kind)
                ),
                range,
            );
        }
    }

    /// `plot(linestyle =)` is fixed for the whole run: TradingView refuses one that is `simple` or
    /// `series`, as a choice between the constants on a bar's prices is.
    fn check_plot_linestyle(
        &mut self,
        arguments: &[crate::syntax::ast::Argument],
        values: &[Inferred],
    ) {
        /// `linestyle` is the last of `plot()`'s parameters.
        const POSITION: usize = 15;
        let Some(index) = arguments
            .iter()
            .position(|argument| argument.name.as_deref() == Some("linestyle"))
            .or_else(|| {
                arguments
                    .get(POSITION)
                    .filter(|argument| argument.name.is_none())
                    .map(|_| POSITION)
            })
        else {
            return;
        };
        if !qualifier_fits(Some(Qualifier::Input), values[index].qualifier()) {
            self.error(
                "PINE3067",
                "Argument 'linestyle' of 'plot' must be input or lower, but it changes from \
                 bar to bar or with the symbol."
                    .to_owned(),
                arguments[index].value.range(),
            );
        }
    }

    fn check_input_default(
        &mut self,
        name: &str,
        arguments: &[crate::syntax::ast::Argument],
        values: &[Inferred],
    ) {
        let Some(index) = arguments.iter().position(|argument| {
            argument.name.is_none() || argument.name.as_deref() == Some("defval")
        }) else {
            return;
        };
        let Inferred::Known(kind, _) = values[index] else {
            return;
        };
        let accepted: &[ValueType] = match name {
            "input.float" | "input.price" => &[ValueType::Float, ValueType::Int],
            "input.bool" => &[ValueType::Bool],
            "input.string" | "input.session" | "input.symbol" | "input.timeframe"
            | "input.text_area" => &[ValueType::String],
            "input.color" => &[ValueType::Color],
            _ => &[ValueType::Int],
        };
        if !accepted.contains(&kind) {
            self.error(
                "PINE3035",
                format!(
                    "{name}() default must be {}, got {}.",
                    value_type_name(accepted[0]),
                    value_type_name(kind)
                ),
                arguments[index].value.range(),
            );
        }
    }
}

// MARK: Helpers

/// The [`Blank`] of one value.
fn blank_of(value: Inferred) -> Blank {
    if value.kind() == Some(ValueType::Bool) {
        Blank::False
    } else {
        Blank::Na
    }
}

fn is_numeric(kind: ValueType) -> bool {
    matches!(kind, ValueType::Int | ValueType::Float)
}

/// What a variable or a block's value is after both `a` and `b` reached it. An unknown one, as of
/// an untyped parameter, stays unknown, unless the other already makes it `series`.
/// The enum two lines of a structure give between them, as [`TypeChecker::value_enum`].
fn either_enum(
    first: Option<(Ty, Option<Qualifier>)>,
    second: Option<(Ty, Option<Qualifier>)>,
) -> Option<(Ty, Option<Qualifier>)> {
    match (first, second) {
        (Some((ty, a)), Some((_, b))) => Some((ty, join_qualifiers(a, b))),
        (one, other) => one.or(other),
    }
}

fn join_qualifiers(a: Option<Qualifier>, b: Option<Qualifier>) -> Option<Qualifier> {
    if a == Some(Qualifier::Series) || b == Some(Qualifier::Series) {
        Some(Qualifier::Series)
    } else {
        max_qualifier(a, b)
    }
}

/// The qualifier of an `if` or `switch` used as a value, whose lines and conditions come to `all`.
/// One that an input leads stays `input` with `simple` lines or later conditions, unlike an
/// assignment under it (TradingView).
fn led_by(first: Option<Qualifier>, all: Option<Qualifier>) -> Option<Qualifier> {
    match all {
        Some(Qualifier::Simple) if first == Some(Qualifier::Input) => first,
        _ => all,
    }
}

fn max_qualifier(a: Option<Qualifier>, b: Option<Qualifier>) -> Option<Qualifier> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ => None,
    }
}

/// The name a call is written with, for a diagnostic about its result.
fn callee(expression: &Expression) -> &str {
    match expression {
        Expression::Call { name, .. } => name,
        _ => "the call",
    }
}

/// Whether `argument` of a call to `name` is the expression `request.security` evaluates on the
/// other market, which may be a tuple.
fn evaluates_expression(name: &str, position: usize, argument: &Argument) -> bool {
    matches!(name, "request.security" | "request.security_lower_tf")
        && match argument.name.as_deref() {
            Some(label) => label == "expression",
            None => position == 2,
        }
}

fn unify(a: Inferred, b: Inferred, test: Option<Qualifier>) -> Inferred {
    match (a, b) {
        (Inferred::Known(x, qx), Inferred::Known(y, qy)) => {
            let qualifier = max_qualifier(test, max_qualifier(qx, qy));
            if x == y {
                return Inferred::Known(x, qualifier);
            }
            if is_numeric(x) && is_numeric(y) {
                return Inferred::Known(ValueType::Float, qualifier);
            }
            Inferred::Unknown(None)
        }
        (Inferred::Known(x, qx), Inferred::Na) | (Inferred::Na, Inferred::Known(x, qx)) => {
            Inferred::Known(x, max_qualifier(test, qx))
        }
        (Inferred::Na, Inferred::Na) => Inferred::Na,
        (Inferred::Typed { ty, kind, .. }, Inferred::Typed { ty: other, .. }) if ty == other => {
            Inferred::Typed {
                ty,
                kind,
                qualifier: max_qualifier(test, max_qualifier(a.qualifier(), b.qualifier())),
            }
        }
        (
            Inferred::Typed {
                ty,
                kind,
                qualifier,
            },
            Inferred::Na,
        )
        | (
            Inferred::Na,
            Inferred::Typed {
                ty,
                kind,
                qualifier,
            },
        ) => Inferred::Typed {
            ty,
            kind,
            qualifier: max_qualifier(test, qualifier),
        },
        // Of no type the checker can name, its qualifier still is what went into it.
        _ => Inferred::Unknown(join_qualifiers(
            test,
            join_qualifiers(a.qualifier(), b.qualifier()),
        )),
    }
}

fn fits(value: Inferred, declared: ValueType) -> bool {
    let Inferred::Known(kind, _) = value else {
        return true;
    };
    kind == declared || (declared == ValueType::Float && kind == ValueType::Int)
}

fn describe(value: Inferred) -> String {
    match value {
        Inferred::Known(kind, _) => value_type_name(kind).to_owned(),
        Inferred::Typed { kind, .. } => kind.map_or("an object".to_owned(), |kind| {
            value_type_name(kind).to_owned()
        }),
        Inferred::Na => "na".to_owned(),
        Inferred::Tuple(arity) => format!("a tuple of {arity} values"),
        Inferred::Unknown(_) => "an unknown type".to_owned(),
    }
}

fn describe_qualifier(qualifier: Qualifier) -> &'static str {
    match qualifier {
        Qualifier::Constant => "const",
        Qualifier::Input => "input",
        Qualifier::Simple => "simple",
        Qualifier::Series => "series",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lexer, Parser};

    fn check(source: &str) -> Vec<Diagnostic> {
        let lexed = Lexer::new(source).lex();
        let mut parser = Parser::new(lexed.tokens, crate::Limits::default(), HashSet::new());
        let (statements, _) = parser.parse();
        TypeChecker::check_program(&statements, false).diagnostics
    }

    #[test]
    fn accepts_a_well_typed_script() {
        let diagnostics = check("x = 1\nfloat y = x\n");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn rejects_a_string_initializer_for_an_int() {
        let diagnostics = check("int x = \"hi\"\n");
        assert!(
            diagnostics.iter().any(|d| d.code == "PINE3030"),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn rejects_a_non_bool_condition() {
        let diagnostics = check("if 1\n    x = 2\n");
        assert!(
            diagnostics.iter().any(|d| d.code == "PINE3033"),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn a_type_or_a_tuple_is_no_condition() {
        // TradingView refuses `if` on both (CE10101, CE10156, and CE10074 for an enum's name, which
        // the name check reports). `once [1]` reads a name `once`.
        let types = "type foo\n    int a = 1\nenum kind\n    a\n";
        for (test, code) in [
            ("if foo\n    x = 1\n", "PINE3033"),
            ("once foo\n    x = 1\n", "PINE3033"),
            ("while foo\n    x = 1\n", "PINE3033"),
            ("y = foo ? 1 : 2\n", "PINE3033"),
            ("switch\n    foo => 1\n", "PINE3033"),
            ("if [1]\n    x = 1\n", "PINE3069"),
            ("if [true, false]\n    x = 1\n", "PINE3069"),
        ] {
            let found = messages(&format!("{types}{test}"));
            assert_eq!(found.len(), 1, "{test}: {found:?}");
            assert_eq!(found[0].0, code, "{test}");
        }
        // A variable of the type's name is what the condition reads, and a switch with a subject
        // compares.
        for test in [
            "f(foo) =>\n    if foo\n        1\n    else\n        2\ny = f(true)\n",
            "k = kind.a\ny = switch k\n    kind.a => 1\n",
        ] {
            let found = messages(&format!("{types}{test}"));
            assert!(found.is_empty(), "{test}: {found:?}");
        }
    }

    #[test]
    fn a_function_takes_the_arguments_its_parameters_can_hold() {
        let refused = |source: &str| {
            let found = messages(source);
            found.iter().filter(|(code, _)| code == "PINE3066").count()
        };
        // CE10115, CE10165, CE10120 and CE10072 on TradingView.
        assert_eq!(refused("foo(a, b) => a\nx = foo(1)\n"), 1);
        assert_eq!(refused("foo(a) => a\nx = foo(z = 1)\n"), 1);
        assert_eq!(refused("foo(a) => a\nx = foo(1, 2)\n"), 1);
        assert_eq!(refused("foo(a) => a\nx = foo(1, a = 2)\n"), 1);
        assert_eq!(refused("foo() => 1\nx = foo(1)\n"), 1);
        assert_eq!(
            refused("foo(int a) => a\nfoo(string a, int b) => b\nx = foo(1, 2, 3)\n"),
            1
        );
        // One of the overloads has the room, and a default may be given or left.
        for source in [
            "foo(int a) => a\nfoo(string a, int b) => b\nx = foo(\"a\", 2)\n",
            "foo(a, b = 1) => a + b\nx = foo(1) + foo(1, 2)\n",
            // The builtin's call, not the script's function.
            "time(string s) => 1\nx = time(\"D\", \"0930-1600\")\n",
            "label() => 1\nx = label(na)\n",
        ] {
            assert_eq!(refused(source), 0, "{source}");
        }
    }

    #[test]
    fn rejects_arithmetic_on_strings() {
        let diagnostics = check("x = \"a\" + 1\n");
        assert!(
            diagnostics.iter().any(|d| d.code == "PINE3034"),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn int_fits_float_but_not_the_reverse() {
        let diagnostics = check("float x = 1\nint y = 1.5\n");
        assert_eq!(
            diagnostics.iter().filter(|d| d.code == "PINE3030").count(),
            1
        );
    }

    fn messages(source: &str) -> Vec<(String, String)> {
        let mut found: Vec<_> = check(source)
            .into_iter()
            .map(|d| (d.code, d.message))
            .collect();
        found.sort();
        found
    }

    #[test]
    fn a_return_type_does_not_depend_on_declaration_order() {
        let callee_first = messages("b() => \"s\"\na() => b()\nint y = a()\n");
        let callee_last = messages("a() => b()\nb() => \"s\"\nint y = a()\n");
        assert_eq!(callee_first.len(), 1, "{callee_first:?}");
        assert_eq!(callee_first[0].0, "PINE3030");
        assert_eq!(callee_first, callee_last);
    }

    #[test]
    fn a_long_chain_declared_in_reverse_still_resolves() {
        let diagnostics =
            messages("a() => b()\nb() => c()\nc() => d()\nd() => 1\nstring y = a()\n");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].0, "PINE3030");
        assert!(messages("a() => b()\nb() => c()\nc() => d()\nd() => 1\nint y = a()\n").is_empty());
    }

    #[test]
    fn a_method_return_does_not_depend_on_declaration_order() {
        let diagnostics =
            messages("method a(int x) => b(x)\nmethod b(int x) => \"s\"\nint y = a(1)\n");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].0, "PINE3030");
    }

    #[test]
    fn a_second_pass_does_not_repeat_diagnostics() {
        // `c` reads `d` before it is settled, forcing another pass; the unrelated error in
        // `bad` must still be reported once, and so must the recursion.
        let source = "c() => d()\nd() => 1\nbad() => 1 + \"s\"\nf() => g()\ng() => f()\nx = c() + bad() + f()\n";
        let diagnostics = messages(source);
        let recursion = diagnostics
            .iter()
            .filter(|(code, _)| code == "PINE3063")
            .count();
        assert_eq!(recursion, 2, "{diagnostics:?}");
        let arithmetic = diagnostics
            .iter()
            .filter(|(code, _)| code != "PINE3063")
            .count();
        assert_eq!(arithmetic, 1, "{diagnostics:?}");
    }

    #[test]
    fn resolutions_do_not_depend_on_declaration_order() {
        let resolved = |source: &str| {
            let lexed = Lexer::new(source).lex();
            let mut parser = Parser::new(lexed.tokens, crate::Limits::default(), HashSet::new());
            let (statements, _) = parser.parse();
            TypeChecker::check_program(&statements, false)
                .resolutions
                .len()
        };
        assert_eq!(
            resolved("b() => 1\na() => b()\nx = a()\n"),
            resolved("a() => b()\nb() => 1\nx = a()\n")
        );
    }

    fn assign_errors(source: &str) -> usize {
        check(source)
            .iter()
            .filter(|d| d.code == "PINE3030")
            .count()
    }

    #[test]
    fn rejects_a_container_where_another_type_is_annotated() {
        for source in [
            "int x = array.new_float(1)\n",
            "map<string, int> m = array.new<int>()\n",
            "matrix<float> m = array.new_float(1)\n",
            "array<int> a = array.new_float(1)\n",
            "string s = array.new_float(1)\n",
        ] {
            assert_eq!(assign_errors(source), 1, "{source}");
        }
    }

    #[test]
    fn map_constructor_types_must_match_the_annotation() {
        for source in [
            "map<float, float> m = map.new<string, int>()\n",
            "map<float, float> m = map.new<int, float>()\n",
        ] {
            assert_eq!(assign_errors(source), 1, "{source}");
        }
        let reassignment = "map<float, float> m = na\nm := map.new<int, float>()\n";
        assert!(check(reassignment).iter().any(|d| d.code == "PINE3032"));
    }

    #[test]
    fn a_split_string_is_an_array_of_strings() {
        let loop_over =
            "for [i, s] in str.split(\"a,b\", \",\")\n    int n = i\n    string t = s\n";
        assert!(check(loop_over).is_empty(), "{:?}", check(loop_over));
        let wrong = "for [i, s] in str.split(\"a,b\", \",\")\n    string n = i\n    int t = s\n";
        assert_eq!(assign_errors(wrong), 2, "{wrong}");
    }

    #[test]
    fn a_write_to_a_typed_map_must_bring_its_types() {
        let wrong = [
            "m = map.new<int, float>()\nm.put(\"a\", 1.0)\n",
            "m = map.new<int, float>()\nm.put(1, \"b\")\n",
            "m = map.new<int, float>()\nmap.put(m, 1.5, 1.0)\n",
            "m = map.new<int, float>()\nmap.put(m, 1, true)\n",
            "m = map.new<int, float>()\nn = map.new<string, float>()\nm.put_all(n)\n",
            "m = map.new<int, float>()\nn = map.new<float, float>()\nmap.put_all(m, n)\n",
        ];
        for source in wrong {
            assert!(
                check(source).iter().any(|d| d.code == "PINE3073"),
                "{source}"
            );
        }
        for source in [
            "m = map.new<int, float>()\nm.put(1, 2)\nm.put(2, na)\nmap.put(m, 3, 4.5)\n",
            "m = map.new<int, float>()\nm.put_all(map.new<int, float>())\n",
            // TradingView takes a map of ints where a map of floats is passed, but not assigned.
            "m = map.new<string, float>()\nm.put_all(map.new<string, int>())\n",
            "f(map<float, float> x) =>\n    x.size()\nm = map.new<int, float>()\nplot(f(m))\n",
        ] {
            assert!(check(source).is_empty(), "{source}: {:?}", check(source));
        }
    }

    #[test]
    fn a_map_of_other_scalar_types_is_passed_but_not_assigned() {
        let assigned = "a = map.new<int, float>()\nmap<float, float> m = a\n";
        assert_eq!(assign_errors(assigned), 1);
        let reassigned = "a = map.new<int, float>()\nmap<float, float> m = na\nm := a\n";
        assert!(check(reassigned).iter().any(|d| d.code == "PINE3032"));
    }

    #[test]
    fn a_map_constructor_takes_no_arguments() {
        let given = "a = array.new_int(0)\nm = map.new<int, int>(a.push(1))\n";
        assert!(check(given).iter().any(|d| d.code == "PINE3072"));
        assert!(check("m = map.new<int, int>()\n").is_empty());
    }

    #[test]
    fn map_iteration_checks_both_binding_types_and_requires_a_pair() {
        for initializer in ["m = map.new<string, bool>()", "map<string, bool> m = na"] {
            let correct =
                format!("{initializer}\nfor [k, v] in m\n    string key = k\n    bool val = v\n");
            assert!(check(&correct).is_empty(), "{:?}", check(&correct));
            let wrong =
                format!("{initializer}\nfor [k, v] in m\n    bool key = k\n    int val = v\n");
            assert_eq!(assign_errors(&wrong), 2, "{wrong}");
        }
        let single = "m = map.new<string, bool>()\nfor item in m\n    continue\n";
        assert!(check(single).iter().any(|d| d.code == "PINE3071"));
    }

    #[test]
    fn rejects_one_user_type_for_another_and_a_scalar_for_a_user_type() {
        let types = "type A\n    int n = 0\ntype B\n    int n = 0\n";
        assert_eq!(assign_errors(&format!("{types}A x = B.new()\n")), 1);
        assert_eq!(assign_errors(&format!("{types}A x = 1\n")), 1);
        assert_eq!(
            assign_errors(&format!("{types}map<string, int> m = 1\n")),
            1
        );
    }

    #[test]
    fn accepts_a_value_of_the_annotated_type() {
        let types = "type A\n    int n = 0\n";
        for source in [
            "array<float> a = array.new_float(1)\n",
            "array<float> a = array.new<float>()\n",
            "array<int> a = array.new_int(1)\n",
            "map<string, int> m = map.new<string, int>()\n",
            "matrix<float> m = matrix.new<float>(1, 1)\n",
            "float f = 1\n",
            "array<float> a = array.from(1.0, 2.0)\n",
            "a = array.new_float(1)\narray<float> b = a\n",
        ] {
            assert_eq!(assign_errors(source), 0, "{source}");
        }
        assert_eq!(assign_errors(&format!("{types}A x = A.new()\n")), 0);
        assert_eq!(assign_errors(&format!("{types}A x = na\n")), 0);
        assert_eq!(
            assign_errors(&format!("{types}A x = A.new()\nA y = x\n")),
            0
        );
    }

    #[test]
    fn what_the_checker_cannot_see_stays_permissive() {
        // The result of a function it cannot type, and a library call, fit any annotation.
        assert_eq!(assign_errors("f(x) => x\narray<int> a = f(1)\n"), 0);
        assert_eq!(assign_errors("int x = unknown_call()\n"), 0);
    }
}
