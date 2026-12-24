//! Static type checker, run after parsing and before the script ever executes. Ported
//! from `PineTypeChecker.swift` + `PineTypeChecker+Expressions.swift`.

use std::collections::{HashMap, HashSet};

use super::builtin_overloads;
use super::builtin_types::{self, value_type_name};
use super::callables::{Callables, Given, NoFit, Resolution};
use super::name_check;
use super::types::{Ty, TyId, Types, qualifier_fits};
use crate::compiler::{registry, symbol_catalog};
use crate::outputs::visuals::FillForm;
use crate::syntax::ast::{
    Argument, AssignmentOperator, BinaryOperator, Blank, Expression, FunctionKind, Literal,
    Qualifier, Statement, TypeAnnotation, TypeRef, UnaryOperator,
};
use crate::syntax::scopes;
use crate::syntax::traversal::assigned_names;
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
    Unknown,
}

impl Inferred {
    pub fn kind(self) -> Option<ValueType> {
        match self {
            Self::Known(kind, _) => Some(kind),
            Self::Typed { kind, .. } => kind,
            _ => None,
        }
    }

    pub fn qualifier(self) -> Option<Qualifier> {
        match self {
            Self::Known(_, qualifier) | Self::Typed { qualifier, .. } => qualifier,
            Self::Na => Some(Qualifier::Constant),
            Self::Tuple(_) => Some(Qualifier::Series),
            Self::Unknown => None,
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

type Scope = HashMap<String, Inferred>;

pub struct TypeChecker {
    diagnostics: Vec<Diagnostic>,
    reassigned: HashSet<String>,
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
            reassigned: assigned_names(statements),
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
            returns: vec![Inferred::Unknown; callables.len()],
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
            constant_fills: HashSet::new(),
            fill_forms: HashMap::new(),
            int_nz: HashSet::new(),
            blanks: HashMap::new(),
            request_blanks: HashMap::new(),
            returns_blank: vec![Blank::Na; callables_len],
            gives: Blank::Na,
            untyped_parameters: HashSet::new(),
            parameter_names: Vec::new(),
            bool_arguments: HashMap::new(),
            last: Inferred::Unknown,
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
        self.int_nz.clear();
        self.blanks.clear();
        self.request_blanks.clear();
        self.bool_arguments.clear();
        self.gives = Blank::Na;
        self.last = Inferred::Unknown;
        self.current = None;
        self.read_unsettled = false;
    }

    // MARK: Statements

    fn check_statements(&mut self, statements: &[Statement], scope: &mut Scope) {
        self.gives = Blank::Na;
        for statement in statements {
            self.last = Inferred::Unknown;
            let mut gives = Blank::Na;
            match statement {
                Statement::Declaration {
                    name,
                    annotation,
                    type_ref,
                    value,
                    ..
                } => {
                    self.declare(name, *annotation, type_ref.as_ref(), value, scope);
                    let declared = scope.get(name).copied().unwrap_or(Inferred::Unknown);
                    self.last = declared;
                    gives = self.last_line(declared, Some(name), false);
                }
                Statement::Assignment {
                    name, op, value, ..
                } => {
                    self.assign(name, *op, value, scope);
                    let held = scope.get(name).copied().unwrap_or(Inferred::Unknown);
                    gives = self.last_line(held, Some(name), false);
                }
                Statement::Expression(expression) => {
                    let value = self.infer_result(expression, scope);
                    self.last = value;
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
                    self.block(when_true, scope);
                    let taken = std::mem::take(&mut self.gives);
                    self.block(when_false, scope);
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
                    // The counter is what it starts from; the end may be a float beside an int. A step
                    // may not, on TradingView: here it makes the counter one as the script runs.
                    let start = self.infer(from, scope).kind();
                    self.infer(to, scope);
                    let step = step.as_ref().map(|step| self.infer(step, scope).kind());
                    let broken = start == Some(ValueType::Int)
                        && step.is_some_and(|step| step != Some(ValueType::Int));
                    let mut inner = scope.clone();
                    inner.insert(
                        variable.clone(),
                        match start {
                            Some(kind) if is_numeric(kind) && !broken => {
                                Inferred::Known(kind, Some(Qualifier::Series))
                            }
                            _ => Inferred::Unknown,
                        },
                    );
                    self.check_statements(body, &mut inner);
                    let body_gives = std::mem::take(&mut self.gives);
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
                                inner.insert(name.clone(), value);
                            }
                        }
                    }
                    self.check_statements(body, &mut inner);
                    let body_gives = std::mem::take(&mut self.gives);
                    gives = self.record_blank(statement, body_gives);
                }
                Statement::WhileLoop {
                    condition, body, ..
                } => {
                    let value = self.infer(condition, scope);
                    self.require_bool(value, "while condition", condition.range());
                    self.block(body, scope);
                    let body_gives = std::mem::take(&mut self.gives);
                    gives = self.record_blank(statement, body_gives);
                }
                Statement::Once {
                    condition, body, ..
                } => {
                    if let Some(condition) = condition {
                        let value = self.infer(condition, scope);
                        self.require_bool(value, "once condition", condition.range());
                    }
                    self.block(body, scope);
                }
                Statement::Switch { subject, arms, .. } => {
                    if let Some(subject) = subject {
                        self.infer(subject, scope);
                    }
                    let mut taken = Blank::Na;
                    for arm in arms {
                        if let Some(condition) = &arm.condition {
                            if subject.is_none() {
                                let value = self.infer(condition, scope);
                                self.require_bool(value, "switch arm condition", condition.range());
                            } else {
                                self.infer(condition, scope);
                            }
                        }
                        self.block(&arm.body, scope);
                        taken = taken.join(std::mem::take(&mut self.gives));
                    }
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
                    gives = self.value_blank(value, Inferred::Unknown);
                    for (position, name) in names.iter().enumerate() {
                        let value = if gives.is_bool_at(position) {
                            Inferred::Known(ValueType::Bool, None)
                        } else {
                            Inferred::Unknown
                        };
                        scope.insert(name.clone(), value);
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
                        let value = match declared {
                            Some(Ty::Scalar(kind)) => Inferred::Known(kind, None),
                            Some(ty) => self.inferred_of(&ty, None),
                            None => Inferred::Unknown,
                        };
                        inner.insert(parameter.name.clone(), value);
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
                    scope.insert(name.clone(), Inferred::Unknown);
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
                self.last = Inferred::Unknown;
            }
            self.gives = gives;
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
            (Inferred::Unknown, Some(name)) => {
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
            Inferred::Unknown
        } else {
            self.infer(expression, scope)
        };
        // `var` and `varip` keep their value's qualifier: only a reassignment makes a variable
        // series, as TradingView's compiler has it.
        let series = self.reassigned.contains(name);

        if let Some(wanted) = annotation.qualifier
            && let Some(actual) = value.qualifier()
            && actual > wanted
        {
            self.error(
                "PINE3031",
                format!(
                    "Cannot assign a {} value to a {} variable '{name}'.",
                    describe_qualifier(actual),
                    describe_qualifier(wanted)
                ),
                expression.range(),
            );
        }
        let mismatched = self.annotation_mismatch(name, type_ref, value, expression.range());
        // A written collection type says what it holds, which its initializer may not show: a call
        // the checker does not type, or `na`.
        let collection = type_ref.filter(|reference| {
            reference.kind == ValueType::Map
                || (matches!(reference.kind, ValueType::Array | ValueType::Matrix)
                    && !reference.arguments.is_empty())
        });
        if let Some(reference) = collection {
            let declared = Ty::from_ref(reference, &self.enums);
            let typed = self.inferred_of(&declared, Some(Qualifier::Series));
            scope.insert(name.to_owned(), typed);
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
                _ => Inferred::Unknown,
            };
            scope.insert(name.to_owned(), kept);
        } else if let Inferred::Typed { ty, kind, .. } = value {
            scope.insert(
                name.to_owned(),
                Inferred::Typed {
                    ty,
                    kind,
                    qualifier: Some(Qualifier::Series),
                },
            );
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
            scope.insert(
                name.to_owned(),
                Inferred::Known(
                    declared,
                    annotation.qualifier.or(if series {
                        Some(Qualifier::Series)
                    } else {
                        value.qualifier()
                    }),
                ),
            );
        } else if let Inferred::Known(kind, qualifier) = value {
            scope.insert(
                name.to_owned(),
                Inferred::Known(
                    kind,
                    if series {
                        Some(Qualifier::Series)
                    } else {
                        annotation.qualifier.or(qualifier)
                    },
                ),
            );
        } else {
            scope.insert(name.to_owned(), Inferred::Unknown);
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
            Inferred::Na | Inferred::Tuple(_) | Inferred::Unknown => false,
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
        let Some(target) = scope.get(name) else {
            return;
        };
        if let declared @ Ty::Map(..) = self.ty_of(*target) {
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
        if let declared @ (Ty::Array(_) | Ty::Matrix(_)) = self.ty_of(*target) {
            let given = self.ty_of(value);
            if declared.accepts(&given).is_none() {
                self.error(
                    "PINE3032",
                    format!(
                        "Cannot assign {} to {} variable '{name}'.",
                        given.describe(),
                        declared.describe()
                    ),
                    expression.range(),
                );
                return;
            }
        }
        let Inferred::Known(kind, _) = *target else {
            return;
        };
        let mut result = value;
        if let AssignmentOperator::Compound(underlying) = op {
            result = self.binary(
                underlying,
                *target,
                value,
                expression.range(),
                expression.range(),
                expression.range(),
            );
        }
        if !fits(result, kind) {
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
        Inferred::Unknown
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
                if let Some(value) = scope.get(name) {
                    *value
                } else if let Some(value) = self.field_path(name, scope) {
                    value
                } else if self.is_type(name, *range) {
                    self.inferred_of(&Ty::Udt(name.clone()), None)
                } else if let Some((of, _)) = name.split_once('.')
                    && self.is_enum(of, *range)
                {
                    self.inferred_of(&Ty::Enum(of.to_owned()), None)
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
                if test == Inferred::Unknown {
                    return Inferred::Unknown;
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
                if let Inferred::Known(kind, _) = value {
                    return Inferred::Known(kind, Some(Qualifier::Series));
                }
                Inferred::Unknown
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
                    None => Inferred::Unknown,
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
                // Only a bool is named here: it is what changes how an empty value reads.
                if self.gives == Blank::False {
                    Inferred::Known(ValueType::Bool, None)
                } else {
                    Inferred::Unknown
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
            return Inferred::Unknown;
        }
        let Some(kind) = operand.kind() else {
            return Inferred::Unknown;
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
            return Inferred::Unknown;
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
                Inferred::Unknown
            };
        }
        if op.is_comparison() && (a == Inferred::Na || b == Inferred::Na) {
            return Inferred::Known(ValueType::Bool, Some(Qualifier::Series));
        }
        if let Some(refused) = self.no_operand(op, a, b) {
            self.error(
                "PINE3034",
                format!(
                    "Operator '{}' cannot be applied to {}.",
                    op.symbol(),
                    refused.describe()
                ),
                range,
            );
            return if op.is_comparison() {
                Inferred::Known(ValueType::Bool, Some(Qualifier::Series))
            } else {
                Inferred::Unknown
            };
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
            return Inferred::Unknown;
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
                        Inferred::Unknown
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
        Inferred::Unknown
    }

    /// The type of `a` or `b` that `op` takes on neither side, whatever the other one is. The name of a
    /// library's type may be its enum's, which is compared, so only the script's own types count.
    /// `and` and `or` say themselves what they want.
    fn no_operand(&self, op: BinaryOperator, a: Inferred, b: Inferred) -> Option<Ty> {
        if matches!(op, BinaryOperator::And | BinaryOperator::Or) {
            return None;
        }
        let compared = matches!(op, BinaryOperator::Equal | BinaryOperator::NotEqual);
        [a, b].into_iter().map(|side| self.ty_of(side)).find(|ty| {
            let foreign =
                matches!(ty, Ty::Udt(name) if self.imports || !self.udts.contains_key(name));
            !foreign && (!ty.is_comparable() || (!compared && ty.is_drawing()))
        })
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
                return Inferred::Unknown;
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
            self.check_collection_fields(object, arguments, &values);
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
                return Inferred::Known(ValueType::Bool, Some(Qualifier::Series));
            }
        }
        if name == "alert" || name == "alertcondition" {
            self.check_alert_message(name, arguments, &values, range);
        }
        let mut qualifier = Some(Qualifier::Constant);
        for value in &values {
            qualifier = max_qualifier(qualifier, value.qualifier());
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
        if let Some(member) = name.strip_prefix("array.")
            && let Some(array) = builtin_types::given(arguments, &values, "id", 0)
        {
            let receiver = self.ty_of(*array);
            self.check_array_call(&receiver, member, arguments, &values, 1, range);
        }
        if name == "str.tostring"
            && let Some(value) = builtin_types::given(arguments, &values, "value", 0)
            && let given = self.ty_of(*value)
            && !is_written_out(&given)
        {
            let expected = "an array of numbers, text or bools";
            self.unusable_argument(name, "value", &given, expected, range);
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
            Inferred::Na | Inferred::Tuple(_) | Inferred::Unknown => Ty::Any,
        }
    }

    /// The inferred value of type `ty`. A scalar stays a plain `Known`, as it always was.
    fn inferred_of(&mut self, ty: &Ty, qualifier: Option<Qualifier>) -> Inferred {
        match ty {
            Ty::Any => Inferred::Unknown,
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
        let mut ty = self.ty_of(scope.get(head).copied()?);
        for field in rest.split('.') {
            let Some(next) = self.field_type(&ty, field) else {
                return Some(Inferred::Unknown);
            };
            ty = next;
        }
        Some(self.inferred_of(&ty, Some(Qualifier::Series)))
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
        if let Some(value) = scope.get(path) {
            return Some(*value);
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
            Inferred::Unknown => None,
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
            Some(self.element_of(values))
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

    /// The element type of `array.from(…)`: floats once one of the numbers is a float, and not known
    /// where a number stands beside a value that may be one.
    fn element_of(&self, values: &[Inferred]) -> Ty {
        let written: Vec<Ty> = values
            .iter()
            .filter(|value| **value != Inferred::Na)
            .map(|value| self.ty_of(*value))
            .collect();
        let float = Ty::Scalar(ValueType::Float);
        let is_number = |ty: &Ty| float.accepts(ty).is_some();
        let Some(first) = written.iter().find(|ty| **ty != Ty::Any) else {
            return Ty::Any;
        };
        if !is_number(first) {
            return first.clone();
        }
        if written.contains(&float) {
            float
        } else if written.contains(&Ty::Any) {
            Ty::Any
        } else {
            first.clone()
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
                Inferred::Unknown
            }
            Resolution::Ambiguous(ids) => {
                self.ambiguous(name, &ids, range);
                Inferred::Unknown
            }
            Resolution::NoFit(reasons) => {
                let only_methods = !reasons.is_empty()
                    && reasons
                        .iter()
                        .all(|(id, _)| self.callables.get(*id).kind == FunctionKind::Method);
                // A value of the wrong type is refused as TradingView does (measured 2026-12-24),
                // and so are arguments no declaration's parameters can hold, unless a builtin of the
                // name (`time`, the cast `label`) may take them.
                let has_builtin = name_check::is_builtin_call(name);
                let misfits = !reasons.is_empty()
                    && reasons.iter().all(|(_, reason)| match reason {
                        NoFit::Type { .. } => true,
                        NoFit::Arity | NoFit::Label(_) => !has_builtin,
                        NoFit::Qualifier { .. } => false,
                    });
                if only_methods || misfits {
                    self.refused(name, &reasons, arguments, false, range);
                } else {
                    // Not refused, so the run still calls one of them by name.
                    let declared = self.callables.declared(name).to_vec();
                    self.candidates.insert(site, declared);
                }
                Inferred::Unknown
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
                return Some(Inferred::Unknown);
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
        Some(Inferred::Unknown)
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
            return Inferred::Unknown;
        }
        let given = self.given(Some(receiver), arguments, values);
        match self.callables.resolve(member, &given, true) {
            Resolution::Selected(id) => self.select(id, site, range),
            Resolution::Dynamic(ids) => {
                self.candidates.insert(site, ids);
                Inferred::Unknown
            }
            Resolution::Ambiguous(ids) => {
                self.ambiguous(member, &ids, range);
                Inferred::Unknown
            }
            Resolution::NoFit(reasons) => {
                // A builtin method of the same name takes the call when no declaration does.
                match self.builtin_method(&receiver_ty, receiver, member, values, site) {
                    Some(result) => {
                        self.check_map_write(&receiver_ty, member, values, range);
                        // A library may export a method of this name, which then takes the call.
                        if !self.imports {
                            self.check_array_call(
                                &receiver_ty,
                                member,
                                arguments,
                                values,
                                0,
                                range,
                            );
                        }
                        result
                    }
                    None => {
                        if reasons.is_empty() {
                            self.unknown_method(member, &receiver_ty, range);
                        } else {
                            self.refused(member, &reasons, arguments, true, range);
                        }
                        Inferred::Unknown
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
                        Inferred::Unknown
                    }
                });
            }
            Ty::Scalar(_) | Ty::Enum(_) | Ty::Plot | Ty::Hline => {
                return self.imports.then_some(Inferred::Unknown);
            }
            Ty::Any => return Some(Inferred::Unknown),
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
                .unwrap_or(Inferred::Unknown),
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

    /// A value written to an array or looked for in it must be of the type the array holds, and what
    /// computes with the elements takes no array of others. `shift` is how many arguments stand
    /// before the ones a method call writes: 1 in `array.push(a, b)`, 0 in `a.push(b)`.
    fn check_array_call(
        &mut self,
        receiver: &Ty,
        member: &str,
        arguments: &[Argument],
        values: &[Inferred],
        shift: usize,
        range: SourceRange,
    ) {
        let Ty::Array(element) = receiver else {
            return;
        };
        let name = format!("array.{member}");
        if let Some(taken) = Ty::elements_for(member) {
            let fits = match &**element {
                Ty::Any => true,
                Ty::Scalar(kind) => taken.contains(kind),
                _ => false,
            };
            if !fits {
                let expected = Ty::Array(Box::new(Ty::Scalar(taken[0]))).describe();
                self.unusable_argument(&name, "id", receiver, &expected, range);
            }
            return;
        }
        let (parameter, position, declared) = match member {
            "push" | "unshift" | "fill" | "includes" | "indexof" | "lastindexof" => {
                ("value", 0, &**element)
            }
            "insert" | "set" => ("value", 1, &**element),
            "concat" => ("id2", 0, receiver),
            _ => return,
        };
        let Some(value) = builtin_types::given(arguments, values, parameter, position + shift)
        else {
            return;
        };
        let given = self.ty_of(*value);
        if declared.accepts(&given).is_none() {
            self.unusable_argument(&name, parameter, &given, &declared.describe(), range);
        }
    }

    /// A field that is a collection takes one of its own type in `T.new(…)`.
    fn check_collection_fields(
        &mut self,
        object: &str,
        arguments: &[Argument],
        values: &[Inferred],
    ) {
        let fields = self.udts.get(object).cloned().unwrap_or_default();
        for (position, (field, declared)) in fields.iter().enumerate() {
            if !matches!(declared, Ty::Array(_) | Ty::Matrix(_) | Ty::Map(..)) {
                continue;
            }
            let Some(value) = builtin_types::given(arguments, values, field, position) else {
                continue;
            };
            let given = self.ty_of(*value);
            if declared.accepts(&given).is_none() {
                let range = arguments
                    .iter()
                    .find(|argument| argument.name.as_deref() == Some(field))
                    .or_else(|| arguments.get(position))
                    .map(|argument| argument.value.range());
                if let Some(range) = range {
                    let name = format!("{object}.new");
                    self.unusable_argument(&name, field, &given, &declared.describe(), range);
                }
            }
        }
    }

    fn unusable_argument(
        &mut self,
        call: &str,
        argument: &str,
        given: &Ty,
        expected: &str,
        range: SourceRange,
    ) {
        let message = format!(
            "Cannot call \"{call}\" with argument \"{argument}\". An argument of \"{}\" type was used but \"{expected}\" is expected.",
            given.describe()
        );
        self.error("CE10123", message, range);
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

/// Whether `str.tostring` writes an array out: one of numbers, text or bools, or of what is not known.
fn is_written_out(array: &Ty) -> bool {
    let Ty::Array(element) = array else {
        return true;
    };
    match &**element {
        Ty::Scalar(kind) => matches!(
            kind,
            ValueType::Int
                | ValueType::Float
                | ValueType::Time
                | ValueType::String
                | ValueType::Bool
        ),
        Ty::Udt(_) | Ty::Enum(_) => false,
        _ => true,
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
            Inferred::Unknown
        }
        (Inferred::Known(x, qx), Inferred::Na) | (Inferred::Na, Inferred::Known(x, qx)) => {
            Inferred::Known(x, max_qualifier(test, qx))
        }
        (Inferred::Na, Inferred::Na) => Inferred::Na,
        _ => Inferred::Unknown,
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
        Inferred::Unknown => "an unknown type".to_owned(),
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
    fn an_array_takes_only_what_it_holds() {
        let types = "type A\n    int n = 0\ntype B\n    int n = 0\n";
        for source in [
            // Each measured on TradingView (2026-12-03, 2026-12-24).
            "box.all.push(line.new(0, 1.0, 1, 2.0))\n",
            "table.all.push(1)\n",
            "box.all.includes(1)\n",
            "array.push(box.all, 1)\n",
            "array.push(id = box.all, value = 1)\n",
            "a = array.new<box>()\na.unshift(1)\n",
            "a = array.new_line()\na.set(0, \"x\")\n",
            "a = array.new_line()\na.insert(0, box.all.first())\n",
            "a = array.new_label()\na.fill(true)\n",
            "a = array.new_float()\na.push(\"x\")\n",
            "a = array.new_string()\na.indexof(1)\n",
            "a = array.new_int()\na.push(1.5)\n",
            "a = array.new_int()\nx = a.includes(close)\n",
            "a = array.new_bool()\na.push(1)\n",
            "a = array.from(1, 2)\na.push(3.5)\n",
            "box.all.concat(line.all)\n",
            "a = array.new_int()\na.concat(array.new_float())\n",
            "a = array.new_string()\na.lastindexof(close)\n",
            "a = array.new_string()\na.push(array.new_string())\n",
            &format!("{types}a = array.new<A>()\na.push(B.new())\n"),
        ] {
            let found = check(source);
            assert_eq!(found.len(), 1, "{source}: {found:?}");
            assert_eq!(found[0].code, "CE10123", "{source}");
        }
        for source in [
            "box.all.push(box.new(0, 1.0, 1, 2.0))\n",
            "box.all.push(na)\nbox.all.includes(na)\n",
            "a = array.new_float()\na.push(1)\na.push(close)\na.set(0, bar_index)\na.fill(time)\n",
            "a = array.from(1, 2.5)\na.push(3.5)\na.includes(close)\n",
            "a = array.from(na, 1, close)\na.push(3.5)\n",
            "f(x) => x\na = array.from(1, f(2.5))\na.push(3.5)\n",
            "a = array.new_int()\na.push(time)\na.push(4 / 2)\na.push(bar_index / 2)\n",
            "a = array.new_int()\na.push(math.round(close))\n",
            "a = array.new_float()\na.concat(array.new_int())\n",
            "a = array.from(nz(bar_index, 1.5))\na.push(2.5)\na := array.new_float()\n",
            "a = array.from(0, nz(bar_index, 1.5))\na.push(2.5)\n",
            "enum E\n    x\n    y\na = array.new<E>()\na.push(E.x)\nb = a.includes(E.y)\n",
            "a = array.new_float()\na.fill(0.0, 1, 2)\na.insert(0, 1.0)\n",
            "f(x) => x\na = array.new_line()\na.push(f(1))\n",
            "f(x) =>\n    x.push(1)\nf(array.new_int())\n",
            &format!("{types}a = array.new<A>()\na.push(A.new())\na.includes(a.first())\n"),
        ] {
            assert!(check(source).is_empty(), "{source}: {:?}", check(source));
        }
    }

    /// A library may export a method called like the builtin, which this checker cannot see.
    #[test]
    fn a_method_of_an_array_is_left_alone_where_a_library_is_imported() {
        let found = |source: &str| {
            let mut parser = Parser::new(
                Lexer::new(source).lex().tokens,
                crate::Limits::default(),
                HashSet::new(),
            );
            let (statements, _) = parser.parse();
            TypeChecker::check_program(&statements, true)
                .diagnostics
                .len()
        };
        assert_eq!(found("a = array.new_bool()\nx = a.join(\",\")\n"), 0);
        assert_eq!(found("a = array.new_bool()\nx = array.join(a, \",\")\n"), 1);
    }

    /// Which numbers are whole ones on TradingView (measured 2026-12-24), by what an array of ints
    /// takes.
    #[test]
    fn an_int_array_takes_what_gives_an_int_on_tradingview() {
        for value in [
            "ta.median(bar_index, 5)",
            "ta.range(bar_index, 5)",
            "ta.mode(bar_index, 5)",
            "ta.change(bar_index)",
            "ta.valuewhen(true, bar_index, 0)",
            "ta.barssince(true)",
            "ta.highestbars(5)",
            "ta.lowestbars(5)",
            "ta.highestbars(bar_index, 5)",
            "fixnan(bar_index)",
            "nz(bar_index)",
            "nz(bar_index, 1)",
            "math.abs(bar_index)",
            "math.max(bar_index, 1)",
            "math.min(bar_index, 1)",
            "math.floor(close)",
            "math.ceil(close)",
            "math.round(close)",
            "str.length(\"a\")",
            "str.pos(\"a\", \"b\")",
            "int(close)",
            "timestamp(2020, 1, 1)",
            "time(\"D\")",
            "time_close(\"D\")",
            "year(time)",
            "month(time)",
            "dayofweek(time)",
            "hour(time)",
            "weekofyear(time)",
            "minute(time)",
            "second(time)",
            "dayofmonth(time)",
            "timeframe.in_seconds(\"D\")",
            "bar_index / 2",
            "bar_index % 2",
            "bar_index * 2",
            "-bar_index",
            "bar_index + 1",
            "5 / 2",
            "bar_index[1]",
            "(close > 1 ? bar_index : 1)",
            "array.size(array.new_int())",
            "array.sum(array.from(1, 2))",
            "array.avg(array.from(1, 2))",
            "array.max(array.from(1, 2))",
            "array.min(array.from(1, 2))",
            "array.range(array.from(1, 2))",
            "array.median(array.from(1, 2))",
            "array.mode(array.from(1, 2))",
            "array.stdev(array.from(1, 2))",
            "array.variance(array.from(1, 2))",
            "array.get(array.from(1, 2), 0)",
            "array.first(array.from(1, 2))",
            "array.last(array.from(1, 2))",
            "array.pop(array.from(1, 2))",
            "array.percentrank(array.from(1, 2), 0)",
            "array.percentile_nearest_rank(array.from(1, 2), 50)",
            "array.indexof(array.from(1, 2), 1)",
            "array.binary_search(array.from(1, 2), 1)",
            "array.from(1, 2).sum()",
            "array.from(1, 2).range()",
            "matrix.rows(matrix.new<int>(1, 1, 0))",
            "matrix.sum(matrix.new<int>(1, 1, 0), 1).get(0, 0)",
            "matrix.max(matrix.new<int>(1, 1, 0))",
            "matrix.avg(matrix.new<int>(1, 1, 0))",
            "matrix.mode(matrix.new<int>(1, 1, 0))",
            "matrix.trace(matrix.new<int>(1, 1, 0))",
            "matrix.det(matrix.new<int>(1, 1, 0))",
            "matrix.rank(matrix.new<int>(1, 1, 0))",
            "last_bar_index",
            "time",
            "timenow",
            "time_close",
            "hour",
            "dayofweek",
            "year",
            "timeframe.multiplier",
            "syminfo.minmove",
            "syminfo.pricescale",
            "syminfo.employees",
            "syminfo.shareholders",
            "syminfo.shares_outstanding_total",
            "syminfo.recommendations_buy",
            "syminfo.expiration_date",
            "last_bar_time",
            "chart.left_visible_bar_time",
            "input.int(1)",
            "input.time(0)",
            "line.new(1, 1, 2, 2).get_x1()",
            "box.new(1, 1, 2, 2).get_left()",
            "label.new(1, 1).get_x()",
            "chart.point.now().index",
            "chart.point.now().time",
            "request.security(syminfo.tickerid, \"D\", bar_index)",
        ] {
            let source = format!("a = array.new_int()\na.push({value})\n");
            assert!(check(&source).is_empty(), "{value}: {:?}", check(&source));
        }
        for value in [
            "ta.pivotlow(bar_index, 2, 2)",
            "ta.sma(bar_index, 5)",
            "ta.stdev(bar_index, 5)",
            "ta.cum(bar_index)",
            "nz(close, 1)",
            "math.round(close, 1)",
            "math.log(bar_index)",
            "math.round_to_mintick(bar_index)",
            "str.tonumber(\"1\")",
            "float(bar_index)",
            "bar_index * 1.0",
            "(close > 1 ? 1 : 2.5)",
            "color.r(color.red)",
            "volume",
            "hl2",
            "syminfo.mintick",
            "syminfo.pointvalue",
            "math.pi",
        ] {
            let found = check(&format!("a = array.new_int()\na.push({value})\n"));
            assert_eq!(found.len(), 1, "{value}: {found:?}");
        }
    }

    /// Measured on TradingView (2026-12-24).
    #[test]
    fn the_counter_of_a_loop_is_what_it_starts_from() {
        for (start, end, whole) in [
            ("0", "close", true),
            ("0", "2.5", true),
            ("0", "math.max(close, 1)", true),
            ("0", "10 by 2", true),
            // Refused there; its counter is not known here.
            ("0", "1 by 0.5", true),
            ("1.5", "4", false),
        ] {
            let source = format!("a = array.new_int()\nfor i = {start} to {end}\n    a.push(i)\n");
            assert_eq!(check(&source).is_empty(), whole, "{start} to {end}");
        }
        let call = "n = input.float(10)\nf(int i) => close[i]\nfor i = 0 to n\n    x = f(i)\n";
        assert!(check(call).is_empty(), "{:?}", check(call));
    }

    #[test]
    fn an_array_function_takes_only_the_arrays_it_can_work_with() {
        for source in [
            // Each measured on TradingView (2026-12-03, 2026-12-24).
            "x = box.all.join(\",\")\n",
            "x = box.all.sum()\n",
            "box.all.sort()\n",
            "x = str.tostring(box.all)\n",
            "enum E\n    x\narray<E> a = array.new<E>()\nb = str.tostring(a)\n",
            "x = array.avg(line.all)\n",
            "a = array.new_label()\nx = a.max()\n",
            "a = array.new_string()\nx = a.sum()\n",
            "a = array.new_bool()\nx = a.sum()\n",
            "a = array.new_bool()\nx = a.join(\",\")\n",
            "a = array.new_color()\na.sort()\n",
            "a = array.new_int()\nx = a.every()\n",
            "type T\n    int n\na = array.new<T>()\nx = a.sum()\n",
            "type T\n    int n\na = array.new<T>()\nx = str.tostring(a)\n",
            "a = array.new_color()\nx = str.tostring(a)\n",
        ] {
            let found = check(source);
            assert_eq!(found.len(), 1, "{source}: {found:?}");
            assert_eq!(found[0].code, "CE10123", "{source}");
        }
        for source in [
            "a = array.new_string()\na.sort()\nx = a.join(\",\")\ny = str.tostring(a)\n",
            "a = array.new_float()\nx = a.sum() + a.max()\ny = str.tostring(a)\n",
            "a = array.new_string()\nx = a.sort_indices()\n",
            "a = array.new_bool()\nx = a.every() or a.some()\ny = str.tostring(a)\n",
            "f(a) => a.sum()\nx = f(array.new_int())\n",
            "x = box.all.size()\nbox.all.reverse()\ny = box.all.slice(0, 1)\n",
        ] {
            assert!(check(source).is_empty(), "{source}: {:?}", check(source));
        }
    }

    #[test]
    fn an_array_of_one_type_is_not_put_where_another_is_declared() {
        let field = "type T\n    array<line> items\n    float n\n";
        for (source, code) in [
            // Each measured on TradingView (2026-12-03, 2026-12-24).
            ("a = box.all\na := line.all\n".to_owned(), "PINE3032"),
            (format!("{field}t = T.new(box.all)\n"), "CE10123"),
            (
                "a = array.new_int()\na := array.new_float()\n".to_owned(),
                "PINE3032",
            ),
            (
                "a = matrix.new<int>(1, 1)\na := matrix.new<string>(1, 1)\n".to_owned(),
                "PINE3032",
            ),
            (
                "a = array.new<box>()\na := array.new<line>()\n".to_owned(),
                "PINE3032",
            ),
            (
                format!("{field}t = T.new(array.new<box>(), 1.0)\n"),
                "CE10123",
            ),
            (
                format!("{field}t = T.new(n = 1.0, items = box.all)\n"),
                "CE10123",
            ),
        ] {
            let found = check(&source);
            assert_eq!(found.len(), 1, "{source}: {found:?}");
            assert_eq!(found[0].code, code, "{source}");
        }
        for source in [
            "a = box.all\na := box.all.copy()\na := na\n",
            "a = array.new_float()\na := array.from(1, 2)\n",
            "a = array.from(1, 2.5)\na := array.new_float()\n",
            "a = array.new_float()\na := array.new_int()\n",
            &format!("{field}t = T.new(line.all)\nu = T.new()\nv = T.new(na, 2)\n"),
            &format!("{field}t = T.new(n = 1.0)\nf(x) => T.new(x)\nu = f(box.all)\n"),
        ] {
            assert!(check(source).is_empty(), "{source}: {:?}", check(source));
        }
    }

    #[test]
    fn a_function_is_not_given_a_value_of_another_type() {
        let types = "type A\n    int n = 0\ntype B\n    int n = 0\n";
        // Each measured on TradingView (2026-12-24).
        for source in [
            "f(array<line> a) => a.size()\nx = f(box.all)\n",
            "f(array<float> a, int n = 1) => a.size()\nx = f(box.all, 2)\n",
            "f(array<int> a) => a.size()\nx = f(array.new<float>())\n",
            "f(line a) => 1\nx = f(box.new(0, 1.0, 1, 2.0))\n",
            "f(int a) => a\nx = f(close)\n",
            "f(float a) => a\nx = f(\"s\")\n",
            "f(float a) => a\nx = f(true)\n",
            "f(string a) => a\nx = f(1)\n",
            "f(color a) => 1\nx = f(1)\n",
            &format!("{types}f(A a) => a.n\nx = f(1)\n"),
            &format!("{types}f(A a) => a.n\nx = f(B.new(1))\n"),
        ] {
            let found = check(source);
            assert_eq!(found.len(), 1, "{source}: {found:?}");
            assert_eq!(found[0].code, "PINE3066", "{source}");
        }
        for source in [
            "f(array<float> a) => a.size()\nx = f(array.new<int>())\n",
            "f(int a) => a\nx = f(bar_index / 2)\ny = f(time)\n",
            "f(line a) => 1\nx = f(na)\n",
            "f(a) => a\nx = f(box.all)\n",
        ] {
            assert!(check(source).is_empty(), "{source}: {:?}", check(source));
        }
    }

    #[test]
    fn an_operator_takes_only_the_types_it_does_on_tradingview() {
        let types = "type T\n    int n\nenum E\n    x\n    y\n";
        // Each measured on TradingView (2026-12-24).
        for source in [
            "b = box.new(0, 1.0, 1, 2.0)\nx = box.all.first() == b\n",
            "b = box.new(0, 1.0, 1, 2.0)\nx = b != b\n",
            "t = table.new(position.top_right, 1, 1)\nx = t == t\n",
            "l = linefill.all\nx = l.first() == l.last()\n",
            "l = polyline.all\nx = l.first() == l.last()\n",
            "a = array.new<float>()\nx = a == a\n",
            "a = matrix.new<float>(1, 1)\nx = a == a\n",
            "a = map.new<int, int>()\nx = a == a\n",
            "x = line.new(0, 1.0, 1, 2.0) == box.new(0, 1.0, 1, 2.0)\n",
            "x = box.all.size() + box.all\n",
            "f(a) => a\nx = f(1) + box.all\n",
            "x = line.new(0, 1.0, 1, 2.0) + 1\n",
            "a = array.new<float>()\nx = a > 1\n",
            "a = map.new<int, int>()\nx = a * 2\n",
            &format!("{types}t = T.new(1)\nx = t == t\n"),
        ] {
            let found = check(source);
            assert_eq!(found.len(), 1, "{source}: {found:?}");
            assert_eq!(found[0].code, "PINE3034", "{source}");
        }
        for source in [
            "l = line.new(0, 1.0, 1, 2.0)\nx = l == l\ny = line.all.first() != l\n",
            "l = label.new(0, 1.0, \"a\")\nx = l != l\n",
            &format!("{types}e = E.x\nx = e == E.y\n"),
            &format!("{types}t = T.new(1)\nx = t.n == 1\n"),
        ] {
            assert!(check(source).is_empty(), "{source}: {:?}", check(source));
        }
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
