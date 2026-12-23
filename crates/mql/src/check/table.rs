//! Declarations collected into a symbol table: types, fields, functions, globals and built-ins.

use std::collections::{HashMap, HashSet};

use crate::diagnostic::{Code, Diagnostic};
use crate::intern::{Interner, Symbol};
use crate::span::Span;
use crate::syntax::ast::{self, *};

use super::builtins::{self, BuiltinFunction};
use super::const_eval::{self, ConstResolver, ConstValue};
use super::types::*;

pub type NamespacePath = Vec<Symbol>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FunctionKind {
    Free,
    Method,
    Constructor,
    Destructor,
    Operator,
}

#[derive(Clone, Debug)]
pub struct FieldDef {
    pub name: Symbol,
    pub type_: Type,
    pub modifiers: Modifiers,
    pub access: Access,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct ParamInfo {
    pub name: Option<Symbol>,
    pub type_: Type,
    pub is_const: bool,
    pub is_reference: bool,
    pub is_pointer: bool,
    pub has_default: bool,
    pub default_expr: Option<ExprId>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FuncDef {
    pub id: FunctionId,
    pub name: Symbol,
    pub kind: FunctionKind,
    pub owner: Option<TypeDefId>,
    pub namespace: NamespacePath,
    pub ret: Type,
    pub params: Vec<ParamInfo>,
    pub modifiers: Modifiers,
    pub is_const_method: bool,
    pub is_static: bool,
    pub is_virtual: bool,
    pub access: Option<Access>,
    pub template_params: Vec<Symbol>,
    pub initializers: Vec<crate::syntax::ast::MemberInit>,
    pub span: Span,
    pub body: Option<Vec<StmtId>>,
}

impl FuncDef {
    pub fn required_params(&self) -> usize {
        self.params
            .iter()
            .filter(|param| !param.has_default)
            .count()
    }
}

#[derive(Clone, Debug)]
pub struct StructInfo {
    pub is_class: bool,
    pub base: Option<TypeDefId>,
    pub fields: Vec<FieldDef>,
    pub field_index: HashMap<Symbol, usize>,
    pub methods: HashMap<Symbol, Vec<FunctionId>>,
    pub constructors: Vec<FunctionId>,
    pub destructor: Option<FunctionId>,
    pub operators: Vec<FunctionId>,
    pub nested_types: HashMap<Symbol, TypeDefId>,
    pub template_params: Vec<Symbol>,
    pub access: Access,
}

#[derive(Clone, Debug)]
pub struct EnumMemberDef {
    pub name: Symbol,
    pub value: i128,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct EnumInfo {
    pub members: Vec<EnumMemberDef>,
    pub values: HashMap<Symbol, ConstValue>,
}

#[derive(Clone, Debug)]
pub struct TypedefInfo {
    pub target: TypeId,
}

#[derive(Clone, Debug)]
pub enum TypeKind {
    Struct(StructInfo),
    Enum(EnumInfo),
    Typedef(TypedefInfo),
}

#[derive(Clone, Debug)]
pub struct TypeDef {
    pub id: TypeDefId,
    pub name: Symbol,
    pub namespace: NamespacePath,
    pub span: Span,
    pub kind: TypeKind,
    pub access: Access,
}

impl TypeDef {
    pub fn is_struct(&self) -> bool {
        matches!(self.kind, TypeKind::Struct(_))
    }

    pub fn is_class(&self) -> bool {
        matches!(&self.kind, TypeKind::Struct(info) if info.is_class)
    }

    pub fn is_enum(&self) -> bool {
        matches!(self.kind, TypeKind::Enum(_))
    }

    pub fn qualified_name(&self, interner: &Interner) -> String {
        let mut parts: Vec<String> = self
            .namespace
            .iter()
            .map(|symbol| interner.resolve(*symbol).to_owned())
            .collect();
        parts.push(interner.resolve(self.name).to_owned());
        parts.join("::")
    }
}

#[derive(Clone, Debug)]
pub struct GlobalDef {
    pub id: GlobalId,
    pub name: Symbol,
    pub namespace: NamespacePath,
    pub type_: Type,
    pub modifiers: Modifiers,
    pub span: Span,
    pub init: Option<ExprId>,
    pub dims: usize,
    pub dims_exprs: Vec<Option<ExprId>>,
}

#[derive(Clone, Debug)]
pub enum EnumLookup {
    Member { type_def: TypeDefId, name: Symbol },
}

#[derive(Clone, Debug)]
pub struct SymbolTable {
    pub type_defs: Vec<TypeDef>,
    pub functions: Vec<FuncDef>,
    pub globals: Vec<GlobalDef>,
    pub builtin_functions: HashMap<&'static str, BuiltinFunction>,
    pub builtin_values: HashMap<&'static str, (Type, ConstValue)>,
    pub known_namespaces: HashSet<NamespacePath>,
    pub type_lookup: HashMap<(NamespacePath, Symbol), TypeDefId>,
    pub global_lookup: HashMap<(NamespacePath, Symbol), GlobalId>,
    pub free_functions: HashMap<(NamespacePath, Symbol), Vec<FunctionId>>,
    pub enum_members: HashMap<(NamespacePath, Symbol), EnumLookup>,
    pub type_by_span: HashMap<Span, TypeDefId>,
    pub function_by_span: HashMap<Span, FunctionId>,
    pub global_by_span: HashMap<Span, GlobalId>,
    pub field_by_span: HashMap<Span, (TypeDefId, Symbol)>,
    pub type_cache: HashMap<TypeId, Type>,
    type_depth: usize,
}

impl TypeRelations for SymbolTable {
    fn is_derived_from(&self, child: TypeDefId, parent: TypeDefId) -> bool {
        if child == parent {
            return true;
        }
        let mut current = child;
        for _ in 0..64 {
            let Some(def) = self.type_defs.get(current as usize) else {
                return false;
            };
            let TypeKind::Struct(info) = &def.kind else {
                return false;
            };
            let Some(base) = info.base else {
                return false;
            };
            if base == parent {
                return true;
            }
            current = base;
        }
        false
    }
}

impl SymbolTable {
    pub fn new() -> Self {
        let builtin_functions = builtins::builtin_functions();
        let mut builtin_values = HashMap::new();
        for (name, ty, value) in builtins::builtin_values() {
            builtin_values.insert(name, (ty, value));
        }
        let mut known_namespaces = HashSet::new();
        known_namespaces.insert(Vec::new());
        Self {
            type_defs: Vec::new(),
            functions: Vec::new(),
            globals: Vec::new(),
            builtin_functions,
            builtin_values,
            known_namespaces,
            type_lookup: HashMap::new(),
            global_lookup: HashMap::new(),
            free_functions: HashMap::new(),
            enum_members: HashMap::new(),
            type_by_span: HashMap::new(),
            function_by_span: HashMap::new(),
            global_by_span: HashMap::new(),
            field_by_span: HashMap::new(),
            type_cache: HashMap::new(),
            type_depth: 0,
        }
    }

    fn is_reserved_type_name(&self, interner: &Interner, name: Symbol) -> bool {
        let text = interner.resolve(name);
        self.builtin_functions.contains_key(text)
            || self.builtin_values.contains_key(text)
            || builtins::builtin_type(text).is_some()
    }

    pub fn collect(
        tree: &SyntaxTree,
        interner: &Interner,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Self {
        let mut table = Self::new();
        let namespace: NamespacePath = Vec::new();
        table.register_types(tree, interner, &tree.items, &namespace, None, diagnostics);
        table.populate(tree, interner, &tree.items, &namespace, None, diagnostics);
        table
    }

    // ------------------------------------------------------------------ registration

    fn register_type(
        &mut self,
        name: Symbol,
        namespace: &[Symbol],
        span: Span,
        kind: TypeKind,
        enclosing: Option<TypeDefId>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> TypeDefId {
        let id = u32::try_from(self.type_defs.len()).unwrap_or(u32::MAX);
        self.type_defs.push(TypeDef {
            id,
            name,
            namespace: namespace.to_vec(),
            span,
            kind,
            access: Access::Public,
        });
        self.type_by_span.insert(span, id);
        if name != Symbol::EMPTY {
            let key = (namespace.to_vec(), name);
            if let Some(previous) = self.type_lookup.get(&key).copied() {
                let _ = previous;
                diagnostics.push(Diagnostic::error(
                    Code::DuplicateDeclaration,
                    span,
                    "a type with this name is already declared in this scope",
                ));
            } else {
                self.type_lookup.insert(key, id);
            }
            if let Some(parent) = enclosing
                && let Some(TypeDef {
                    kind: TypeKind::Struct(info),
                    ..
                }) = self.type_defs.get_mut(parent as usize)
            {
                info.nested_types.insert(name, id);
            }
        }
        id
    }

    fn register_types(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        items: &[Item],
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let _ = (tree, interner);
        for item in items {
            match &item.kind {
                ItemKind::Namespace(decl) => {
                    let mut inner = namespace.to_vec();
                    inner.extend(decl.path.iter().copied());
                    self.known_namespaces.insert(inner.clone());
                    for depth in 0..=inner.len() {
                        self.known_namespaces
                            .insert(inner.get(..depth).unwrap_or(&[]).to_vec());
                    }
                    self.register_types(tree, interner, &decl.items, &inner, None, diagnostics);
                }
                ItemKind::Class(class) => {
                    if self.is_reserved_type_name(interner, class.name) {
                        diagnostics.push(Diagnostic::error(
                            Code::DuplicateDeclaration,
                            item.span,
                            format!(
                                "identifier '{}' is already used by a built-in",
                                interner.resolve(class.name)
                            ),
                        ));
                    }
                    let info = StructInfo {
                        is_class: !class.is_struct,
                        base: None,
                        fields: Vec::new(),
                        field_index: HashMap::new(),
                        methods: HashMap::new(),
                        constructors: Vec::new(),
                        destructor: None,
                        operators: Vec::new(),
                        nested_types: HashMap::new(),
                        template_params: class.template_params.clone(),
                        access: if class.is_struct {
                            Access::Public
                        } else {
                            Access::Private
                        },
                    };
                    let id = self.register_type(
                        class.name,
                        namespace,
                        item.span,
                        TypeKind::Struct(info),
                        enclosing,
                        diagnostics,
                    );
                    self.register_types(
                        tree,
                        interner,
                        &class.members,
                        namespace,
                        Some(id),
                        diagnostics,
                    );
                }
                ItemKind::Enum(decl) => {
                    let name = decl.name.unwrap_or(Symbol::EMPTY);
                    if name != Symbol::EMPTY && self.is_reserved_type_name(interner, name) {
                        diagnostics.push(Diagnostic::error(
                            Code::DuplicateDeclaration,
                            item.span,
                            format!(
                                "identifier '{}' is already used by a built-in",
                                interner.resolve(name)
                            ),
                        ));
                    }
                    self.register_type(
                        name,
                        namespace,
                        item.span,
                        TypeKind::Enum(EnumInfo {
                            members: Vec::new(),
                            values: HashMap::new(),
                        }),
                        enclosing,
                        diagnostics,
                    );
                }
                ItemKind::Typedef(typedef) => {
                    if self.is_reserved_type_name(interner, typedef.name) {
                        diagnostics.push(Diagnostic::error(
                            Code::DuplicateDeclaration,
                            item.span,
                            format!(
                                "identifier '{}' is already used by a built-in",
                                interner.resolve(typedef.name)
                            ),
                        ));
                    }
                    self.register_type(
                        typedef.name,
                        namespace,
                        item.span,
                        TypeKind::Typedef(TypedefInfo {
                            target: typedef.target,
                        }),
                        enclosing,
                        diagnostics,
                    );
                }
                ItemKind::Function(_)
                | ItemKind::Variables(_)
                | ItemKind::InputGroup { .. }
                | ItemKind::Error => {}
            }
        }
    }

    // ------------------------------------------------------------------ population

    fn populate(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        items: &[Item],
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        for item in items {
            match &item.kind {
                ItemKind::Namespace(decl) => {
                    let mut inner = namespace.to_vec();
                    inner.extend(decl.path.iter().copied());
                    self.populate(tree, interner, &decl.items, &inner, None, diagnostics);
                }
                ItemKind::Class(class) => {
                    if let Some(id) = self.type_by_span.get(&item.span).copied() {
                        self.populate_class(
                            tree,
                            interner,
                            class,
                            item,
                            id,
                            namespace,
                            diagnostics,
                        );
                    }
                }
                ItemKind::Enum(decl) => {
                    if let Some(id) = self.type_by_span.get(&item.span).copied() {
                        self.populate_enum(
                            tree,
                            interner,
                            decl,
                            item.span,
                            id,
                            namespace,
                            diagnostics,
                        );
                    }
                }
                ItemKind::Typedef(_) => {}
                ItemKind::Function(function) => {
                    self.collect_function(
                        tree,
                        interner,
                        function,
                        namespace,
                        enclosing,
                        item.access,
                        diagnostics,
                    );
                }
                ItemKind::Variables(var) => {
                    self.collect_global(tree, interner, var, namespace, diagnostics);
                }
                ItemKind::InputGroup { .. } | ItemKind::Error => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn populate_class(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        class: &ClassDecl,
        item: &Item,
        id: TypeDefId,
        namespace: &[Symbol],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let default_access = if class.is_struct {
            Access::Public
        } else {
            Access::Private
        };
        // Base class.
        let mut base_id = None;
        if let Some(base) = &class.base
            && !base.path.is_empty()
        {
            match self.lookup_type_path(interner, namespace, None, &base.path) {
                Some(base_id_found) => {
                    if matches!(
                        self.type_defs
                            .get(base_id_found as usize)
                            .map(|def| &def.kind),
                        Some(TypeKind::Struct(_))
                    ) {
                        if base_id_found == id || self.is_derived_from(id, base_id_found) {
                            diagnostics.push(Diagnostic::error(
                                Code::InvalidTemplate,
                                base.span,
                                "a class cannot inherit from itself",
                            ));
                        } else {
                            base_id = Some(base_id_found);
                        }
                    } else {
                        diagnostics.push(Diagnostic::error(
                            Code::TypeMismatch,
                            base.span,
                            "a base class must be a class or struct",
                        ));
                    }
                }
                None => {
                    diagnostics.push(Diagnostic::error(
                        Code::UnknownType,
                        base.span,
                        "unknown base class",
                    ));
                }
            }
        }
        let _ = item;
        if let Some(TypeDef {
            kind: TypeKind::Struct(info),
            access,
            ..
        }) = self.type_defs.get_mut(id as usize)
        {
            info.base = base_id;
            *access = item.access.unwrap_or(Access::Public);
        }

        for member in &class.members {
            match &member.kind {
                ItemKind::Function(function) => {
                    let access = member.access.unwrap_or(default_access);
                    self.collect_function(
                        tree,
                        interner,
                        function,
                        namespace,
                        Some(id),
                        Some(access),
                        diagnostics,
                    );
                }
                ItemKind::Variables(var) => {
                    let type_id = var.type_id;
                    let base_type = self.resolve_type_expr(
                        tree,
                        interner,
                        type_id,
                        namespace,
                        Some(id),
                        &class.template_params,
                        diagnostics,
                    );
                    let access = member.access.unwrap_or(default_access);
                    for decl in &var.decls {
                        let field_type = base_type.clone().array(decl.dims.len());
                        let field = FieldDef {
                            name: decl.name,
                            type_: field_type,
                            modifiers: var.modifiers,
                            access,
                            span: decl.span,
                        };
                        let mut duplicate = false;
                        if let Some(TypeDef {
                            kind: TypeKind::Struct(info),
                            ..
                        }) = self.type_defs.get_mut(id as usize)
                        {
                            if info.field_index.contains_key(&decl.name) {
                                duplicate = true;
                            } else {
                                let index = info.fields.len() as u32;
                                info.field_index.insert(decl.name, index as usize);
                                info.fields.push(field);
                            }
                        }
                        if duplicate {
                            diagnostics.push(Diagnostic::error(
                                Code::DuplicateDeclaration,
                                decl.span,
                                "a field with this name already exists in the class",
                            ));
                        } else {
                            self.field_by_span.insert(decl.span, (id, decl.name));
                        }
                    }
                }
                ItemKind::Enum(decl) => {
                    if let Some(enum_id) = self.type_by_span.get(&member.span).copied() {
                        self.populate_enum(
                            tree,
                            interner,
                            decl,
                            member.span,
                            enum_id,
                            namespace,
                            diagnostics,
                        );
                        if let Some(TypeDef {
                            kind: TypeKind::Struct(info),
                            ..
                        }) = self.type_defs.get_mut(id as usize)
                            && let Some(name) = decl.name
                        {
                            info.nested_types.insert(name, enum_id);
                        }
                    }
                }
                ItemKind::Typedef(_) | ItemKind::Class(_) | ItemKind::Namespace(_) => {
                    if let Some(nested_id) = self.type_by_span.get(&member.span).copied() {
                        if let Some(TypeDef {
                            name: nested_name, ..
                        }) = self.type_defs.get(nested_id as usize).cloned()
                            && let Some(TypeDef {
                                kind: TypeKind::Struct(info),
                                ..
                            }) = self.type_defs.get_mut(id as usize)
                        {
                            info.nested_types.insert(nested_name, nested_id);
                        }
                        match &member.kind {
                            ItemKind::Class(nested) => {
                                self.populate_class(
                                    tree,
                                    interner,
                                    nested,
                                    member,
                                    nested_id,
                                    namespace,
                                    diagnostics,
                                );
                            }
                            ItemKind::Enum(nested_enum) => {
                                self.populate_enum(
                                    tree,
                                    interner,
                                    nested_enum,
                                    member.span,
                                    nested_id,
                                    namespace,
                                    diagnostics,
                                );
                            }
                            _ => {}
                        }
                    }
                }
                ItemKind::InputGroup { .. } | ItemKind::Error => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn populate_enum(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        decl: &EnumDecl,
        span: Span,
        id: TypeDefId,
        namespace: &[Symbol],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut values: HashMap<Symbol, ConstValue> = HashMap::new();
        let mut members: Vec<EnumMemberDef> = Vec::new();
        let mut next_value: i128 = 0;
        for member in &decl.members {
            let value = if let Some(expr) = member.value {
                let resolver = BuiltinResolver {
                    table: self,
                    interner,
                    locals: Some(&values),
                    namespace,
                };
                match const_eval::evaluate(tree, expr, &resolver) {
                    Ok(value) => match value.as_int() {
                        Some(int) => int,
                        None => {
                            diagnostics.push(Diagnostic::error(
                                Code::InvalidConstantValue,
                                member.span,
                                "enum values must be integer constant expressions",
                            ));
                            next_value
                        }
                    },
                    Err(const_eval::ConstError::DivisionByZero) => {
                        diagnostics.push(Diagnostic::error(
                            Code::ConstantDivisionByZero,
                            member.span,
                            "division by zero in a constant expression",
                        ));
                        next_value
                    }
                    Err(_) => {
                        diagnostics.push(Diagnostic::error(
                            Code::InvalidConstantValue,
                            member.span,
                            "enum value is not a constant expression",
                        ));
                        next_value
                    }
                }
            } else {
                next_value
            };
            values.insert(member.name, ConstValue::Int(value));
            members.push(EnumMemberDef {
                name: member.name,
                value,
                span: member.span,
            });
            next_value = value.wrapping_add(1);
        }
        if let Some(TypeDef {
            kind: TypeKind::Enum(info),
            ..
        }) = self.type_defs.get_mut(id as usize)
        {
            info.members = members.clone();
            info.values = values.clone();
        }
        let _ = (span, id);
        // Unqualified enum members are visible in the enclosing namespace.
        for member in members {
            let key = (namespace.to_vec(), member.name);
            if let Some(previous) = self.enum_members.get(&key) {
                let _ = previous;
                diagnostics.push(Diagnostic::error(
                    Code::DuplicateDeclaration,
                    member.span,
                    "an enum member with this name is already declared in this scope",
                ));
            } else {
                self.enum_members.insert(
                    key,
                    EnumLookup::Member {
                        type_def: id,
                        name: member.name,
                    },
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_function(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        decl: &FunctionDecl,
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        access: Option<Access>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut owner = if decl.path.is_empty() {
            enclosing
        } else {
            None
        };
        let mut function_ns = namespace.to_vec();
        if !decl.path.is_empty() {
            if let Some(id) = self.lookup_type_path(interner, namespace, None, &decl.path)
                && matches!(
                    self.type_defs.get(id as usize).map(|def| &def.kind),
                    Some(TypeKind::Struct(_))
                )
            {
                owner = Some(id);
            }
            if owner.is_none() {
                // Try splitting namespace + class path.
                let mut found = false;
                for split in (1..decl.path.len()).rev() {
                    let class_part = decl.path.get(split..).unwrap_or(&[]);
                    if let Some(id) = self.lookup_type_path(interner, namespace, None, class_part)
                        && matches!(
                            self.type_defs.get(id as usize).map(|def| &def.kind),
                            Some(TypeKind::Struct(_))
                        )
                    {
                        let prefix = decl.path.get(..split).unwrap_or(&[]);
                        function_ns.extend_from_slice(prefix);
                        owner = Some(id);
                        found = true;
                        break;
                    }
                }
                if !found {
                    function_ns.extend(decl.path.iter().copied());
                    self.known_namespaces.insert(function_ns.clone());
                }
            }
        }
        let kind = match decl.name_kind {
            FunctionName::Constructor => FunctionKind::Constructor,
            FunctionName::Destructor => FunctionKind::Destructor,
            FunctionName::Operator(_) => FunctionKind::Operator,
            FunctionName::Ident(_) => {
                if owner.is_some() {
                    FunctionKind::Method
                } else {
                    FunctionKind::Free
                }
            }
        };
        let template_params = decl.template_params.clone();
        let mut type_template_params: Vec<Symbol> = owner
            .and_then(|owner_id| self.type_defs.get(owner_id as usize))
            .and_then(|def| match &def.kind {
                TypeKind::Struct(info) => Some(info.template_params.clone()),
                _ => None,
            })
            .unwrap_or_default();
        type_template_params.extend(template_params.iter().copied());
        let return_type = match decl.return_type {
            Some(type_id) => self.resolve_type_expr(
                tree,
                interner,
                type_id,
                &function_ns,
                owner,
                &type_template_params,
                diagnostics,
            ),
            None => match kind {
                FunctionKind::Constructor => owner.map_or(Type::Error, Type::Struct),
                FunctionKind::Destructor => Type::Void,
                _ => Type::Error,
            },
        };
        let mut params = Vec::new();
        for param in &decl.params {
            let type_id = param.type_id;
            let base = self.resolve_type_expr(
                tree,
                interner,
                type_id,
                &function_ns,
                owner,
                &type_template_params,
                diagnostics,
            );
            params.push(ParamInfo {
                name: param.name,
                type_: base.array(param.dims.len()),
                is_const: param.is_const,
                is_reference: param.is_reference,
                is_pointer: param.is_pointer,
                has_default: param.default.is_some(),
                default_expr: param.default,
                span: param.span,
            });
        }
        let id = u32::try_from(self.functions.len()).unwrap_or(u32::MAX);
        let func = FuncDef {
            id,
            name: decl.name,
            kind,
            owner,
            namespace: function_ns.clone(),
            ret: return_type,
            params,
            modifiers: decl.modifiers,
            is_const_method: decl.modifiers.is_const,
            is_static: decl.modifiers.is_static,
            is_virtual: decl.modifiers.is_virtual,
            access,
            template_params,
            initializers: decl.initializers.clone(),
            span: decl.span,
            body: decl.body.clone(),
        };
        self.functions.push(func);
        self.function_by_span.insert(decl.span, id);
        if let Some(owner_id) = owner {
            if let Some(TypeDef {
                kind: TypeKind::Struct(info),
                ..
            }) = self.type_defs.get_mut(owner_id as usize)
            {
                match kind {
                    FunctionKind::Constructor => info.constructors.push(id),
                    FunctionKind::Destructor => info.destructor = Some(id),
                    FunctionKind::Operator => {
                        info.operators.push(id);
                    }
                    _ => {
                        info.methods.entry(decl.name).or_default().push(id);
                    }
                }
            }
        } else {
            self.free_functions
                .entry((function_ns, decl.name))
                .or_default()
                .push(id);
        }
    }

    fn collect_global(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        var: &VarDecl,
        namespace: &[Symbol],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let base = self.resolve_type_expr(
            tree,
            interner,
            var.type_id,
            namespace,
            None,
            &[],
            diagnostics,
        );
        for decl in &var.decls {
            let type_ = base.clone().array(decl.dims.len());
            let key = (namespace.to_vec(), decl.name);
            if self.global_lookup.contains_key(&key) {
                diagnostics.push(Diagnostic::error(
                    Code::DuplicateDeclaration,
                    decl.span,
                    "a variable with this name is already declared in this scope",
                ));
                continue;
            }
            let id = u32::try_from(self.globals.len()).unwrap_or(u32::MAX);
            self.globals.push(GlobalDef {
                id,
                name: decl.name,
                namespace: namespace.to_vec(),
                type_,
                modifiers: var.modifiers,
                span: decl.span,
                init: decl.init,
                dims: decl.dims.len(),
                dims_exprs: decl.dims.iter().map(|dim| dim.size).collect(),
            });
            self.global_lookup.insert(key, id);
            self.global_by_span.insert(decl.span, id);
        }
    }

    // ------------------------------------------------------------------ type resolution

    #[allow(clippy::too_many_arguments)]
    pub fn resolve_type_expr(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        type_id: TypeId,
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        template_params: &[Symbol],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Type {
        if let Some(cached) = self.type_cache.get(&type_id) {
            return cached.clone();
        }
        if self.type_depth >= 64 {
            diagnostics.push(Diagnostic::error(
                Code::UnknownType,
                tree.type_expr(type_id)
                    .map_or(Span::dummy(), |expr| expr.span),
                "type alias nesting is too deep or recursive",
            ));
            return Type::Error;
        }
        self.type_depth = self.type_depth.saturating_add(1);
        let result = self.resolve_type_expr_inner(
            tree,
            interner,
            type_id,
            namespace,
            enclosing,
            template_params,
            diagnostics,
        );
        self.type_depth = self.type_depth.saturating_sub(1);
        self.type_cache.insert(type_id, result.clone());
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_type_expr_inner(
        &mut self,
        tree: &SyntaxTree,
        interner: &Interner,
        type_id: TypeId,
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        template_params: &[Symbol],
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Type {
        let Some(type_expr) = tree.type_expr(type_id).cloned() else {
            return Type::Error;
        };
        let span = type_expr.span;
        match type_expr.kind {
            ast::TypeKind::Error => Type::Error,
            ast::TypeKind::Primitive(primitive) => Type::from_primitive(primitive),
            ast::TypeKind::Named(path) => {
                if path.len() == 1
                    && let Some(only) = path.first()
                    && template_params.contains(only)
                {
                    return Type::Template(*only);
                }
                if path.len() == 1
                    && let Some(only) = path.first()
                    && let Some(builtin) = builtins::builtin_type(interner.resolve(*only))
                {
                    return builtin;
                }
                match self.lookup_type_path(interner, namespace, enclosing, &path) {
                    Some(type_def) => {
                        let def = self.type_defs.get(type_def as usize).cloned();
                        if let Some(TypeDef {
                            kind: TypeKind::Typedef(info),
                            namespace: def_ns,
                            ..
                        }) = def
                        {
                            self.resolve_type_expr(
                                tree,
                                interner,
                                info.target,
                                &def_ns,
                                None,
                                &[],
                                diagnostics,
                            )
                        } else {
                            match def.map(|d| d.kind) {
                                Some(TypeKind::Enum(_)) => Type::Enum(type_def),
                                Some(TypeKind::Struct(_)) => Type::Struct(type_def),
                                _ => Type::Error,
                            }
                        }
                    }
                    None => {
                        let name = path
                            .iter()
                            .map(|symbol| interner.resolve(*symbol))
                            .collect::<Vec<_>>()
                            .join("::");
                        diagnostics.push(Diagnostic::error(
                            Code::UnknownType,
                            span,
                            format!("unknown type '{name}'"),
                        ));
                        Type::Error
                    }
                }
            }
            ast::TypeKind::Template { path, args } => {
                let mut resolved_args = Vec::new();
                for arg in &args {
                    resolved_args.push(self.resolve_type_expr(
                        tree,
                        interner,
                        *arg,
                        namespace,
                        enclosing,
                        template_params,
                        diagnostics,
                    ));
                }
                let head = path.first().copied().map(|symbol| interner.resolve(symbol));
                if head == Some("array") && resolved_args.len() == 1 {
                    let element = resolved_args.first().cloned().unwrap_or(Type::Error);
                    return Type::Array(Box::new(element));
                }
                if matches!(head, Some("map" | "set" | "matrix" | "vector")) {
                    // Standard-library generic containers are recognised by name; their methods
                    // are not modelled in stage 2.
                    return Type::Error;
                }
                match self.lookup_type_path(interner, namespace, enclosing, &path) {
                    Some(type_def) => {
                        if matches!(
                            self.type_defs.get(type_def as usize).map(|def| &def.kind),
                            Some(TypeKind::Struct(_))
                        ) {
                            // Class templates are accepted syntactically; generic arguments are
                            // not substituted until needed (documented in design).
                            Type::Struct(type_def)
                        } else {
                            diagnostics.push(Diagnostic::error(
                                Code::InvalidTemplate,
                                span,
                                "template arguments are only valid for class types",
                            ));
                            Type::Error
                        }
                    }
                    None => {
                        let name = path
                            .iter()
                            .map(|symbol| interner.resolve(*symbol))
                            .collect::<Vec<_>>()
                            .join("::");
                        diagnostics.push(Diagnostic::error(
                            Code::UnknownType,
                            span,
                            format!("unknown type '{name}'"),
                        ));
                        Type::Error
                    }
                }
            }
            ast::TypeKind::FunctionPointer {
                ret,
                params,
                variadic,
            } => {
                let ret_type = self.resolve_type_expr(
                    tree,
                    interner,
                    ret,
                    namespace,
                    enclosing,
                    template_params,
                    diagnostics,
                );
                let mut param_types = Vec::new();
                for param in &params {
                    let base = self.resolve_type_expr(
                        tree,
                        interner,
                        param.type_id,
                        namespace,
                        enclosing,
                        template_params,
                        diagnostics,
                    );
                    param_types.push(base.array(0));
                }
                Type::FunctionPointer {
                    ret: Box::new(ret_type),
                    params: param_types,
                    variadic,
                }
            }
        }
    }

    // ------------------------------------------------------------------ lookups

    pub fn lookup_type_path(
        &self,
        interner: &Interner,
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        path: &[Symbol],
    ) -> Option<TypeDefId> {
        let last = *path.last()?;
        if path.len() == 1 {
            if let Some(class_id) = enclosing
                && let Some(found) = self.lookup_nested_type(class_id, last, 0)
            {
                return Some(found);
            }
            if let Some(symbol) = path.first()
                && builtins::builtin_type(interner.resolve(*symbol)).is_none()
            {
                // fall through to user types below
            }
            for depth in (0..=namespace.len()).rev() {
                let key = (namespace.get(..depth).unwrap_or(&[]).to_vec(), last);
                if let Some(id) = self.type_lookup.get(&key) {
                    return Some(*id);
                }
            }
            return None;
        }
        // Nested type through a resolved type: `Outer::Inner`.
        let first = *path.first()?;
        if let Some(outer) = self.lookup_type_path(interner, namespace, enclosing, &[first]) {
            let mut current = outer;
            for segment in path.get(1..)? {
                let found = self.lookup_nested_type(current, *segment, 0)?;
                current = found;
            }
            return Some(current);
        }
        // Qualified namespace path: try each possible namespace suffix of the qualifier.
        let qualifier = path.get(..path.len() - 1)?;
        for prefix_len in (0..=namespace.len()).rev() {
            let mut full = namespace.get(..prefix_len).unwrap_or(&[]).to_vec();
            full.extend_from_slice(qualifier);
            let key = (full, last);
            if let Some(id) = self.type_lookup.get(&key) {
                return Some(*id);
            }
        }
        None
    }

    fn lookup_nested_type(
        &self,
        class_id: TypeDefId,
        name: Symbol,
        depth: usize,
    ) -> Option<TypeDefId> {
        if depth > 32 {
            return None;
        }
        let def = self.type_defs.get(class_id as usize)?;
        if let TypeKind::Struct(info) = &def.kind {
            if let Some(found) = info.nested_types.get(&name) {
                return Some(*found);
            }
            if let Some(base) = info.base {
                return self.lookup_nested_type(base, name, depth + 1);
            }
        }
        None
    }

    pub fn lookup_global(&self, namespace: &[Symbol], path: &[Symbol]) -> Option<GlobalId> {
        let last = *path.last()?;
        if path.len() == 1 {
            for depth in (0..=namespace.len()).rev() {
                let key = (namespace.get(..depth).unwrap_or(&[]).to_vec(), last);
                if let Some(id) = self.global_lookup.get(&key) {
                    return Some(*id);
                }
            }
            return None;
        }
        let qualifier = path.get(..path.len() - 1)?;
        for prefix_len in (0..=namespace.len()).rev() {
            let mut full = namespace.get(..prefix_len).unwrap_or(&[]).to_vec();
            full.extend_from_slice(qualifier);
            if let Some(id) = self.global_lookup.get(&(full, last)) {
                return Some(*id);
            }
        }
        None
    }

    pub fn lookup_free_functions(&self, namespace: &[Symbol], path: &[Symbol]) -> Vec<FunctionId> {
        let Some(last) = path.last().copied() else {
            return Vec::new();
        };
        if path.len() == 1 {
            for depth in (0..=namespace.len()).rev() {
                if let Some(found) = self
                    .free_functions
                    .get(&(namespace.get(..depth).unwrap_or(&[]).to_vec(), last))
                {
                    return found.clone();
                }
            }
            return Vec::new();
        }
        let qualifier = path.get(..path.len() - 1).unwrap_or(&[]);
        for prefix_len in (0..=namespace.len()).rev() {
            let mut full = namespace.get(..prefix_len).unwrap_or(&[]).to_vec();
            full.extend_from_slice(qualifier);
            if let Some(found) = self.free_functions.get(&(full, last)) {
                return found.clone();
            }
        }
        Vec::new()
    }

    pub fn lookup_methods(&self, class_id: TypeDefId, name: Symbol) -> Vec<FunctionId> {
        let mut result = Vec::new();
        let mut current = Some(class_id);
        let mut depth = 0;
        while let Some(id) = current {
            if depth > 32 {
                break;
            }
            depth += 1;
            let Some(def) = self.type_defs.get(id as usize) else {
                break;
            };
            let TypeKind::Struct(info) = &def.kind else {
                break;
            };
            if let Some(methods) = info.methods.get(&name) {
                result.extend(methods.iter().copied());
            }
            current = info.base;
        }
        result
    }

    pub fn lookup_constructors(&self, class_id: TypeDefId) -> Vec<FunctionId> {
        self.type_defs
            .get(class_id as usize)
            .and_then(|def| match &def.kind {
                TypeKind::Struct(info) => Some(info.constructors.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub fn lookup_operators(&self, class_id: TypeDefId, op: Symbol) -> Vec<FunctionId> {
        let mut result = Vec::new();
        let mut current = Some(class_id);
        let mut depth = 0;
        while let Some(id) = current {
            if depth > 32 {
                break;
            }
            depth += 1;
            let Some(def) = self.type_defs.get(id as usize) else {
                break;
            };
            let TypeKind::Struct(info) = &def.kind else {
                break;
            };
            for function_id in &info.operators {
                if let Some(function) = self.functions.get(*function_id as usize)
                    && function.name == op
                {
                    result.push(*function_id);
                }
            }
            current = info.base;
        }
        result
    }

    pub fn lookup_operators_text(
        &self,
        interner: &Interner,
        class_id: TypeDefId,
        op: &str,
    ) -> Vec<FunctionId> {
        let mut result = Vec::new();
        let mut current = Some(class_id);
        let mut depth = 0;
        while let Some(id) = current {
            if depth > 32 {
                break;
            }
            depth += 1;
            let Some(def) = self.type_defs.get(id as usize) else {
                break;
            };
            let TypeKind::Struct(info) = &def.kind else {
                break;
            };
            for function_id in &info.operators {
                if let Some(function) = self.functions.get(*function_id as usize)
                    && interner.resolve(function.name) == op
                {
                    result.push(*function_id);
                }
            }
            current = info.base;
        }
        result
    }

    pub fn lookup_field(&self, class_id: TypeDefId, name: Symbol) -> Option<FieldDef> {
        let mut current = Some(class_id);
        let mut depth = 0;
        while let Some(id) = current {
            if depth > 32 {
                break;
            }
            depth += 1;
            let def = self.type_defs.get(id as usize)?;
            let TypeKind::Struct(info) = &def.kind else {
                return None;
            };
            if let Some(index) = info.field_index.get(&name)
                && let Some(field) = info.fields.get(*index)
            {
                return Some(field.clone());
            }
            current = info.base;
        }
        None
    }

    pub fn lookup_field_owner(&self, class_id: TypeDefId, name: Symbol) -> Option<TypeDefId> {
        let mut current = Some(class_id);
        let mut depth = 0;
        while let Some(id) = current {
            if depth > 32 {
                break;
            }
            depth += 1;
            let def = self.type_defs.get(id as usize)?;
            let TypeKind::Struct(info) = &def.kind else {
                return None;
            };
            if info.field_index.contains_key(&name) {
                return Some(id);
            }
            current = info.base;
        }
        None
    }

    pub fn lookup_enum_member(
        &self,
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        path: &[Symbol],
    ) -> Option<(TypeDefId, Symbol, ConstValue)> {
        let last = *path.last()?;
        if path.len() == 1 {
            // Enum type member inside enclosing class.
            if let Some(class_id) = enclosing {
                let mut current = Some(class_id);
                let mut depth = 0;
                while let Some(id) = current {
                    if depth > 32 {
                        break;
                    }
                    depth += 1;
                    let Some(def) = self.type_defs.get(id as usize) else {
                        break;
                    };
                    let TypeKind::Struct(info) = &def.kind else {
                        break;
                    };
                    if let Some(enum_id) = info.nested_types.get(&last) {
                        let _ = enum_id;
                    }
                    if let Some(enum_id) = info.nested_types.values().find(|nested| {
                        matches!(
                            self.type_defs.get(**nested as usize).map(|def| &def.kind),
                            Some(TypeKind::Enum(_))
                        )
                    }) {
                        let _ = enum_id;
                    }
                    current = info.base;
                }
            }
            for depth in (0..=namespace.len()).rev() {
                let key = (namespace.get(..depth).unwrap_or(&[]).to_vec(), last);
                if let Some(EnumLookup::Member { type_def, name }) = self.enum_members.get(&key) {
                    let value = self
                        .enum_value(*type_def, *name)
                        .unwrap_or(ConstValue::Int(0));
                    return Some((*type_def, *name, value));
                }
            }
            return None;
        }
        // `Enum::Member` or `Namespace::Enum::Member`.
        let enum_path = path.get(..path.len() - 1)?;
        let enum_id = self.lookup_type_path(&Interner::new(), namespace, None, enum_path)?;
        // The lookup above with an empty interner still works for user names because symbols are
        // compared by id, but qualified namespace names need a real interner; callers using
        // paths normally go through lookup_enum_member_with_interner below.
        let value = self.enum_value(enum_id, last)?;
        Some((enum_id, last, value))
    }

    pub fn lookup_enum_member_interned(
        &self,
        interner: &Interner,
        namespace: &[Symbol],
        enclosing: Option<TypeDefId>,
        path: &[Symbol],
    ) -> Option<(TypeDefId, Symbol, ConstValue)> {
        let last = *path.last()?;
        if path.len() == 1 {
            // Check class nested enums first for unqualified member names if explicitly requested.
            if let Some(class_id) = enclosing {
                let mut current = Some(class_id);
                let mut depth = 0;
                while let Some(id) = current {
                    if depth > 32 {
                        break;
                    }
                    depth += 1;
                    let Some(TypeDef {
                        kind: TypeKind::Struct(info),
                        ..
                    }) = self.type_defs.get(id as usize)
                    else {
                        break;
                    };
                    for nested in info.nested_types.values() {
                        if let Some(value) = self.enum_value(*nested, last) {
                            return Some((*nested, last, value));
                        }
                    }
                    current = info.base;
                }
            }
            for depth in (0..=namespace.len()).rev() {
                let key = (namespace.get(..depth).unwrap_or(&[]).to_vec(), last);
                if let Some(EnumLookup::Member { type_def, name }) = self.enum_members.get(&key) {
                    let value = self
                        .enum_value(*type_def, *name)
                        .unwrap_or(ConstValue::Int(0));
                    return Some((*type_def, *name, value));
                }
            }
            return None;
        }
        let enum_path = path.get(..path.len() - 1)?;
        let enum_id = self.lookup_type_path(interner, namespace, enclosing, enum_path)?;
        if !self
            .type_defs
            .get(enum_id as usize)
            .is_some_and(TypeDef::is_enum)
        {
            return None;
        }
        let value = self.enum_value(enum_id, last)?;
        Some((enum_id, last, value))
    }

    pub fn enum_value(&self, type_def: TypeDefId, name: Symbol) -> Option<ConstValue> {
        match &self.type_defs.get(type_def as usize)?.kind {
            TypeKind::Enum(info) => info.values.get(&name).cloned(),
            _ => None,
        }
    }

    pub fn enum_type_of(&self, type_def: TypeDefId) -> Option<TypeDefId> {
        let def = self.type_defs.get(type_def as usize)?;
        if matches!(def.kind, TypeKind::Enum(_)) {
            Some(type_def)
        } else {
            None
        }
    }

    pub fn lookup_builtin_value(&self, name: &str) -> Option<(Type, ConstValue)> {
        self.builtin_values.get(name).cloned()
    }

    pub fn is_derived(&self, child: TypeDefId, parent: TypeDefId) -> bool {
        self.is_derived_from(child, parent)
    }

    pub fn is_predefined_name(&self, name: &str) -> bool {
        self.builtin_values.contains_key(name)
            || self.builtin_functions.contains_key(name)
            || builtins::builtin_type(name).is_some()
    }

    pub fn type_name(&self, type_def: TypeDefId, interner: &Interner) -> String {
        self.type_defs
            .get(type_def as usize)
            .map_or_else(|| "?".to_owned(), |def| def.qualified_name(interner))
    }

    pub fn display_type(&self, ty: &Type, interner: &Interner) -> String {
        ty.display(interner, &|id| self.type_name(id, interner))
    }

    pub fn access_allowed(
        &self,
        declared: Access,
        member_owner: TypeDefId,
        from_class: Option<TypeDefId>,
    ) -> bool {
        match declared {
            Access::Public => true,
            Access::Private => from_class == Some(member_owner),
            Access::Protected => {
                let Some(from) = from_class else {
                    return false;
                };
                from == member_owner || self.is_derived_from(from, member_owner)
            }
        }
    }
}

impl Default for SymbolTable {
    fn default() -> Self {
        Self::new()
    }
}

struct BuiltinResolver<'a> {
    table: &'a SymbolTable,
    interner: &'a Interner,
    locals: Option<&'a HashMap<Symbol, ConstValue>>,
    namespace: &'a [Symbol],
}

impl ConstResolver for BuiltinResolver<'_> {
    fn ident(&self, name: Symbol, _span: Span) -> Option<ConstValue> {
        if let Some(locals) = self.locals
            && let Some(value) = locals.get(&name)
        {
            return Some(value.clone());
        }
        let text = self.interner.resolve(name);
        if let Some((_, value)) = self.table.builtin_values.get(text) {
            return Some(value.clone());
        }
        let _ = self.namespace;
        None
    }

    fn qualified(&self, path: &[Symbol], _span: Span) -> Option<ConstValue> {
        let (_, _, value) =
            self.table
                .lookup_enum_member_interned(self.interner, self.namespace, None, path)?;
        Some(value)
    }
}
