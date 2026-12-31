//! What statements do to the variables they mention: which they rebind, and which collections or
//! objects they may change.
//!
//! The effects of the script's functions come first (`Functions`, a fixpoint over the call graph),
//! then one walk over the script's own statements records the effects of each in an event log, from
//! which `Facts` reads them back per statement.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::members::{
    COLLECTION_NAMESPACES, MUTATING_METHODS, READ_ONLY_MEMBERS, collection_argument,
    returns_reference,
};
use super::reads::Reads;
use crate::check::builtin_overloads;
use crate::compiler::{is_builtin_namespace, symbol_catalog};
use crate::syntax::ast::{
    Argument, DeclarationMode, Expression, FunctionKind, Parameter, Statement, TypeField,
};
use crate::syntax::scopes::{Binding, Bindings, LocalId, head};
use crate::syntax::token::ValueType;
use crate::syntax::traversal;

/// A name a change reaches, once the locals that were copied from it are looked through.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Origin<'a> {
    /// A global or a builtin, by its name in the variable table.
    Name(&'a str),
    /// A parameter of the function being walked, by position.
    Parameter(usize),
}

/// One thing a statement does.
#[derive(Clone, Copy, Debug)]
pub(super) enum Effect<'a> {
    /// A declaration or a reassignment (`x := …`) of a global, or of a local when the walker
    /// records those (`Walker::local_names`).
    Assigned(&'a str),
    /// Changed through the value: a collection filled, a field assigned, an argument or a global a
    /// function changes. A collection changed through one name is changed for every name that
    /// aliases it. The offset is where the changing statement starts, which decides which copies
    /// of a global have been made by then (`Aliases::reaching`).
    Mutated(Origin<'a>, usize),
}

/// The script's top-level functions and methods. A call's `target` is the position among them.
pub(super) struct Functions<'a> {
    pub bodies: Vec<(&'a [Parameter], &'a [Statement])>,
    /// For each function, what its body reads of the script's names: a parameter, or a variable the
    /// body declares before it reads it, is the function's own.
    reads: Vec<Reads<'a>>,
    pub by_name: HashMap<&'a str, Vec<usize>>,
    /// The ones declared with `method`.
    pub methods: HashSet<usize>,
    /// For each function, the positions of the parameters it may change.
    pub mutated: Vec<HashSet<usize>>,
    /// For each function, the globals it may change: a collection or object of the script's it
    /// fills or assigns a field of without having been handed it.
    pub global_writes: Vec<HashSet<&'a str>>,
}

impl<'a> Functions<'a> {
    pub fn new(
        bindings: &Bindings<'a>,
        sharing: &Sharing<'a>,
        statements: &'a [Statement],
    ) -> Self {
        let mut bodies = Vec::new();
        let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut methods = HashSet::new();
        for statement in statements {
            if let Statement::Function {
                name,
                kind,
                parameters,
                body,
                ..
            } = statement
            {
                if *kind == FunctionKind::Method {
                    methods.insert(bodies.len());
                }
                by_name.entry(name).or_default().push(bodies.len());
                bodies.push((parameters.as_slice(), body.as_slice()));
            }
        }
        let reads = bodies
            .iter()
            .map(|(_, body)| Reads::of_statements(bindings, body))
            .collect();
        let mut functions = Self {
            reads,
            mutated: vec![HashSet::new(); bodies.len()],
            global_writes: vec![HashSet::new(); bodies.len()],
            bodies,
            by_name,
            methods,
        };
        functions.find_effects(bindings, sharing);
        functions
    }

