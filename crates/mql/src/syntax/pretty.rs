//! Pretty printer for the AST. Parsing its output again yields the same tree (spans aside), which
//! the round-trip tests assert.

use std::fmt::Write as _;

use crate::intern::{Interner, Symbol};
use crate::syntax::ast::*;
use crate::syntax::token::TokenKind;

pub fn print(tree: &SyntaxTree, interner: &Interner) -> String {
    let mut printer = Printer {
        tree,
        interner,
        out: String::new(),
        indent: 0,
    };
    printer.file();
    printer.out
}

struct Printer<'a> {
    tree: &'a SyntaxTree,
    interner: &'a Interner,
    out: String,
    indent: usize,
}

impl Printer<'_> {
    fn file(&mut self) {
        for property in &self.tree.properties {
            self.properties(property);
        }
        if !self.tree.properties.is_empty() && !self.tree.items.is_empty() {
            self.out.push('\n');
        }
        for item in &self.tree.items {
            self.item(item);
        }
    }

    fn properties(&mut self, property: &Property) {
        let name = self.interner.resolve(property.name);
        self.out.push_str("#property ");
        self.out.push_str(name);
        if !property.args.is_empty() {
            self.out.push(' ');
            let args: Vec<&str> = property
                .args
                .iter()
                .map(|token| self.interner.resolve(token.text))
                .collect();
            self.out.push_str(&args.join(" "));
        }
        self.out.push('\n');
    }

    fn newline(&mut self) {
        self.out.push('\n');
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
    }

    fn push_symbol(&mut self, symbol: Symbol) {
        let text = self.interner.resolve(symbol).to_owned();
        self.out.push_str(&text);
    }

    fn string_literal(&mut self, symbol: Symbol) {
        self.out.push('"');
        let text = self.interner.resolve(symbol).to_owned();
        for ch in text.chars() {
            match ch {
                '\\' => self.out.push_str("\\\\"),
                '"' => self.out.push_str("\\\""),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                c if c.is_control() => {
                    write!(self.out, "\\x{:04X}", u32::from(c)).unwrap_or(());
                }
                c => self.out.push(c),
            }
        }
        self.out.push('"');
    }

    fn quote(name: &str) -> String {
        let mut quoted = String::from("\"");
        for ch in name.chars() {
            match ch {
                '\\' => quoted.push_str("\\\\"),
                '"' => quoted.push_str("\\\""),
                c if c.is_control() => {
                    write!(quoted, "\\x{:04X}", u32::from(c)).unwrap_or(());
                }
                c => quoted.push(c),
            }
        }
        quoted.push('"');
        quoted
    }

    fn char_literal(&mut self, value: u16) {
        self.out.push('\'');
        let ch = char::from_u32(u32::from(value)).unwrap_or('\u{FFFD}');
        match ch {
            '\\' => self.out.push_str("\\\\"),
            '\'' => self.out.push_str("\\'"),
            '\n' => self.out.push_str("\\n"),
            '\r' => self.out.push_str("\\r"),
            '\t' => self.out.push_str("\\t"),
            c if u32::from(c) < 0x20 || u32::from(c) > 0x7E => {
                write!(self.out, "\\x{:04X}", u32::from(c)).unwrap_or(());
            }
            c => self.out.push(c),
        }
        self.out.push('\'');
    }

    fn date_literal(&mut self, seconds: i64) {
        let days = seconds.div_euclid(86_400);
        let day_seconds = seconds.rem_euclid(86_400);
        let hour = day_seconds / 3600;
        let minute = (day_seconds % 3600) / 60;
        let second = day_seconds % 60;
        let (year, month, day) = civil_from_days(days);
        write!(
            self.out,
            "D'{year:04}.{month:02}.{day:02} {hour:02}:{minute:02}:{second:02}'"
        )
        .unwrap_or(());
    }

    fn color_literal(&mut self, value: u32) {
        let red = value & 0xFF;
        let green = (value >> 8) & 0xFF;
        let blue = (value >> 16) & 0xFF;
        write!(self.out, "C'{red},{green},{blue}'").unwrap_or(());
    }

    fn modifiers_prefix(&mut self, modifiers: &Modifiers, include_input: bool) {
        if modifiers.is_static {
            self.out.push_str("static ");
        }
        if modifiers.is_extern {
            self.out.push_str("extern ");
        }
        if modifiers.is_virtual {
            self.out.push_str("virtual ");
        }
        if modifiers.is_const {
            self.out.push_str("const ");
        }
        if include_input {
            if modifiers.is_input {
                self.out.push_str("input ");
            } else if modifiers.is_sinput {
                self.out.push_str("sinput ");
            }
        }
    }

    fn function_modifiers_prefix(&mut self, modifiers: &Modifiers) {
        if modifiers.is_static {
            self.out.push_str("static ");
        }
        if modifiers.is_extern {
            self.out.push_str("extern ");
        }
        if modifiers.is_virtual {
            self.out.push_str("virtual ");
        }
    }

    fn type_expr(&mut self, id: TypeId) {
        let Some(type_expr) = self.tree.type_expr(id) else {
            self.out.push_str("int");
            return;
        };
        match &type_expr.kind {
            TypeKind::Primitive(primitive) => self.out.push_str(primitive.as_str()),
            TypeKind::Named(path) => self.path(path),
            TypeKind::Template { path, args } => {
                self.path(path);
                self.out.push('<');
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.type_expr(*arg);
                }
                self.out.push('>');
            }
            TypeKind::FunctionPointer { ret, params, .. } => {
                self.type_expr(*ret);
                self.out.push_str(" (*)(");
                self.fnptr_params(params);
                self.out.push(')');
            }
            TypeKind::Error => self.out.push_str("int"),
        }
    }

    fn fnptr_params(&mut self, params: &[FnPtrParam]) {
        for (index, param) in params.iter().enumerate() {
            if index > 0 {
                self.out.push_str(", ");
            }
            if param.is_const {
                self.out.push_str("const ");
            }
            self.type_expr(param.type_id);
            if param.is_reference {
                self.out.push_str(" &");
            }
            if param.is_pointer {
                self.out.push_str(" *");
            }
            if let Some(name) = param.name {
                self.out.push(' ');
                self.push_symbol(name);
            }
        }
    }

    fn path(&mut self, path: &[Symbol]) {
        for (index, segment) in path.iter().enumerate() {
            if index > 0 {
                self.out.push_str("::");
            }
            self.push_symbol(*segment);
        }
    }

    fn item(&mut self, item: &Item) {
        match &item.kind {
            ItemKind::Function(function) => self.function(function),
            ItemKind::Class(class) => self.class(class),
            ItemKind::Enum(enum_decl) => self.enum_decl(enum_decl),
            ItemKind::Variables(var) => {
                self.var_decl(var, true);
                self.out.push('\n');
            }
            ItemKind::Typedef(typedef) => self.typedef(typedef),
            ItemKind::Namespace(namespace) => {
                self.out.push_str("namespace ");
                self.path(&namespace.path);
                self.out.push_str(" {\n");
                self.indent = self.indent.saturating_add(1);
                for item in &namespace.items {
                    self.newline();
                    self.item(item);
                }
                self.indent = self.indent.saturating_sub(1);
                self.out.push('\n');
                self.newline();
                self.out.push_str("}\n");
            }
            ItemKind::InputGroup { title } => {
                self.out.push_str("input group ");
                let quoted = Self::quote(self.interner.resolve(*title));
                self.out.push_str(&quoted);
                self.out.push('\n');
            }
            ItemKind::Error => {
                self.out.push_str("/* error */\n");
            }
        }
    }

    fn typedef(&mut self, typedef: &TypedefDecl) {
        self.out.push_str("typedef ");
        let target = self.tree.type_expr(typedef.target);
        let is_fnptr = matches!(
            target.map(|expr| &expr.kind),
            Some(TypeKind::FunctionPointer { .. })
        );
        if let Some(TypeExpr {
            kind: TypeKind::FunctionPointer { ret, params, .. },
            ..
        }) = target
        {
            self.type_expr(*ret);
            self.out.push_str(" (*");
            self.push_symbol(typedef.name);
            self.out.push_str(")(");
            self.fnptr_params(params);
            self.out.push(')');
            self.out.push_str(";\n");
        } else if is_fnptr {
            // Fallback (unreachable in practice).
            self.type_expr(typedef.target);
            self.out.push_str(";\n");
        } else {
            self.type_expr(typedef.target);
            self.out.push(' ');
            self.push_symbol(typedef.name);
            self.out.push_str(";\n");
        }
    }

    fn enum_decl(&mut self, enum_decl: &EnumDecl) {
        self.out.push_str("enum ");
        if let Some(name) = enum_decl.name {
            self.push_symbol(name);
            self.out.push(' ');
        }
        self.out.push('{');
        for (index, member) in enum_decl.members.iter().enumerate() {
            if index > 0 {
                self.out.push_str(", ");
            } else {
                self.out.push(' ');
            }
            self.push_symbol(member.name);
            if let Some(value) = member.value {
                self.out.push_str(" = ");
                self.expr(value, 0);
            }
        }
        if !enum_decl.members.is_empty() {
            self.out.push(' ');
        }
        self.out.push_str("};\n");
    }

    fn class(&mut self, class: &ClassDecl) {
        if !class.template_params.is_empty() {
            self.out.push_str("template <");
            for (index, param) in class.template_params.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(", ");
                }
                self.out.push_str("typename ");
                self.push_symbol(*param);
            }
            self.out.push_str("> ");
        }
        self.out
            .push_str(if class.is_struct { "struct " } else { "class " });
        self.push_symbol(class.name);
        if let Some(base) = &class.base {
            self.out.push_str(" : ");
            if let Some(access) = base.access {
                self.out.push_str(access.as_str());
                self.out.push(' ');
            }
            self.path(&base.path);
        }
        self.out.push_str(" {\n");
        self.indent = self.indent.saturating_add(1);
        let mut last_access: Option<Access> = None;
        for member in &class.members {
            if let Some(access) = member.access
                && last_access != Some(access)
            {
                self.newline();
                self.out.push_str(access.as_str());
                self.out.push_str(":\n");
                last_access = Some(access);
            }
            self.newline();
            self.item(member);
        }
        self.indent = self.indent.saturating_sub(1);
        self.out.push('\n');
        self.newline();
        self.out.push_str("};\n");
    }

    fn var_decl(&mut self, var: &VarDecl, semicolon: bool) {
        self.modifiers_prefix(&var.modifiers, var.input_options.is_empty());
        self.var_decl_type(&var.type_id, &var.decls, &var.input_options, semicolon);
    }

    fn var_decl_type(
        &mut self,
        type_id: &TypeId,
        decls: &[Declarator],
        input_options: &[InputOption],
        semicolon: bool,
    ) {
        if !input_options.is_empty() {
            self.out.push_str("input(");
            for (index, option) in input_options.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(", ");
                }
                self.push_symbol(option.key);
                self.out.push('=');
                match &option.value {
                    InputOptionValue::String(symbol) => self.string_literal(*symbol),
                    InputOptionValue::Int(value) => {
                        write!(self.out, "{value}").unwrap_or(());
                    }
                    InputOptionValue::Float(value) => {
                        let text = format_float(*value);
                        self.out.push_str(&text);
                    }
                    InputOptionValue::Ident(symbol) => self.push_symbol(*symbol),
                }
            }
            self.out.push(')');
            self.out.push(' ');
        }
        let target = self.tree.type_expr(*type_id);
        if let Some(TypeExpr {
            kind: TypeKind::FunctionPointer { ret, params, .. },
            ..
        }) = target
        {
            for (index, decl) in decls.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(", ");
                }
                self.type_expr(*ret);
                self.out.push_str(" (*");
                self.push_symbol(decl.name);
                self.out.push_str(")(");
                self.fnptr_params(params);
                self.out.push(')');
                self.declarator_tail(decl);
            }
        } else {
            self.type_expr(*type_id);
            self.out.push(' ');
            for (index, decl) in decls.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(", ");
                }
                self.declarator(decl);
            }
        }
        if semicolon {
            self.out.push(';');
        }
    }

    fn declarator(&mut self, decl: &Declarator) {
        if decl.is_reference {
            self.out.push('&');
        }
        if decl.is_pointer {
            self.out.push('*');
        }
        self.push_symbol(decl.name);
        self.declarator_tail(decl);
    }

    fn declarator_tail(&mut self, decl: &Declarator) {
        for dim in &decl.dims {
            self.out.push('[');
            if let Some(size) = dim.size {
                self.expr(size, 0);
            }
            self.out.push(']');
        }
        if let Some(init) = decl.init {
            self.out.push_str(" = ");
            self.expr(init, 0);
        }
    }

    fn function(&mut self, function: &FunctionDecl) {
        if !function.template_params.is_empty() {
            self.out.push_str("template <");
            for (index, param) in function.template_params.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(", ");
                }
                self.out.push_str("typename ");
                self.push_symbol(*param);
            }
            self.out.push_str("> ");
        }
        self.function_modifiers_prefix(&function.modifiers);
        if let Some(ret) = function.return_type {
            self.type_expr(ret);
            self.out.push(' ');
        }
        for segment in &function.path {
            self.push_symbol(*segment);
            self.out.push_str("::");
        }
        match function.name_kind {
            FunctionName::Ident(_) => self.push_symbol(function.name),
            FunctionName::Operator(_) => {
                self.out.push_str("operator");
                self.push_symbol(function.name);
            }
            FunctionName::Constructor => self.push_symbol(function.name),
            FunctionName::Destructor => {
                self.out.push('~');
                self.push_symbol(function.name);
            }
        }
        self.out.push('(');
        for (index, param) in function.params.iter().enumerate() {
            if index > 0 {
                self.out.push_str(", ");
            }
            if param.is_const {
                self.out.push_str("const ");
            }
            self.type_expr(param.type_id);
            if param.is_reference {
                self.out.push_str(" &");
            }
            if param.is_pointer {
                self.out.push_str(" *");
            }
            if let Some(name) = param.name {
                self.out.push(' ');
                self.push_symbol(name);
            }
            for dim in &param.dims {
                self.out.push('[');
                if let Some(size) = dim.size {
                    self.expr(size, 0);
                }
                self.out.push(']');
            }
            if let Some(default) = param.default {
                self.out.push_str(" = ");
                self.expr(default, 0);
            }
        }
        self.out.push(')');
        if function.modifiers.is_const {
            self.out.push_str(" const");
        }
        if function.modifiers.is_override {
            self.out.push_str(" override");
        }
        if function.modifiers.is_final {
            self.out.push_str(" final");
        }
        if !function.initializers.is_empty() {
            self.out.push_str(" : ");
            for (index, init) in function.initializers.iter().enumerate() {
                if index > 0 {
                    self.out.push_str(", ");
                }
                self.push_symbol(init.name);
                if let Some(value) = init.value {
                    self.out.push_str(" = ");
                    self.expr(value, 0);
                } else {
                    self.out.push('(');
                    for (arg_index, arg) in init.args.iter().enumerate() {
                        if arg_index > 0 {
                            self.out.push_str(", ");
                        }
                        self.expr(*arg, 0);
                    }
                    self.out.push(')');
                }
            }
        }
        match &function.body {
            None => self.out.push_str(";\n"),
            Some(stmts) => {
                self.out.push_str(" {\n");
                self.indent = self.indent.saturating_add(1);
                for stmt in stmts {
                    self.newline();
                    self.stmt(*stmt, 0);
                }
                self.indent = self.indent.saturating_sub(1);
                self.out.push('\n');
                self.newline();
                self.out.push_str("}\n");
            }
        }
    }

    fn stmt(&mut self, id: StmtId, depth: usize) {
        if depth > 256 {
            self.out.push_str("/* deep */");
            return;
        }
        let Some(stmt) = self.tree.stmt(id) else {
            self.out.push(';');
            return;
        };
        match &stmt.kind {
            StmtKind::Error => self.out.push(';'),
            StmtKind::Empty => self.out.push(';'),
            StmtKind::Expr(expr) => {
                self.expr(*expr, 0);
                self.out.push(';');
            }
            StmtKind::Decl(var) => {
                self.var_decl(var, true);
            }
            StmtKind::Block(stmts) => {
                if stmts.is_empty() {
                    self.out.push_str("{}");
                    return;
                }
                self.out.push_str("{\n");
                self.indent = self.indent.saturating_add(1);
                for child in stmts {
                    self.newline();
                    self.stmt(*child, depth.saturating_add(1));
                }
                self.indent = self.indent.saturating_sub(1);
                self.out.push('\n');
                self.newline();
                self.out.push('}');
            }
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.out.push_str("if (");
                self.expr(*condition, 0);
                self.out.push_str(") ");
                self.stmt(*then_branch, depth.saturating_add(1));
                if let Some(else_branch) = else_branch {
                    self.out.push_str(" else ");
                    self.stmt(*else_branch, depth.saturating_add(1));
                }
            }
            StmtKind::Switch { value, cases } => {
                self.out.push_str("switch (");
                self.expr(*value, 0);
                self.out.push_str(") {\n");
                self.indent = self.indent.saturating_add(1);
                for case in cases {
                    self.newline();
                    match case.label {
                        Some(label) => {
                            self.out.push_str("case ");
                            self.expr(label, 0);
                            self.out.push(':');
                        }
                        None => self.out.push_str("default:"),
                    }
                    self.out.push('\n');
                    self.indent = self.indent.saturating_add(1);
                    for child in &case.stmts {
                        self.newline();
                        self.stmt(*child, depth.saturating_add(1));
                    }
                    self.indent = self.indent.saturating_sub(1);
                }
                self.indent = self.indent.saturating_sub(1);
                self.newline();
                self.out.push('}');
            }
            StmtKind::For {
                init,
                condition,
                step,
                body,
            } => {
                self.out.push_str("for (");
                match init {
                    Some(ForInit::Decl(var)) => self.var_decl(var, false),
                    Some(ForInit::Expr(expr)) => self.expr(*expr, 0),
                    None => {}
                }
                self.out.push_str("; ");
                if let Some(condition) = condition {
                    self.expr(*condition, 0);
                }
                self.out.push_str("; ");
                if let Some(step) = step {
                    self.expr(*step, 0);
                }
                self.out.push_str(") ");
                self.stmt(*body, depth.saturating_add(1));
            }
            StmtKind::While { condition, body } => {
                self.out.push_str("while (");
                self.expr(*condition, 0);
                self.out.push_str(") ");
                self.stmt(*body, depth.saturating_add(1));
            }
            StmtKind::DoWhile { body, condition } => {
                self.out.push_str("do ");
                self.stmt(*body, depth.saturating_add(1));
                self.out.push_str(" while (");
                self.expr(*condition, 0);
                self.out.push_str(");");
            }
            StmtKind::Break => self.out.push_str("break;"),
            StmtKind::Continue => self.out.push_str("continue;"),
            StmtKind::Return(value) => {
                self.out.push_str("return");
                if let Some(value) = value {
                    self.out.push(' ');
                    self.expr(*value, 0);
                }
                self.out.push(';');
            }
            StmtKind::Delete(value) => {
                self.out.push_str("delete ");
                self.expr(*value, 0);
                self.out.push(';');
            }
        }
    }

    fn expr(&mut self, id: ExprId, parent_precedence: u8) {
        let Some(expr) = self.tree.expr(id) else {
            self.out.push('0');
            return;
        };
        let precedence = own_precedence(&expr.kind);
        let parens = precedence < parent_precedence;
        if parens {
            self.out.push('(');
        }
        self.expr_inner(expr);
        if parens {
            self.out.push(')');
        }
    }

    fn expr_inner(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Error => self.out.push('0'),
            ExprKind::Int(value) => {
                write!(self.out, "{value}").unwrap_or(());
            }
            ExprKind::Float(value) => {
                self.out.push_str(&format_float(*value));
                if value.is_finite()
                    && value.fract() == 0.0
                    && !format_float(*value).contains(['.', 'e', 'E'])
                {
                    self.out.push_str(".0");
                }
            }
            ExprKind::String(symbol) => self.string_literal(*symbol),
            ExprKind::Char(value) => self.char_literal(*value),
            ExprKind::Date(value) => self.date_literal(*value),
            ExprKind::Color(value) => self.color_literal(*value),
            ExprKind::Bool(value) => self.out.push_str(if *value { "true" } else { "false" }),
            ExprKind::Null => self.out.push_str("NULL"),
            ExprKind::Ident(symbol) => self.push_symbol(*symbol),
            ExprKind::Qualified(path) => self.path(path),
            ExprKind::Template { path, args } => {
                self.path(path);
                self.out.push('<');
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.type_expr(*arg);
                }
                self.out.push('>');
            }
            ExprKind::This => self.out.push_str("this"),
            ExprKind::Unary { op, operand } => {
                let shadowed = match self.tree.expr(*operand) {
                    Some(Expr {
                        kind: ExprKind::Unary { op: inner, .. },
                        ..
                    }) => !op.is_postfix() && !inner.is_postfix(),
                    _ => false,
                };
                if op.is_postfix() {
                    self.expr(*operand, 15);
                    self.out.push_str(op.as_str());
                } else {
                    self.out.push_str(op.as_str());
                    if shadowed {
                        self.out.push('(');
                        self.expr(*operand, 0);
                        self.out.push(')');
                    } else {
                        self.expr(*operand, 14);
                    }
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let precedence = op.precedence().saturating_add(2);
                self.expr(*lhs, precedence);
                self.out.push(' ');
                self.out.push_str(op.as_str());
                self.out.push(' ');
                self.expr(*rhs, precedence.saturating_add(1));
            }
            ExprKind::Assign { op, target, value } => {
                self.expr(*target, 14);
                self.out.push(' ');
                self.out.push_str(op.as_str());
                self.out.push(' ');
                self.expr(*value, 0);
            }
            ExprKind::Ternary {
                condition,
                then_value,
                else_value,
            } => {
                self.expr(*condition, 2);
                self.out.push_str(" ? ");
                self.expr(*then_value, 0);
                self.out.push_str(" : ");
                self.expr(*else_value, 1);
            }
            ExprKind::Call { callee, args } => {
                self.expr(*callee, 15);
                self.out.push('(');
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.expr(*arg, 0);
                }
                self.out.push(')');
            }
            ExprKind::Index { target, index } => {
                self.expr(*target, 15);
                self.out.push('[');
                self.expr(*index, 0);
                self.out.push(']');
            }
            ExprKind::Member { target, name } => {
                self.expr(*target, 15);
                self.out.push('.');
                self.push_symbol(*name);
            }
            ExprKind::New {
                type_id,
                args,
                dims,
            } => {
                self.out.push_str("new ");
                self.type_expr(*type_id);
                if !args.is_empty() {
                    self.out.push('(');
                    for (index, arg) in args.iter().enumerate() {
                        if index > 0 {
                            self.out.push_str(", ");
                        }
                        self.expr(*arg, 0);
                    }
                    self.out.push(')');
                }
                for dim in dims {
                    self.out.push('[');
                    self.expr(*dim, 0);
                    self.out.push(']');
                }
            }
            ExprKind::Cast { type_id, value } => {
                self.out.push('(');
                self.type_expr(*type_id);
                self.out.push(')');
                self.expr(*value, 14);
            }
            ExprKind::SizeofType(type_id) => {
                self.out.push_str("sizeof(");
                self.type_expr(*type_id);
                self.out.push(')');
            }
            ExprKind::SizeofExpr(value) => {
                self.out.push_str("sizeof(");
                self.expr(*value, 0);
                self.out.push(')');
            }
            ExprKind::InitList(items) => {
                self.out.push('{');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.expr(*item, 0);
                }
                self.out.push('}');
            }
        }
    }
}

