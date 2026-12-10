//! Static type checker, run after parsing and before the script ever executes. Ported
//! from `PineTypeChecker.swift` + `PineTypeChecker+Expressions.swift`.

use std::collections::{HashMap, HashSet};

use super::builtin_overloads;
use super::builtin_types::{self, value_type_name};
use super::language_rules;
use super::callables::{Callables, Given, NoFit, Resolution};
use super::types::{Ty, TyId, Types};
use crate::pine::compiler::{registry, symbol_catalog};
use crate::pine::language::{LanguageVersion, lower::Sites};
use crate::pine::outputs::visuals::FillForm;
use crate::pine::syntax::ast::{
    Argument, AssignmentOperator, BinaryOperator, Blank, DeclarationMode, Expression, FunctionKind,
    Literal, Qualifier, Statement, TypeAnnotation, TypeRef, UnaryOperator,
};
use crate::pine::syntax::scopes;
use crate::pine::syntax::traversal::{assigned_names, blocks_within};
use crate::pine::{Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange, ValueType};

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
    /// The names (by source offset) whose history is read while they hold a value of a user type,
    /// an object or an enum.
    pub user_type_histories: HashSet<usize>,
    /// The `fill()` call sites whose colours are all `const`.
    pub constant_fills: HashSet<usize>,
    /// The form of each `fill()` call site, which says what its positional arguments are.
    pub fill_forms: HashMap<usize, FillForm>,
    /// The structures and functions that give something other than `na` where their last line
    /// gives nothing, by the source offset they start at (see [`Blank`]).
    pub blanks: HashMap<usize, Blank>,
    /// The same for `request.security` calls, by call-site number: what one gives before its
    /// expression has a value.
    pub request_blanks: HashMap<usize, Blank>,
    /// The expressions whose version gives them a meaning [`lower`](crate::pine::language::lower)
    /// has to write into the tree.
    pub sites: Sites,
}

type Scope = HashMap<String, Inferred>;

/// The `bool` parameters of builtins that a script gives something other than a literal, with
/// their positions.
const BOOL_PARAMETERS: [(&str, &str, usize); 14] = [
    ("alertcondition", "condition", 0),
    ("array.covariance", "biased", 2),
    ("array.stdev", "biased", 1),
    ("array.variance", "biased", 1),
    ("plot", "trackprice", 5),
    ("plot", "join", 8),
    ("ta.barssince", "condition", 0),
    ("ta.pivot_point_levels", "anchor", 1),
    ("ta.pivot_point_levels", "developing", 2),
    ("ta.stdev", "biased", 2),
    ("ta.tr", "handle_na", 0),
    ("ta.valuewhen", "condition", 0),
    ("ta.variance", "biased", 2),
    ("strategy.close", "immediately", 5),
];

/// The colour parameters of the functions that took `transp`, with their positions.
const COLOR_PARAMETERS: [(&str, &str, usize); 7] = [
    ("plot", "color", 2),
    ("plotshape", "color", 4),
    ("plotchar", "color", 4),
    ("plotarrow", "colorup", 2),
    ("plotarrow", "colordown", 3),
    ("bgcolor", "color", 0),
    ("fill", "color", 2),
];

/// The functions whose `offset` is one value for the whole script, with its position.
const OFFSETS: [(&str, usize); 6] = [
    ("plot", 7),
    ("plotshape", 5),
    ("plotchar", 5),
    ("plotarrow", 4),
    ("bgcolor", 1),
    ("barcolor", 1),
];

/// What the calls of a function pass to one of its parameters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Passed {
    ConstantInt,
    OtherInt,
    /// Constant `int`s and other `int`s.
    Mixed,
    Other,
}

impl Passed {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (a, b) if a == b => a,
            (Self::Other, _) | (_, Self::Other) => Self::Other,
            _ => Self::Mixed,
        }
    }
}

/// The names reassigned inside a block of the script: of an `if`, loop, `switch` or function.
fn assigned_in_blocks(statements: &[Statement]) -> HashSet<String> {
    statements
        .iter()
        .flat_map(blocks_within)
        .flat_map(assigned_names)
        .collect()
}

