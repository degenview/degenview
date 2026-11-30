//! How far back a program can read each series, which is how far back `reclaim` has to keep what a
//! history entry names. Read off the syntax, so it holds for every bar of every run: an offset that
//! is not written as a number reaches all the way back.

use crate::pine::compiler::program::CompiledProgram;
use crate::pine::runtime::fast_hash::FastMap;
use crate::pine::runtime::session::INTERNAL_PREFIX;
use crate::pine::syntax::ast::{Expression, Literal, Statement};
use crate::pine::syntax::traversal::{children, expressions, nested_blocks};

/// The depth of a series that can be read any number of bars back.
const ALL: usize = usize::MAX;

#[derive(Default)]
pub(super) struct HistoryReads {
    /// For each name read as `name[n]`, the largest `n`.
    names: FastMap<String, usize>,
    /// The same over every `expression[n]` whose base is not a plain name; their histories are
    /// keyed by call site, so they share one depth.
    expressions: Option<usize>,
}

impl HistoryReads {
    /// Of `program` and the libraries it imports.
    pub(super) fn of(program: &CompiledProgram) -> Self {
        let mut reads = Self::default();
        reads.program(program);
        reads
    }

    /// How many bars back the history kept under `key` can be read; None when it never is.
    pub(super) fn depth(&self, key: &str) -> Option<usize> {
        if key.starts_with(INTERNAL_PREFIX) {
            return self.expressions;
        }
        // A function's local keeps a series per call site: `fn:<site>:<name>`.
        let name = key
            .strip_prefix("fn:")
            .and_then(|rest| rest.split_once(':'))
            .map_or(key, |(_, local)| local);
        self.names.get(name).copied()
    }

    fn program(&mut self, program: &CompiledProgram) {
        self.statements(&program.statements);
        for import in &program.imports {
            if let Some(library) = &import.library {
                self.program(library);
            }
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
            Expression::History { base, offset, .. } => {
                let depth = match offset.as_ref() {
                    Expression::Literal(Literal::Int(n), _) => usize::try_from(*n).unwrap_or(ALL),
                    _ => ALL,
                };
                match base.as_ref() {
                    Expression::Identifier(name, _) => self.read(name, depth),
                    _ => self.expressions = self.expressions.max(Some(depth)),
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
