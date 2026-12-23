//! Scope resolution pass: binds every identifier use to a declaration, keyed by source span.
//!
//! Runs before type checking. The interpreter (stage 3) executes slot-addressed bindings from
//! here rather than looking names up at run time.

use std::collections::HashMap;

use crate::check::table::SymbolTable;
use crate::check::types::{FunctionId, GlobalId, LocalId, Type, TypeDefId};
use crate::diagnostic::{Code, Diagnostic};
use crate::intern::{Interner, Symbol};
use crate::span::Span;
use crate::syntax::ast::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    Error,
    Local(LocalId),
    Global(GlobalId),
    Field {
        owner: TypeDefId,
        name: Symbol,
    },
    Overload {
        candidates: Vec<FunctionId>,
        name: Symbol,
    },
    Function(FunctionId),
    BuiltinFunction(Symbol),
    EnumMember {
        type_def: TypeDefId,
        name: Symbol,
    },
    BuiltinConstant(Symbol),
    BuiltinVariable(Symbol),
    TypeName(TypeDefId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalKind {
    Parameter,
    Local,
    StaticLocal,
}

#[derive(Clone, Debug)]
pub struct LocalInfo {
    pub name: Symbol,
    pub span: Span,
    pub kind: LocalKind,
    pub is_const: bool,
    pub is_static: bool,
    pub type_: Type,
    pub owner_function: Option<FunctionId>,
}

#[derive(Clone, Debug, Default)]
pub struct Bindings {
    /// Resolved identifier uses, keyed by the source span of the expression.
    pub uses: HashMap<Span, Binding>,
    /// Declarations keyed by the source span of the parameter or declarator.
    pub declarations: HashMap<Span, LocalId>,
    pub locals: Vec<LocalInfo>,
}

impl Bindings {
    pub fn binding_at(&self, span: Span) -> Option<&Binding> {
        self.uses.get(&span)
    }
}

pub fn resolve(
    tree: &SyntaxTree,
    interner: &Interner,
    table: &SymbolTable,
    diagnostics: &mut Vec<Diagnostic>,
) -> Bindings {
    let mut resolver = Resolver {
        tree,
        interner,
        table,
        diagnostics,
        bindings: Bindings::default(),
        scopes: Vec::new(),
        namespace: Vec::new(),
        current_class: None,
        current_function: None,
    };
    resolver.visit_items(&tree.items, &Vec::new(), None);
    resolver.bindings
}

struct Resolver<'a> {
    tree: &'a SyntaxTree,
    interner: &'a Interner,
    table: &'a SymbolTable,
    diagnostics: &'a mut Vec<Diagnostic>,
    bindings: Bindings,
    scopes: Vec<HashMap<Symbol, LocalId>>,
    namespace: Vec<Symbol>,
    current_class: Option<TypeDefId>,
    current_function: Option<FunctionId>,
}

