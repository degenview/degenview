//! The statements a `request.security` expression needs to run on another series.
//!
//! `request.security(sym, tf, longTrend)` does not read the chart's `longTrend`: TradingView runs
//! the statements that compute it on the requested series. The session cannot run the whole script
//! there (it would draw and trade), so at build time each request gets the *slice* of statements
//! written **before it** that declare or change a name the expression reads, directly or through
//! other slice statements and the script's functions. Those are the top-level statements before the
//! request's own, and the statements before the request in the blocks around it, block locals
//! included. The slice runs in the request's own state, in source order, before the expression.
//!
//! A request inside a function has a slice for each chain of calls that reaches it (`paths`): the
//! top-level statements before the outermost call, then for every function on the way its
//! parameters, declared from the caller's arguments, and the statements of its body before the next
//! call or the request. So `f(bar_index)` with a request on `x` inside `f` reads the requested
//! series' `bar_index`, and an object handed down the chain is the requested series' own, as
//! measured on TradingView.
//!
//! On the way to a request inside a function, a statement or argument that makes a request (itself
//! or through a function it calls) is not run again: what it declares is read as the chart has it,
//! and the rest is computed on the requested series from that. Where that cannot work the request
//! gets no slice and reads the chart's values: such a statement reassigns a name the slice needs, or
//! the history of something computed from a request is read, which the requested series has none of.
//!
//! A chain may enter an imported library. Its frames run in the library's scope, where calls and
//! constants are the library's own; the parameters handed across are all it shares with the caller.
//!
//! All of this relies on `syntax::rename` having run: a local or a parameter shares its name with
//! nothing else, so the statements of different scopes can run side by side in one table.
//!
//! A statement changes a name when it declares it, assigns it (`x := …`, `x.field := …`), or, for a
//! collection or object, passes it to something that may fill it: `array.push(samples, x)`,
//! `samples.push(x)`, or a call of one of the script's functions that changes the parameter it
//! receives it as (a function that only reads its argument is not replayed). Calls of the script's
//! functions follow the overload the type checker resolved (`Expression::Call::target`).
//!
//! Position matters for a name that is rebound (declared, `x := …`): a variable is computed as it
//! stands where it is read, so what is rebound after the statement that reads it is left out. Not so
//! for a name that is changed through its value (a collection filled later is the same collection),
//! for a `var` or `varip` (a read sees what the previous bar wrote after it) or for one read as
//! `level[1]`.
//!
//! Reads and writes are found scope-aware, on the names `syntax::scopes` resolved once for the whole
//! script: a block's own `level` is not the global of that name, and a function's parameter is not
//! the global it shares a name with. An alias of a collection (`alias = samples` or a slice of it,
//! `samples.slice(0, 2)`, in a block or a helper too, and one an inner block reassigns) is the
//! collection, a collection argument is found
//! by its label (`id`) or its position, and a function that changes a global collection (not only
//! one it is handed) writes it where it is called. Aliases are per variable (two blocks' `alias`
//! are different locals), a copy of one global into another (`a := b`) reaches the changes that come
//! after it in the source, and the next bar's when it is copied into a `var` or `varip`, a builtin namespace's functions (`ta.sma`) are never the script's `sma`,
//! and a method the type checker resolved to the script's own definition has that definition's
//! effects, not the builtin ones of its name. Known limits: aliasing through a function's return
//! value or a container, and handles other than collections and objects, are not followed.
//!
//! A statement in a block around the request is replayed as written, whatever the block's condition
//! says: the request was reached, so the block ran. It cannot be replayed when a loop or `once` runs
//! it more or fewer times than once per bar. Such a statement leaves the request without a slice:
//! the expression reads the chart's values.

mod effects;
mod locate;
mod members;
mod reads;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::compiler::program::Import;
use crate::compiler::registry;

use self::effects::{
    Aliases, Effect, Functions, Origin, Walker, persistent_names, reference_names,
};
use self::locate::locate;
pub(crate) use self::members::{
    COLLECTION_NAMESPACES, MUTATING_METHODS, collection_argument, request_expression,
};
use self::members::{expression_argument, is_sliced_request, makes_request};
use self::reads::Reads;
use crate::syntax::ast::DeclarationMode;
use crate::syntax::ast::{Argument, Expression, Parameter, Statement, TypeAnnotation};
use crate::syntax::scopes::{self, Binding, Bindings, head};
use crate::syntax::traversal;

/// Where an expression sits in the source (start and end offsets), which is how the runtime finds
/// the slice of the request it evaluates.
pub(crate) type ExpressionKey = (usize, usize);

/// The calls of the script's functions a request is reached through, outermost first; none for a
/// request outside a function.
pub(crate) type CallPath = Vec<ExpressionKey>;

/// A run of a slice's statements written in one program.
#[derive(Debug)]
pub(crate) struct Segment {
    /// The library the statements are written in; none for the script's.
    pub scope: Option<Arc<str>>,
    pub statements: Vec<Statement>,
}

