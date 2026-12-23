//! Type checker, overload resolution, constant folding and member/virtual resolution.

use std::collections::HashMap;

use crate::check::const_eval::{self, ConstError, ConstResolver, ConstValue};
use crate::check::table::{NamespacePath, SymbolTable, TypeDef, TypeKind};
use crate::check::types::*;
use crate::diagnostic::{Code, Diagnostic};
use crate::intern::{Interner, Symbol};
use crate::scope::{Binding, Bindings};
use crate::span::Span;
use crate::syntax::ast::*;

#[derive(Clone, Debug, Default)]
pub struct StructLayout {
    pub fields: Vec<(Symbol, usize)>,
    pub offsets: Vec<usize>,
    pub size: usize,
    pub align: usize,
}

#[derive(Clone, Debug)]
pub struct TypeCheckInfo {
    pub expr_types: HashMap<ExprId, Type>,
    pub const_values: HashMap<ExprId, ConstValue>,
    pub global_constants: HashMap<GlobalId, ConstValue>,
    pub local_constants: HashMap<LocalId, ConstValue>,
    pub layouts: HashMap<TypeDefId, StructLayout>,
    pub resolutions: HashMap<Span, FunctionId>,
}

struct ExprConstants<'a> {
    table: &'a SymbolTable,
    bindings: &'a Bindings,
    interner: &'a Interner,
    local_constants: &'a HashMap<LocalId, ConstValue>,
    global_constants: &'a HashMap<GlobalId, ConstValue>,
    layouts: &'a HashMap<TypeDefId, StructLayout>,
}

impl ConstResolver for ExprConstants<'_> {
    fn ident(&self, name: Symbol, span: Span) -> Option<ConstValue> {
        let binding = self.bindings.uses.get(&span)?;
        match binding {
            Binding::Local(id) => self.local_constants.get(id).cloned(),
            Binding::Global(id) => self.global_constants.get(id).cloned(),
            Binding::EnumMember { type_def, name } => self.table.enum_value(*type_def, *name),
            Binding::BuiltinConstant(symbol) | Binding::BuiltinVariable(symbol) => {
                let _ = name;
                self.table
                    .builtin_values
                    .get(self.interner.resolve(*symbol))
                    .map(|(_, value)| value.clone())
            }
            Binding::Field { .. } => None,
            _ => None,
        }
    }

    fn qualified(&self, _path: &[Symbol], span: Span) -> Option<ConstValue> {
        let binding = self.bindings.uses.get(&span)?;
        match binding {
            Binding::EnumMember { type_def, name } => self.table.enum_value(*type_def, *name),
            Binding::Global(id) => self.global_constants.get(id).cloned(),
            Binding::BuiltinConstant(symbol) | Binding::BuiltinVariable(symbol) => self
                .table
                .builtin_values
                .get(self.interner.resolve(*symbol))
                .map(|(_, value)| value.clone()),
            _ => None,
        }
    }

    fn cast(&self, type_id: TypeId, value: ConstValue) -> Option<ConstValue> {
        let target = self.table.type_cache.get(&type_id)?;
        cast_constant(target, &value)
    }

    fn sizeof_type(&self, type_id: TypeId) -> Option<i128> {
        let ty = self.table.type_cache.get(&type_id)?;
        type_size(ty, self.table, self.layouts).map(|size| size as i128)
    }
}

pub fn cast_constant(target: &Type, value: &ConstValue) -> Option<ConstValue> {
    if matches!(target, Type::Error | Type::Template(_)) {
        return Some(value.clone());
    }
    match target {
        Type::Bool => Some(ConstValue::Bool(value.as_bool().unwrap_or(false))),
        Type::String => None,
        Type::Float | Type::Double => Some(ConstValue::Float(value.as_float()?)),
        Type::Color => Some(ConstValue::Color(u32::try_from(value.as_int()?).ok()?)),
        Type::Datetime => Some(ConstValue::Date(i64::try_from(value.as_int()?).ok()?)),
        Type::Void => None,
        other if other.is_integer() || matches!(other, Type::Enum(_)) => {
            let int = match value {
                ConstValue::Float(float) => *float as i128,
                ConstValue::Bool(b) => i128::from(*b),
                other => other.as_int()?,
            };
            Some(ConstValue::Int(int))
        }
        _ => None,
    }
}

pub fn type_size(
    ty: &Type,
    _table: &SymbolTable,
    layouts: &HashMap<TypeDefId, StructLayout>,
) -> Option<usize> {
    Some(match ty {
        Type::Bool | Type::Char | Type::Uchar => 1,
        Type::Short | Type::Ushort => 2,
        Type::Int | Type::Uint | Type::Float | Type::Color | Type::Enum(_) => 4,
        Type::Long | Type::Ulong | Type::Double | Type::Datetime => 8,
        Type::Struct(id) => layouts.get(id).map_or(0, |layout| layout.size),
        Type::BuiltinStruct(builtin) => match builtin {
            BuiltinStruct::MqlDateTime => 32,
            BuiltinStruct::MqlRates => 60,
            BuiltinStruct::MqlTick => 56,
        },
        Type::Template(_) | Type::Error => return None,
        Type::Void | Type::String | Type::Array(_) | Type::FunctionPointer { .. } | Type::Null => {
            return None;
        }
    })
}

pub fn compute_layouts(table: &SymbolTable) -> HashMap<TypeDefId, StructLayout> {
    let mut layouts: HashMap<TypeDefId, StructLayout> = HashMap::new();
    for def in &table.type_defs {
        let TypeKind::Struct(_) = &def.kind else {
            continue;
        };
        build_layout(table, def.id, &mut layouts, 0);
    }
    layouts
}

fn build_layout(
    table: &SymbolTable,
    id: TypeDefId,
    layouts: &mut HashMap<TypeDefId, StructLayout>,
    depth: usize,
) -> Option<StructLayout> {
    if let Some(layout) = layouts.get(&id) {
        return Some(layout.clone());
    }
    if depth > 32 {
        return None;
    }
    let def = table.type_defs.get(id as usize)?;
    let TypeKind::Struct(info) = &def.kind else {
        return None;
    };
    let mut layout = if let Some(base) = info.base {
        build_layout(table, base, layouts, depth + 1).unwrap_or_default()
    } else {
        StructLayout {
            fields: Vec::new(),
            offsets: Vec::new(),
            size: 0,
            align: 1,
        }
    };
    for field in &info.fields {
        let (size, align) = match type_size(&field.type_, table, layouts) {
            Some(size) if size > 0 => {
                let align = match &field.type_ {
                    Type::Array(_) => 8,
                    Type::Struct(inner) => {
                        layouts.get(inner).map_or(8, |layout| layout.align.max(1))
                    }
                    Type::Double | Type::Long | Type::Ulong | Type::Datetime => 8,
                    Type::Int | Type::Uint | Type::Float | Type::Color | Type::Enum(_) => 4,
                    Type::Short | Type::Ushort => 2,
                    _ => 1,
                };
                (size, align)
            }
            _ => (8, 8),
        };
        let offset = layout.size.next_multiple_of(align);
        layout.fields.push((field.name, offset));
        layout.offsets.push(offset);
        layout.size = offset.saturating_add(size);
        layout.align = layout.align.max(align);
    }
    layout.size = layout.size.next_multiple_of(layout.align.max(1));
    layouts.insert(id, layout.clone());
    Some(layout)
}

pub fn check_types(
    tree: &SyntaxTree,
    interner: &Interner,
    table: &mut SymbolTable,
    bindings: &mut Bindings,
    diagnostics: &mut Vec<Diagnostic>,
) -> TypeCheckInfo {
    let layouts = compute_layouts(table);
    let mut checker = Checker {
        tree,
        interner,
        table,
        bindings,
        diagnostics,
        expr_types: HashMap::new(),
        const_values: HashMap::new(),
        local_constants: HashMap::new(),
        global_constants: HashMap::new(),
        layouts,
        resolutions: HashMap::new(),
        current_function: None,
        current_class: None,
        current_return: Type::Void,
        namespace: Vec::new(),
        in_loop: 0,
        in_switch: 0,
    };
    checker.check_items(&tree.items, &Vec::new(), None);
    TypeCheckInfo {
        expr_types: checker.expr_types,
        const_values: checker.const_values,
        global_constants: checker.global_constants,
        local_constants: checker.local_constants,
        layouts: checker.layouts,
        resolutions: checker.resolutions,
    }
}

struct Checker<'a> {
    tree: &'a SyntaxTree,
    interner: &'a Interner,
    table: &'a mut SymbolTable,
    bindings: &'a mut Bindings,
    diagnostics: &'a mut Vec<Diagnostic>,
    expr_types: HashMap<ExprId, Type>,
    const_values: HashMap<ExprId, ConstValue>,
    local_constants: HashMap<LocalId, ConstValue>,
    global_constants: HashMap<GlobalId, ConstValue>,
    layouts: HashMap<TypeDefId, StructLayout>,
    resolutions: HashMap<Span, FunctionId>,
    current_function: Option<FunctionId>,
    current_class: Option<TypeDefId>,
    current_return: Type,
    namespace: NamespacePath,
    in_loop: usize,
    in_switch: usize,
}