    /// What each function may change: the parameters it assigns a field of, calls a mutating
    /// function or method on, or hands to a parameter another function changes, and the globals it
    /// does the same to. Repeated until nothing is added, so a chain of calls settles.
    fn find_effects(&mut self, bindings: &Bindings<'a>, sharing: &Sharing<'a>) {
        loop {
            let next: Vec<(HashSet<usize>, HashSet<&'a str>)> = (0..self.bodies.len())
                .map(|id| {
                    let (parameters, body) = self.bodies[id];
                    // Inside a function, a collection is known by being handed in.
                    let references: HashSet<&str> =
                        parameters.iter().map(|p| p.slot.as_str()).collect();
                    let mut walker = Walker::new(bindings, &references, self, sharing);
                    for statement in body {
                        walker.statement(statement);
                    }
                    let mut changed = self.mutated[id].clone();
                    let mut globals = self.global_writes[id].clone();
                    for effect in walker.effects {
                        match effect {
                            Effect::Mutated(Origin::Parameter(position), _) => {
                                changed.insert(position);
                            }
                            // A name in the body that is a parameter is `Origin::Parameter`; this
                            // one is a global a callee fills. The callee runs with its own lexical
                            // scope, so it is not the parameter of the same name, if any.
                            Effect::Mutated(Origin::Name(name), _) => {
                                globals.insert(name);
                            }
                            Effect::Assigned(_) => {}
                        }
                    }
                    (changed, globals)
                })
                .collect();
            let (mutated, global_writes): (Vec<_>, Vec<_>) = next.into_iter().unzip();
            if mutated == self.mutated && global_writes == self.global_writes {
                return;
            }
            self.mutated = mutated;
            self.global_writes = global_writes;
        }
    }

    /// `reads` and what the bodies of the functions it reaches read, however deep the calls go.
    pub fn expanded(&self, mut reads: Reads<'a>) -> Reads<'a> {
        let mut seen = HashSet::new();
        loop {
            let mut pending: Vec<usize> = reads.targets.iter().copied().collect();
            for name in &reads.names {
                pending.extend_from_slice(self.named(name));
            }
            pending.retain(|id| seen.insert(*id));
            if pending.is_empty() {
                return reads;
            }
            for id in pending {
                reads.extend(&self.reads[id]);
            }
        }
    }

    /// Every function or method called `name`: all overloads, for a call nothing resolved.
    fn named(&self, name: &str) -> &[usize] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    /// The definitions a call may reach: the one the type checker chose, else every one of that
    /// name.
    fn callees<'s>(&'s self, name: &str, target: &'s Option<usize>) -> &'s [usize] {
        match target {
            Some(id) => std::slice::from_ref(id),
            // A bare builtin name is the builtin, whatever the script also declares.
            None => match builtin_overloads::split(name) {
                (written, false) if symbol_catalog::is_function(written) => &[],
                (written, _) => self.named(written),
            },
        }
    }
}

/// Finds the effects of statements, in source order. `references` are the names known to hold a
/// collection, for which any method that is not read-only counts as a change.
///
/// A local that is a plain copy of another name (`alias = samples`) stands for what it was copied
/// from, so changing it changes that; so does one holding a slice of it, or a collection or object
/// out of its field. What a local was copied from (`sources`) changes as the walk goes: a
/// reassignment (`alias := other`) adds a source. One in a block counts for the rest of the block
/// and, once the statement the block belongs to is done, for the enclosing one, never for a sibling
/// block.
pub(super) struct Walker<'w, 'a> {
    bindings: &'w Bindings<'a>,
    references: &'w HashSet<&'a str>,
    functions: &'w Functions<'a>,
    sharing: &'w Sharing<'a>,
    /// For each local, the outer names it was copied from: an empty list for a plain value.
    sources: Vec<Vec<Origin<'a>>>,
    /// The sources added to locals since the walk began, innermost block last.
    additions: Vec<(LocalId, Origin<'a>)>,
    /// The additions made by the blocks of the statements being walked, to apply when the
    /// statement ends.
    pending: Vec<(LocalId, Origin<'a>)>,
    pub effects: Vec<Effect<'a>>,
    /// Where the statement being walked starts.
    current: usize,
    /// The `var` and `varip` names declared globally so far.
    lasting: HashSet<&'a str>,
    /// Where in `effects` the effects of each statement of a block are. Kept when asked for.
    pub spans: Option<HashMap<*const Statement, Range<usize>>>,
    /// Set to record what happens to locals and parameters under their own names as well, which
    /// `syntax::rename` has made unique: the parameters are those of the function being walked.
    pub local_names: Option<&'a [Parameter]>,
}

impl<'w, 'a> Walker<'w, 'a> {
    pub fn new(
        bindings: &'w Bindings<'a>,
        references: &'w HashSet<&'a str>,
        functions: &'w Functions<'a>,
        sharing: &'w Sharing<'a>,
    ) -> Self {
        Self {
            bindings,
            references,
            functions,
            sharing,
            sources: vec![Vec::new(); bindings.local_count()],
            additions: Vec::new(),
            pending: Vec::new(),
            effects: Vec::new(),
            current: 0,
            lasting: HashSet::new(),
            spans: None,
            local_names: None,
        }
    }

    /// The effects of `statement`, one of a block or the program.
    pub fn statement(&mut self, statement: &'a Statement) {
        let start = self.effects.len();
        let pending = self.pending.len();
        self.visit(statement);
        while self.pending.len() > pending {
            if let Some((local, origin)) = self.pending.pop() {
                self.add(local, origin);
            }
        }
        self.copy(statement);
        let end = self.effects.len();
        if let Some(spans) = &mut self.spans {
            spans.insert(std::ptr::from_ref(statement), start..end);
        }
    }

    fn visit(&mut self, statement: &'a Statement) {
        let outer = std::mem::replace(&mut self.current, statement.range().start.offset);
        self.visit_in_place(statement);
        self.current = outer;
    }

    fn visit_in_place(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Declaration { .. } | Statement::TupleDeclaration { .. } => {
                for binding in self.bindings.introduced(statement) {
                    if let Some(name) = self.written_name(binding) {
                        self.effects.push(Effect::Assigned(name));
                    }
                }
                if let Statement::Declaration { mode, value, .. } = statement
                    && *mode != DeclarationMode::Ordinary
                {
                    if let Some(Binding::Global(name)) = self.bindings.declaration(statement) {
                        self.lasting.insert(name);
                    }
                    self.claim(value);
                }
            }
            Statement::Assignment { value, .. } => {
                if let Some(binding) = self.bindings.target(statement)
                    && let Some(name) = self.written_name(binding)
                {
                    self.effects.push(Effect::Assigned(name));
                    if self.lasting.contains(name) {
                        self.claim(value);
                    }
                }
            }
            Statement::FieldAssignment { target, .. } => {
                if let Some(root) = written_root(self.bindings, target) {
                    self.mutate(root);
                }
            }
            _ => {}
        }
        for expression in traversal::expressions(statement) {
            self.expression(expression);
        }
        for block in traversal::nested_blocks(statement) {
            self.block(statement, block);
        }
    }

    /// A block of `owner`: the sources it adds to the locals outside `owner` wait for `owner` to be
    /// done, and the walk of the next block starts from where this one began.
    fn block(&mut self, owner: &'a Statement, block: &'a [Statement]) {
        let mark = self.additions.len();
        for binding in self.bindings.introduced(owner) {
            if let Binding::Local(id) = binding {
                self.sources[id].clear();
            }
        }
        for statement in block {
            self.statement(statement);
        }
        if self.additions.len() == mark {
            return;
        }
        let outside = owner.range().start.offset;
        while self.additions.len() > mark {
            if let Some((local, origin)) = self.additions.pop() {
                self.sources[local].retain(|source| *source != origin);
                let info = self.bindings.local(local);
                if info.site < outside {
                    self.pending.push((local, origin));
                }
            }
        }
    }

    /// The name a write to `binding` is recorded under: a global's, and a local's or a parameter's
    /// only when `local_names` is set.
    fn written_name(&self, binding: Binding<'a>) -> Option<&'a str> {
        match binding {
            Binding::Global(name) => Some(name),
            Binding::Local(id) => self.local_names.map(|_| self.bindings.local(id).name),
            Binding::Parameter { position, .. } => self
                .local_names
                .and_then(|parameters| parameters.get(position))
                .map(|parameter| parameter.slot.as_str()),
            Binding::Free(_) => None,
        }
    }

    /// A `var` or `varip` name taking a slice claims the array under it: what other slices of it
    /// show from then on depends on that statement having run (`runtime::session::slice_claims`),
    /// so it counts as a change to the array. Only a slice written there is seen.
    fn claim(&mut self, value: &'a Expression) {
        if is_slice_call(value)
            && let Some(root) = written_root(self.bindings, value)
        {
            self.mutate(root);
        }
    }

    fn add(&mut self, local: LocalId, origin: Origin<'a>) {
        if !self.sources[local].contains(&origin) {
            self.sources[local].push(origin);
            self.additions.push((local, origin));
        }
    }

    /// What a statement that copies a name does to the local it assigns.
    fn copy(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Declaration { value, .. } => {
                if let Some(Binding::Local(id)) = self.bindings.declaration(statement) {
                    self.sources[id] = self.copied_from(value);
                }
            }
            Statement::TupleDeclaration { .. } => {
                for binding in self.bindings.introduced(statement) {
                    if let Binding::Local(id) = binding {
                        self.sources[id].clear();
                    }
                }
            }
            Statement::Assignment { value, .. } => {
                if let Some(Binding::Local(id)) = self.bindings.target(statement) {
                    for origin in self.copied_from(value) {
                        self.add(id, origin);
                    }
                }
            }
            _ => {}
        }
    }

    /// The outer names `value` stands for when it is copied: itself, or what a local it names was
    /// copied from.
    fn copied_from(&self, value: &'a Expression) -> Vec<Origin<'a>> {
        match self.sharing.with(self.bindings, value) {
            Some(Binding::Local(id)) => {
                let mut origins = self.sources[id].clone();
                // Where locals are recorded, the copied one is changed with its copy.
                if self.local_names.is_some() {
                    origins.push(Origin::Name(self.bindings.local(id).name));
                }
                origins
            }
            Some(Binding::Parameter { position, .. }) => vec![Origin::Parameter(position)],
            Some(Binding::Global(name) | Binding::Free(name)) => vec![Origin::Name(name)],
            None => Vec::new(),
        }
    }

    /// `root` is changed. A local stands for what it was copied from; any other is a global or a
    /// parameter, whose aliases the caller adds.
    fn mutate(&mut self, root: Binding<'a>) {
        if matches!(root, Binding::Local(_) | Binding::Parameter { .. })
            && let Some(name) = self.written_name(root)
        {
            let at = self.current;
            self.effects.push(Effect::Mutated(Origin::Name(name), at));
        }
        match root {
            Binding::Local(id) => {
                for index in 0..self.sources[id].len() {
                    let origin = self.sources[id][index];
                    let at = self.current;
                    self.effects.push(Effect::Mutated(origin, at));
                }
            }
            Binding::Parameter { position, .. } => {
                let at = self.current;
                self.effects
                    .push(Effect::Mutated(Origin::Parameter(position), at));
            }
            Binding::Global(name) | Binding::Free(name) => {
                let at = self.current;
                self.effects.push(Effect::Mutated(Origin::Name(name), at));
            }
        }
    }

    pub(super) fn expression(&mut self, expression: &'a Expression) {
        match expression {
            Expression::Call {
                name,
                arguments,
                target,
                ..
            } => self.call(expression, name, arguments, target),
            Expression::MethodCall {
                receiver,
                name,
                arguments,
                target,
                ..
            } => {
                let root = written_root(self.bindings, receiver);
                // A method the type checker resolved to the script's own definition has that
                // definition's effects, whatever it is called.
                if target.is_none()
                    && MUTATING_METHODS.contains(&name.as_str())
                    && let Some(root) = root
                {
                    self.mutate(root);
                }
                let functions = self.functions;
                self.user_call(functions.callees(name, target), root, arguments);
            }
            Expression::Statement(statement, _) => self.visit(statement),
            _ => {}
        }
        for child in traversal::children(expression) {
            self.expression(child);
        }
    }

    /// A call by name: `array.push(samples, x)`, `samples.push(x)`, `f(x)` or `samples.add(x)`.
    fn call(
        &mut self,
        call: &'a Expression,
        name: &'a str,
        arguments: &'a [Argument],
        target: &'a Option<usize>,
    ) {
        let functions = self.functions;
        let (receiver, member) = match name.rsplit_once('.') {
            Some((receiver, member)) => (Some(receiver), member),
            None => (None, name),
        };
        let changes = !READ_ONLY_MEMBERS.contains(&member);
        match receiver {
            Some(namespace) if COLLECTION_NAMESPACES.contains(&namespace) => {
                if changes
                    && let Some(collection) = collection_argument(arguments)
                    && let Some(root) = written_root(self.bindings, collection)
                {
                    self.mutate(root);
                }
            }
            // `ta.sma` is the builtin, not a script function that happens to be called `sma`.
            Some(variable) if target.is_none() && is_builtin_namespace(head(variable)) => {}
            Some(variable) => {
                let root = self.bindings.occurrence(call);
                if target.is_none()
                    && ((changes && self.references.contains(head(variable)))
                        || MUTATING_METHODS.contains(&member))
                    && let Some(root) = root
                {
                    self.mutate(root);
                }
                self.user_call(functions.callees(member, target), root, arguments);
            }
            None => {
                self.user_call(functions.callees(name, target), None, arguments);
            }
        }
    }

    /// A call of the script's functions: what each hands to a parameter it changes (the receiver is
    /// parameter 0, then the arguments in order or by label) and the globals it changes.
    fn user_call(
        &mut self,
        callees: &[usize],
        receiver: Option<Binding<'a>>,
        arguments: &'a [Argument],
    ) {
        let functions = self.functions;
        for &id in callees {
            let changed = &functions.mutated[id];
            let (parameters, _) = functions.bodies[id];
            for global in &functions.global_writes[id] {
                let at = self.current;
                self.effects.push(Effect::Mutated(Origin::Name(global), at));
            }
            if let Some(receiver) = receiver
                && changed.contains(&0)
            {
                self.mutate(receiver);
            }
            let mut position = usize::from(receiver.is_some());
            for argument in arguments {
                let index = match &argument.name {
                    Some(label) => parameters.iter().position(|p| &p.name == label),
                    None => {
                        position += 1;
                        Some(position - 1)
                    }
                };
                if index.is_some_and(|index| changed.contains(&index))
                    && let Some(root) = written_root(self.bindings, &argument.value)
                {
                    self.mutate(root);
                }
            }
        }
    }
}

/// The variable a write to `value` changes: the one `value` starts at, looking through slices,
/// since what is written to a slice is written to its array. `Bindings::root` does not see past
/// `array.slice(samples, …)`, whose name begins with the namespace and not the array.
fn written_root<'a>(bindings: &Bindings<'a>, value: &'a Expression) -> Option<Binding<'a>> {
    match value {
        Expression::Member { base, .. } | Expression::History { base, .. } => {
            written_root(bindings, base)
        }
        Expression::MethodCall { receiver, .. } => written_root(bindings, receiver),
        Expression::Call {
            name,
            arguments,
            target: None,
            ..
        } if name == "array.slice" => written_root(bindings, collection_argument(arguments)?),
        _ => bindings.root(value),
    }
}

/// `array.slice(samples, …)` or `samples.slice(…)`.
fn is_slice_call(value: &Expression) -> bool {
    match value {
        Expression::Call {
            name, target: None, ..
        } => name.ends_with(".slice"),
        Expression::MethodCall {
            name, target: None, ..
        } => name == "slice",
        _ => false,
    }
}

/// Which name a value is a second hold on: what a copy of it shares its elements or fields with.
pub(super) struct Sharing<'a> {
    /// The fields that hold a collection or an object in a type of the script. A field of a number
    /// or a text is copied by value, and following it would replay statements that change nothing.
    fields: HashSet<&'a str>,
}

impl<'a> Sharing<'a> {
    pub fn new(statements: &'a [Statement]) -> Self {
        let enums: HashSet<&str> = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::EnumDeclaration { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let shared = |field: &TypeField| {
            field
                .type_ref
                .as_ref()
                .is_some_and(|declared| match declared.kind {
                    ValueType::Array | ValueType::Map | ValueType::Matrix => true,
                    ValueType::Object => declared
                        .name
                        .as_deref()
                        .is_some_and(|name| !enums.contains(name)),
                    _ => false,
                })
        };
        let fields = statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::TypeDeclaration { fields, .. } => Some(fields),
                _ => None,
            })
            .flatten()
            .filter(|field| shared(field))
            .map(|field| field.name.as_str())
            .collect();
        Self { fields }
    }

    /// The name whose elements `value` shares when it is kept under another: a plain name itself,
    /// the object a collection or an object is read out of (`holder.items`,
    /// `holders.get(0).items`), or what a slice looks into (`samples.slice(0, 2)`,
    /// `array.slice(samples, 0, 2)`, `holder.items.slice(0, 2)`).
    fn with(&self, bindings: &Bindings<'a>, value: &'a Expression) -> Option<Binding<'a>> {
        match value {
            Expression::Identifier(name, _) => match name.rsplit_once('.') {
                None => bindings.occurrence(value),
                Some((_, field)) => self.held_in(bindings, value, field),
            },
            Expression::Member { name, .. } => self.held_in(bindings, value, name),
            // A call the type checker resolved to the script's own `slice` is no window.
            Expression::Call {
                name,
                arguments,
                target: None,
                ..
            } => match name.rsplit_once('.')? {
                ("array", "slice") => self.sliced(bindings, collection_argument(arguments)?),
                // The call's binding is that of the variable its receiver starts at.
                (receiver, "slice") if !is_builtin_namespace(head(receiver)) => {
                    bindings.occurrence(value)
                }
                _ => None,
            },
            Expression::MethodCall {
                receiver,
                name,
                target: None,
                ..
            } if name == "slice" => self.sliced(bindings, receiver),
            _ => None,
        }
    }

    /// The variable `path` starts at, when the field it ends in holds something that is shared.
    fn held_in(
        &self,
        bindings: &Bindings<'a>,
        path: &'a Expression,
        field: &str,
    ) -> Option<Binding<'a>> {
        self.fields
            .contains(field)
            .then(|| bindings.root(path))
            .flatten()
    }