/// What runs ahead of a request's expression.
#[derive(Debug, Default)]
pub(crate) struct Slice(pub Vec<Segment>);

#[cfg(test)]
impl Slice {
    /// The statements in it.
    pub fn len(&self) -> usize {
        self.0.iter().map(|segment| segment.statements.len()).sum()
    }
}

/// The slice of each request expression, for each call path to it.
#[derive(Debug, Default)]
pub(crate) struct Slices(HashMap<ExpressionKey, HashMap<CallPath, Arc<Slice>>>);

impl Slices {
    pub fn get(&self, expression: ExpressionKey, path: &[ExpressionKey]) -> Option<&Arc<Slice>> {
        self.0.get(&expression)?.get(path)
    }

    /// Every slice, one for each call path.
    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = (&ExpressionKey, &Arc<Slice>)> {
        self.0
            .iter()
            .flat_map(|(key, paths)| paths.values().map(move |slice| (key, slice)))
    }
}

/// How many call paths are followed to the requests of one script. Calls multiply along a chain;
/// what is past this reads the chart's values.
const MAX_PATHS: usize = 512;

pub(crate) fn key(expression: &Expression) -> ExpressionKey {
    let range = expression.range();
    (range.start.offset, range.end.offset)
}

/// The script, or a library it imports: a program of its own, with its own functions.
struct Source<'a> {
    /// The library's path; none for the script.
    scope: Option<Arc<str>>,
    statements: &'a [Statement],
    /// The import aliases it names libraries by, to their place among the sources.
    aliases: HashMap<&'a str, usize>,
}

/// The script first, then every library it imports, directly or through another.
fn sources<'a>(statements: &'a [Statement], imports: &'a [Import]) -> Vec<Source<'a>> {
    let mut sources = vec![Source {
        scope: None,
        statements,
        aliases: HashMap::new(),
    }];
    let mut pending = vec![(0, imports)];
    while let Some((importer, imports)) = pending.pop() {
        for import in imports {
            let Some(library) = &import.library else {
                continue;
            };
            let found = sources
                .iter()
                .position(|source| source.scope.as_deref() == Some(import.path.as_str()));
            let at = found.unwrap_or_else(|| {
                sources.push(Source {
                    scope: Some(import.path.as_str().into()),
                    statements: &library.statements,
                    aliases: HashMap::new(),
                });
                pending.push((sources.len() - 1, &library.imports));
                sources.len() - 1
            });
            sources[importer].aliases.insert(&import.alias, at);
        }
    }
    sources
}

/// The slice of every `request.security` / `request.security_lower_tf` call, for the requests that
/// read a name the code computes. The programs have their names made unique (`syntax::rename`).
pub(crate) fn build(statements: &[Statement], imports: &[Import]) -> Slices {
    let sources = sources(statements, imports);
    if !sources
        .iter()
        .any(|source| has_sliced_request(source.statements))
    {
        return Slices::default();
    }
    let scripts: Vec<Script> = sources
        .iter()
        .map(|source| Script::new(source.statements))
        .collect();
    let mut search = Search {
        reaches: Vec::new(),
        requesting: Vec::new(),
        caches: scripts.iter().map(|_| FactsCache::default()).collect(),
        sources: &sources,
        scripts: &scripts,
        chain: Vec::new(),
        paths: 0,
        slices: Slices::default(),
    };
    search.reaches = search.functions_calling(|node| request_of(node).is_some(), Search::callees);
    search.requesting = search.functions_calling(is_request, Search::sure_callees);
    for (index, statement) in statements.iter().enumerate() {
        if !matches!(statement, Statement::Function { .. }) {
            search.visit(0, index, statement);
        }
    }
    search.slices
}

/// A function: which source declares it, and its place among that source's.
type FunctionId = (usize, usize);

/// A call or a request on the way down to a request: the node, the source it is written in, and
/// the statement of its block (the program, or a function's body) it sits in.
#[derive(Clone, Copy)]
struct Step<'a> {
    source: usize,
    index: usize,
    node: &'a Expression,
    /// The function the node calls, along this chain.
    callee: Option<Callee>,
}

/// A function a call may run.
#[derive(Clone, Copy)]
struct Callee {
    function: FunctionId,
    /// Whether the head of the call's dotted name is its first argument (`zone.grow()`).
    method: bool,
}

/// The walk over every chain of calls that reaches a request.
struct Search<'s, 'a> {
    sources: &'s [Source<'a>],
    scripts: &'s [Script<'a>],
    caches: Vec<FactsCache<'a>>,
    /// For each function of each source, whether its body makes a sliced request, itself or
    /// through a call.
    reaches: Vec<Vec<bool>>,
    /// The same for any `request.*` call, sliced or not.
    requesting: Vec<Vec<bool>>,
    chain: Vec<Step<'a>>,
    paths: usize,
    slices: Slices,
}

