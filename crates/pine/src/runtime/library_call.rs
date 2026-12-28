//! Name resolution for imported libraries, ported from `PineRuntimeSession+Libraries.swift`.
//! A library's code runs in its own scope (the import path): its functions, types, enums and
//! constants shadow nothing of the script's and are visible to it only through the alias and only
//! when exported.
//!
//! The session wires the three entry points in — `scoped_function` into `call` (so `alias.fn()` and
//! `alias.Type.new()` resolve), `type_key` into type resolution, and `library_identifier` into
//! `resolve_identifier` (so `alias.constant` and `alias.Enum.member` resolve). The compiled linkage
//! (`LibraryLinkage`) is already built by `Session::new`.

use super::session::{INTERNAL_PREFIX, Session};
use super::types::{RuntimeContext, RuntimeFunction};
use super::value::RuntimeValue;
use crate::syntax::ast::SYNTHETIC;
use crate::syntax::rename;
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};

const SEPARATOR: &str = "::";

impl Session {
    /// Whether the running code reads `name` from the tables keyed by name: the variables, their
    /// histories and the chart's values of a request. The script's code reads all of them. A
    /// library's reads only what `syntax::rename` and the session's own passes named, which no
    /// script can write: any other name it writes is a builtin or one of its own declarations,
    /// none of which are in the tables, so the script's variable of that name is not it.
    pub(crate) fn sees(name: &str, context: &RuntimeContext) -> bool {
        let head = name.split_once('.').map_or(name, |(head, _)| head);
        context.scope.is_none()
            || head.contains(rename::MARK)
            || head.starts_with(INTERNAL_PREFIX)
            || head.starts_with(SYNTHETIC)
    }

