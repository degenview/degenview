//! What a script declares, known without running it: its title, whether it draws over the price,
//! its inputs and the chart points they name. [`Declarations`] keeps it for each script on a chart,
//! compiled once and kept until the instance goes, its source changes or the script libraries it
//! compiles against do.

use crate::host::mql::inputs as mql_inputs;
use crate::model::pine::script::ScriptLanguage;
use crate::store::scripts::registry::LibraryRegistry;
use degenview_pine::compiler;
use degenview_pine::compiler::program::InputSchema;
use degenview_pine::inputs::points::{self, PointInput};
use degenview_pine::syntax::token::Limits;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Default)]
pub struct ScriptDeclaration {
    /// The `indicator()` / `strategy()` title, when it has one.
    pub title: Option<String>,
    /// `shorttitle`: what the legend calls the script, when it gives one.
    pub short_title: Option<String>,
    /// `format` and `precision`: how the script's values are written.
    pub format: Option<String>,
    pub precision: Option<i64>,
    pub overlay: bool,
    pub schema: InputSchema,
    pub points: Vec<PointInput>,
    /// Whether the script compiles. One that does not has nothing to ask for.
    pub valid: bool,
}

impl ScriptDeclaration {
    pub fn of(source: &str, language: ScriptLanguage) -> Self {
        match language {
            ScriptLanguage::Pine => pine_declaration(source),
            ScriptLanguage::Mql5 => mql_declaration(source),
        }
    }
}

fn pine_declaration(source: &str) -> ScriptDeclaration {
    let program = compiler::compile(source, Limits::default(), &LibraryRegistry);
    let valid = program.is_valid();
    let named = |title: &str| Some(title.trim().to_owned()).filter(|title| !title.is_empty());
    let declared = &program.declaration;
    ScriptDeclaration {
        title: named(&declared.title),
        short_title: declared.short_title.as_deref().and_then(named),
        format: declared.format.clone(),
        precision: declared.precision,
        overlay: declared.overlay,
        points: points::points(&program.input_schema),
        schema: program.input_schema,
        valid,
    }
}

fn mql_declaration(source: &str) -> ScriptDeclaration {
    let parsed = degenview_mql::parse(source, &degenview_mql::ParseOptions::default());
    let checked = parsed.check();
    let valid = !parsed
        .diagnostics
        .iter()
        .chain(checked.diagnostics.iter())
        .any(|diagnostic| diagnostic.severity == degenview_mql::Severity::Error);
    let lowered = degenview_mql::lower(checked.program);
    let metadata = &lowered.indicator;
    let named = |title: &str| Some(title.trim().to_owned()).filter(|title| !title.is_empty());
    ScriptDeclaration {
        title: named(&metadata.short_name),
        short_title: None,
        format: None,
        precision: metadata.digits.map(i64::from),
        overlay: metadata.chart_window && !metadata.separate_window,
        points: Vec::new(),
        schema: mql_inputs::schema(metadata),
        valid,
    }
}

/// The declarations of the scripts on one chart, against one state of the libraries.
#[derive(Default)]
pub struct Declarations(RefCell<Compiled>);

#[derive(Default)]
struct Compiled {
    libraries: u64,
    /// What each instance was last found to declare, with the text it was found in.
    by_instance: HashMap<u64, (String, ScriptLanguage, Arc<ScriptDeclaration>)>,
}

impl Declarations {
    /// What the script of instance `id` declares. The legend asks every frame, so the text is
    /// compared with the last one of the instance, which costs far less than hashing it.
    pub fn of_instance(
        &self,
        id: u64,
        source: &str,
        language: ScriptLanguage,
    ) -> Arc<ScriptDeclaration> {
        let libraries = LibraryRegistry::revision();
        let mut compiled = self.0.borrow_mut();
        if compiled.libraries != libraries {
            compiled.libraries = libraries;
            compiled.by_instance.clear();
        }
        if let Some((text, cached_language, declared)) = compiled.by_instance.get(&id)
            && text == source
            && *cached_language == language
        {
            return Arc::clone(declared);
        }
        let declared = Arc::new(ScriptDeclaration::of(source, language));
        compiled
            .by_instance
            .insert(id, (source.to_owned(), language, Arc::clone(&declared)));
        declared
    }

    /// How many instances something is kept for.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0.borrow().by_instance.len()
    }

    /// Forgets the instances `stays` says no to.
    pub fn retain(&self, stays: impl Fn(u64) -> bool) {
        self.0.borrow_mut().by_instance.retain(|id, _| stays(*id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pine::script::{LocalScript, ScriptType};

    #[test]
    fn a_script_is_compiled_again_once_the_libraries_change() {
        let declarations = Declarations::default();
        let source = "//@version=6\nindicator(\"T\")\nimport me/DeclarationCacheLib/1 as lib\n\
                      plot(lib.one())";
        let before = declarations.of_instance(1, source, ScriptLanguage::Pine);
        assert!(!before.valid, "the library is not there yet");
        LibraryRegistry::publish(&[LocalScript {
            id: "declaration-cache-lib".into(),
            name: "DeclarationCacheLib".into(),
            script_type: ScriptType::Library,
            language: crate::model::pine::script::ScriptLanguage::Pine,
            source: "//@version=6\nlibrary(\"DeclarationCacheLib\")\nexport one() =>\n    1\n"
                .into(),
            latest_revision_id: None,
            created_at_ms: 0,
            modified_at_ms: 0,
            is_favorite: false,
            compile_record: None,
        }]);
        assert!(!Arc::ptr_eq(
            &before,
            &declarations.of_instance(1, source, ScriptLanguage::Pine)
        ));
    }

    #[test]
    fn an_instance_follows_its_source() {
        let declarations = Declarations::default();
        let one = "//@version=6\nindicator(\"One\")\nplot(close)";
        let two = "//@version=6\nindicator(\"Two\")\nplot(close)";
        let libraries = LibraryRegistry::revision();
        let first = declarations.of_instance(1, one, ScriptLanguage::Pine);
        let again = declarations.of_instance(1, one, ScriptLanguage::Pine);
        // Another test publishing a library in between compiles everything again, rightly.
        if LibraryRegistry::revision() == libraries {
            assert!(Arc::ptr_eq(&first, &again));
        }
        assert_eq!(
            declarations
                .of_instance(1, two, ScriptLanguage::Pine)
                .title
                .as_deref(),
            Some("Two")
        );
        assert_eq!(first.title.as_deref(), Some("One"));
    }

    #[test]
    fn a_forgotten_instance_and_a_replaced_source_are_released() {
        let declarations = Declarations::default();
        let one = "//@version=6\nindicator(\"One\")\nplot(close)";
        let two = "//@version=6\nindicator(\"Two\")\nplot(close)";
        let replaced = Arc::downgrade(&declarations.of_instance(1, one, ScriptLanguage::Pine));
        let removed = Arc::downgrade(&declarations.of_instance(2, one, ScriptLanguage::Pine));
        let kept = declarations.of_instance(1, two, ScriptLanguage::Pine);
        assert!(replaced.upgrade().is_none());
        declarations.retain(|id| id == 1);
        assert!(removed.upgrade().is_none());
        assert_eq!(Arc::strong_count(&kept), 2);
    }
}