impl<'a> Search<'_, 'a> {
    /// The functions `node`, written in `source`, may run. Where the type checker settled on one,
    /// that one. Otherwise (a library's calls, an overload chosen by a value's type, a method on a
    /// value it does not know) every definition that could be it: each gets the slices of its own
    /// requests, and only the one that runs looks its up.
    fn callees(&self, source: usize, node: &Expression) -> Vec<Callee> {
        let (name, method_call) = match node {
            Expression::Call { name, .. } => (name, false),
            Expression::MethodCall { name, .. } => (name, true),
            _ => return Vec::new(),
        };
        if let Some(function) = target(node) {
            return vec![Callee {
                function: (source, function),
                method: method_call || name.contains('.'),
            }];
        }
        let named = |source: usize, name: &str, method: bool| {
            let functions = &self.scripts[source].functions;
            functions
                .by_name
                .get(name)
                .into_iter()
                .flatten()
                .filter(|function| !method || functions.methods.contains(function))
                .map(move |function| Callee {
                    function: (source, *function),
                    method,
                })
                .collect::<Vec<_>>()
        };
        let member = match name.rsplit_once('.') {
            _ if method_call => name,
            Some((head, member)) => match self.sources[source].aliases.get(head) {
                Some(library) => return named(*library, member, false),
                None => member,
            },
            None => return named(source, name, false),
        };
        // A method of any program the value may come from; a library sees none of the script's.
        (usize::from(source != 0)..self.sources.len())
            .flat_map(|source| named(source, member, true))
            .collect()
    }

    fn visit(&mut self, source: usize, index: usize, statement: &'a Statement) {
        let mut nodes = Vec::new();
        for_each_node(statement, &mut |node| nodes.push(node));
        for node in nodes {
            let mut step = Step {
                source,
                index,
                node,
                callee: None,
            };
            if let Some(expression) = request_of(node) {
                self.chain.push(step);
                self.add(expression);
                self.chain.pop();
            }
            for callee in self.callees(source, node) {
                let (library, function) = callee.function;
                if !self.reaches[library][function] || self.paths >= MAX_PATHS {
                    continue;
                }
                self.paths += 1;
                step.callee = Some(callee);
                self.chain.push(step);
                let (_, body) = self.scripts[library].functions.bodies[function];
                for (index, statement) in body.iter().enumerate() {
                    self.visit(library, index, statement);
                }
                self.chain.pop();
            }
        }
    }

    /// For each function, whether calling it may run a call `wanted` picks.
    fn functions_calling(
        &self,
        wanted: fn(&Expression) -> bool,
        callees: fn(&Self, usize, &Expression) -> Vec<Callee>,
    ) -> Vec<Vec<bool>> {
        let mut reaches: Vec<Vec<bool>> = self
            .scripts
            .iter()
            .map(|script| vec![false; script.functions.bodies.len()])
            .collect();
        loop {
            let mut changed = false;
            for (source, script) in self.scripts.iter().enumerate() {
                for (function, (_, body)) in script.functions.bodies.iter().enumerate() {
                    if reaches[source][function] {
                        continue;
                    }
                    let mut found = false;
                    for statement in *body {
                        for_each_node(statement, &mut |node| {
                            found |= wanted(node)
                                || callees(self, source, node).iter().any(|callee| {
                                    let (library, function) = callee.function;
                                    reaches[library][function]
                                });
                        });
                    }
                    if found {
                        reaches[source][function] = true;
                        changed = true;
                    }
                }
            }
            if !changed {
                return reaches;
            }
        }
    }

    /// Records the slice of the request whose `expression` the chain ends at.
    fn add(&mut self, expression: &'a Expression) {
        let Some(slice) = self.compose(expression) else {
            return;
        };
        if slice.0.is_empty() {
            return;
        }
        let path = self.chain[..self.chain.len() - 1]
            .iter()
            .map(|step| key(step.node))
            .collect();
        self.slices
            .0
            .entry(key(expression))
            .or_default()
            .insert(path, Arc::new(slice));
    }

    /// The parameters of the function the step at `depth` is written in.
    fn parameters(&self, depth: usize) -> &'a [Parameter] {
        match depth
            .checked_sub(1)
            .and_then(|outer| self.chain[outer].callee)
        {
            Some(Callee {
                function: (source, function),
                ..
            }) => self.scripts[source].functions.bodies[function].0,
            None => &[],
        }
    }

    /// The `callees` of `node` that are not merely namesakes: a method of an unknown value that a
    /// collection has too (`a.get(0)`) is taken for the collection's.
    fn sure_callees(&self, source: usize, node: &Expression) -> Vec<Callee> {
        let member = match node {
            Expression::MethodCall {
                name, target: None, ..
            } => Some(name.as_str()),
            Expression::Call {
                name, target: None, ..
            } => name
                .rsplit_once('.')
                .filter(|(head, _)| !self.sources[source].aliases.contains_key(head))
                .map(|(_, member)| member),
            _ => None,
        };
        let builtin = member.is_some_and(|member| {
            COLLECTION_NAMESPACES
                .iter()
                .any(|namespace| registry::is_function(&format!("{namespace}.{member}")))
        });
        if builtin {
            Vec::new()
        } else {
            self.callees(source, node)
        }
    }

    /// Whether `statement`, written in `source`, makes a request, itself or through a function.
    fn makes_requests(&self, source: usize, statement: &Statement) -> bool {
        let mut found = false;
        for_each_node(statement, &mut |node| {
            found |= is_request(node)
                || self.sure_callees(source, node).iter().any(|callee| {
                    let (library, function) = callee.function;
                    self.requesting[library][function]
                });
        });
        found
    }

    /// The names along the chain whose values come from a request: what the program and each
    /// function on the way compute from one, and the parameters handed one. Only their history is a
    /// problem. Empty for a request outside a function, which hands nothing down.
    fn requested(&mut self, expression: &'a Expression) -> HashSet<&'a str> {
        let mut requested = HashSet::new();
        let innermost = self.chain.len() - 1;
        if innermost == 0 {
            return requested;
        }
        let scripts = self.scripts;
        for depth in 0..=innermost {
            let step = self.chain[depth];
            let script = &scripts[step.source];
            let own = self.parameters(depth);
            let block = match depth.checked_sub(1) {
                Some(outer) => {
                    let call = self.chain[outer];
                    let Some(callee) = call.callee else { break };
                    let caller = self.parameters(outer);
                    let from = &scripts[call.source];
                    for (position, parameter) in own.iter().enumerate() {
                        let Some((value, reads)) = argument(
                            from,
                            (call.node, callee.method),
                            position,
                            parameter,
                            caller,
                        ) else {
                            continue;
                        };
                        let reads = from.functions.expanded(reads);
                        if self.makes_requests(call.source, &Statement::Expression(value))
                            || names_of(from, &reads, caller)
                                .iter()
                                .any(|name| requested.contains(name))
                        {
                            requested.insert(parameter.slot.as_str());
                        }
                    }
                    let (source, function) = callee.function;
                    scripts[source].functions.bodies[function].1
                }
                None => self.sources[0].statements,
            };
            let point = if depth == innermost {
                key(expression)
            } else {
                key(step.node)
            };
            let units = self.caches[step.source].units(script, (block, own), step.index, point);
            for unit in &units {
                if self.caches[step.source].facts[unit.facts]
                    .requesting
                    .is_none()
                {
                    let requesting = self.makes_requests(step.source, unit.statement);
                    self.caches[step.source].facts[unit.facts].requesting = Some(requesting);
                }
            }
            let facts = &self.caches[step.source].facts;
            loop {
                let mut changed = false;
                for unit in &units {
                    let facts = &facts[unit.facts];
                    if facts.comes_from_request(&requested) {
                        for name in facts.assigned.iter().chain(&facts.mutated) {
                            changed |= requested.insert(name);
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        requested
    }

    /// The statements to run for `expression`, worked out from the request outwards: what each
    /// function on the chain must run for the names needed so far, then what that needs from its
    /// caller. None when one of them cannot be run again.
    fn compose(&mut self, expression: &'a Expression) -> Option<Slice> {
        let scripts = self.scripts;
        let mut needed = Needed::default();
        let innermost = self.chain.len() - 1;
        let script = &scripts[self.chain[innermost].source];
        needed.add(
            script,
            script
                .functions
                .expanded(Reads::of_expression(&script.bindings, expression)),
            self.parameters(innermost),
        );

        let requested = self.requested(expression);
        let function = (innermost > 0).then_some(&requested);
        if function.is_some_and(|requested| reads_history_of(expression, requested)) {
            return None;
        }
        let mut segments = Vec::new();
        for depth in (0..=innermost).rev() {
            let step = self.chain[depth];
            let point = if depth == innermost {
                key(expression)
            } else {
                key(step.node)
            };
            let block = match depth.checked_sub(1) {
                Some(outer) => {
                    let (source, function) = self.chain[outer].callee?.function;
                    scripts[source].functions.bodies[function].1
                }
                None => self.sources[0].statements,
            };
            let own = self.parameters(depth);
            let mut frame = self.caches[step.source].select(
                &scripts[step.source],
                (block, own),
                step.index,
                point,
                function,
                &mut needed,
            )?;
            let source = &self.sources[step.source];
            if !frame.is_empty() {
                segments.push(Segment {
                    scope: source.scope.clone(),
                    statements: std::mem::take(&mut frame),
                });
            }
            let Some(outer) = depth.checked_sub(1) else {
                break;
            };
            // The arguments are the caller's code.
            let call = self.chain[outer];
            let script = &scripts[call.source];
            let caller = self.parameters(outer);
            let handed: Vec<(usize, &Parameter)> = own
                .iter()
                .enumerate()
                .filter(|(_, parameter)| needed.names.remove(parameter.slot.as_str()))
                .collect();
            // What else a library's code reads is its own constants, which the caller knows
            // nothing of.
            if call.source != step.source {
                needed.names.clear();
            }
            let mut bound = Vec::new();
            for (position, parameter) in handed {
                let Some((value, reads)) = argument(
                    script,
                    (call.node, call.callee?.method),
                    position,
                    parameter,
                    caller,
                ) else {
                    continue;
                };
                // An argument that makes a request is left unbound: the chart's value.
                if self.makes_requests(call.source, &Statement::Expression(value.clone())) {
                    continue;
                }
                if reads_history_of(&value, &requested) {
                    return None;
                }
                needed.add(script, script.functions.expanded(reads), caller);
                bound.push(declare(parameter, value));
            }
            if !bound.is_empty() {
                segments.push(Segment {
                    scope: self.sources[call.source].scope.clone(),
                    statements: bound,
                });
            }
        }
        segments.reverse();
        Some(Slice(segments))
    }
}

/// The names a slice still has to compute.
#[derive(Default)]
struct Needed<'a> {
    names: HashSet<&'a str>,
}

impl<'a> Needed<'a> {
    fn add(&mut self, script: &Script<'a>, reads: Reads<'a>, parameters: &'a [Parameter]) {
        self.names.extend(names_of(script, &reads, parameters));
    }
}

/// Every name `reads` holds, written in a function with `parameters`.
fn names_of<'a>(
    script: &Script<'a>,
    reads: &Reads<'a>,
    parameters: &'a [Parameter],
) -> HashSet<&'a str> {
    let mut names = reads.names.clone();
    names.extend(
        reads
            .locals
            .iter()
            .map(|id| script.bindings.local(*id).name),
    );
    names.extend(
        reads
            .parameters
            .iter()
            .filter_map(|position| parameters.get(*position))
            .map(|parameter| parameter.slot.as_str()),
    );
    names
}

/// What the call `call` hands to the `position`th parameter of its function, and what that reads in
/// the caller, whose parameters are `caller`. None when nothing hands it a value.
fn argument<'a>(
    script: &Script<'a>,
    (call, method): (&'a Expression, bool),
    position: usize,
    parameter: &'a Parameter,
    caller: &'a [Parameter],
) -> Option<(Expression, Reads<'a>)> {
    let (arguments, receiver): (&[Argument], _) = match call {
        Expression::Call {
            name, arguments, ..
        } => {
            let receiver = name.rsplit_once('.').filter(|_| method);
            (arguments, receiver.map(|(receiver, _)| receiver))
        }
        Expression::MethodCall {
            receiver,
            arguments,
            ..
        } => {
            if position == 0 {
                return Some(read(script, receiver));
            }
            return written(arguments, position - 1, parameter)
                .or(parameter.default_value.as_ref())
                .map(|value| read(script, value));
        }
        _ => return None,
    };
    // `zone.grow(2)`: the receiver is the first parameter.
    if let Some(receiver) = receiver
        && position == 0
    {
        let mut reads = Reads::default();
        match script.bindings.occurrence(call)? {
            Binding::Global(name) | Binding::Free(name) => {
                reads.names.insert(name);
            }
            Binding::Local(id) => {
                reads.locals.insert(id);
            }
            Binding::Parameter { position, .. } => {
                reads.names.insert(caller.get(position)?.slot.as_str());
            }
        }
        let value = Expression::Identifier(receiver.to_owned(), call.range());
        return Some((value, reads));
    }
    let offset = usize::from(receiver.is_some());
    written(arguments, position - offset, parameter)
        .or(parameter.default_value.as_ref())
        .map(|value| read(script, value))
}

/// The argument written for `parameter`: by its label, else the `position`th without one.
fn written<'a>(
    arguments: &'a [Argument],
    position: usize,
    parameter: &Parameter,
) -> Option<&'a Expression> {
    arguments
        .iter()
        .find(|argument| argument.name.as_deref() == Some(&parameter.name))
        .or_else(|| {
            arguments
                .iter()
                .filter(|argument| argument.name.is_none())
                .nth(position)
        })
        .map(|argument| &argument.value)
}