impl Resolver<'_> {
    fn report(&mut self, code: Code, span: Span, message: impl Into<String>) {
        if self.diagnostics.len() < 400 {
            self.diagnostics
                .push(Diagnostic::error(code, span, message));
        }
    }

    fn warn(&mut self, code: Code, span: Span, message: impl Into<String>) {
        if self.diagnostics.len() < 400 {
            self.diagnostics
                .push(Diagnostic::warning(code, span, message));
        }
    }

    fn visit_items(&mut self, items: &[Item], namespace: &[Symbol], class: Option<TypeDefId>) {
        for item in items {
            match &item.kind {
                ItemKind::Namespace(decl) => {
                    let mut inner = namespace.to_vec();
                    inner.extend(decl.path.iter().copied());
                    let saved_ns = std::mem::replace(&mut self.namespace, inner);
                    let saved_class = self.current_class;
                    self.current_class = None;
                    self.visit_items(&decl.items, &saved_ns.clone(), None);
                    self.current_class = saved_class;
                    self.namespace = saved_ns;
                }
                ItemKind::Class(class_decl) => {
                    if let Some(id) = self.table.type_by_span.get(&item.span).copied() {
                        let saved_ns = std::mem::replace(&mut self.namespace, namespace.to_vec());
                        let saved_class = self.current_class;
                        self.current_class = Some(id);
                        self.visit_class_members(class_decl);
                        self.current_class = saved_class;
                        self.namespace = saved_ns;
                    }
                }
                ItemKind::Enum(_)
                | ItemKind::Typedef(_)
                | ItemKind::InputGroup { .. }
                | ItemKind::Error => {}
                ItemKind::Variables(var) => {
                    let saved_ns = std::mem::replace(&mut self.namespace, namespace.to_vec());
                    let saved_class = self.current_class;
                    let saved_function = self.current_function;
                    let saved_scopes = std::mem::take(&mut self.scopes);
                    if class.is_none() {
                        self.current_class = None;
                        self.current_function = None;
                    }
                    self.resolve_var_decl(var, false);
                    self.current_class = saved_class;
                    self.current_function = saved_function;
                    self.scopes = saved_scopes;
                    self.namespace = saved_ns;
                }
                ItemKind::Function(decl) => {
                    if let Some(id) = self.table.function_by_span.get(&item.span).copied() {
                        self.resolve_function(id, decl);
                    }
                }
            }
        }
    }

    fn visit_class_members(&mut self, class: &ClassDecl) {
        for member in &class.members {
            match &member.kind {
                ItemKind::Function(decl) => {
                    if let Some(fid) = self.table.function_by_span.get(&member.span).copied() {
                        self.resolve_function(fid, decl);
                    }
                }
                ItemKind::Variables(var) => {
                    let saved_function = self.current_function;
                    let saved_scopes = std::mem::take(&mut self.scopes);
                    self.current_function = None;
                    self.resolve_var_decl(var, false);
                    self.current_function = saved_function;
                    self.scopes = saved_scopes;
                }
                ItemKind::Class(nested) => {
                    if let Some(nested_id) = self.table.type_by_span.get(&member.span).copied() {
                        let saved_class = self.current_class;
                        self.current_class = Some(nested_id);
                        self.visit_class_members(nested);
                        self.current_class = saved_class;
                    }
                }
                ItemKind::Enum(_)
                | ItemKind::Typedef(_)
                | ItemKind::InputGroup { .. }
                | ItemKind::Error => {}
                ItemKind::Namespace(_) => {}
            }
        }
    }

    fn resolve_function(&mut self, id: FunctionId, decl: &FunctionDecl) {
        let Some(func) = self.table.functions.get(id as usize).cloned() else {
            return;
        };
        let saved_ns = std::mem::replace(&mut self.namespace, func.namespace.clone());
        let saved_class = std::mem::replace(&mut self.current_class, func.owner);
        let saved_function = self.current_function.replace(id);
        let saved_scopes = std::mem::take(&mut self.scopes);

        self.scopes.push(HashMap::new());
        for (index, param) in func.params.iter().enumerate() {
            if let Some(name) = param.name {
                let local = self.create_local(
                    name,
                    param.span,
                    LocalKind::Parameter,
                    param.is_const,
                    false,
                    param.type_.clone(),
                    true,
                );
                self.bindings.declarations.insert(param.span, local);
                let _ = index;
            }
        }
        // Default parameter expressions see the class/global scope (and earlier parameters).
        for param in &func.params {
            if let Some(default) = param.default_expr {
                self.resolve_expr(default);
            }
        }
        for initializer in &decl.initializers {
            for arg in &initializer.args {
                self.resolve_expr(*arg);
            }
            if let Some(value) = initializer.value {
                self.resolve_expr(value);
            }
        }
        if let Some(body) = &func.body {
            for stmt in body {
                self.resolve_stmt(*stmt);
            }
        } else if let Some(body) = &decl.body {
            for stmt in body {
                self.resolve_stmt(*stmt);
            }
        }
        self.scopes.pop();

        self.scopes = saved_scopes;
        self.current_function = saved_function;
        self.current_class = saved_class;
        self.namespace = saved_ns;
    }

    #[allow(clippy::too_many_arguments)]
    fn create_local(
        &mut self,
        name: Symbol,
        span: Span,
        kind: LocalKind,
        is_const: bool,
        is_static: bool,
        type_: Type,
        is_param: bool,
    ) -> LocalId {
        let name_text = self.interner.resolve(name).to_owned();
        let duplicate = self
            .scopes
            .last()
            .is_some_and(|scope| scope.contains_key(&name));
        if duplicate {
            let code = if is_param {
                Code::DuplicateParameter
            } else {
                Code::DuplicateDeclaration
            };
            self.report(
                code,
                span,
                format!("'{name_text}' is already declared in this scope"),
            );
        } else {
            let outer = self
                .scopes
                .get(..self.scopes.len().saturating_sub(1))
                .is_some_and(|outer| outer.iter().any(|scope| scope.contains_key(&name)));
            // Measured MetaEditor 5.0.0.6416 (2026-12-23): shadowing a local by a local produces
            // no diagnostic; hiding a predefined variable (64) or a global (62) does.
            if self.table.builtin_values.contains_key(name_text.as_str()) {
                self.warn(
                    Code::HidesPredefined,
                    span,
                    format!("'{name_text}' hides a predefined variable"),
                );
            } else if self.table.lookup_global(&self.namespace, &[name]).is_some() {
                self.warn(
                    Code::ShadowedGlobal,
                    span,
                    format!("'{name_text}' hides a global variable"),
                );
            } else if outer {
                let _ = outer;
            } else if let Some(class) = self.current_class
                && (self.table.lookup_field(class, name).is_some()
                    || !self.table.lookup_methods(class, name).is_empty())
            {
                self.warn(
                    Code::ShadowedGlobal,
                    span,
                    format!("'{name_text}' hides a class member"),
                );
            }
        }
        let id = u32::try_from(self.bindings.locals.len()).unwrap_or(u32::MAX);
        self.bindings.locals.push(LocalInfo {
            name,
            span,
            kind,
            is_const,
            is_static,
            type_,
            owner_function: self.current_function,
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, id);
        }
        id
    }

    fn resolve_var_decl(&mut self, var: &VarDecl, declare_locals: bool) {
        for decl in &var.decls {
            for dim in &decl.dims {
                if let Some(size) = dim.size {
                    self.resolve_expr(size);
                }
            }
            let local_id = if declare_locals {
                let kind = if var.modifiers.is_static {
                    LocalKind::StaticLocal
                } else {
                    LocalKind::Local
                };
                let id = self.create_local(
                    decl.name,
                    decl.span,
                    kind,
                    var.modifiers.is_const,
                    var.modifiers.is_static,
                    Type::Error,
                    false,
                );
                self.bindings.declarations.insert(decl.span, id);
                Some(id)
            } else {
                None
            };
            let _ = local_id;
            if let Some(init) = decl.init {
                self.resolve_expr(init);
            }
        }
    }

    fn resolve_substatement(&mut self, stmt: StmtId) {
        let is_block = self
            .tree
            .stmt(stmt)
            .is_some_and(|item| matches!(item.kind, StmtKind::Block(_)));
        if is_block {
            self.resolve_stmt(stmt);
        } else {
            self.scopes.push(HashMap::new());
            self.resolve_stmt(stmt);
            self.scopes.pop();
        }
    }

    fn resolve_stmt(&mut self, stmt_id: StmtId) {
        let Some(stmt) = self.tree.stmt(stmt_id).cloned() else {
            return;
        };
        match stmt.kind {
            StmtKind::Error | StmtKind::Empty | StmtKind::Break | StmtKind::Continue => {}
            StmtKind::Expr(expr) => self.resolve_expr(expr),
            StmtKind::Decl(var) => self.resolve_var_decl(&var, true),
            StmtKind::Block(stmts) => {
                self.scopes.push(HashMap::new());
                for child in stmts {
                    self.resolve_stmt(child);
                }
                self.scopes.pop();
            }
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.resolve_expr(condition);
                self.resolve_substatement(then_branch);
                if let Some(else_branch) = else_branch {
                    self.resolve_substatement(else_branch);
                }
            }
            StmtKind::While { condition, body } => {
                self.resolve_expr(condition);
                self.resolve_substatement(body);
            }
            StmtKind::DoWhile { body, condition } => {
                self.resolve_substatement(body);
                self.resolve_expr(condition);
            }
            StmtKind::For {
                init,
                condition,
                step,
                body,
            } => {
                self.scopes.push(HashMap::new());
                match init {
                    Some(ForInit::Expr(expr)) => self.resolve_expr(expr),
                    Some(ForInit::Decl(var)) => self.resolve_var_decl(&var, true),
                    None => {}
                }
                if let Some(condition) = condition {
                    self.resolve_expr(condition);
                }
                if let Some(step) = step {
                    self.resolve_expr(step);
                }
                self.resolve_substatement(body);
                self.scopes.pop();
            }
            StmtKind::Switch { value, cases } => {
                self.resolve_expr(value);
                self.scopes.push(HashMap::new());
                for case in cases {
                    if let Some(label) = case.label {
                        self.resolve_expr(label);
                    }
                    for child in case.stmts {
                        self.resolve_stmt(child);
                    }
                }
                self.scopes.pop();
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.resolve_expr(value);
                }
            }
            StmtKind::Delete(value) => self.resolve_expr(value),
        }
    }

    fn resolve_expr(&mut self, expr_id: ExprId) {
        let Some(expr) = self.tree.expr(expr_id).cloned() else {
            return;
        };
        match expr.kind {
            ExprKind::Error
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::String(_)
            | ExprKind::Char(_)
            | ExprKind::Date(_)
            | ExprKind::Color(_)
            | ExprKind::Bool(_)
            | ExprKind::Null
            | ExprKind::This
            | ExprKind::SizeofType(_) => {}
            ExprKind::Ident(symbol) => {
                let name = self.interner.resolve(symbol).to_owned();
                let binding = self.resolve_value(&[symbol], expr.span).unwrap_or_else(|| {
                    self.report(
                        Code::UnknownIdentifier,
                        expr.span,
                        format!("undeclared identifier '{name}'"),
                    );
                    Binding::Error
                });
                self.bindings.uses.insert(expr.span, binding);
            }
            ExprKind::Qualified(path) => {
                let binding = self.resolve_value(&path, expr.span).unwrap_or_else(|| {
                    let name = path
                        .iter()
                        .map(|symbol| self.interner.resolve(*symbol))
                        .collect::<Vec<_>>()
                        .join("::");
                    self.report(
                        Code::UnknownIdentifier,
                        expr.span,
                        format!("undeclared identifier '{name}'"),
                    );
                    Binding::Error
                });
                self.bindings.uses.insert(expr.span, binding);
            }
            ExprKind::Template { path, args } => {
                let _ = args;
                if let Some(binding) = self.resolve_overload_path(&path) {
                    self.bindings.uses.insert(expr.span, binding);
                }
            }
            ExprKind::Unary { operand, .. } => self.resolve_expr(operand),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.resolve_expr(lhs);
                self.resolve_expr(rhs);
            }
            ExprKind::Assign { target, value, .. } => {
                self.resolve_expr(target);
                self.resolve_expr(value);
            }
            ExprKind::Ternary {
                condition,
                then_value,
                else_value,
            } => {
                self.resolve_expr(condition);
                self.resolve_expr(then_value);
                self.resolve_expr(else_value);
            }
            ExprKind::Call { callee, args } => {
                self.resolve_expr(callee);
                for arg in args {
                    self.resolve_expr(arg);
                }
            }
            ExprKind::Index { target, index } => {
                self.resolve_expr(target);
                self.resolve_expr(index);
            }
            ExprKind::Member { target, .. } => self.resolve_expr(target),
            ExprKind::New { args, dims, .. } => {
                for arg in args {
                    self.resolve_expr(arg);
                }
                for dim in dims {
                    self.resolve_expr(dim);
                }
            }
            ExprKind::Cast { value, .. } => self.resolve_expr(value),
            ExprKind::SizeofExpr(value) => self.resolve_expr(value),
            ExprKind::InitList(items) => {
                for item in items {
                    self.resolve_expr(item);
                }
            }
        }
    }

    fn resolve_value(&mut self, path: &[Symbol], span: Span) -> Option<Binding> {
        if path.len() == 1 {
            let name = path.first().copied()?;
            for scope in self.scopes.iter().rev() {
                if let Some(id) = scope.get(&name) {
                    return Some(Binding::Local(*id));
                }
            }
            if let Some(class) = self.current_class {
                if let Some(owner) = self.table.lookup_field_owner(class, name) {
                    return Some(Binding::Field { owner, name });
                }
                let methods = self.table.lookup_methods(class, name);
                if !methods.is_empty() {
                    return Some(Binding::Overload {
                        candidates: methods,
                        name,
                    });
                }
            }
            if let Some(id) = self.table.lookup_global(&self.namespace, path) {
                return Some(Binding::Global(id));
            }
            let free = self.table.lookup_free_functions(&self.namespace, path);
            if !free.is_empty() {
                return Some(Binding::Overload {
                    candidates: free,
                    name,
                });
            }
            if let Some((type_def, member, _)) = self.table.lookup_enum_member_interned(
                self.interner,
                &self.namespace,
                self.current_class,
                path,
            ) {
                return Some(Binding::EnumMember {
                    type_def,
                    name: member,
                });
            }
            let text = self.interner.resolve(name);
            if self.table.builtin_values.contains_key(text) {
                return Some(Binding::BuiltinConstant(name));
            }
            if self.table.builtin_functions.contains_key(text) {
                return Some(Binding::BuiltinFunction(name));
            }
            let _ = span;
            return None;
        }
        // Qualified path.
        if let Some((type_def, member, _)) = self.table.lookup_enum_member_interned(
            self.interner,
            &self.namespace,
            self.current_class,
            path,
        ) {
            return Some(Binding::EnumMember {
                type_def,
                name: member,
            });
        }
        let last = *path.last()?;
        let prefix = path.get(..path.len().saturating_sub(1))?;
        if let Some(type_def) =
            self.table
                .lookup_type_path(self.interner, &self.namespace, self.current_class, prefix)
            && let Some(def) = self.table.type_defs.get(type_def as usize)
        {
            match &def.kind {
                crate::check::table::TypeKind::Struct(_) => {
                    if let Some(owner) = self.table.lookup_field_owner(type_def, last) {
                        return Some(Binding::Field { owner, name: last });
                    }
                    let methods = self.table.lookup_methods(type_def, last);
                    if !methods.is_empty() {
                        return Some(Binding::Overload {
                            candidates: methods,
                            name: last,
                        });
                    }
                }
                crate::check::table::TypeKind::Enum(_) => {
                    if self.table.enum_value(type_def, last).is_some() {
                        return Some(Binding::EnumMember {
                            type_def,
                            name: last,
                        });
                    }
                }
                crate::check::table::TypeKind::Typedef(_) => {}
            }
        }
        if let Some(candidates) = self.resolve_overload_path(path) {
            return Some(candidates);
        }
        if let Some(id) = self.table.lookup_global(&self.namespace, path) {
            return Some(Binding::Global(id));
        }
        None
    }

    fn resolve_overload_path(&self, path: &[Symbol]) -> Option<Binding> {
        let last = *path.last()?;
        let prefix = path.get(..path.len().saturating_sub(1))?;
        if !prefix.is_empty()
            && let Some(type_def) = self.table.lookup_type_path(
                self.interner,
                &self.namespace,
                self.current_class,
                prefix,
            )
        {
            let methods = self.table.lookup_methods(type_def, last);
            if !methods.is_empty() {
                return Some(Binding::Overload {
                    candidates: methods,
                    name: last,
                });
            }
        }
        let free = self.table.lookup_free_functions(&self.namespace, path);
        if !free.is_empty() {
            return Some(Binding::Overload {
                candidates: free,
                name: last,
            });
        }
        None
    }
}
