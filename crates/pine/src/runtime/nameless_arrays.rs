//! Which slices a script takes of an array that nothing else can hold. On TradingView such an array
//! is not rolled back between the ticks of a live bar, as no name rolls back with it (measured
//! 2026-12-03, #982): `var s = array.new_int(1, 0).slice(0, 1)`, or a slice of an ordinary
//! variable's array.
//!
//! Read off the source, not off what the names hold as a bar ends: a `request.security` runs only
//! the statements its expression needs, so a line that gives the array another name may not run
//! there, and the two would answer differently. It errs towards a name: an ordinary variable counts
//! only while the script does nothing with it but read, write or slice its array, and an array that
//! came through a function of the script or an `if` is not followed.

use std::collections::HashSet;

use super::fast_hash::FastSet;
use super::security_slice::{
    ExpressionKey, MUTATING_METHODS, READ_ONLY_MEMBERS, collection_argument, key,
};
use crate::compiler::program::CompiledProgram;
use crate::syntax::ast::{DeclarationMode, Expression, Statement};
use crate::syntax::scopes::head;
use crate::syntax::traversal;

/// The values of the `var` declarations and the assignments of `program` that are such a slice.
/// `program` as the session runs it: once renamed, a name stands for one variable.
pub(crate) fn sliced(program: &CompiledProgram) -> FastSet<ExpressionKey> {
    let imported = program
        .imports
        .iter()
        .filter_map(|import| import.library.as_deref());
    let mut walk = Walk {
        methods: std::iter::once(program)
            .chain(imported)
            .flat_map(|program| program.method_names.iter().map(String::as_str))
            .collect(),
        slices: Vec::new(),
        held: HashSet::new(),
    };
    walk.block(&program.statements);
    let Walk { slices, held, .. } = walk;
    slices
        .into_iter()
        .filter(|(_, taken)| match taken {
            TakenOf::New => true,
            TakenOf::Name(name) => !held.contains(name),
        })
        .map(|(slice, _)| slice)
        .collect()
}

/// What a slice was taken of.
enum TakenOf<'a> {
    /// An array made for it.
    New,
    Name(&'a str),
}

struct Walk<'a> {
    /// The methods the script and its libraries declare, which hide the builtin ones.
    methods: HashSet<&'a str>,
    slices: Vec<(ExpressionKey, TakenOf<'a>)>,
    /// The names whose array something else may hold, or that may hold another's.
    held: HashSet<&'a str>,
}