impl Checker<'_> {
    fn report(&mut self, code: Code, span: Span, message: impl Into<String>) {
        if self.diagnostics.len() < 500 {
            self.diagnostics
                .push(Diagnostic::error(code, span, message));
        }
    }

    fn display_type(&self, ty: &Type) -> String {
        self.table.display_type(ty, self.interner)
    }

    fn assignable(&self, from: &Type, to: &Type) -> bool {
        to.assignable_from(from, self.table)
    }

    fn report_mismatch(&mut self, span: Span, from: &Type, to: &Type, context: &str) {
        let from_text = self.display_type(from);
        let to_text = self.display_type(to);
        self.report(
            Code::TypeMismatch,
            span,
            format!("cannot convert '{from_text}' to '{to_text}' in {context}"),
        );
    }

    fn check_conversion(&mut self, span: Span, from: &Type, to: &Type, context: &str) -> bool {
        if !self.assignable(from, to) {
            self.report_mismatch(span, from, to, context);
            return false;
        }
        let string_to_number = matches!(from, Type::String) && to.is_numeric();
        let number_to_string = from.is_numeric() && matches!(to, Type::String);
        if string_to_number || number_to_string {
            let from_text = self.display_type(from);
            let to_text = self.display_type(to);
            if self.diagnostics.len() < 500 {
                self.diagnostics.push(Diagnostic::warning(
                    Code::ImplicitConversion,
                    span,
                    format!("implicit conversion from '{from_text}' to '{to_text}'"),
                ));
            }
        }
        true
    }

    fn fold(&mut self, id: ExprId) {
        if self.const_values.contains_key(&id) {
            return;
        }
        let result = {
            let resolver = ExprConstants {
                table: self.table,
                bindings: self.bindings,
                interner: self.interner,
                local_constants: &self.local_constants,
                global_constants: &self.global_constants,
                layouts: &self.layouts,
            };
            const_eval::evaluate(self.tree, id, &resolver)
        };
        match result {
            Ok(value) => {
                self.const_values.insert(id, value);
            }
            Err(ConstError::DivisionByZero) => {
                let is_division = matches!(
                    self.tree.expr(id).map(|expr| &expr.kind),
                    Some(ExprKind::Binary {
                        op: BinaryOp::Div | BinaryOp::Mod,
                        ..
                    })
                );
                if is_division && let Some(expr) = self.tree.expr(id) {
                    let span = expr.span;
                    self.report(
                        Code::ConstantDivisionByZero,
                        span,
                        "division by zero in a constant expression",
                    );
                }
            }
            Err(_) => {}
        }
    }

    fn const_of(&self, id: ExprId) -> Option<ConstValue> {
        self.const_values.get(&id).cloned()
    }

    fn resolve_type(
        &mut self,
        type_id: TypeId,
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
    ) -> Type {
        if let Some(cached) = self.table.type_cache.get(&type_id) {
            return cached.clone();
        }
        let tree = self.tree;
        let interner = self.interner;
        let table = &mut *self.table;
        let diagnostics = &mut *self.diagnostics;
        table.resolve_type_expr(
            tree,
            interner,
            type_id,
            namespace,
            enclosing,
            &[],
            diagnostics,
        )
    }

    fn check_items(&mut self, items: &[Item], namespace: &[Symbol], class: Option<TypeDefId>) {
        for item in items {
            match &item.kind {
                ItemKind::Namespace(decl) => {
                    let mut inner = namespace.to_vec();
                    inner.extend(decl.path.iter().copied());
                    let saved = std::mem::replace(&mut self.namespace, inner);
                    let saved_class = self.current_class;
                    self.current_class = None;
                    self.check_items(&decl.items, &saved.clone(), None);
                    self.current_class = saved_class;
                    self.namespace = saved;
                }
                ItemKind::Class(decl) => {
                    if let Some(id) = self.table.type_by_span.get(&item.span).copied() {
                        let saved_ns = std::mem::replace(&mut self.namespace, namespace.to_vec());
                        let saved_class = self.current_class;
                        self.current_class = Some(id);
                        self.check_class(decl, id, namespace);
                        self.current_class = saved_class;
                        self.namespace = saved_ns;
                    }
                }
                ItemKind::Enum(_) | ItemKind::InputGroup { .. } | ItemKind::Error => {}
                ItemKind::Typedef(decl) => {
                    let target = decl.target;
                    let _ = self.resolve_type(target, namespace, class);
                }
                ItemKind::Variables(var) => {
                    let saved_ns = std::mem::replace(&mut self.namespace, namespace.to_vec());
                    let saved_class = self.current_class;
                    let saved_function = self.current_function;
                    let saved_return = std::mem::replace(&mut self.current_return, Type::Void);
                    self.current_class = None;
                    self.current_function = None;
                    self.check_var_decl(var, false, None);
                    self.current_return = saved_return;
                    self.current_function = saved_function;
                    self.current_class = saved_class;
                    self.namespace = saved_ns;
                }
                ItemKind::Function(decl) => {
                    if let Some(id) = self.table.function_by_span.get(&item.span).copied() {
                        self.check_function(id, decl);
                    }
                }
            }
        }
    }

    fn check_class(&mut self, class: &ClassDecl, id: TypeDefId, namespace: &[Symbol]) {
        for member in &class.members {
            match &member.kind {
                ItemKind::Function(decl) => {
                    if let Some(fid) = self.table.function_by_span.get(&member.span).copied() {
                        self.check_function(fid, decl);
                    }
                }
                ItemKind::Variables(var) => {
                    let saved_function = self.current_function;
                    let saved_return = std::mem::replace(&mut self.current_return, Type::Void);
                    self.current_function = None;
                    self.check_var_decl(var, false, Some(id));
                    self.current_return = saved_return;
                    self.current_function = saved_function;
                }
                ItemKind::Class(nested) => {
                    if let Some(nested_id) = self.table.type_by_span.get(&member.span).copied() {
                        let saved_class = self.current_class;
                        self.current_class = Some(nested_id);
                        self.check_class(nested, nested_id, namespace);
                        self.current_class = saved_class;
                    }
                }
                ItemKind::Typedef(decl) => {
                    let target = decl.target;
                    let _ = self.resolve_type(target, namespace, Some(id));
                }
                ItemKind::Enum(_)
                | ItemKind::InputGroup { .. }
                | ItemKind::Error
                | ItemKind::Namespace(_) => {}
            }
        }
    }

    fn check_function(&mut self, id: FunctionId, decl: &FunctionDecl) {
        let Some(func) = self.table.functions.get(id as usize).cloned() else {
            return;
        };
        let saved_ns = std::mem::replace(&mut self.namespace, func.namespace.clone());
        let saved_class = std::mem::replace(&mut self.current_class, func.owner);
        let saved_function = self.current_function.replace(id);
        let saved_return = std::mem::replace(&mut self.current_return, func.ret.clone());
        let saved_loop = std::mem::replace(&mut self.in_loop, 0);
        let saved_switch = std::mem::replace(&mut self.in_switch, 0);

        for (index, param) in func.params.iter().enumerate() {
            if let Some(default) = param.default_expr {
                let actual = self.check_expr_expected(default, &param.type_);
                let _ = self.check_conversion(
                    default_span(self.tree, default),
                    &actual,
                    &param.type_,
                    "default parameter value",
                );
            }
            let _ = index;
        }
        for initializer in &decl.initializers {
            for arg in &initializer.args {
                let _ = self.check_expr(*arg);
            }
            if let Some(value) = initializer.value {
                let _ = self.check_expr(value);
            }
        }
        if let Some(body) = &func.body {
            for stmt in body {
                self.check_stmt(*stmt);
            }
        }

        self.in_switch = saved_switch;
        self.in_loop = saved_loop;
        self.current_return = saved_return;
        self.current_function = saved_function;
        self.current_class = saved_class;
        self.namespace = saved_ns;
    }

    fn check_var_decl(&mut self, var: &VarDecl, is_local: bool, owner: Option<TypeDefId>) {
        let base = self.resolve_type(
            var.type_id,
            &self.namespace.clone(),
            owner.or(self.current_class),
        );
        for decl in &var.decls {
            let mut target = base.clone();
            let mut first_dim_size: Option<i128> = None;
            for (dim_index, dim) in decl.dims.iter().enumerate() {
                if let Some(size) = dim.size {
                    let size_ty = self.check_expr(size);
                    if !size_ty.is_integer() && !size_ty.is_error() && !size_ty.is_template() {
                        self.report(
                            Code::InvalidArraySize,
                            self.tree.expr(size).map_or(decl.span, |expr| expr.span),
                            "array size must be an integer constant",
                        );
                    } else if !self.const_values.contains_key(&size) {
                        self.report(
                            Code::InvalidArraySize,
                            self.tree.expr(size).map_or(decl.span, |expr| expr.span),
                            "array size must be a constant expression",
                        );
                    } else if let Some(value) =
                        self.const_values.get(&size).and_then(ConstValue::as_int)
                    {
                        if value <= 0 {
                            self.report(
                                Code::InvalidArraySize,
                                self.tree.expr(size).map_or(decl.span, |expr| expr.span),
                                "array size must be a positive constant",
                            );
                        } else if dim_index == 0 {
                            first_dim_size = Some(value);
                        }
                    }
                }
                target = Type::Array(Box::new(target));
            }

            let init = decl.init;
            if let (Some(init_expr), Some(limit)) = (init, first_dim_size)
                && let Some(Expr {
                    kind: ExprKind::InitList(items),
                    span,
                }) = self.tree.expr(init_expr).cloned()
                && i128::try_from(items.len()).unwrap_or(i128::MAX) > limit
            {
                self.report(
                    Code::InvalidInitializer,
                    span,
                    "too many values in an array initializer",
                );
            }
            if is_local {
                let local_id = self.bindings.declarations.get(&decl.span).copied();
                if let Some(local_id) = local_id
                    && let Some(info) = self.bindings.locals.get_mut(local_id as usize)
                {
                    info.type_ = target.clone();
                } else {
                    // A field checked as a member of a class: there is no local slot.
                }
                if let Some(local_id) = local_id {
                    let is_const = self
                        .bindings
                        .locals
                        .get(local_id as usize)
                        .is_some_and(|info| info.is_const);
                    if is_const && init.is_none() {
                        self.report(
                            Code::ConstNotInitialized,
                            decl.span,
                            "a const variable must be initialized at declaration",
                        );
                    }
                    if let Some(init_expr) = init {
                        let actual = self.check_expr_expected(init_expr, &target);
                        let init_span = self
                            .tree
                            .expr(init_expr)
                            .map_or(decl.span, |expr| expr.span);
                        let _ = self.check_conversion(init_span, &actual, &target, "initializer");
                        if is_const {
                            let value = self.const_of(init_expr);
                            if let Some(value) = value {
                                self.local_constants.insert(local_id, value);
                            }
                        }
                    }
                }
            } else {
                // Field or global: match a class field or a global declaration.
                let field = self.table.field_by_span.get(&decl.span).copied();
                if field.is_some() {
                    let is_const = var.modifiers.is_const;
                    if is_const && init.is_none() {
                        // Const fields may be initialized by constructors; not an error here.
                    }
                    if let Some(init_expr) = init {
                        let actual = self.check_expr_expected(init_expr, &target);
                        let init_span = self
                            .tree
                            .expr(init_expr)
                            .map_or(decl.span, |expr| expr.span);
                        let _ =
                            self.check_conversion(init_span, &actual, &target, "field initializer");
                    }
                } else if let Some(global_id) = self.table.global_by_span.get(&decl.span).copied() {
                    if var.modifiers.is_const && init.is_none() {
                        self.report(
                            Code::ConstNotInitialized,
                            decl.span,
                            "a const variable must be initialized at declaration",
                        );
                    }
                    if let Some(init_expr) = init {
                        let actual = self.check_expr_expected(init_expr, &target);
                        let init_span = self
                            .tree
                            .expr(init_expr)
                            .map_or(decl.span, |expr| expr.span);
                        let _ = self.check_conversion(init_span, &actual, &target, "initializer");
                        if var.modifiers.is_const
                            && let Some(value) = self.const_of(init_expr)
                        {
                            self.global_constants.insert(global_id, value);
                        }
                    }
                }
            }
        }
    }

    fn check_stmt(&mut self, id: StmtId) {
        let Some(stmt) = self.tree.stmt(id).cloned() else {
            return;
        };
        let span = stmt.span;
        match stmt.kind {
            StmtKind::Error | StmtKind::Empty => {}
            StmtKind::Expr(expr) => {
                let _ = self.check_expr(expr);
            }
            StmtKind::Decl(var) => self.check_var_decl(&var, true, None),
            StmtKind::Block(stmts) => {
                for child in stmts {
                    self.check_stmt(child);
                }
            }
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let cond_ty = self.check_expr(condition);
                self.require_truthy(&cond_ty, condition);
                self.check_stmt(then_branch);
                if let Some(else_branch) = else_branch {
                    self.check_stmt(else_branch);
                }
            }
            StmtKind::While { condition, body } => {
                let cond_ty = self.check_expr(condition);
                self.require_truthy(&cond_ty, condition);
                self.in_loop = self.in_loop.saturating_add(1);
                self.check_stmt(body);
                self.in_loop = self.in_loop.saturating_sub(1);
            }
            StmtKind::DoWhile { body, condition } => {
                self.in_loop = self.in_loop.saturating_add(1);
                self.check_stmt(body);
                self.in_loop = self.in_loop.saturating_sub(1);
                let cond_ty = self.check_expr(condition);
                self.require_truthy(&cond_ty, condition);
            }
            StmtKind::For {
                init,
                condition,
                step,
                body,
            } => {
                match init {
                    Some(ForInit::Expr(expr)) => {
                        let _ = self.check_expr(expr);
                    }
                    Some(ForInit::Decl(var)) => self.check_var_decl(&var, true, None),
                    None => {}
                }
                if let Some(condition) = condition {
                    let cond_ty = self.check_expr(condition);
                    self.require_truthy(&cond_ty, condition);
                }
                if let Some(step) = step {
                    let _ = self.check_expr(step);
                }
                self.in_loop = self.in_loop.saturating_add(1);
                self.check_stmt(body);
                self.in_loop = self.in_loop.saturating_sub(1);
            }
            StmtKind::Switch { value, cases } => {
                let value_ty = self.check_expr(value);
                self.in_switch = self.in_switch.saturating_add(1);
                for case in cases {
                    if let Some(label) = case.label {
                        let label_ty = self.check_expr(label);
                        if !self.assignable(&label_ty, &value_ty) {
                            self.report_mismatch(case.span, &label_ty, &value_ty, "case label");
                        }
                    }
                    for child in case.stmts {
                        self.check_stmt(child);
                    }
                }
                self.in_switch = self.in_switch.saturating_sub(1);
            }
            StmtKind::Break => {
                if self.in_loop == 0 && self.in_switch == 0 {
                    self.report(
                        Code::InvalidBreakContinue,
                        span,
                        "'break' is not inside a loop or switch",
                    );
                }
            }
            StmtKind::Continue => {
                if self.in_loop == 0 {
                    self.report(
                        Code::InvalidBreakContinue,
                        span,
                        "'continue' is not inside a loop",
                    );
                }
            }
            StmtKind::Return(value) => {
                if self.current_function.is_none() {
                    self.report(
                        Code::InvalidReturn,
                        span,
                        "'return' is not inside a function",
                    );
                } else {
                    let expected = self.current_return.clone();
                    if expected.is_void() {
                        if let Some(value) = value {
                            let _ = self.check_expr(value);
                            self.report(
                                Code::InvalidReturn,
                                span,
                                "a void function cannot return a value",
                            );
                        }
                    } else if let Some(value) = value {
                        let actual = self.check_expr_expected(value, &expected);
                        let value_span = self.tree.expr(value).map_or(span, |expr| expr.span);
                        let _ = self.check_conversion(
                            value_span,
                            &actual,
                            &expected,
                            "return statement",
                        );
                    } else {
                        self.report(
                            Code::InvalidReturn,
                            span,
                            "a non-void function must return a value",
                        );
                    }
                }
            }
            StmtKind::Delete(value) => {
                let ty = self.check_expr(value);
                let ok = matches!(
                    ty,
                    Type::Struct(_) | Type::Array(_) | Type::Null | Type::Error
                ) || ty.is_template();
                if !ok {
                    self.report(
                        Code::InvalidNewDelete,
                        self.tree.expr(value).map_or(span, |expr| expr.span),
                        format!(
                            "'delete' needs a class object or array, found {}",
                            self.display_type(&ty)
                        ),
                    );
                }
            }
        }
    }

    fn require_truthy(&mut self, ty: &Type, expr: ExprId) {
        if !ty.is_truthy_compatible() && !matches!(ty, Type::Void) {
            return;
        }
        if matches!(ty, Type::Void) {
            let span = self.tree.expr(expr).map_or(Span::dummy(), |item| item.span);
            self.report(
                Code::TypeMismatch,
                span,
                "a void expression cannot be used as a condition",
            );
        }
    }

    fn check_expr_expected(&mut self, id: ExprId, expected: &Type) -> Type {
        if let Some(expr) = self.tree.expr(id).cloned() {
            if matches!(expr.kind, ExprKind::InitList(_)) {
                let ty = self.check_init_list(id, expected);
                self.expr_types.insert(id, ty.clone());
                return ty;
            }
            if matches!(expr.kind, ExprKind::Ident(_) | ExprKind::Qualified(_))
                && let Some(Binding::Overload { candidates, .. }) =
                    self.bindings.uses.get(&expr.span).cloned()
            {
                if let Some(fid) = self.match_overload_to_pointer(&candidates, expected) {
                    self.bindings.uses.insert(expr.span, Binding::Function(fid));
                    let ty = self.function_pointer_type(fid);
                    self.expr_types.insert(id, ty.clone());
                    return ty;
                }
                self.report(
                    Code::InvalidFunctionPointer,
                    expr.span,
                    "no overload matches the expected function pointer type",
                );
                self.expr_types.insert(id, Type::Error);
                return Type::Error;
            }
        }
        self.check_expr(id)
    }

    fn check_init_list(&mut self, id: ExprId, expected: &Type) -> Type {
        let Some(expr) = self.tree.expr(id).cloned() else {
            return Type::Error;
        };
        let ExprKind::InitList(items) = expr.kind else {
            return self.check_expr(id);
        };
        match expected {
            Type::Array(element) => {
                for item in items {
                    let actual = self.check_expr_expected(item, element);
                    if !self.assignable(&actual, element) {
                        let span = self.tree.expr(item).map_or(expr.span, |expr| expr.span);
                        self.report_mismatch(span, &actual, element, "array initializer");
                    }
                }
                expected.clone()
            }
            Type::Struct(td) => {
                let field_types: Vec<Type> = self
                    .table
                    .type_defs
                    .get(*td as usize)
                    .and_then(|def| match &def.kind {
                        TypeKind::Struct(info) => {
                            let mut types: Vec<Type> = info
                                .fields
                                .iter()
                                .map(|field| field.type_.clone())
                                .collect();
                            types.push(Type::Error);
                            Some(types)
                        }
                        _ => None,
                    })
                    .unwrap_or_default();
                let field_count = field_types.len().saturating_sub(1);
                if items.len() > field_count {
                    self.report(
                        Code::InvalidInitializer,
                        expr.span,
                        "too many values in a struct initializer",
                    );
                }
                for (index, item) in items.iter().enumerate() {
                    let Some(field_ty) = field_types.get(index) else {
                        break;
                    };
                    let actual = self.check_expr_expected(*item, field_ty);
                    if !self.assignable(&actual, field_ty) {
                        let span = self.tree.expr(*item).map_or(expr.span, |expr| expr.span);
                        self.report_mismatch(span, &actual, field_ty, "struct initializer");
                    }
                }
                expected.clone()
            }
            Type::Error | Type::Template(_) => {
                for item in items {
                    let _ = self.check_expr(item);
                }
                expected.clone()
            }
            _ => {
                for item in items {
                    let _ = self.check_expr(item);
                }
                self.report(
                    Code::InvalidInitializer,
                    expr.span,
                    "an initializer list can only initialize an array or struct",
                );
                Type::Error
            }
        }
    }

    fn function_pointer_type(&self, id: FunctionId) -> Type {
        let Some(func) = self.table.functions.get(id as usize) else {
            return Type::Error;
        };
        Type::FunctionPointer {
            ret: Box::new(func.ret.clone()),
            params: func
                .params
                .iter()
                .map(|param| param.type_.clone())
                .collect(),
            variadic: false,
        }
    }

    fn match_overload_to_pointer(
        &self,
        candidates: &[FunctionId],
        expected: &Type,
    ) -> Option<FunctionId> {
        let Type::FunctionPointer { .. } = expected else {
            return None;
        };
        candidates.iter().copied().find(|id| {
            let ty = self.function_pointer_type(*id);
            expected.assignable_from(&ty, self.table)
        })
    }

    fn check_expr(&mut self, id: ExprId) -> Type {
        if let Some(ty) = self.expr_types.get(&id) {
            return ty.clone();
        }
        let Some(expr) = self.tree.expr(id).cloned() else {
            return Type::Error;
        };
        let span = expr.span;
        let ty = match &expr.kind {
            ExprKind::Error => Type::Error,
            ExprKind::Int(_) => Type::Int,
            ExprKind::Float(_) => Type::Double,
            ExprKind::String(_) => Type::String,
            ExprKind::Char(_) => Type::Ushort,
            ExprKind::Date(_) => Type::Datetime,
            ExprKind::Color(_) => Type::Color,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Null => Type::Null,
            ExprKind::This => match self.current_class {
                Some(id) => Type::Struct(id),
                None => {
                    self.report(
                        Code::TypeMismatch,
                        span,
                        "'this' is only valid inside a class method",
                    );
                    Type::Error
                }
            },
            ExprKind::Ident(_) | ExprKind::Qualified(_) => self.check_identifier(&expr),
            ExprKind::Template { .. } => {
                self.report(
                    Code::InvalidFunctionPointer,
                    span,
                    "a template call must be called",
                );
                Type::Error
            }
            ExprKind::Unary { op, operand } => {
                let operand_ty = self.check_expr(*operand);
                self.check_unary(*op, &operand_ty, span)
            }
            ExprKind::Binary { op, lhs, rhs } => self.check_binary(*op, *lhs, *rhs, span),
            ExprKind::Assign { op, target, value } => self.check_assign(*op, *target, *value, span),
            ExprKind::Ternary {
                condition,
                then_value,
                else_value,
            } => {
                let cond_ty = self.check_expr(*condition);
                self.require_truthy(&cond_ty, *condition);
                let then_ty = self.check_expr(*then_value);
                let else_ty = self.check_expr(*else_value);
                self.common_type(&then_ty, &else_ty, span)
            }
            ExprKind::Call { callee, args } => self.check_call(*callee, args, span),
            ExprKind::Index { target, index } => {
                let target_ty = self.check_expr(*target);
                let index_ty = self.check_expr(*index);
                if !index_ty.is_integer() && !index_ty.is_error() && !index_ty.is_template() {
                    let span_index = self.tree.expr(*index).map_or(span, |expr| expr.span);
                    self.report(
                        Code::TypeMismatch,
                        span_index,
                        format!(
                            "array index must be an integer, found {}",
                            self.display_type(&index_ty)
                        ),
                    );
                }
                match target_ty {
                    Type::Array(element) => *element,
                    Type::Error => Type::Error,
                    other if other.is_template() => other,
                    other => {
                        self.report(
                            Code::NotAnArray,
                            span,
                            format!("cannot index a value of type {}", self.display_type(&other)),
                        );
                        Type::Error
                    }
                }
            }
            ExprKind::Member { target, name } => self.check_member(*target, *name, span),
            ExprKind::New {
                type_id,
                args,
                dims,
            } => self.check_new(*type_id, args, dims, span),
            ExprKind::Cast { type_id, value } => {
                let target =
                    self.resolve_type(*type_id, &self.namespace.clone(), self.current_class);
                let value_ty = self.check_expr(*value);
                if !value_ty.castable_to(&target, self.table) {
                    let from = self.display_type(&value_ty);
                    let to = self.display_type(&target);
                    self.report(
                        Code::InvalidCast,
                        span,
                        format!("cannot cast '{from}' to '{to}'"),
                    );
                    Type::Error
                } else {
                    target
                }
            }
            ExprKind::SizeofType(type_id) => {
                let _ = self.resolve_type(*type_id, &self.namespace.clone(), self.current_class);
                Type::Int
            }
            ExprKind::SizeofExpr(value) => {
                let _ = self.check_expr(*value);
                Type::Int
            }
            ExprKind::InitList(items) => {
                for item in items {
                    let _ = self.check_expr(*item);
                }
                self.report(
                    Code::InvalidInitializer,
                    span,
                    "an initializer list is not valid in this position",
                );
                Type::Error
            }
        };
        self.expr_types.insert(id, ty.clone());
        self.fold(id);
        ty
    }

    fn check_identifier(&mut self, expr: &Expr) -> Type {
        let span = expr.span;
        let binding = self
            .bindings
            .uses
            .get(&span)
            .cloned()
            .unwrap_or(Binding::Error);
        match binding {
            Binding::Error => Type::Error,
            Binding::Local(id) => self
                .bindings
                .locals
                .get(id as usize)
                .map_or(Type::Error, |info| info.type_.clone()),
            Binding::Global(id) => self
                .table
                .globals
                .get(id as usize)
                .map_or(Type::Error, |global| global.type_.clone()),
            Binding::Field { owner, name } => self
                .table
                .lookup_field(owner, name)
                .map_or(Type::Error, |field| field.type_),
            Binding::EnumMember { type_def, .. } => {
                if self
                    .table
                    .type_defs
                    .get(type_def as usize)
                    .is_some_and(TypeDef::is_enum)
                {
                    Type::Enum(type_def)
                } else {
                    Type::Error
                }
            }
            Binding::BuiltinConstant(symbol) | Binding::BuiltinVariable(symbol) => {
                let name = self.interner.resolve(symbol).to_owned();
                self.table
                    .builtin_values
                    .get(name.as_str())
                    .map_or(Type::Error, |(ty, _)| ty.clone())
            }
            Binding::Overload { .. } | Binding::BuiltinFunction(_) => {
                self.report(
                    Code::InvalidFunctionPointer,
                    span,
                    "a function name can only be used as a call or assigned to a function pointer",
                );
                Type::Error
            }
            Binding::Function(id) => self.function_pointer_type(id),
            Binding::TypeName(_) => {
                self.report(
                    Code::TypeMismatch,
                    span,
                    "a type name cannot be used as a value",
                );
                Type::Error
            }
        }
    }

    fn check_unary(&mut self, op: UnaryOp, operand: &Type, span: Span) -> Type {
        match op {
            UnaryOp::Plus | UnaryOp::Minus => {
                if operand.is_numeric() || operand.is_error() || operand.is_template() {
                    if matches!(operand, Type::Bool | Type::Enum(_)) {
                        Type::Int
                    } else {
                        operand.clone()
                    }
                } else {
                    self.report(
                        Code::InvalidOperator,
                        span,
                        format!(
                            "unary '{}' needs a numeric operand, found {}",
                            op.as_str(),
                            self.display_type(operand)
                        ),
                    );
                    Type::Error
                }
            }
            UnaryOp::Not => Type::Bool,
            UnaryOp::BitNot => {
                if operand.is_integer() || operand.is_error() || operand.is_template() {
                    if matches!(operand, Type::Bool | Type::Enum(_)) {
                        Type::Int
                    } else {
                        operand.clone()
                    }
                } else {
                    self.report(
                        Code::InvalidOperator,
                        span,
                        format!(
                            "'~' needs an integer operand, found {}",
                            self.display_type(operand)
                        ),
                    );
                    Type::Error
                }
            }
            UnaryOp::PreIncrement
            | UnaryOp::PreDecrement
            | UnaryOp::PostIncrement
            | UnaryOp::PostDecrement => {
                if !operand.is_numeric() && !operand.is_error() && !operand.is_template() {
                    self.report(
                        Code::InvalidOperator,
                        span,
                        format!(
                            "'{}' needs a numeric operand, found {}",
                            op.as_str(),
                            self.display_type(operand)
                        ),
                    );
                    Type::Error
                } else {
                    operand.clone()
                }
            }
        }
    }

    fn check_binary(&mut self, op: BinaryOp, lhs: ExprId, rhs: ExprId, span: Span) -> Type {
        let lhs_ty = self.check_expr(lhs);
        let rhs_ty = self.check_expr(rhs);
        if lhs_ty.is_error() || rhs_ty.is_error() {
            return Type::Error;
        }
        // Operator overloading on a class/struct operand.
        for (operand, arg) in [(&lhs_ty, rhs), (&rhs_ty, lhs)] {
            if let Type::Struct(class_id) = operand {
                let candidates =
                    self.table
                        .lookup_operators_text(self.interner, *class_id, op.as_str());
                if !candidates.is_empty() {
                    if let Some((chosen, ret)) =
                        self.resolve_overload_single(candidates, &[arg], span, Some(*class_id))
                    {
                        self.resolutions.insert(span, chosen);
                        return ret;
                    }
                    return Type::Error;
                }
            }
        }
        if lhs_ty.is_template() || rhs_ty.is_template() {
            return if matches!(
                op,
                BinaryOp::Eq
                    | BinaryOp::Ne
                    | BinaryOp::Lt
                    | BinaryOp::Le
                    | BinaryOp::Gt
                    | BinaryOp::Ge
                    | BinaryOp::LogAnd
                    | BinaryOp::LogOr
            ) {
                Type::Bool
            } else if lhs_ty.is_template() {
                lhs_ty
            } else {
                rhs_ty
            };
        }
        match op {
            BinaryOp::LogAnd | BinaryOp::LogOr => {
                self.require_truthy(&lhs_ty, lhs);
                self.require_truthy(&rhs_ty, rhs);
                Type::Bool
            }
            BinaryOp::Add if matches!(lhs_ty, Type::String) || matches!(rhs_ty, Type::String) => {
                if matches!(lhs_ty, Type::String) || matches!(rhs_ty, Type::String) {
                    Type::String
                } else {
                    Type::Error
                }
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                if lhs_ty.is_numeric() && rhs_ty.is_numeric() {
                    Type::numeric_result(&lhs_ty, &rhs_ty, self.table)
                } else {
                    let a = self.display_type(&lhs_ty);
                    let b = self.display_type(&rhs_ty);
                    self.report(
                        Code::InvalidOperator,
                        span,
                        format!(
                            "operator '{}' cannot be applied to '{a}' and '{b}'",
                            op.as_str()
                        ),
                    );
                    Type::Error
                }
            }
            BinaryOp::Shl
            | BinaryOp::Shr
            | BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor => {
                if lhs_ty.is_integer() && rhs_ty.is_integer() {
                    Type::numeric_result(&lhs_ty, &rhs_ty, self.table)
                } else {
                    let a = self.display_type(&lhs_ty);
                    let b = self.display_type(&rhs_ty);
                    self.report(
                        Code::InvalidOperator,
                        span,
                        format!(
                            "operator '{}' needs integer operands, found '{a}' and '{b}'",
                            op.as_str()
                        ),
                    );
                    Type::Error
                }
            }
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => {
                let comparable = (lhs_ty.is_numeric() && rhs_ty.is_numeric())
                    || (matches!(lhs_ty, Type::String) && matches!(rhs_ty, Type::String))
                    || (matches!(lhs_ty, Type::Null)
                        && matches!(
                            rhs_ty,
                            Type::Struct(_)
                                | Type::FunctionPointer { .. }
                                | Type::String
                                | Type::Null
                        ))
                    || (matches!(rhs_ty, Type::Null)
                        && matches!(
                            lhs_ty,
                            Type::Struct(_)
                                | Type::FunctionPointer { .. }
                                | Type::String
                                | Type::Null
                        ));
                if comparable {
                    Type::Bool
                } else {
                    let a = self.display_type(&lhs_ty);
                    let b = self.display_type(&rhs_ty);
                    self.report(
                        Code::InvalidOperator,
                        span,
                        format!("operator '{}' cannot compare '{a}' and '{b}'", op.as_str()),
                    );
                    Type::Error
                }
            }
        }
    }

    fn check_assign(&mut self, op: AssignOp, target: ExprId, value: ExprId, span: Span) -> Type {
        let target_ty = self.check_expr(target);
        if !self.is_lvalue(target) {
            let target_span = self.tree.expr(target).map_or(span, |expr| expr.span);
            self.report(
                Code::InvalidAssignmentTarget,
                target_span,
                "expression is not assignable",
            );
            let _ = self.check_expr(value);
            return Type::Error;
        }
        if self.is_const_lvalue(target) {
            let target_span = self.tree.expr(target).map_or(span, |expr| expr.span);
            self.report(
                Code::AssignmentToConst,
                target_span,
                "cannot assign to a const value",
            );
        }
        let value_ty = self.check_expr_expected(value, &target_ty);
        if matches!(op, AssignOp::Assign) {
            let value_span = self.tree.expr(value).map_or(span, |expr| expr.span);
            let _ = self.check_conversion(value_span, &value_ty, &target_ty, "assignment");
        } else if matches!(op, AssignOp::Add)
            && matches!(target_ty, Type::String)
            && (matches!(value_ty, Type::String)
                || value_ty.is_numeric()
                || value_ty.is_error()
                || value_ty.is_template())
        {
            // string += accepts string or scalar concatenation
        } else if target_ty.is_numeric() && value_ty.is_numeric() {
            // numeric compound assignment converts back to the left type
        } else if target_ty.is_template()
            || value_ty.is_template()
            || target_ty.is_error()
            || value_ty.is_error()
        {
            // tolerated
        } else {
            let a = self.display_type(&target_ty);
            let b = self.display_type(&value_ty);
            self.report(
                Code::InvalidOperator,
                span,
                format!(
                    "operator '{}' cannot be applied to '{a}' and '{b}'",
                    op.as_str()
                ),
            );
        }
        target_ty
    }

    fn is_lvalue(&self, id: ExprId) -> bool {
        let Some(expr) = self.tree.expr(id) else {
            return false;
        };
        match &expr.kind {
            ExprKind::Ident(_) | ExprKind::Qualified(_) => matches!(
                self.bindings.uses.get(&expr.span),
                Some(Binding::Local(_) | Binding::Global(_) | Binding::Field { .. })
            ),
            ExprKind::Index { target, .. } => self.is_lvalue(*target),
            ExprKind::Member { target, .. } => {
                self.is_lvalue(*target)
                    || matches!(
                        self.tree.expr(*target).map(|expr| &expr.kind),
                        Some(ExprKind::This)
                    )
            }
            _ => false,
        }
    }

    fn is_const_lvalue(&self, id: ExprId) -> bool {
        let Some(expr) = self.tree.expr(id) else {
            return false;
        };
        match &expr.kind {
            ExprKind::Ident(_) | ExprKind::Qualified(_) => match self.bindings.uses.get(&expr.span)
            {
                Some(Binding::Local(local)) => self
                    .bindings
                    .locals
                    .get(*local as usize)
                    .is_some_and(|info| info.is_const),
                Some(Binding::Global(global)) => self
                    .table
                    .globals
                    .get(*global as usize)
                    .is_some_and(|global| global.modifiers.is_const),
                Some(Binding::Field { owner, name }) => self
                    .table
                    .lookup_field(*owner, *name)
                    .is_some_and(|field| field.modifiers.is_const),
                _ => false,
            },
            ExprKind::Index { target, .. } => self.is_const_lvalue(*target),
            ExprKind::Member { target, name } => {
                if matches!(
                    self.tree.expr(*target).map(|expr| &expr.kind),
                    Some(ExprKind::This)
                ) && self
                    .current_function
                    .and_then(|id| self.table.functions.get(id as usize))
                    .is_some_and(|function| function.is_const_method)
                {
                    return true;
                }
                if self.is_const_lvalue(*target) {
                    return true;
                }
                match self.expr_types.get(target) {
                    Some(Type::Struct(class_id)) => self
                        .table
                        .lookup_field_owner(*class_id, *name)
                        .and_then(|owner| self.table.lookup_field(owner, *name))
                        .is_some_and(|field| field.modifiers.is_const),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn common_type(&mut self, a: &Type, b: &Type, span: Span) -> Type {
        if a == b {
            return a.clone();
        }
        if a.is_error() || b.is_error() {
            return Type::Error;
        }
        if a.is_template() || b.is_template() {
            return if a.is_template() {
                a.clone()
            } else {
                b.clone()
            };
        }
        if a.is_numeric() && b.is_numeric() {
            return Type::numeric_result(a, b, self.table);
        }
        if matches!(a, Type::Null)
            && matches!(
                b,
                Type::Struct(_) | Type::FunctionPointer { .. } | Type::String
            )
        {
            return b.clone();
        }
        if matches!(b, Type::Null)
            && matches!(
                a,
                Type::Struct(_) | Type::FunctionPointer { .. } | Type::String
            )
        {
            return a.clone();
        }
        if self.assignable(a, b) {
            return b.clone();
        }
        if self.assignable(b, a) {
            return a.clone();
        }
        let a_text = self.display_type(a);
        let b_text = self.display_type(b);
        self.report(
            Code::TypeMismatch,
            span,
            format!("conditional branches have incompatible types '{a_text}' and '{b_text}'"),
        );
        Type::Error
    }

    fn check_member(&mut self, target: ExprId, name: Symbol, span: Span) -> Type {
        let target_ty = self.check_expr(target);
        let name_text = self.interner.resolve(name).to_owned();
        match target_ty {
            Type::Error => Type::Error,
            Type::Template(_) => Type::Error,
            Type::Struct(class_id) => match self.table.lookup_field(class_id, name) {
                Some(field) => {
                    let owner = self
                        .table
                        .lookup_field_owner(class_id, name)
                        .unwrap_or(class_id);
                    if !self
                        .table
                        .access_allowed(field.access, owner, self.current_class)
                    {
                        self.report(
                            Code::AccessViolation,
                            span,
                            format!("'{name_text}' is not accessible from here"),
                        );
                    }
                    self.bindings
                        .uses
                        .insert(span, Binding::Field { owner, name });
                    field.type_
                }
                None => {
                    let ty_name = self.table.type_name(class_id, self.interner);
                    self.report(
                        Code::MemberNotFound,
                        span,
                        format!("'{ty_name}' has no field named '{name_text}'"),
                    );
                    Type::Error
                }
            },
            Type::BuiltinStruct(builtin) => match builtin.field_type(&name_text) {
                Some(ty) => ty,
                None => {
                    self.report(
                        Code::MemberNotFound,
                        span,
                        format!("'{}' has no field named '{name_text}'", builtin.name()),
                    );
                    Type::Error
                }
            },
            other => {
                self.report(
                    Code::MemberNotFound,
                    span,
                    format!(
                        "type '{}' has no member named '{name_text}'",
                        self.display_type(&other)
                    ),
                );
                Type::Error
            }
        }
    }

    fn check_new(&mut self, type_id: TypeId, args: &[ExprId], dims: &[ExprId], span: Span) -> Type {
        let ty = self.resolve_type(type_id, &self.namespace.clone(), self.current_class);
        if !dims.is_empty() {
            for dim in dims {
                let dim_ty = self.check_expr(*dim);
                if !dim_ty.is_integer() && !dim_ty.is_error() && !dim_ty.is_template() {
                    self.report(
                        Code::InvalidArraySize,
                        self.tree.expr(*dim).map_or(span, |expr| expr.span),
                        "array size must be an integer",
                    );
                }
            }
            return ty.array(dims.len());
        }
        match &ty {
            Type::Struct(class_id) => {
                let constructors = self.table.lookup_constructors(*class_id);
                if args.is_empty() && constructors.is_empty() {
                    return Type::Struct(*class_id);
                }
                if args.is_empty() {
                    if let Some((chosen, _)) =
                        self.resolve_overload_single(constructors.clone(), &[], span, None)
                    {
                        self.resolutions.insert(span, chosen);
                        return Type::Struct(*class_id);
                    }
                    // Constructors exist but none takes no arguments.
                    return Type::Error;
                }
                if constructors.is_empty() {
                    let _ = self.check_args(args);
                    self.report(
                        Code::WrongArgumentCount,
                        span,
                        "this class has no constructor taking arguments",
                    );
                    return Type::Error;
                }
                if let Some((chosen, _)) =
                    self.resolve_overload_single(constructors, args, span, None)
                {
                    self.resolutions.insert(span, chosen);
                    Type::Struct(*class_id)
                } else {
                    Type::Error
                }
            }
            Type::Error | Type::Template(_) => Type::Error,
            other => {
                let name = self.display_type(other);
                self.report(
                    Code::InvalidNewDelete,
                    span,
                    format!("'new' needs a class type, found '{name}'"),
                );
                let _ = self.check_args(args);
                Type::Error
            }
        }
    }

    fn check_args(&mut self, args: &[ExprId]) -> Vec<Type> {
        args.iter().map(|arg| self.check_expr(*arg)).collect()
    }

    fn check_call(&mut self, callee: ExprId, args: &[ExprId], span: Span) -> Type {
        let Some(callee_expr) = self.tree.expr(callee).cloned() else {
            return Type::Error;
        };
        match &callee_expr.kind {
            ExprKind::Template {
                path,
                args: type_args,
            } => self.check_template_call(path, type_args, args, span),
            ExprKind::Member { target, name } => {
                let target_ty = self.check_expr(*target);
                let name_text = self.interner.resolve(*name).to_owned();
                match target_ty {
                    Type::Error => {
                        let _ = self.check_args(args);
                        Type::Error
                    }
                    Type::Template(_) => {
                        let _ = self.check_args(args);
                        Type::Error
                    }
                    Type::Struct(class_id) => {
                        // A field holding a function pointer may be called.
                        if let Some(field) = self.table.lookup_field(class_id, *name) {
                            let ty = field.type_.clone();
                            let _ = self.check_expr(callee);
                            if let Type::FunctionPointer { .. } = ty {
                                return self.check_function_pointer_call(&ty, args, span);
                            }
                            self.report(
                                Code::CallNotAFunction,
                                span,
                                format!("'{}' is not a function", name_text),
                            );
                            return Type::Error;
                        }
                        let candidates = self.table.lookup_methods(class_id, *name);
                        if candidates.is_empty() {
                            let ty_name = self.table.type_name(class_id, self.interner);
                            self.report(
                                Code::MemberNotFound,
                                span,
                                format!("'{ty_name}' has no method named '{name_text}'"),
                            );
                            let _ = self.check_args(args);
                            return Type::Error;
                        }
                        let receiver_const = self.is_const_lvalue(*target);
                        match self.resolve_overload_single(candidates, args, span, Some(class_id)) {
                            Some((chosen, ret)) => {
                                self.check_method_access(chosen, span);
                                if receiver_const
                                    && self.table.functions.get(chosen as usize).is_some_and(
                                        |function| !function.is_const_method && !function.is_static,
                                    )
                                {
                                    self.report(
                                        Code::AssignmentToConst,
                                        span,
                                        format!("method '{name_text}' is not const and cannot be called on a const object"),
                                    );
                                }
                                self.bindings.uses.insert(span, Binding::Function(chosen));
                                ret
                            }
                            None => Type::Error,
                        }
                    }
                    Type::String => {
                        let result = self.check_string_method(&name_text, args, span);
                        self.bindings
                            .uses
                            .insert(span, Binding::BuiltinFunction(*name));
                        result
                    }
                    Type::Array(_) => {
                        if name_text == "Size" && args.is_empty() {
                            Type::Int
                        } else {
                            let _ = self.check_args(args);
                            self.report(
                                Code::MemberNotFound,
                                span,
                                format!("arrays have no method '{name_text}'"),
                            );
                            Type::Error
                        }
                    }
                    other => {
                        let _ = self.check_args(args);
                        self.report(
                            Code::MemberNotFound,
                            span,
                            format!(
                                "type '{}' has no method named '{name_text}'",
                                self.display_type(&other)
                            ),
                        );
                        Type::Error
                    }
                }
            }
            ExprKind::Ident(_) | ExprKind::Qualified(_) => {
                let binding = self
                    .bindings
                    .uses
                    .get(&callee_expr.span)
                    .cloned()
                    .unwrap_or(Binding::Error);
                match binding {
                    Binding::Error => {
                        let _ = self.check_args(args);
                        Type::Error
                    }
                    Binding::Overload { candidates, .. } => {
                        match self.resolve_overload_single(candidates, args, span, None) {
                            Some((chosen, ret)) => {
                                self.bindings
                                    .uses
                                    .insert(callee_expr.span, Binding::Function(chosen));
                                self.expr_types
                                    .insert(callee, self.function_pointer_type(chosen));
                                ret
                            }
                            None => Type::Error,
                        }
                    }
                    Binding::Function(chosen) => {
                        match self.resolve_overload_single(vec![chosen], args, span, None) {
                            Some((_chosen, ret)) => ret,
                            None => Type::Error,
                        }
                    }
                    Binding::BuiltinFunction(symbol) => self.check_builtin_call(symbol, args, span),
                    Binding::Local(_) | Binding::Global(_) | Binding::Field { .. } => {
                        let ty = self.check_identifier(&callee_expr);
                        self.expr_types.insert(callee, ty.clone());
                        if let Type::FunctionPointer { .. } = ty {
                            self.check_function_pointer_call(&ty, args, span)
                        } else {
                            let _ = self.check_args(args);
                            let text = self.display_type(&ty);
                            self.report(
                                Code::CallNotAFunction,
                                span,
                                format!("value of type '{text}' is not callable"),
                            );
                            Type::Error
                        }
                    }
                    Binding::EnumMember { .. }
                    | Binding::BuiltinConstant(_)
                    | Binding::BuiltinVariable(_)
                    | Binding::TypeName(_) => {
                        let _ = self.check_args(args);
                        self.report(Code::CallNotAFunction, span, "this value is not a function");
                        Type::Error
                    }
                }
            }
            _ => {
                let callee_ty = self.check_expr(callee);
                match callee_ty {
                    Type::FunctionPointer { .. } => {
                        self.check_function_pointer_call(&callee_ty, args, span)
                    }
                    Type::Error | Type::Template(_) => {
                        let _ = self.check_args(args);
                        Type::Error
                    }
                    other => {
                        let _ = self.check_args(args);
                        self.report(
                            Code::CallNotAFunction,
                            span,
                            format!(
                                "value of type '{}' is not callable",
                                self.display_type(&other)
                            ),
                        );
                        Type::Error
                    }
                }
            }
        }
    }

    fn check_method_access(&mut self, chosen: FunctionId, span: Span) {
        if let Some(func) = self.table.functions.get(chosen as usize).cloned()
            && let (Some(owner), Some(access)) = (func.owner, func.access)
            && !self.table.access_allowed(access, owner, self.current_class)
        {
            self.report(
                Code::AccessViolation,
                span,
                format!(
                    "method '{}' is not accessible from here",
                    self.interner.resolve(func.name)
                ),
            );
        }
    }

    fn check_function_pointer_call(&mut self, ty: &Type, args: &[ExprId], span: Span) -> Type {
        let Type::FunctionPointer {
            ret,
            params,
            variadic,
        } = ty
        else {
            return Type::Error;
        };
        if args.len() != params.len() && !*variadic {
            self.report(
                Code::WrongArgumentCount,
                span,
                format!(
                    "function pointer expects {} argument(s), {} given",
                    params.len(),
                    args.len()
                ),
            );
        }
        for (index, arg) in args.iter().enumerate() {
            if let Some(param_ty) = params.get(index) {
                let actual = self.check_expr_expected(*arg, param_ty);
                let span_arg = self.tree.expr(*arg).map_or(span, |expr| expr.span);
                let _ = self.check_conversion(span_arg, &actual, param_ty, "argument");
            } else {
                let _ = self.check_expr(*arg);
            }
        }
        (**ret).clone()
    }

    fn resolve_overload_single(
        &mut self,
        candidates: Vec<FunctionId>,
        args: &[ExprId],
        span: Span,
        _receiver: Option<TypeDefId>,
    ) -> Option<(FunctionId, Type)> {
        if candidates.is_empty() {
            return None;
        }
        let mut actual: Vec<Option<Type>> = Vec::with_capacity(args.len());
        for arg in args {
            let deferred = self.tree.expr(*arg).is_some_and(|expr| {
                matches!(expr.kind, ExprKind::InitList(_))
                    || (matches!(expr.kind, ExprKind::Ident(_) | ExprKind::Qualified(_))
                        && matches!(
                            self.bindings.uses.get(&expr.span),
                            Some(Binding::Overload { .. })
                        ))
            });
            if deferred {
                actual.push(None);
            } else {
                actual.push(Some(self.check_expr(*arg)));
            }
        }
        let mut best: Option<(FunctionId, Type, u32)> = None;
        let mut ambiguous = false;
        let mut any_arity = false;
        for &fid in &candidates {
            let Some(func) = self.table.functions.get(fid as usize).cloned() else {
                continue;
            };
            let required = func.required_params();
            if args.len() < required || args.len() > func.params.len() {
                continue;
            }
            any_arity = true;
            let (param_types, ret_type) = if func.template_params.is_empty() {
                (
                    func.params
                        .iter()
                        .map(|param| param.type_.clone())
                        .collect::<Vec<_>>(),
                    func.ret.clone(),
                )
            } else {
                let mut mapping: HashMap<Symbol, Type> = HashMap::new();
                let mut deduced = true;
                for (index, arg_actual) in actual.iter().enumerate() {
                    let Some(param) = func.params.get(index) else {
                        deduced = false;
                        break;
                    };
                    let Some(actual_ty) = arg_actual else {
                        deduced = false;
                        break;
                    };
                    if !deduce_template(
                        &param.type_,
                        actual_ty,
                        &func.template_params,
                        &mut mapping,
                    ) {
                        deduced = false;
                        break;
                    }
                }
                if !deduced || mapping.len() != func.template_params.len() {
                    continue;
                }
                (
                    func.params
                        .iter()
                        .map(|param| substitute_type(&param.type_, &mapping))
                        .collect::<Vec<_>>(),
                    substitute_type(&func.ret, &mapping),
                )
            };
            let mut cost: u32 = 0;
            let mut ok = true;
            for (index, arg_actual) in actual.iter().enumerate() {
                let Some(param_ty) = param_types.get(index) else {
                    ok = false;
                    break;
                };
                let Some(actual_ty) = arg_actual else {
                    continue;
                };
                if actual_ty.is_error() || param_ty == actual_ty {
                    continue;
                }
                if param_ty.assignable_from(actual_ty, self.table) {
                    cost = cost.saturating_add(1);
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
            match best {
                Some((_best_id, _, best_cost)) if cost > best_cost => {}
                Some((best_id, _, best_cost)) if cost == best_cost => {
                    let same_signature =
                        self.table
                            .functions
                            .get(best_id as usize)
                            .is_some_and(|best_func| {
                                best_func.params.len() == func.params.len()
                                    && best_func
                                        .params
                                        .iter()
                                        .zip(func.params.iter())
                                        .all(|(a, b)| a.type_ == b.type_)
                            });
                    if !same_signature {
                        let _ = best_id;
                        ambiguous = true;
                    }
                }
                _ => {
                    ambiguous = false;
                    best = Some((fid, ret_type, cost));
                }
            }
        }
        if ambiguous {
            let name = candidates
                .first()
                .and_then(|id| self.table.functions.get(*id as usize))
                .map(|func| self.interner.resolve(func.name).to_owned())
                .unwrap_or_else(|| "function".to_owned());
            self.report(
                Code::AmbiguousCall,
                span,
                format!("ambiguous call to overloaded function '{name}'"),
            );
            return None;
        }
        let Some((chosen, ret, _)) = best else {
            let name = candidates
                .first()
                .and_then(|id| self.table.functions.get(*id as usize))
                .map(|func| self.interner.resolve(func.name).to_owned())
                .unwrap_or_else(|| "function".to_owned());
            if any_arity {
                let given: Vec<String> = actual
                    .iter()
                    .map(|ty| {
                        ty.as_ref()
                            .map_or_else(|| "_".to_owned(), |ty| self.display_type(ty))
                    })
                    .collect();
                self.report(
                    Code::NoMatchingOverload,
                    span,
                    format!(
                        "no overload of '{name}' matches argument types ({})",
                        given.join(", ")
                    ),
                );
            } else {
                self.report(
                    Code::WrongArgumentCount,
                    span,
                    format!("no overload of '{name}' accepts {} argument(s)", args.len()),
                );
            }
            return None;
        };
        let func = self.table.functions.get(chosen as usize)?.clone();
        for (index, arg) in args.iter().enumerate() {
            let Some(param) = func.params.get(index) else {
                continue;
            };
            if actual.get(index).is_some_and(|value| value.is_none()) {
                let expected = param.type_.clone();
                let arg_ty = self.check_expr_expected(*arg, &expected);
                let concrete_expected = if func.template_params.is_empty() {
                    expected
                } else {
                    substitute_type(&expected, &HashMap::new())
                };
                let span_arg = self.tree.expr(*arg).map_or(span, |expr| expr.span);
                let _ = self.check_conversion(span_arg, &arg_ty, &concrete_expected, "argument");
            }
        }
        // Implicit conversions on ordinary arguments (deferred ones were checked above).
        for (index, arg) in args.iter().enumerate() {
            if let Some(Some(arg_ty)) = actual.get(index).cloned()
                && let Some(param) = func.params.get(index)
            {
                let span_arg = self.tree.expr(*arg).map_or(span, |expr| expr.span);
                let _ = self.check_conversion(span_arg, &arg_ty, &param.type_, "argument");
            }
        }
        Some((chosen, ret))
    }

    fn check_template_call(
        &mut self,
        path: &[Symbol],
        type_args: &[TypeId],
        args: &[ExprId],
        span: Span,
    ) -> Type {
        let concrete_args: Vec<Type> = type_args
            .iter()
            .map(|id| self.resolve_type(*id, &self.namespace.clone(), self.current_class))
            .collect();
        let mut candidates: Vec<FunctionId> = Vec::new();
        let mut function_name = path.last().copied();
        if let Some(last) = path.last().copied() {
            function_name = Some(last);
        }
        if path.len() == 1 {
            candidates.extend(self.table.lookup_free_functions(&self.namespace, path));
            if let Some(class) = self.current_class {
                candidates.extend(
                    self.table
                        .lookup_methods(class, *path.last().unwrap_or(&Symbol::EMPTY)),
                );
            }
        } else {
            let prefix = path.get(..path.len() - 1).unwrap_or(&[]);
            if let Some(type_def) = self.table.lookup_type_path(
                self.interner,
                &self.namespace.clone(),
                self.current_class,
                prefix,
            ) && let Some(last) = path.last().copied()
            {
                candidates.extend(self.table.lookup_methods(type_def, last));
            }
            candidates.extend(self.table.lookup_free_functions(&self.namespace, path));
        }
        let mut best: Option<(FunctionId, Type, u32)> = None;
        for fid in candidates {
            let Some(func) = self.table.functions.get(fid as usize).cloned() else {
                continue;
            };
            if func.template_params.len() != concrete_args.len() {
                continue;
            }
            let mut mapping: HashMap<Symbol, Type> = HashMap::new();
            for (param, concrete) in func.template_params.iter().zip(concrete_args.iter()) {
                mapping.insert(*param, concrete.clone());
            }
            if args.len() > func.params.len() || args.len() < func.required_params() {
                continue;
            }
            let param_types: Vec<Type> = func
                .params
                .iter()
                .map(|param| substitute_type(&param.type_, &mapping))
                .collect();
            let ret = substitute_type(&func.ret, &mapping);
            let mut actual = Vec::new();
            let mut ok = true;
            for (index, arg) in args.iter().enumerate() {
                let arg_ty = self.check_expr(*arg);
                let param_ty = param_types.get(index).cloned().unwrap_or(Type::Error);
                if !param_ty.assignable_from(&arg_ty, self.table) {
                    ok = false;
                    break;
                }
                actual.push(arg_ty);
            }
            if !ok {
                continue;
            }
            let cost: u32 = args.len() as u32;
            if best
                .as_ref()
                .is_none_or(|(_, _, best_cost)| cost < *best_cost)
            {
                best = Some((fid, ret, cost));
            }
        }
        match best {
            Some((fid, ret, _)) => {
                self.bindings.uses.insert(span, Binding::Function(fid));
                ret
            }
            None => {
                let _ = self.check_args(args);
                let name = function_name
                    .map(|symbol| self.interner.resolve(symbol).to_owned())
                    .unwrap_or_else(|| "function".to_owned());
                self.report(
                    Code::NoMatchingOverload,
                    span,
                    format!("no template overload of '{name}' matches the arguments"),
                );
                Type::Error
            }
        }
    }

    fn check_builtin_call(&mut self, symbol: Symbol, args: &[ExprId], span: Span) -> Type {
        let name = self.interner.resolve(symbol).to_owned();
        let Some(spec) = self.table.builtin_functions.get(name.as_str()).cloned() else {
            let _ = self.check_args(args);
            self.report(
                Code::UnknownFunction,
                span,
                format!("unknown built-in function '{name}'"),
            );
            return Type::Error;
        };
        if args.len() < spec.min_args || (!spec.variadic && args.len() > spec.params.len()) {
            self.report(
                Code::WrongArgumentCount,
                span,
                format!(
                    "'{name}' expects {} argument(s), {} given",
                    spec.min_args,
                    args.len()
                ),
            );
        }
        for (index, arg) in args.iter().enumerate() {
            let arg_ty = self.check_expr(*arg);
            if let Some(kind) = spec.params.get(index)
                && !kind.accepts(&arg_ty)
            {
                let span_arg = self.tree.expr(*arg).map_or(span, |expr| expr.span);
                self.report(
                    Code::TypeMismatch,
                    span_arg,
                    format!(
                        "argument {} of '{name}' has type {}",
                        index + 1,
                        self.display_type(&arg_ty)
                    ),
                );
            }
        }
        spec.ret.ty()
    }

    fn check_string_method(&mut self, name: &str, args: &[ExprId], span: Span) -> Type {
        let (min_args, max_args, result) = match name {
            "Length" => (0usize, 0usize, Type::Uint),
            "Substr" => (1, 2, Type::String),
            "Find" => (1, 2, Type::Int),
            "Replace" => (2, 2, Type::Int),
            "Split" => (2, 2, Type::Int),
            "TrimLeft" | "TrimRight" => (0, 0, Type::Uint),
            "Init" => (2, 2, Type::Bool),
            "Fill" => (1, 1, Type::Bool),
            "Reserve" => (1, 1, Type::Bool),
            "Compare" => (1, 2, Type::Int),
            _ => {
                let _ = self.check_args(args);
                self.report(
                    Code::MemberNotFound,
                    span,
                    format!("string has no method named '{name}'"),
                );
                return Type::Error;
            }
        };
        if args.len() < min_args || args.len() > max_args {
            self.report(
                Code::WrongArgumentCount,
                span,
                format!(
                    "string.{name} expects {} to {} argument(s)",
                    min_args, max_args
                ),
            );
        }
        let _ = self.check_args(args);
        result
    }
}

fn default_span(tree: &SyntaxTree, id: ExprId) -> Span {
    tree.expr(id).map_or(Span::dummy(), |expr| expr.span)
}

fn deduce_template(
    param: &Type,
    actual: &Type,
    template_params: &[Symbol],
    mapping: &mut HashMap<Symbol, Type>,
) -> bool {
    if actual.is_error() {
        return true;
    }
    match param {
        Type::Template(symbol) if template_params.contains(symbol) => {
            if let Some(existing) = mapping.get(symbol) {
                existing == actual
            } else {
                mapping.insert(*symbol, actual.clone());
                true
            }
        }
        Type::Array(inner) => match actual {
            Type::Array(actual_inner) => {
                deduce_template(inner, actual_inner, template_params, mapping)
            }
            Type::Error | Type::Template(_) => true,
            _ => false,
        },
        _ => true,
    }
}

fn substitute_type(ty: &Type, mapping: &HashMap<Symbol, Type>) -> Type {
    match ty {
        Type::Template(symbol) => mapping.get(symbol).cloned().unwrap_or_else(|| ty.clone()),
        Type::Array(element) => Type::Array(Box::new(substitute_type(element, mapping))),
        Type::FunctionPointer {
            ret,
            params,
            variadic,
        } => Type::FunctionPointer {
            ret: Box::new(substitute_type(ret, mapping)),
            params: params
                .iter()
                .map(|param| substitute_type(param, mapping))
                .collect(),
            variadic: *variadic,
        },
        other => other.clone(),
    }
}