fn own_precedence(kind: &ExprKind) -> u8 {
    match kind {
        ExprKind::Assign { .. } => 0,
        ExprKind::Ternary { .. } => 1,
        ExprKind::Binary { op, .. } => op.precedence().saturating_add(2),
        ExprKind::Unary { op, .. } => {
            if op.is_postfix() {
                15
            } else {
                14
            }
        }
        ExprKind::Call { .. } | ExprKind::Index { .. } | ExprKind::Member { .. } => 15,
        _ => 16,
    }
}

fn format_float(value: f64) -> String {
    if value.is_nan() {
        "0.0".to_owned()
    } else if value.is_infinite() {
        if value.is_sign_negative() {
            "-1e999".to_owned()
        } else {
            "1e999".to_owned()
        }
    } else {
        let text = format!("{value:?}");
        if text.contains(['.', 'e', 'E']) {
            text
        } else {
            format!("{text}.0")
        }
    }
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month, day)
}

/// Render a single token kind for tests and diagnostics (not used for code generation).
#[allow(dead_code)]
pub(crate) fn token_kind_text(kind: TokenKind) -> String {
    match kind {
        TokenKind::Eof => "end of file".to_owned(),
        TokenKind::Newline => "newline".to_owned(),
        TokenKind::Ident(symbol) => format!("ident#{symbol:?}"),
        TokenKind::Keyword(keyword) => keyword.as_str().to_owned(),
        TokenKind::Punct(punct) => punct.as_str().to_owned(),
        TokenKind::IntLit(value) => value.to_string(),
        TokenKind::FloatLit(value) => value.to_string(),
        TokenKind::StringLit(symbol) => format!("string#{symbol:?}"),
        TokenKind::CharLit(value) => format!("char {value}"),
        TokenKind::DateLit(value) => format!("date {value}"),
        TokenKind::ColorLit(value) => format!("color {value}"),
    }
}