    /// What a slice of `value` shares its elements with: what `value` itself shares, or the
    /// variable it reads the array out of, whatever is known of the field.
    fn sliced(&self, bindings: &Bindings<'a>, value: &'a Expression) -> Option<Binding<'a>> {
        self.with(bindings, value).or_else(|| match value {
            Expression::Identifier(..) | Expression::Member { .. } | Expression::History { .. } => {
                bindings.root(value)
            }
            _ => None,
        })
    }
}

/// One copy of a script global into another: `into = from` or `into := from`, `from` itself, a
/// slice of it or a collection or object it holds.
struct Copy<'a> {
    into: &'a str,
    from: &'a str,
    /// Where the copying statement starts.
    at: usize,
}

/// The globals that refer to the same value because one was copied from the other
/// (`alias = samples`, `alias := samples`). A collection changed through one is changed for the
/// other, once the copy has run: in the same bar, a copy reaches the changes after it in the source,
/// and a `var`/`varip` copied into keeps it for the next bar's changes wherever they sit. Only
/// globals: a name a block declares is its own, and the walker follows it per block.
pub(super) struct Aliases<'a> {
    copies: Vec<Copy<'a>>,
    persistent: HashSet<&'a str>,
}

impl<'a> Aliases<'a> {
    pub fn new(
        bindings: &Bindings<'a>,
        sharing: &Sharing<'a>,
        statements: &'a [Statement],
        persistent: HashSet<&'a str>,
    ) -> Self {
        let mut copies = Vec::new();
        copies_in(bindings, sharing, statements, &mut copies);
        Self { copies, persistent }
    }