impl<'a> Walk<'a> {
    fn block(&mut self, statements: &'a [Statement]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    fn statement(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Declaration {
                name, mode, value, ..
            } => {
                if *mode != DeclarationMode::Ordinary || !self.is_new_array(value) {
                    self.held.insert(name);
                }
                if *mode == DeclarationMode::Variable {
                    self.slice(value);
                }
            }
            Statement::Assignment { name, value, .. } => {
                if !self.is_new_array(value) {
                    self.held.insert(name);
                }
                self.slice(value);
            }
            Statement::TupleDeclaration { names, .. } => {
                self.held.extend(names.iter().map(String::as_str));
            }
            Statement::ForRange { variable, .. } => {
                self.held.insert(variable);
            }
            Statement::ForIn { index, value, .. } => {
                self.held.extend(index.as_deref());
                self.held.insert(value);
            }
            Statement::Function { parameters, .. } => {
                for parameter in parameters {
                    self.held.insert(&parameter.slot);
                    if let Some(value) = &parameter.default_value {
                        self.expression(value);
                    }
                }
            }
            _ => {}
        }
        for expression in traversal::expressions(statement) {
            self.expression(expression);
        }
        for block in traversal::nested_blocks(statement) {
            self.block(block);
        }
    }

    /// Notes the names `expression` does more with than use the array they hold.
    fn expression(&mut self, expression: &'a Expression) {
        match expression {
            Expression::Identifier(name, _) => {
                self.held.insert(head(name));
            }
            Expression::Call {
                name,
                arguments,
                target,
                ..
            } => {
                let (receiver, member) = name.rsplit_once('.').unwrap_or(("", name.as_str()));
                let only_uses = target.is_none() && self.only_uses(member);
                let given = match receiver {
                    "array" if only_uses => collection_argument(arguments),
                    _ => None,
                };
                if !only_uses {
                    self.held.insert(head(name));
                }
                for argument in arguments {
                    let value = &argument.value;
                    let used = given.is_some_and(|given| std::ptr::eq(given, value));
                    if !(used && matches!(value, Expression::Identifier(..))) {
                        self.expression(value);
                    }
                }
            }
            Expression::Statement(statement, _) => self.statement(statement),
            _ => {
                for child in traversal::children(expression) {
                    self.expression(child);
                }
            }
        }
    }

    /// Whether the builtin `member` neither keeps nor returns the array it is given.
    /// `array.concat` returns it.
    fn only_uses(&self, member: &str) -> bool {
        member != "concat"
            && !self.methods.contains(member)
            && (READ_ONLY_MEMBERS.contains(&member) || MUTATING_METHODS.contains(&member))
    }

    fn is_new_array(&self, value: &Expression) -> bool {
        match value {
            Expression::Call {
                name, target: None, ..
            } => {
                name.starts_with("array.new")
                    || name == "array.from"
                    || (name.ends_with(".copy") && !self.methods.contains("copy"))
            }
            Expression::MethodCall {
                name, target: None, ..
            } => name == "copy" && !self.methods.contains("copy"),
            _ => false,
        }
    }

    /// Notes `value` if it is a slice, or a slice of one.
    fn slice(&mut self, value: &'a Expression) {
        if let Some(taken) = self.taken_of(value) {
            self.slices.push((key(value), taken));
        }
    }

    fn taken_of(&self, value: &'a Expression) -> Option<TakenOf<'a>> {
        if self.methods.contains("slice") {
            return None;
        }
        let mut from = value;
        let mut is_slice = false;
        loop {
            match from {
                Expression::Call {
                    name,
                    arguments,
                    target: None,
                    ..
                } if name.ends_with(".slice") => match name.rsplit_once('.')?.0 {
                    "array" => from = collection_argument(arguments)?,
                    receiver if !receiver.contains('.') => return Some(TakenOf::Name(receiver)),
                    _ => return None,
                },
                Expression::MethodCall {
                    receiver,
                    name,
                    target: None,
                    ..
                } if name == "slice" => from = receiver,
                Expression::Identifier(name, _) if is_slice && !name.contains('.') => {
                    return Some(TakenOf::Name(name));
                }
                _ => return (is_slice && self.is_new_array(from)).then_some(TakenOf::New),
            }
            is_slice = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use crate::compiler::{NoLibraries, compile};

    /// How many slices of `body` are found to be of an array nothing else can hold.
    fn found(body: &str) -> usize {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\nplot(close)\n");
        let program = compile(&source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{body}: {:?}", program.diagnostics);
        sliced(&program).len()
    }

    #[test]
    fn an_array_made_for_the_slice_has_no_name() {
        for body in [
            "var s = array.new_int(3, 0).slice(0, 1)",
            "var s = array.from(1, 2).slice(0, 2).slice(0, 1)",
            "var s = array.slice(array.from(1, 2), 0, 1)",
            "var array<int> s = na\nif barstate.isfirst\n    s := array.from(1, 2).slice(0, 1)",
            "f() =>\n    var s = array.from(1, 2).slice(0, 1)\n    s.size()\nplot(f())",
        ] {
            assert_eq!(found(body), 1, "{body}");
        }
    }

    #[test]
    fn an_ordinary_name_counts_while_its_array_is_only_used() {
        const SLICED: &str = "p = array.new_int(3, 0)\nvar s = p.slice(0, 1)\n";
        for (more, expected) in [
            ("", 1),
            ("p.push(1)\narray.set(p, 0, p.get(1))", 1),
            ("f() => p.size()\nplot(f())", 1),
            ("var other = p", 0),
            ("other = p.concat(array.from(1))", 0),
            ("f(array<int> a) => a.size()\nplot(f(p))", 0),
            ("type H\n    array<int> v\nvar h = H.new(p)", 0),
            ("var h = p[1]", 0),
        ] {
            assert_eq!(found(&format!("{SLICED}{more}")), expected, "{more}");
        }
        for body in [
            "var p = array.new_int(3, 0)\nvar s = p.slice(0, 1)",
            "var o = array.new_int(3, 0)\np = o\nvar s = p.slice(0, 1)",
            "f(array<int> p) =>\n    var s = p.slice(0, 1)\n    s.size()\n\
             var o = array.new_int(3, 0)\nplot(f(o))",
        ] {
            assert_eq!(found(body), 0, "{body}");
        }
    }
}
