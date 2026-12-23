//! Semantic analysis: symbol collection, type checking, constant folding and overload resolution.

pub mod builtins;
pub mod checker;
pub mod const_eval;
pub mod table;
pub mod types;

use crate::diagnostic::Diagnostic;
use crate::intern::Interner;
use crate::scope::{self, Bindings};
use crate::syntax::ast::SyntaxTree;

pub use checker::{StructLayout, TypeCheckInfo};
pub use table::SymbolTable;
pub use types::{BuiltinStruct, FunctionId, GlobalId, LocalId, Type, TypeDefId};

/// The checked program, ready for lowering to the interpreter (stage 3).
#[derive(Clone, Debug)]
pub struct CheckedProgram {
    pub table: SymbolTable,
    pub bindings: Bindings,
    pub info: TypeCheckInfo,
    pub tree: crate::syntax::ast::SyntaxTree,
    pub interner: Interner,
}

#[derive(Clone, Debug)]
pub struct CheckResult {
    pub program: CheckedProgram,
    pub diagnostics: Vec<Diagnostic>,
}

impl CheckResult {
    pub fn is_ok(&self) -> bool {
        !self.diagnostics.iter().any(Diagnostic::is_error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.is_error())
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == crate::diagnostic::Severity::Warning)
    }
}

/// Run scope resolution and type checking over a parsed syntax tree.
#[must_use]
pub fn check(tree: &SyntaxTree, interner: &Interner) -> CheckResult {
    let mut diagnostics = Vec::new();
    let mut table = SymbolTable::collect(tree, interner, &mut diagnostics);
    let mut bindings = scope::resolve(tree, interner, &table, &mut diagnostics);
    let info = checker::check_types(tree, interner, &mut table, &mut bindings, &mut diagnostics);
    CheckResult {
        program: CheckedProgram {
            table,
            bindings,
            info,
            tree: tree.clone(),
            interner: interner.clone(),
        },
        diagnostics,
    }
}
