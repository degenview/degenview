//! `Type.new(…)` instantiates a script-defined (or library) type into a `containers::Object`, ported
//! from `PineRuntimeSession+Objects.swift`; `Type.copy(object)` copies one. The session wires
//! [`Session::constructor_call`] into `call`, ahead of the user-function/builtin dispatch.

use std::collections::HashMap;

use super::containers::Object;
use super::session::Session;
use super::types::RuntimeContext;
use super::value::{RefKind, RuntimeValue};
use crate::ValueType;
use crate::check::builtin_overloads;
use crate::outputs::drawings;
use crate::syntax::ast::{Argument, Expression};
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

impl Session {
    /// `Type.new(…)` or `Type.copy(object)`. None when `name` does not mean a declared type's: above
    /// the declaration of a `type box`, `box.new` is the builtin (`builtin_overloads`).
    pub(crate) fn constructor_call(
        &mut self,
        name: &str,
        arguments: &[Argument],
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        let Some((written, member)) = builtin_overloads::type_call(name) else {
            return Ok(None);
        };
        let Some(type_name) = self.type_key(written, range, context)? else {
            return Ok(None);
        };
        if member == "copy" {
            let value = self.arg_value(arguments, 0, None, context)?;
            return match self.copy_object(&value) {
                Some(copy) => Ok(Some(copy)),
                None => Err(Diagnostic::error(
                    "PINE4018",
                    DiagnosticCategory::Runtime,
                    format!("'{written}.copy' was given no '{written}' to copy."),
                    range,
                )),
            };
        }
        let Some(fields) = self.types.get(&type_name).cloned() else {
            return Ok(None);
        };
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        let mut args = Vec::with_capacity(arguments.len());
        for argument in arguments {
            args.push(drawings::Arg {
                name: argument.name.clone(),
                value: self.eval(&argument.value, context)?,
            });
        }
        let supplied = drawings::bind(&args, &names);
        if let Some(unknown) = supplied.keys().find(|name| !names.contains(&name.as_str())) {
            return Err(Diagnostic::error(
                "PINE4019",
                DiagnosticCategory::Runtime,
                format!("Type '{written}' has no field '{unknown}'."),
                range,
            ));
        }

        // A field's default value belongs to the type's definition scope: a library's, or the script's.
        let library = type_name.split_once("::").map(|(path, _)| path.to_owned());
        let mut values = HashMap::new();
        for field in &fields {
            if let Some(value) = supplied.get(&field.name) {
                values.insert(field.name.clone(), value.clone());
            } else if let Some(initial) = &field.default_value {
                values.insert(
                    field.name.clone(),
                    self.eval_in_library(initial, library.as_deref(), context)?,
                );
            } else if field
                .type_ref
                .as_ref()
                .is_some_and(|reference| reference.kind == ValueType::Bool)
            {
                values.insert(field.name.clone(), RuntimeValue::Bool(false));
            } else {
                values.insert(field.name.clone(), RuntimeValue::Na);
            }
        }

        self.working.next_reference += 1;
        let id = self.working.next_reference;
        self.working.instances.insert(
            id,
            Object {
                type_name,
                fields: values,
            },
        );
        Ok(Some(RuntimeValue::Ref(RefKind::Object, id)))
    }

    /// A new object with the same field values (nested objects are shared); None when `value` is no
    /// object.
    pub(crate) fn copy_object(&mut self, value: &RuntimeValue) -> Option<RuntimeValue> {
        let RuntimeValue::Ref(RefKind::Object, id) = value else {
            return None;
        };
        let object = self.working.instances.get(id).cloned()?;
        self.working.next_reference += 1;
        let copy = self.working.next_reference;
        self.working.instances.insert(copy, object);
        Some(RuntimeValue::Ref(RefKind::Object, copy))
    }

    /// Evaluates `expression`, a default of a type's field or a function's parameter, in the scope
    /// that declares it: `library`'s, or the script's when none.
    pub(crate) fn eval_in_library(
        &mut self,
        expression: &Expression,
        library: Option<&str>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let saved_scope = context.scope.clone();
        context.scope = library.map(str::to_owned);
        let result = self.eval(expression, context);
        context.scope = saved_scope;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::program::SymbolInfo;
    use crate::compiler::{self, NoLibraries};
    use crate::runtime::types::BarFlags;
    use crate::syntax::ast::{Argument, Expression, Literal};
    use crate::syntax::token::{Limits, SourceRange};
    use degenview_market_core::Kline;

    fn bar() -> Kline {
        Kline {
            open_time: 0,
            close_time: 60_000,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 1.0,
        }
    }

    fn literal(number: f64) -> Expression {
        Expression::Literal(Literal::Float(number), SourceRange::ZERO)
    }

    fn argument(value: Expression) -> Argument {
        Argument {
            name: None,
            value,
            name_range: None,
        }
    }

    #[test]
    fn a_type_constructor_instantiates_an_object() {
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")\ntype Point\n    float x\n    float y",
            Limits::default(),
            &NoLibraries,
        );
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        let mut context = RuntimeContext::new(bar(), BarFlags::default());
        let result = session
            .constructor_call(
                "Point.new",
                &[argument(literal(1.0)), argument(literal(2.0))],
                SourceRange::ZERO,
                &mut context,
            )
            .unwrap()
            .unwrap();
        let RuntimeValue::Ref(RefKind::Object, id) = result else {
            panic!("{result:?}");
        };
        let object = &session.working.instances[&id];
        assert_eq!(object.type_name, "Point");
        assert_eq!(object.fields["x"], RuntimeValue::Float(1.0));
        assert_eq!(object.fields["y"], RuntimeValue::Float(2.0));
    }

    #[test]
    fn a_missing_field_is_pine4019() {
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")\ntype Point\n    float x",
            Limits::default(),
            &NoLibraries,
        );
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        let mut context = RuntimeContext::new(bar(), BarFlags::default());
        let error = session
            .constructor_call(
                "Point.new",
                &[Argument {
                    name: Some("z".to_owned()),
                    value: literal(1.0),
                    name_range: None,
                }],
                SourceRange::ZERO,
                &mut context,
            )
            .unwrap_err();
        assert_eq!(error.code, "PINE4019");
    }

    #[test]
    fn a_non_type_name_is_none() {
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")",
            Limits::default(),
            &NoLibraries,
        );
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        let mut context = RuntimeContext::new(bar(), BarFlags::default());
        let result = session
            .constructor_call("plot", &[], SourceRange::ZERO, &mut context)
            .unwrap();
        assert!(result.is_none());
    }
}