    /// The methods called `name` the running code may run: a library's code never one of the
    /// script's.
    pub(crate) fn methods_in_sight<'a>(
        &'a self,
        name: &str,
        context: &RuntimeContext,
    ) -> impl Iterator<Item = &'a RuntimeFunction> + use<'a> {
        let in_library = context.scope.is_some();
        self.methods
            .get(name)
            .into_iter()
            .flatten()
            .filter(move |method| !in_library || method.scope.is_some())
    }

    /// The user function `name` names from where the code is running: the running library's own,
    /// the script's own, or `alias.name` of an imported library.
    pub(crate) fn scoped_function(
        &self,
        name: &str,
        range: SourceRange,
        context: &RuntimeContext,
    ) -> Result<Option<RuntimeFunction>, Diagnostic> {
        Ok(self
            .scoped_function_key(name, range, context)?
            .and_then(|key| self.functions.get(&key).cloned()))
    }

    /// The registry key of the function `name` refers to from the running code, if it is one.
    pub(crate) fn scoped_function_key(
        &self,
        name: &str,
        range: SourceRange,
        context: &RuntimeContext,
    ) -> Result<Option<String>, Diagnostic> {
        if let Some(scope) = &context.scope {
            let own = format!("{scope}{SEPARATOR}{name}");
            if self.functions.contains_key(&own) {
                return Ok(Some(own));
            }
        } else if self.functions.contains_key(name) {
            return Ok(Some(name.to_owned()));
        }
        let Some((path, member)) = self
            .linkage
            .resolve(name, context.scope.as_deref().unwrap_or(""))
        else {
            return Ok(None);
        };
        let key = format!("{path}{SEPARATOR}{member}");
        if !self.functions.contains_key(&key) {
            return Ok(None);
        }
        self.require_export(&member, &path, name, range)?;
        Ok(Some(key))
    }

    /// The registry key of the type `name` refers to from the running code, if it is one.
    pub(crate) fn type_key(
        &self,
        name: &str,
        range: SourceRange,
        context: &RuntimeContext,
    ) -> Result<Option<String>, Diagnostic> {
        if let Some(scope) = &context.scope {
            let own = format!("{scope}{SEPARATOR}{name}");
            if self.types.contains_key(&own) {
                return Ok(Some(own));
            }
        } else if self.types.contains_key(name) {
            return Ok(Some(name.to_owned()));
        }
        let Some((path, member)) = self
            .linkage
            .resolve(name, context.scope.as_deref().unwrap_or(""))
        else {
            return Ok(None);
        };
        let key = format!("{path}{SEPARATOR}{member}");
        if !self.types.contains_key(&key) {
            return Ok(None);
        }
        self.require_export(&member, &path, name, range)?;
        Ok(Some(key))
    }

    /// A constant or enum member a library defines, read from inside it or through an import alias.
    /// None when `name` is neither, so the ordinary lookup carries on.
    pub(crate) fn library_identifier(
        &mut self,
        name: &str,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        if let Some(scope) = context.scope.clone()
            && let Some(value) = self.library_member(name, &scope, range, context)?
        {
            return Ok(Some(value));
        }
        let Some((path, member)) = self
            .linkage
            .resolve(name, context.scope.as_deref().unwrap_or(""))
        else {
            return Ok(None);
        };
        let Some(value) = self.library_member(&member, &path, range, context)? else {
            return Ok(None);
        };
        let root = member.split('.').next().unwrap_or(&member);
        self.require_export(root, &path, name, range)?;
        Ok(Some(value))
    }

    /// A library's constant or enum member, by name, within `path`'s scope.
    fn library_member(
        &mut self,
        name: &str,
        path: &str,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        if let Some(value) = self.library_constant(name, path, range, context)? {
            return Ok(Some(value));
        }
        let Some((enum_name, member)) = name.split_once('.') else {
            return Ok(None);
        };
        let key = format!("{path}{SEPARATOR}{enum_name}");
        let Some(members) = self.enums.get(&key) else {
            return Ok(None);
        };
        if !members.iter().any(|item| item.name == member) {
            return Err(Diagnostic::error(
                "PINE4025",
                DiagnosticCategory::Runtime,
                format!("Enum '{enum_name}' has no member '{member}'."),
                range,
            ));
        }
        Ok(Some(RuntimeValue::String(format!("{key}.{member}"))))
    }

    /// Evaluates a library constant, caching the value. One that holds a reference, in a tuple too,
    /// is never cached: the handle belongs to the state that was running, which would not know the
    /// session still has it.
    fn library_constant(
        &mut self,
        name: &str,
        path: &str,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<Option<RuntimeValue>, Diagnostic> {
        let Some(expression) = self
            .linkage
            .constants
            .get(path)
            .and_then(|constants| constants.get(name))
            .cloned()
        else {
            return Ok(None);
        };
        let key = format!("{path}{SEPARATOR}{name}");
        if let Some(cached) = self.library_constants.get(&key) {
            return Ok(Some(cached.clone()));
        }
        if !self.constants_in_progress.insert(key.clone()) {
            return Err(Diagnostic::error(
                "PINE4032",
                DiagnosticCategory::Runtime,
                format!("Library constant '{name}' is defined in terms of itself."),
                range,
            ));
        }
        let mut inner = context.clone();
        inner.scope = Some(path.to_owned());
        let value = self.eval(&expression, &mut inner);
        self.constants_in_progress.remove(&key);
        let value = value?;
        if value.holds_reference() {
            return Ok(Some(value));
        }
        self.library_constants.insert(key, value.clone());
        Ok(Some(value))
    }

    /// Whether `written` is an exported name of `path`, or a runtime error.
    fn require_export(
        &self,
        member: &str,
        path: &str,
        written: &str,
        range: SourceRange,
    ) -> Result<(), Diagnostic> {
        if self
            .linkage
            .exports
            .get(path)
            .is_some_and(|exports| exports.contains(member))
        {
            Ok(())
        } else {
            Err(Diagnostic::error(
                "PINE4031",
                DiagnosticCategory::Runtime,
                format!("'{written}' is not exported by the library."),
                range,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::program::SymbolInfo;
    use crate::compiler::{self, NoLibraries};
    use crate::syntax::token::Limits;
    use std::collections::HashMap;

    struct MapResolver(HashMap<String, String>);

    impl compiler::LibraryResolver for MapResolver {
        fn source_for_library(&self, path: &str) -> Option<String> {
            self.0.get(path).cloned()
        }
    }

    #[test]
    fn an_import_resolves_and_compiles_the_library() {
        let mut libraries = HashMap::new();
        libraries.insert(
            "user/Math/1".to_owned(),
            "//@version=6\nlibrary(\"Math\")\nexport double(float x) => x * 2\n".to_owned(),
        );
        let resolver = MapResolver(libraries);
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")\nimport user/Math/1 as m\ny = m.double(21)",
            Limits::default(),
            &resolver,
        );
        assert!(
            program
                .diagnostics
                .iter()
                .all(|d| d.severity != crate::DiagnosticSeverity::Error)
        );
        assert_eq!(program.imports.len(), 1);
        assert_eq!(program.imports[0].alias, "m");
        assert!(program.imports[0].library.is_some());
        // The compiled library registers its exported function under the scoped key.
        let session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        assert!(session.functions.contains_key("user/Math/1::double"));
    }

    #[test]
    fn a_missing_library_is_pine3040() {
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")\nimport user/Nope/1",
            Limits::default(),
            &NoLibraries,
        );
        assert!(program.diagnostics.iter().any(|d| d.code == "PINE3040"));
    }
}