pub struct TypeChecker {
    language: LanguageVersion,
    diagnostics: Vec<Diagnostic>,
    reassigned: HashSet<String>,
    /// The names reassigned inside a block, which are series in every version.
    reassigned_locally: HashSet<String>,
    sites: Sites,
    /// What the calls of each callable pass to each of its parameters, for the versions where
    /// that decides how the body's arithmetic reads.
    passed: HashMap<(usize, usize), Passed>,
    /// The parameters of the function being checked that some calls give a constant `int` and
    /// others do not.
    mixed_parameters: HashSet<String>,
    /// Whether `request.*()` takes series arguments.
    dynamic_requests: bool,
    /// The names of `for [x, y] in` that mean an outer variable in the loop (`scopes::resolve`),
    /// by the loop's slot: whether that variable is a global.
    outer_reads: HashMap<scopes::Slot, bool>,
    /// What the function being checked saw before its parameters were added.
    function_globals: Scope,
    types: Types,
    enums: HashSet<String>,
    /// The fields of each user type the script declares, in order.
    udts: HashMap<String, Vec<(String, Ty)>>,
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
    user_type_histories: HashSet<usize>,
    constant_fills: HashSet<usize>,
    fill_forms: HashMap<usize, FillForm>,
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
    pub fn check_program(
        statements: &[Statement],
        imports: bool,
        language: LanguageVersion,
    ) -> Checked {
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
        let callables = Callables::collect(statements, &enums);
        let callables_len = callables.len();
        let mut checker = Self {
            language,
            diagnostics: Vec::new(),
            reassigned: assigned_names(statements),
            reassigned_locally: assigned_in_blocks(statements),
            sites: Sites::default(),
            passed: HashMap::new(),
            mixed_parameters: HashSet::new(),
            dynamic_requests: language_rules::dynamic_requests(statements, language),
            outer_reads: scopes::resolve(statements)
                .unread()
                .iter()
                .map(|(slot, variable)| (*slot, matches!(variable, scopes::Binding::Global(_))))
                .collect(),
            function_globals: Scope::new(),
            types: Types::default(),
            enums,
            udts,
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
            user_type_histories: HashSet::new(),
            constant_fills: HashSet::new(),
            fill_forms: HashMap::new(),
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
        // A body is read before the calls below it, so what they pass needs another pass.
        let mut again = checker.read_unsettled || !checker.passed.is_empty();
        while again && passes <= checker.returns.len() {
            passes += 1;
            let before = (
                checker.returns.clone(),
                checker.returns_blank.clone(),
                checker.passed.clone(),
            );
            checker.reset_pass();
            checker.check_statements(statements, &mut Scope::new());
            again = (&checker.returns, &checker.returns_blank, &checker.passed)
                != (&before.0, &before.1, &before.2);
        }
        checker.report_recursion();
        if language.rules().na_bools {
            // A bool that has no value is na, like anything else.
            checker.blanks.clear();
            checker.request_blanks.clear();
        }
        Checked {
            diagnostics: checker.diagnostics,
            resolutions: checker.resolutions,
            builtin_methods: checker.builtin_methods,
            candidates: checker.candidates,
            maybe_builtin: checker.maybe_builtin,
            either: checker.either,
            user_type_histories: checker.user_type_histories,
            constant_fills: checker.constant_fills,
            fill_forms: checker.fill_forms,
            blanks: checker.blanks,
            request_blanks: checker.request_blanks,
            sites: checker.sites,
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
        self.user_type_histories.clear();
        self.blanks.clear();
        self.request_blanks.clear();
        self.bool_arguments.clear();
        self.sites = Sites::default();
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
                    mode,
                    ..
                } => {
                    self.declare(name, *mode, *annotation, type_ref.as_ref(), value, scope);
                    let declared = scope.get(name).copied().unwrap_or(Inferred::Unknown);
                    self.last = declared;
                    gives = self.last_line(declared, Some(name), false);
                }
                Statement::Assignment {
                    name,
                    op,
                    value,
                    range,
                } => {
                    self.assign(name, *op, value, range.start.offset, scope);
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
                    self.require_bool(value, "if condition", condition);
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
                    let mut operands = vec![self.infer(from, scope), self.infer(to, scope)];
                    if let Some(step) = step {
                        operands.push(self.infer(step, scope));
                    }
                    let mut inner = scope.clone();
                    let all_int = operands.iter().all(|o| o.kind() == Some(ValueType::Int));
                    let any_float = operands.iter().any(|o| o.kind() == Some(ValueType::Float));
                    inner.insert(
                        variable.clone(),
                        if all_int {
                            Inferred::Known(ValueType::Int, Some(Qualifier::Series))
                        } else if any_float {
                            Inferred::Known(ValueType::Float, Some(Qualifier::Series))
                        } else {
                            Inferred::Unknown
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
                    self.require_bool(value, "while condition", condition);
                    self.block(body, scope);
                    let body_gives = std::mem::take(&mut self.gives);
                    gives = self.record_blank(statement, body_gives);
                }
                Statement::Once {
                    condition, body, ..
                } => {
                    if let Some(condition) = condition {
                        let value = self.infer(condition, scope);
                        self.require_bool(value, "once condition", condition);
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
                            let value = self.infer(condition, scope);
                            if subject.is_none() {
                                self.require_bool(value, "switch arm condition", condition);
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
                    self.mixed_parameters.clear();
                    for (position, parameter) in parameters.iter().enumerate() {
                        let passed = self
                            .current
                            .and_then(|id| self.passed.get(&(id, position)));
                        match passed {
                            Some(Passed::ConstantInt) => {
                                inner.insert(
                                    parameter.name.clone(),
                                    Inferred::Known(ValueType::Int, Some(Qualifier::Constant)),
                                );
                            }
                            Some(Passed::Mixed) => {
                                self.mixed_parameters.insert(parameter.name.clone());
                            }
                            _ => {}
                        }
                    }
                    self.check_statements(body, &mut inner);
                    self.untyped_parameters.clear();
                    self.parameter_names.clear();
                    self.mixed_parameters.clear();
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
        mode: DeclarationMode,
        annotation: TypeAnnotation,
        type_ref: Option<&TypeRef>,
        expression: &Expression,
        scope: &mut Scope,
    ) {
        let value = self.infer(expression, scope);
        // A reassignment inside a block makes a variable series. One at the script's own level
        // keeps the qualifier of what is assigned, except that from v6 on it also makes a `var`
        // or `varip` variable series, as TradingView's compiler has it.
        let series = self.reassigned_locally.contains(name)
            || (mode != DeclarationMode::Ordinary
                && !self.language.rules().sticky_qualifiers
                && self.reassigned.contains(name));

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
        let value = match annotation.kind {
            Some(ValueType::Bool) => self.as_bool(value, expression),
            _ => value,
        };
        if annotation.kind == Some(ValueType::Bool) {
            self.refuse_na_bool(value, expression);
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
        at: usize,
        scope: &mut Scope,
    ) {
        let value = self.infer(expression, scope);
        let Some(target) = scope.get(name).copied() else {
            return;
        };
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
        let Inferred::Known(kind, qualifier) = target else {
            return;
        };
        let mut result = value;
        if let AssignmentOperator::Compound(underlying) = op {
            if underlying == BinaryOperator::Divide && self.divides_as_int(target, value) {
                self.sites.truncated_assignments.insert(at);
            }
            result = self.binary(
                underlying,
                target,
                value,
                expression.range(),
                expression.range(),
                expression.range(),
            );
        } else if kind == ValueType::Bool {
            result = self.as_bool(result, expression);
            self.refuse_na_bool(result, expression);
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
        // A reassignment at the script's own level carries its value's qualifier on.
        scope.insert(
            name.to_owned(),
            Inferred::Known(kind, max_qualifier(qualifier, result.qualifier())),
        );
    }

    /// Whether `a / b` is the integer division of a version that has one: two `const int`s.
    fn divides_as_int(&self, a: Inferred, b: Inferred) -> bool {
        let constant_int =
            |value| value == Inferred::Known(ValueType::Int, Some(Qualifier::Constant));
        self.language.rules().const_int_division && constant_int(a) && constant_int(b)
    }

    /// `value`, which `expression` gives to something that takes a `bool`. A version that reads a
    /// number as one takes it, with a warning; the others leave it to be refused.
    fn as_bool(&mut self, value: Inferred, expression: &Expression) -> Inferred {
        let Inferred::Known(ValueType::Int | ValueType::Float, qualifier) = value else {
            return value;
        };
        if !self.language.rules().numeric_bools {
            return value;
        }
        self.sites.truths.insert(Sites::of(expression));
        self.warn(
            "PINE3033",
            "This takes a 'bool' argument and is given a number: na and 0 read as false. Pine \
             Script v6 does not take it, so compare the number or wrap it in bool()."
                .to_owned(),
            expression.range(),
        );
        Inferred::Known(ValueType::Bool, qualifier)
    }

    /// `na` given to something that is a `bool`, in a version without `na` bools.
    fn refuse_na_bool(&mut self, value: Inferred, expression: &Expression) {
        if value == Inferred::Na && !self.language.rules().na_bools {
            self.error(
                "PINE3021",
                "Boolean values cannot be na in Pine v6.".to_owned(),
                expression.range(),
            );
        }
    }

    fn warn(&mut self, code: &str, message: String, range: SourceRange) {
        let mut diagnostic =
            Diagnostic::error(code, DiagnosticCategory::Semantic, message, range);
        diagnostic.severity = DiagnosticSeverity::Warning;
        self.diagnostics.push(diagnostic);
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
        let names = ["a", "b", "c", "d"][..arity.min(4)].join(", ");
        let callee = callee(expression);
        self.error(
            "PINE3069",
            format!(
                "{callee} returns {arity} values, which one variable or operand cannot hold: bind them together, as in `[{names}] = {callee}(…)`."
            ),
            expression.range(),
        );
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
            Expression::Identifier(name, _) => {
                if let Some(value) = scope.get(name) {
                    *value
                } else if let Some(value) = self.field_path(name, scope) {
                    value
                } else {
                    self.builtin_identifier(name)
                }
            }
            Expression::Unary { op, operand, range } => {
                let operand_inferred = self.infer(operand, scope);
                self.unary(*op, operand_inferred, operand, *range)
            }
            Expression::Binary {
                lhs,
                op,
                rhs,
                range,
                ..
            } => {
                let mut a = self.infer(lhs, scope);
                let mut b = self.infer(rhs, scope);
                if matches!(op, BinaryOperator::Equal | BinaryOperator::NotEqual) {
                    self.check_na_comparison(lhs, rhs, *range);
                }
                if matches!(op, BinaryOperator::And | BinaryOperator::Or) {
                    a = self.as_bool(a, lhs);
                    b = self.as_bool(b, rhs);
                } else if matches!(op, BinaryOperator::Equal | BinaryOperator::NotEqual) {
                    // `x > 0 == 1`: the number stands for a bool.
                    if a.kind() == Some(ValueType::Bool) {
                        b = self.as_bool(b, rhs);
                    } else if b.kind() == Some(ValueType::Bool) {
                        a = self.as_bool(a, lhs);
                    }
                }
                if *op == BinaryOperator::Divide {
                    if self.divides_as_int(a, b) {
                        self.sites.truncations.insert(Sites::of(expression));
                    }
                    self.check_mixed_division(lhs, rhs, *range);
                }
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
                self.require_bool(test, "Ternary condition", condition);
                self.refuse_na_bool(test, condition);
                if a.kind() == Some(ValueType::Bool) {
                    self.refuse_na_bool(b, when_false);
                } else if b.kind() == Some(ValueType::Bool) {
                    self.refuse_na_bool(a, when_true);
                }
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
                    // `nz()` of a bool is a bool, where the replacement it falls back on is 0.
                    if name == "nz"
                        && result.kind() == Some(ValueType::Bool)
                        && self.language.rules().na_bools
                    {
                        self.sites.truths.insert(Sites::of(expression));
                    }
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
                Inferred::Unknown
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

    fn require_bool(&mut self, value: Inferred, what: &str, expression: &Expression) {
        if let Inferred::Known(kind, _) = self.as_bool(value, expression)
            && kind != ValueType::Bool
        {
            self.error(
                "PINE3033",
                format!("{what} must be bool, got {}.", value_type_name(kind)),
                expression.range(),
            );
        }
    }

    fn unary(
        &mut self,
        op: UnaryOperator,
        operand: Inferred,
        expression: &Expression,
        range: SourceRange,
    ) -> Inferred {
        // `not` gives a bool whatever it is applied to, also to what is not known yet.
        if op == UnaryOperator::Not {
            self.require_bool(operand, "Operand of 'not'", expression);
            return Inferred::Known(ValueType::Bool, operand.qualifier());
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
        if op.is_comparison() && (a == Inferred::Na || b == Inferred::Na) {
            return Inferred::Known(ValueType::Bool, Some(Qualifier::Series));
        }
        let (Some(x), Some(y)) = (a.kind(), b.kind()) else {
            // A comparison, `and` and `or` give a bool whatever their operands are, also when one
            // is not known yet: it is what makes a last line of one read false, not na, when empty.
            if op.is_comparison() || matches!(op, BinaryOperator::And | BinaryOperator::Or) {
                if !op.is_comparison() {
                    let symbol = op.symbol();
                    self.refuse_non_bool(a, &format!("Operand of '{symbol}'"), left);
                    self.refuse_non_bool(b, &format!("Operand of '{symbol}'"), right);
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
                self.refuse_non_bool(a, &format!("Operand of '{symbol}'"), left);
                self.refuse_non_bool(b, &format!("Operand of '{symbol}'"), right);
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
            BinaryOperator::Divide | BinaryOperator::TruncDivide => {
                if is_numeric(x) && is_numeric(y) {
                    if self.divides_as_int(a, b) {
                        return Inferred::Known(ValueType::Int, qualifier);
                    }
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

    /// `x == na`, which is never true: v6 refuses it, v5 warns.
    fn check_na_comparison(&mut self, lhs: &Expression, rhs: &Expression, range: SourceRange) {
        let na = |side: &Expression| matches!(side, Expression::Literal(Literal::Na, _));
        if !na(lhs) && !na(rhs) {
            return;
        }
        let message =
            "Cannot compare a value to \"na\" directly. Use the \"na()\" function instead.";
        if self.language.rules().na_comparisons {
            self.warn("CE10187", message.to_owned(), range);
        } else {
            self.error("CE10187", message.to_owned(), range);
        }
    }

    /// `na()`, `nz()`, `fixnan()` of a bool, and `array.new_bool` filled with `na`, which a
    /// version without `na` bools refuses.
    fn check_na_functions(&mut self, name: &str, arguments: &[Argument], values: &[Inferred]) {
        if self.language.rules().na_bools {
            return;
        }
        if matches!(name, "na" | "nz" | "fixnan")
            && values.first().and_then(|value| value.kind()) == Some(ValueType::Bool)
        {
            self.error(
                "CE10123",
                format!(
                    "Cannot call \"{name}\" with a \"bool\" argument. Boolean values cannot be \
                     na in Pine v6."
                ),
                arguments[0].value.range(),
            );
        }
        if name == "array.new_bool"
            && let Some(value) =
                builtin_types::given(arguments, values, "initial_value", 1).copied()
            && let Some(argument) = arguments.last()
        {
            self.refuse_na_bool(value, &argument.value);
        }
    }

    /// An operand of `and` or `or` that has been through [`Self::as_bool`].
    fn refuse_non_bool(&mut self, value: Inferred, what: &str, range: SourceRange) {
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

    /// A division by or of a parameter that is a constant `int` in some calls only: TradingView
    /// reads the body once per kind of call, and here it is read once, as a fraction.
    fn check_mixed_division(&mut self, lhs: &Expression, rhs: &Expression, range: SourceRange) {
        let mixed = [lhs, rhs].iter().any(|operand| {
            matches!(operand, Expression::Identifier(name, _)
                if self.mixed_parameters.contains(name))
        });
        if mixed {
            self.warn(
                "PINE3078",
                "This function is called with constant and with other `int` arguments. The \
                 division keeps its fraction for all of them; TradingView drops it for the \
                 constant ones."
                    .to_owned(),
                range,
            );
        }
    }

    // MARK: Calls

    /// A number given for a `bool` parameter, of a builtin or of the script's own function: v5
    /// casts it, v6 refuses it.
    fn check_bool_parameters(
        &mut self,
        name: &str,
        arguments: &[Argument],
        values: &mut [Inferred],
    ) {
        let own = match self.callables.declared(name) {
            [only] => Some(*only),
            [] => None,
            // Which of several overloads is meant is the resolution's to say.
            _ => return,
        };
        for (position, argument) in arguments.iter().enumerate() {
            let label = argument.name.as_deref();
            let takes_bool = match own {
                Some(id) => {
                    let parameters = &self.callables.get(id).params;
                    let parameter = match label {
                        Some(label) => parameters.iter().find(|p| p.name == label),
                        None => parameters.get(position),
                    };
                    parameter.is_some_and(|p| p.ty == Some(Ty::Scalar(ValueType::Bool)))
                }
                None => BOOL_PARAMETERS.iter().any(|(function, parameter, at)| {
                    *function == name
                        && label.map_or(*at == position, |label| label == *parameter)
                }),
            };
            if !takes_bool {
                continue;
            }
            values[position] = self.as_bool(values[position], &argument.value);
            if let Some(kind @ (ValueType::Int | ValueType::Float)) = values[position].kind() {
                self.error(
                    "CE10123",
                    format!(
                        "Cannot call \"{name}\" with a \"{}\" argument where a \"bool\" is \
                         expected.",
                        value_type_name(kind)
                    ),
                    argument.value.range(),
                );
            }
        }
    }

    /// v5's `transp` has no effect on a colour that is worked out at run time, as TradingView's
    /// own warning says.
    fn note_inert_transparency(
        &mut self,
        name: &str,
        arguments: &[Argument],
        values: &[Inferred],
        site: usize,
    ) {
        if !arguments
            .iter()
            .any(|argument| argument.name.as_deref() == Some("transp"))
        {
            return;
        }
        let series = COLOR_PARAMETERS
            .iter()
            .filter(|(function, ..)| *function == name)
            .any(|(_, parameter, position)| {
                builtin_types::given(arguments, values, parameter, *position)
                    .is_some_and(|value| value.qualifier() == Some(Qualifier::Series))
            });
        if series {
            self.sites.inert_transparency.insert(site);
        }
    }

    /// The arguments whose qualifier a version limits.
    fn check_qualifiers(&mut self, name: &str, arguments: &[Argument], values: &[Inferred]) {
        let series = |parameter: &str, position: usize| {
            let value = builtin_types::given(arguments, values, parameter, position)?;
            (value.qualifier() == Some(Qualifier::Series)).then(|| {
                arguments
                    .iter()
                    .find(|argument| argument.name.as_deref() == Some(parameter))
                    .or_else(|| arguments.get(position))
                    .map(|argument| argument.value.range())
            })?
        };
        let offset = OFFSETS
            .iter()
            .find(|(function, _)| *function == name)
            .and_then(|(_, position)| series("offset", *position));
        if let Some(range) = offset {
            let message = format!(
                "The \"offset\" argument of \"{name}\" must be \"simple int\", not a series."
            );
            if self.language.rules().sticky_qualifiers {
                // v5 draws the whole plot with the offset of the last bar.
                self.warn("CE10123", message, range);
            } else {
                self.error("CE10123", message, range);
            }
        }
        if !self.dynamic_requests
            && matches!(name, "request.security" | "request.security_lower_tf")
        {
            for (position, parameter) in ["symbol", "timeframe"].into_iter().enumerate() {
                if let Some(range) = series(parameter, position) {
                    self.error(
                        "CE10123",
                        format!(
                            "Cannot call \"{name}\" with a series \"{parameter}\": a \"simple \
                             string\" is expected when `dynamic_requests` is `false`."
                        ),
                        range,
                    );
                }
            }
        }
    }

    fn call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        site: usize,
        scope: &Scope,
        range: SourceRange,
    ) -> Inferred {
        let mut values: Vec<Inferred> = arguments
            .iter()
            .enumerate()
            .map(|(position, argument)| {
                if evaluates_expression(name, position, argument) {
                    self.infer_result(&argument.value, scope)
                } else {
                    self.infer(&argument.value, scope)
                }
            })
            .collect();
        self.check_bool_parameters(name, arguments, &mut values);
        self.note_bool_arguments(site, None, arguments, &values);
        // `levels.push(x)` reads as one dotted name: a variable (or a builtin series) and a method.
        if let Some((path, member)) = name.rsplit_once('.') {
            // A variable named like a namespace (`timeframe.change(timeframe)` with a `timeframe`
            // parameter) does not hide the namespace's function: a method it could be would have to
            // be declared by the script.
            let builtin = registry::is_function(name) && self.callables.declared(member).is_empty();
            if !builtin && let Some(receiver) = self.receiver_value(path, member, scope) {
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
            && self.udts.contains_key(object)
        {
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
        self.check_na_functions(name, arguments, &values);
        self.check_qualifiers(name, arguments, &values);
        self.note_inert_transparency(name, arguments, &values, site);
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
            "plot" => return self.inferred_of(&Ty::Plot, Some(Qualifier::Series)),
            "hline" => return self.inferred_of(&Ty::Hline, Some(Qualifier::Series)),
            "fill" => self.check_fill(arguments, &values, site),
            _ => {}
        }
        let result = builtin_types::call(name, arguments, &values, qualifier);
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
            if let Some(typed) = self.collection_result(namespace, member, &receiver) {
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
            values.first().map(|first| self.ty_of(*first))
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
    ) -> Option<Inferred> {
        let ty = match (namespace, receiver, member) {
            // The same members as `builtin_types` names, called on the collection.
            ("array", Ty::Array(_), "includes" | "every" | "some")
            | ("map", Ty::Map(..), "contains") => Ty::Scalar(ValueType::Bool),
            ("matrix", Ty::Matrix(_), member) if member.starts_with("is_") => {
                Ty::Scalar(ValueType::Bool)
            }
            // A bool matrix gives bools back, singly or as arrays and matrices of them.
            ("matrix", Ty::Matrix(element), "get") if **element == Ty::Scalar(ValueType::Bool) => {
                (**element).clone()
            }
            ("matrix", Ty::Matrix(element), "row" | "col" | "remove_row" | "remove_col")
                if **element == Ty::Scalar(ValueType::Bool) =>
            {
                Ty::Array(element.clone())
            }
            ("matrix", Ty::Matrix(element), "submatrix" | "transpose")
                if **element == Ty::Scalar(ValueType::Bool) =>
            {
                receiver.clone()
            }
            // A bool map gives bools back.
            ("map", Ty::Map(_, element), "get" | "put" | "remove")
                if **element == Ty::Scalar(ValueType::Bool) =>
            {
                (**element).clone()
            }
            (
                "array",
                Ty::Array(element),
                "get" | "first" | "last" | "pop" | "shift" | "remove",
            ) => (**element).clone(),
            ("array", Ty::Array(_), "copy" | "slice")
            | ("map", Ty::Map(..), "copy")
            | ("matrix", Ty::Matrix(_), "copy") => receiver.clone(),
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
    fn select(
        &mut self,
        id: usize,
        given: &[Given],
        site: usize,
        range: SourceRange,
    ) -> Inferred {
        self.note_passed(id, given);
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

    /// Joins what a call passes into what callable `id`'s parameters have been given so far.
    fn note_passed(&mut self, id: usize, given: &[Given]) {
        if !self.language.rules().const_int_division {
            return;
        }
        let parameters = &self.callables.get(id).params;
        for (position, parameter) in parameters.iter().enumerate() {
            let argument = given
                .iter()
                .find(|argument| argument.label.as_deref() == Some(parameter.name.as_str()))
                .or_else(|| {
                    given
                        .get(position)
                        .filter(|argument| argument.label.is_none())
                });
            let Some(argument) = argument else {
                continue;
            };
            let passed = if argument.ty != Ty::Scalar(ValueType::Int) {
                Passed::Other
            } else if argument.qualifier == Some(Qualifier::Constant) {
                Passed::ConstantInt
            } else {
                Passed::OtherInt
            };
            self.passed
                .entry((id, position))
                .and_modify(|before| *before = before.join(passed))
                .or_insert(passed);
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
            Resolution::Selected(id) => self.select(id, &given, site, range),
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
                if only_methods {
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
    fn overload_of_builtin(
        &mut self,
        name: &str,
        arguments: &[Argument],
        values: &[Inferred],
        site: usize,
        range: SourceRange,
    ) -> Option<Inferred> {
        let ids = self.callables.above(name, range.start.offset, self.current);
        let given = self.given(None, arguments, values);
        let candidates = match self.callables.resolve_among(&ids, &given, false) {
            Resolution::Selected(id) if self.callables.get(id).proves(&given) => {
                return Some(self.select(id, &given, site, range));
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
            Resolution::Selected(id) => self.select(id, &given, site, range),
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
        let _ = values;
        Some(
            self.collection_result(namespace, member, receiver)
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
        arguments: &[crate::pine::syntax::ast::Argument],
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

    fn check_input_default(
        &mut self,
        name: &str,
        arguments: &[crate::pine::syntax::ast::Argument],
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
    use crate::pine::{Lexer, Parser};

    fn check(source: &str) -> Vec<Diagnostic> {
        let lexed = Lexer::new(source).lex();
        let mut parser = Parser::new(lexed.tokens, crate::pine::Limits::default(), HashSet::new());
        let (statements, _) = parser.parse();
        TypeChecker::check_program(&statements, false, LanguageVersion::V6).diagnostics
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
            let mut parser =
                Parser::new(lexed.tokens, crate::pine::Limits::default(), HashSet::new());
            let (statements, _) = parser.parse();
            TypeChecker::check_program(&statements, false, LanguageVersion::V6)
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