/// `value` as written in the caller, and what it reads there.
fn read<'a>(script: &Script<'a>, value: &'a Expression) -> (Expression, Reads<'a>) {
    (value.clone(), Reads::of_expression(&script.bindings, value))
}

/// `slot = value`, which gives a parameter its value in the slice.
fn declare(parameter: &Parameter, value: Expression) -> Statement {
    Statement::Declaration {
        name: parameter.slot.clone(),
        annotation: TypeAnnotation::default(),
        type_ref: parameter.type_ref.clone(),
        mode: DeclarationMode::Ordinary,
        range: value.range(),
        value,
    }
}

/// The function a node calls, when the type checker resolved it to one definition.
fn target(node: &Expression) -> Option<usize> {
    match node {
        Expression::Call { target, .. } | Expression::MethodCall { target, .. } => *target,
        _ => None,
    }
}

/// The expression of `node` when it is a request that gets a slice.
fn request_of(node: &Expression) -> Option<&Expression> {
    match node {
        Expression::Call {
            name, arguments, ..
        } => expression_argument(name, arguments),
        _ => None,
    }
}

/// Whether `expression` reads the history of one of `names` (`level[1]`, locals and parameters
/// included).
fn reads_history_of(expression: &Expression, names: &HashSet<&str>) -> bool {
    any_history(&Statement::Expression(expression.clone()), names)
}