    /// `name` and every name a change of it at `position` (where the changing statement starts)
    /// reaches: through the copies already made by then, however many are chained.
    pub fn reaching(&self, name: &'a str, position: usize) -> Vec<&'a str> {
        let mut reached = vec![name];
        let mut next = 0;
        while next < reached.len() {
            let current = reached[next];
            next += 1;
            for copy in &self.copies {
                if copy.at >= position && !self.persistent.contains(copy.into) {
                    continue;
                }
                let other = if copy.into == current {
                    copy.from
                } else if copy.from == current {
                    copy.into
                } else {
                    continue;
                };
                if !reached.contains(&other) {
                    reached.push(other);
                }
            }
        }
        reached
    }
}

/// The copies of one script global into another: `alias = samples` at the top level, `alias := other`
/// anywhere outside the functions, also in the blocks of an expression (`x = if …`). Both sides must
/// be globals: a name a block declares is its own, and a builtin (`a = close`) is no object two
/// names could share.
fn copies_in<'a>(
    bindings: &Bindings<'a>,
    sharing: &Sharing<'a>,
    statements: &'a [Statement],
    found: &mut Vec<Copy<'a>>,
) {
    for statement in statements {
        let (value, target) = match statement {
            Statement::Function { .. } => continue,
            Statement::Declaration { value, .. } => (Some(value), bindings.declaration(statement)),
            Statement::Assignment { value, .. } => (Some(value), bindings.target(statement)),
            _ => (None, None),
        };
        if let Some(value) = value
            && let Some(Binding::Global(into)) = target
            && let Some(Binding::Global(from)) = sharing.with(bindings, value)
        {
            found.push(Copy {
                into,
                from,
                at: statement.range().start.offset,
            });
        }
        for block in traversal::nested_blocks(statement) {
            copies_in(bindings, sharing, block, found);
        }
        for expression in traversal::expressions(statement) {
            copies_held_by(bindings, sharing, expression, found);
        }
    }
}

