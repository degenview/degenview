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
//! measured on TradingView. An argument that itself makes a request keeps the chart's value.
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
use crate::syntax::scopes::{self, Binding, Bindings};
use crate::syntax::traversal;

/// Where an expression sits in the source (start and end offsets), which is how the runtime finds
/// the slice of the request it evaluates.
pub(crate) type ExpressionKey = (usize, usize);

/// The calls of the script's functions a request is reached through, outermost first; none for a
/// request outside a function.
pub(crate) type CallPath = Vec<ExpressionKey>;

/// The slice of each request expression, for each call path to it.
#[derive(Debug, Default)]
pub(crate) struct Slices(HashMap<ExpressionKey, HashMap<CallPath, Arc<Vec<Statement>>>>);

impl Slices {
    pub fn get(
        &self,
        expression: ExpressionKey,
        path: &[ExpressionKey],
    ) -> Option<&Arc<Vec<Statement>>> {
        self.0.get(&expression)?.get(path)
    }

    /// Every slice, one for each call path.
    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = (&ExpressionKey, &Arc<Vec<Statement>>)> {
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

/// The slice of every `request.security` / `request.security_lower_tf` call, for the requests that
/// read a name the script computes. `statements` have their names made unique (`syntax::rename`).
pub(crate) fn build(statements: &[Statement]) -> Slices {
    if !has_sliced_request(statements) {
        return Slices::default();
    }
    let script = Script::new(statements);
    let mut search = Search {
        script: &script,
        statements,
        cache: FactsCache::default(),
        reaches: reaches_request(&script.functions),
        chain: Vec::new(),
        paths: 0,
        slices: Slices::default(),
    };
    for (index, statement) in statements.iter().enumerate() {
        if !matches!(statement, Statement::Function { .. }) {
            search.visit(index, statement);
        }
    }
    search.slices
}

/// A call or a request on the way down to a request: the node, and the statement of its block (the
/// program, or a function's body) it sits in.
#[derive(Clone, Copy)]
struct Step<'a> {
    index: usize,
    node: &'a Expression,
}

/// The walk over every chain of calls that reaches a request.
struct Search<'s, 'a> {
    script: &'s Script<'a>,
    statements: &'a [Statement],
    cache: FactsCache<'a>,
    /// For each function, whether its body makes a sliced request, itself or through a call.
    reaches: Vec<bool>,
    chain: Vec<Step<'a>>,
    paths: usize,
    slices: Slices,
}

impl<'a> Search<'_, 'a> {
    fn visit(&mut self, index: usize, statement: &'a Statement) {
        let mut nodes = Vec::new();
        for_each_node(statement, &mut |node| nodes.push(node));
        for node in nodes {
            self.chain.push(Step { index, node });
            if let Some(expression) = request_of(node) {
                self.add(expression);
            }
            if let Some(function) = target(node)
                && self.reaches.get(function) == Some(&true)
                && self.paths < MAX_PATHS
            {
                self.paths += 1;
                let (_, body) = self.script.functions.bodies[function];
                for (index, statement) in body.iter().enumerate() {
                    self.visit(index, statement);
                }
            }
            self.chain.pop();
        }
    }