fn any_history(statement: &Statement, names: &HashSet<&str>) -> bool {
    fn root(expression: &Expression) -> Option<&str> {
        match expression {
            Expression::Identifier(name, _) => Some(head(name)),
            Expression::Member { base, .. } => root(base),
            _ => None,
        }
    }
    let mut found = false;
    for_each_node(statement, &mut |node| {
        if let Expression::History { base, .. } = node {
            found |= root(base).is_some_and(|name| names.contains(name));
        }
    });
    found
}

/// Whether `node` calls a `request.*` function.
fn is_request(node: &Expression) -> bool {
    matches!(node, Expression::Call { name, .. } if makes_request(name))
}

/// Every expression in `statement`, its blocks included, outer ones first.
fn for_each_node<'a>(statement: &'a Statement, visit: &mut impl FnMut(&'a Expression)) {
    fn node<'a>(expression: &'a Expression, visit: &mut impl FnMut(&'a Expression)) {
        visit(expression);
        if let Expression::Statement(statement, _) = expression {
            for_each_node(statement, visit);
        }
        for child in traversal::children(expression) {
            node(child, visit);
        }
    }
    for expression in traversal::expressions(statement) {
        node(expression, visit);
    }
    for block in traversal::nested_blocks(statement) {
        for child in block {
            for_each_node(child, visit);
        }
    }
}