/// The copies in the statements `expression` holds (`x = if …`), however deep.
fn copies_held_by<'a>(
    bindings: &Bindings<'a>,
    sharing: &Sharing<'a>,
    expression: &'a Expression,
    found: &mut Vec<Copy<'a>>,
) {
    if let Expression::Statement(statement, _) = expression {
        copies_in(
            bindings,
            sharing,
            std::slice::from_ref(statement.as_ref()),
            found,
        );
    }
    for child in traversal::children(expression) {
        copies_held_by(bindings, sharing, child, found);
    }
}

/// The declared names known to hold a collection or an object: those declared from a constructor
/// (`array.new_float()`, `Point.new()`). Other names may hold one too (a script function returned
/// it); a call that changes it still shows up as a write through the call's own shape.
pub(super) fn reference_names(statements: &[Statement]) -> HashSet<&str> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Declaration {
                name,
                value: Expression::Call { name: callee, .. },
                ..
            } if returns_reference(callee) => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

/// The names a script declares at its top level with `var` or `varip`.
pub(super) fn persistent_names(statements: &[Statement]) -> HashSet<&str> {
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Declaration { name, mode, .. } if *mode != DeclarationMode::Ordinary => {
                Some(name.as_str())
            }
            _ => None,
        })
        .collect()
}