    /// Records the slice of the request whose `expression` the chain ends at.
    fn add(&mut self, expression: &'a Expression) {
        let Some(slice) = self.compose(expression) else {
            return;
        };
        if slice.is_empty() {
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

    /// The statements to run for `expression`, worked out from the request outwards: what each
    /// function on the chain must run for the names needed so far, then what that needs from its
    /// caller. None when one of them cannot be run again.
    fn compose(&mut self, expression: &'a Expression) -> Option<Vec<Statement>> {
        let script = self.script;
        let mut needed = Needed::default();
        let innermost = self.chain.len() - 1;
        // The parameters of the function the request or the next call is written in.
        let parameters = |depth: usize, chain: &[Step<'a>]| -> &'a [Parameter] {
            match depth
                .checked_sub(1)
                .and_then(|outer| target(chain[outer].node))
            {
                Some(function) => script.functions.bodies[function].0,
                None => &[],
            }
        };
        needed.add(
            script,
            script
                .functions
                .expanded(Reads::of_expression(&script.bindings, expression)),
            parameters(innermost, &self.chain),
        );

        let mut frames = Vec::new();
        for depth in (0..=innermost).rev() {
            let step = self.chain[depth];
            let point = if depth == innermost {
                key(expression)
            } else {
                key(step.node)
            };
            let block = match depth.checked_sub(1) {
                Some(outer) => {
                    let function = target(self.chain[outer].node)?;
                    script.functions.bodies[function].1
                }
                None => self.statements,
            };
            let mut frame = self
                .cache
                .select(script, block, step.index, point, &mut needed)?;
            if let Some(outer) = depth.checked_sub(1) {
                let call = self.chain[outer].node;
                let own = parameters(depth, &self.chain);
                let caller = parameters(outer, &self.chain);
                let mut bound = Vec::new();
                for (position, parameter) in own.iter().enumerate() {
                    if !needed.names.remove(parameter.slot.as_str()) {
                        continue;
                    }
                    // An argument that cannot be computed again keeps the chart's value.
                    let Some((value, reads)) = argument(script, call, position, parameter, caller)
                    else {
                        continue;
                    };
                    needed.add(script, script.functions.expanded(reads), caller);
                    bound.push(declare(parameter, value));
                }
                bound.append(&mut frame);
                frame = bound;
            }
            frames.push(frame);
        }
        Some(frames.into_iter().rev().flatten().collect())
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
/// the caller, whose parameters are `caller`. None when it cannot be computed again: a request.
fn argument<'a>(
    script: &Script<'a>,
    call: &'a Expression,
    position: usize,
    parameter: &'a Parameter,
    caller: &'a [Parameter],
) -> Option<(Expression, Reads<'a>)> {
    let (arguments, receiver): (&[Argument], _) = match call {
        Expression::Call {
            name, arguments, ..
        } => (
            arguments,
            name.rsplit_once('.').map(|(receiver, _)| receiver),
        ),
        Expression::MethodCall {
            receiver,
            arguments,
            ..
        } => {
            if position == 0 {
                return computable(script, receiver);
            }
            return written(arguments, position - 1, parameter).map_or_else(
                || default_of(script, parameter),
                |value| computable(script, value),
            );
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
    written(arguments, position - offset, parameter).map_or_else(
        || default_of(script, parameter),
        |value| computable(script, value),
    )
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

fn default_of<'a>(
    script: &Script<'a>,
    parameter: &'a Parameter,
) -> Option<(Expression, Reads<'a>)> {
    computable(script, parameter.default_value.as_ref()?)
}

fn computable<'a>(script: &Script<'a>, value: &'a Expression) -> Option<(Expression, Reads<'a>)> {
    let mut requests = false;
    let holder = Statement::Expression(value.clone());
    traversal::for_each_call(std::slice::from_ref(&holder), &mut |name, _| {
        requests |= makes_request(name);
    });
    (!requests).then(|| (value.clone(), Reads::of_expression(&script.bindings, value)))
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

/// For each function, whether calling it may run a sliced request.
fn reaches_request(functions: &Functions<'_>) -> Vec<bool> {
    let mut reaches = vec![false; functions.bodies.len()];
    loop {
        let mut changed = false;
        for (id, (_, body)) in functions.bodies.iter().enumerate() {
            if reaches[id] {
                continue;
            }
            let mut found = false;
            for statement in *body {
                for_each_node(statement, &mut |node| {
                    found |= request_of(node).is_some()
                        || target(node).is_some_and(|callee| reaches.get(callee) == Some(&true));
                });
            }
            if found {
                reaches[id] = true;
                changed = true;
            }
        }
        if !changed {
            return reaches;
        }
    }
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
    /// The positions of the parameters it reads.
    parameters: HashSet<usize>,
    /// Whether it calls a `request.*` function. Such a statement is never part of a slice: run
    /// inside another request it would nest requests, so a name it computes keeps the chart's value.
    requests: bool,
}

impl<'a> Facts<'a> {
    /// The facts of `statement`, a top-level statement or one in a block.
    fn of(script: &Script<'a>, statement: &'a Statement) -> Self {
        let mut facts = Self::default();
        if matches!(statement, Statement::Function { .. }) {
            return facts;
        }
        let bindings = &script.bindings;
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
                Effect::Mutated(Origin::Parameter(_), _) => {}
            }
        }
        let mut reads = Reads::of_statements(bindings, std::slice::from_ref(statement));
        facts.parameters = std::mem::take(&mut reads.parameters);
        let reads = script.functions.expanded(reads);
        facts.reads = names_of(script, &reads, &[]);
        facts.history = reads.history;
        traversal::for_each_call(std::slice::from_ref(statement), &mut |name, _| {
            facts.requests |= makes_request(name);
        });
        facts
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
    fn id(&mut self, script: &Script<'a>, statement: &'a Statement) -> usize {
        let key = std::ptr::from_ref(statement);
        if let Some(id) = self.index.get(&key) {
            return *id;
        }
        let id = self.facts.len();
        self.facts.push(Facts::of(script, statement));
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
    /// The statements of `block` (the program, or a function's body) to run for the names
    /// `needed`, on the way to the expression at `point` in its `index`th statement, and what
    /// those read in turn, added to `needed`. None when one that is needed cannot be run.
    fn select(
        &mut self,
        script: &Script<'a>,
        block: &'a [Statement],
        index: usize,
        point: ExpressionKey,
        needed: &mut Needed<'a>,
    ) -> Option<Vec<Statement>> {
        // Only what is written before the request: TradingView computes a variable as it stands
        // where the request is, and the request's own statement would run the request again from
        // inside itself.
        let location = locate(&block[index], point).unwrap_or_default();
        let units: Vec<Unit> = block[..index]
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
                facts: self.id(script, statement),
                replayable,
            })
            .collect();

        // For each name the slice needs, the position its readers are at: only what is rebound
        // before that matters, except where a read also sees a later write (a `var`, or a history
        // read, sees the previous bar's).
        let end = units.len();
        let mut limits: HashMap<&str, usize> =
            needed.names.iter().map(|name| (*name, end)).collect();
        let mut included = vec![false; end];
        loop {
            let mut changed = false;
            for (position, unit) in units.iter().enumerate() {
                let facts = &self.facts[unit.facts];
                if included[position] || facts.requests || !facts.writes_needed(position, &limits) {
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