/// The `request.security` / `request.security_lower_tf` expressions that change a collection or
/// object, anywhere in the script or a library, by the program's path (none for the script).
/// TradingView evaluates such an expression on the chart too, at the call, so the change shows on
/// the chart's own values; the requested series' run changes its own copies
/// (`Session::run_on_chart`).
pub(crate) fn changing_requests(
    statements: &[Statement],
    imports: &[Import],
) -> HashMap<Option<String>, HashSet<ExpressionKey>> {
    let mut programs = HashMap::new();
    for source in sources(statements, imports) {
        let statements = source.statements;
        let bindings = scopes::resolve(statements);
        let references = reference_names(statements);
        let functions = Functions::new(&bindings, statements);
        let mut changing = HashSet::new();
        traversal::for_each_call_with_args(statements, &mut |name, arguments, _| {
            if let Some(expression) = expression_argument(name, arguments) {
                let mut walker = Walker::new(&bindings, &references, &functions);
                // A function's local or parameter is changed on the chart like a global.
                walker.local_names = Some(&[]);
                walker.expression(expression);
                if walker
                    .effects
                    .iter()
                    .any(|effect| matches!(effect, Effect::Mutated(..)))
                {
                    changing.insert(key(expression));
                }
            }
        });
        if !changing.is_empty() {
            programs.insert(source.scope.as_deref().map(str::to_owned), changing);
        }
    }
    programs
}

/// Whether the script calls a request that gets a slice.
fn has_sliced_request(statements: &[Statement]) -> bool {
    let mut found = false;
    traversal::for_each_call(statements, &mut |name, _| {
        found |= is_sliced_request(name);
    });
    found
}

/// What the script declares and does, as `build` needs it.
struct Script<'a> {
    bindings: Bindings<'a>,
    /// The `var` and `varip` names: a read of one sees what the previous bar wrote after it, too.
    persistent: HashSet<&'a str>,
    aliases: Aliases<'a>,
    functions: Functions<'a>,
    /// What the statements outside the functions do, in source order, and where each one's effects
    /// are in it.
    effects: Vec<Effect<'a>>,
    spans: HashMap<*const Statement, Range<usize>>,
}

