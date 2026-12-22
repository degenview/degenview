//! How far back a program can read each series, which is how far back `reclaim` has to keep what a
//! history entry names. Read off the syntax, so it holds for every bar of a run: an offset that is
//! not made of numbers and of inputs, which are the same on every bar, reaches all the way back.

use crate::compiler::program::CompiledProgram;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::session::{INTERNAL_PREFIX, LOCAL_PREFIX};
use crate::syntax::ast::{BinaryOperator, Expression, Literal, Statement};
use crate::syntax::traversal::{blocks_within, children, expressions, nested_blocks};

/// The depth of a series that can be read any number of bars back.
const ALL: usize = usize::MAX;

#[derive(Default)]
pub(super) struct HistoryReads {
    /// For each name read as `name[n]`, the largest `n`.
    names: FastMap<String, usize>,
    /// For each `expression[n]` whose base is not a plain name, by where it is written: the
    /// largest `n`.
    written: FastMap<usize, usize>,
    /// The same by history key, which holds a call site too and so is only known once the
    /// expression has run (`name_expression`).
    computed: FastMap<String, usize>,
    /// What each input variable of the program being read is set to, where that is a whole number
    /// and nothing assigns the variable another.
    inputs: FastMap<String, i64>,
}

impl HistoryReads {
    /// Of `program`, whose input variables are set to `inputs`, and the libraries it imports.
    pub(super) fn of(program: &CompiledProgram, inputs: FastMap<String, i64>) -> Self {
        let mut reads = Self {
            inputs,
            ..Self::default()
        };
        reads.forget_assigned(&program.statements);
        reads.statements(&program.statements);
        // The names of a library are its own.
        reads.inputs.clear();
        reads.imports(program);
        reads
    }

    /// Tells that the history `key` is of the `expression[n]` written at `offset`.
    pub(super) fn name_expression(&mut self, key: &str, offset: usize) {
        if !self.computed.contains_key(key) {
            let depth = self.written.get(&offset).copied().unwrap_or(ALL);
            self.computed.insert(key.to_owned(), depth);
        }
    }

    /// How many bars back the history kept under `key` can be read; None when it never is.
    pub(super) fn depth(&self, key: &str) -> Option<usize> {
        if key.starts_with(INTERNAL_PREFIX) {
            return self.computed.get(key).copied();
        }
        // A function's local keeps a series per call site: `fn:<site>:<name>`.
        let name = key
            .strip_prefix(LOCAL_PREFIX)
            .and_then(|rest| rest.split_once(':'))
            .map_or(key, |(_, local)| local);
        self.names.get(name).copied()
    }

    fn imports(&mut self, program: &CompiledProgram) {
        for import in &program.imports {
            if let Some(library) = &import.library {
                self.statements(&library.statements);
                self.imports(library);
            }
        }
    }

    /// Takes the variables `statements` assign to out of the inputs.
    fn forget_assigned(&mut self, statements: &[Statement]) {
        if self.inputs.is_empty() {
            return;
        }
        for statement in statements {
            if let Statement::Assignment { name, .. } = statement {
                self.inputs.remove(name);
            }
            for block in blocks_within(statement) {
                self.forget_assigned(block);
            }
        }
    }

    /// The bars back `offset` always is; None when it can differ from bar to bar.
    fn fixed(&self, offset: &Expression) -> Option<usize> {
        let bars = match offset {
            Expression::Literal(value, _) => value.history_bars(),
            _ => self.whole(offset),
        };
        usize::try_from(bars?).ok()
    }

    /// The whole number `expression` always is.
    fn whole(&self, expression: &Expression) -> Option<i64> {
        match expression {
            Expression::Literal(Literal::Int(value), _) => Some(*value),
            Expression::Identifier(name, _) => self.inputs.get(name).copied(),
            Expression::Binary { lhs, op, rhs, .. } => {
                let (lhs, rhs) = (self.whole(lhs)?, self.whole(rhs)?);
                match op {
                    BinaryOperator::Add => lhs.checked_add(rhs),
                    BinaryOperator::Subtract => lhs.checked_sub(rhs),
                    BinaryOperator::Multiply => lhs.checked_mul(rhs),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn statements(&mut self, statements: &[Statement]) {
        for statement in statements {
            if let Statement::Function { parameters, .. } = statement {
                for default in parameters.iter().filter_map(|p| p.default_value.as_ref()) {
                    self.expression(default);
                }
            }
            for expression in expressions(statement) {
                self.expression(expression);
            }
            for block in nested_blocks(statement) {
                self.statements(block);
            }
        }
    }

    fn expression(&mut self, expression: &Expression) {
        match expression {
            Expression::History {
                base,
                offset,
                range,
            } => {
                let depth = self.fixed(offset).unwrap_or(ALL);
                match base.as_ref() {
                    Expression::Identifier(name, _) => self.read(name, depth),
                    // Two sources (a script and a library) can write one at the same offset.
                    _ => {
                        let known = self.written.entry(range.start.offset).or_default();
                        *known = (*known).max(depth);
                    }
                }
            }
            Expression::Statement(statement, _) => {
                self.statements(std::slice::from_ref(statement.as_ref()));
            }
            _ => {}
        }
        for child in children(expression) {
            self.expression(child);
        }
    }

    fn read(&mut self, name: &str, depth: usize) {
        match self.names.get_mut(name) {
            Some(known) => *known = (*known).max(depth),
            None => {
                self.names.insert(name.to_owned(), depth);
            }
        }
    }
}