impl<'a> Script<'a> {
    fn new(statements: &'a [Statement]) -> Self {
        let bindings = scopes::resolve(statements);
        let references = reference_names(statements);
        let functions = Functions::new(&bindings, statements);
        let mut walker = Walker::new(&bindings, &references, &functions);
        walker.spans = Some(HashMap::new());
        walker.local_names = Some(&[]);
        for statement in statements {
            if !matches!(statement, Statement::Function { .. }) {
                walker.statement(statement);
            }
        }
        let Walker {
            mut effects, spans, ..
        } = walker;
        let mut spans = spans.unwrap_or_default();
        // The bodies, each with its parameters known as the collections they may be handed.
        for (parameters, body) in &functions.bodies {
            let mut handed = references.clone();
            handed.extend(parameters.iter().map(|parameter| parameter.slot.as_str()));
            let mut walker = Walker::new(&bindings, &handed, &functions);
            walker.spans = Some(HashMap::new());
            walker.local_names = Some(parameters);
            for statement in *body {
                walker.statement(statement);
            }
            let offset = effects.len();
            for (statement, span) in walker.spans.unwrap_or_default() {
                spans.insert(statement, span.start + offset..span.end + offset);
            }
            effects.extend(walker.effects);
        }
        let persistent = persistent_names(statements);
        Self {
            aliases: Aliases::new(&bindings, statements, persistent.clone()),
            persistent,
            functions,
            effects,
            spans,
            bindings,
        }
    }
}

/// What one statement writes (of the names the script declares) and reads.
#[derive(Default)]
struct Facts<'a> {
    /// Names it rebinds: declared at the top level, or reassigned (`x := …`).
    assigned: HashSet<&'a str>,
    /// Names it changes through the value: a collection filled, a field assigned, an argument or a
    /// global a function changes. A collection changed through one name is changed for every name
    /// that aliases it.
    mutated: HashSet<&'a str>,
    /// The names it reads, with the functions it calls expanded, and those read through the
    /// history operator. A parameter is missing: `Needed::add` knows whose it is.
    reads: HashSet<&'a str>,
    history: HashSet<&'a str>,
    /// Whether it calls a `request.*` function. Such a statement is never part of a slice: run
    /// inside another request it would nest requests, so a name it computes keeps the chart's value.
    requests: bool,
    /// Whether it makes a request, through a function too; worked out when first asked for.
    requesting: Option<bool>,
    /// The names it declares, which `assigned` holds too.
    declared: HashSet<&'a str>,
}

impl<'a> Facts<'a> {
    /// The facts of `statement`, a top-level statement or one in a block.
    /// `parameters` are those of the function `statement` is written in.
    fn of(script: &Script<'a>, statement: &'a Statement, parameters: &'a [Parameter]) -> Self {
        let mut facts = Self::default();
        if matches!(statement, Statement::Function { .. }) {
            return facts;
        }
        let bindings = &script.bindings;
        if matches!(
            statement,
            Statement::Declaration { .. } | Statement::TupleDeclaration { .. }
        ) {
            facts.declared = bindings
                .introduced(statement)
                .filter_map(|binding| match binding {
                    Binding::Local(id) => Some(bindings.local(id).name),
                    other => other.name(),
                })
                .collect();
        }
        let span = script
            .spans
            .get(&std::ptr::from_ref(statement))
            .cloned()
            .unwrap_or_default();
        for effect in &script.effects[span] {
            match *effect {
                Effect::Assigned(name) => {
                    facts.assigned.insert(name);
                }
                Effect::Mutated(Origin::Name(name), at) => {
                    facts.mutated.extend(script.aliases.reaching(name, at));
                }
                // Changed through an alias of the parameter.
                Effect::Mutated(Origin::Parameter(position), _) => {
                    facts
                        .mutated
                        .extend(parameters.get(position).map(|p| p.slot.as_str()));
                }
            }
        }
        let mut reads = Reads::of_statements(bindings, std::slice::from_ref(statement));
        let own = std::mem::take(&mut reads.parameters);
        let reads = script.functions.expanded(reads);
        facts.reads = names_of(script, &reads, &[]);
        // Its own function's parameters: a called one's are not names the slice computes.
        facts.reads.extend(
            own.iter()
                .filter_map(|position| parameters.get(*position))
                .map(|parameter| parameter.slot.as_str()),
        );
        facts.history = reads.history;
        traversal::for_each_call(std::slice::from_ref(statement), &mut |name, _| {
            facts.requests |= makes_request(name);
        });
        facts
    }

    /// Whether what it computes comes from a request: it makes one, or reads one of `requested`.
    fn comes_from_request(&self, requested: &HashSet<&str>) -> bool {
        self.requesting == Some(true) || self.reads.iter().any(|name| requested.contains(name))
    }

    /// Whether it writes a name the slice needs: it rebinds one that is read after it (`limits` has
    /// the position a name's readers are at), or changes one in any way, since a collection
    /// filled later is the same collection.
    fn writes_needed(&self, position: usize, limits: &HashMap<&str, usize>) -> bool {
        self.assigned
            .iter()
            .any(|name| limits.get(name).is_some_and(|limit| position < *limit))
            || self.mutated.iter().any(|name| limits.contains_key(name))
    }
}

/// The facts of the statements a slice may hold, each worked out once however many requests it
/// precedes.
#[derive(Default)]
struct FactsCache<'a> {
    index: HashMap<*const Statement, usize>,
    facts: Vec<Facts<'a>>,
}

impl<'a> FactsCache<'a> {
    /// Where the facts of `statement` are in `facts`.
    fn id(
        &mut self,
        script: &Script<'a>,
        statement: &'a Statement,
        parameters: &'a [Parameter],
    ) -> usize {
        let key = std::ptr::from_ref(statement);
        if let Some(id) = self.index.get(&key) {
            return *id;
        }
        let id = self.facts.len();
        self.facts.push(Facts::of(script, statement, parameters));
        self.index.insert(key, id);
        id
    }
}

/// A statement that may be part of a slice, in source order: those of a block before the point a
/// slice leads to, then those in the blocks around that point.
struct Unit<'a> {
    statement: &'a Statement,
    facts: usize,
    /// Whether the slice can run it on its own, once per bar.
    replayable: bool,
}

impl<'a> FactsCache<'a> {
    /// The statements of `block` (the program, or a function's body) that come before the
    /// expression at `point` in its `index`th statement: the block's earlier ones, then those in
    /// the blocks around the point.
    fn units(
        &mut self,
        script: &Script<'a>,
        (block, parameters): (&'a [Statement], &'a [Parameter]),
        index: usize,
        point: ExpressionKey,
    ) -> Vec<Unit<'a>> {
        // Only what is written before the request: TradingView computes a variable as it stands
        // where the request is, and the request's own statement would run the request again from
        // inside itself.
        let location = locate(&block[index], point).unwrap_or_default();
        block[..index]
            .iter()
            .filter(|statement| !matches!(statement, Statement::Function { .. }))
            .map(|statement| (statement, true))
            .chain(
                location
                    .preceding
                    .iter()
                    .map(|before| (before.statement, before.replayable)),
            )
            .map(|(statement, replayable)| Unit {
                statement,
                facts: self.id(script, statement, parameters),
                replayable,
            })
            .collect()
    }

    /// The statements of `block` (the program, or a function's body) to run for the names
    /// `needed`, on the way to the expression at `point` in its `index`th statement, and what
    /// those read in turn, added to `needed`. None when one that is needed cannot be run.
    fn select(
        &mut self,
        script: &Script<'a>,
        block: (&'a [Statement], &'a [Parameter]),
        index: usize,
        point: ExpressionKey,
        // For a request inside a function, the names that come from a request.
        requested: Option<&HashSet<&str>>,
        needed: &mut Needed<'a>,
    ) -> Option<Vec<Statement>> {
        let units = self.units(script, block, index, point);

        // For each name the slice needs, the position its readers are at: only what is rebound
        // before that matters, except where a read also sees a later write (a `var`, or a history
        // read, sees the previous bar's).
        let end = units.len();
        let mut limits: HashMap<&str, usize> =
            needed.names.iter().map(|name| (*name, end)).collect();
        let mut included = vec![false; end];
        // What is needed but left to the chart's value.
        let mut unrun: HashSet<&str> = HashSet::new();
        loop {
            let mut changed = false;
            // Backwards: what a statement reads is mostly written above it, so one pass settles a
            // chain of any length.
            for (position, unit) in units.iter().enumerate().rev() {
                let facts = &self.facts[unit.facts];
                if included[position] || !facts.writes_needed(position, &limits) {
                    continue;
                }
                if requested.is_some() && facts.requesting == Some(true) {
                    // The chart's value stands for what it declares, not for what it changes on
                    // the way to it.
                    if facts.assigned.iter().any(|name| {
                        !facts.declared.contains(name)
                            && limits.get(name).is_some_and(|limit| position < *limit)
                    }) {
                        return None;
                    }
                    unrun.extend(facts.declared.iter().copied());
                    continue;
                }
                if facts.requests {
                    continue;
                }
                // The slice cannot run it, so it cannot compute what the expression needs: the
                // expression reads the chart's values.
                if !unit.replayable {
                    return None;
                }
                included[position] = true;
                changed = true;
                for name in &facts.reads {
                    needed.names.insert(name);
                    let limit = if facts.history.contains(name) || script.persistent.contains(name)
                    {
                        end
                    } else {
                        position
                    };
                    let slot = limits.entry(name).or_insert(limit);
                    *slot = (*slot).max(limit);
                }
            }
            if !changed {
                break;
            }
        }
        if let Some(requested) = requested {
            let stale = units.iter().zip(&included).any(|(unit, included)| {
                let facts = &self.facts[unit.facts];
                *included
                    && (facts.assigned.iter().any(|name| unrun.contains(name))
                        || facts.history.iter().any(|name| requested.contains(name))
                        || any_history(unit.statement, requested))
            });
            if stale {
                return None;
            }
        }
        Some(
            units
                .iter()
                .zip(&included)
                .filter(|(_, included)| **included)
                .map(|(unit, _)| unit.statement.clone())
                .collect(),
        )
    }
}
