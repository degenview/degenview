use super::*;

#[test]
fn read_source_decodes_utf16_and_strips_utf8_bom() {
    let (_, root) = temp_store("encoding");
    fs::create_dir_all(&root).unwrap();
    let le = root.join("le.mq5");
    let mut bytes = vec![0xFF, 0xFE];
    for unit in "int x = 7;".encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(&le, bytes).unwrap();
    assert_eq!(read_source(&le).as_deref(), Some("int x = 7;"));
    let be = root.join("be.mq5");
    let mut bytes = vec![0xFE, 0xFF];
    for unit in "int y = 8;".encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    fs::write(&be, bytes).unwrap();
    assert_eq!(read_source(&be).as_deref(), Some("int y = 8;"));
    let bom = root.join("bom.mq5");
    fs::write(&bom, b"\xEF\xBB\xBFint z = 9;").unwrap();
    assert_eq!(read_source(&bom).as_deref(), Some("int z = 9;"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn source_hash_is_sha256() {
    assert_eq!(
        hash_source("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

fn temp_store(tag: &str) -> (ScriptStore, PathBuf) {
    let root = std::env::temp_dir().join(format!("degenview-store-{tag}-{}", new_id()));
    let store = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    (store, root)
}

#[test]
fn create_uses_template_and_disambiguates() {
    let (mut store, root) = temp_store("create");
    let first = store
        .create("Alpha", ScriptType::Indicator, None, true)
        .unwrap();
    assert_eq!(
        first.source,
        "//@version=6\nindicator(\"Alpha\", overlay=true)\nplot(close)\n"
    );
    let second = store
        .create("alpha", ScriptType::Strategy, None, true)
        .unwrap();
    assert_eq!(second.name, "alpha 2");
    assert!(matches!(
        store.create("ALPHA", ScriptType::Indicator, None, false),
        Err(ScriptStoreError::NameConflict)
    ));
    assert_eq!(store.all_scripts().unwrap().len(), 2);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn save_updates_type_from_declaration_and_records_revisions() {
    let (mut store, root) = temp_store("save");
    let script = store
        .create("S", ScriptType::Indicator, None, true)
        .unwrap();
    let saved = store
        .save(&script.id, "//@version=6\nstrategy(\"S\")\n")
        .unwrap();
    assert_eq!(saved.script_type, ScriptType::Strategy);
    assert_eq!(
        saved.compile_record.as_ref().unwrap().compiler_version,
        COMPILER_VERSION
    );
    // Mid-edit source with no declaration keeps the old type.
    let kept = store.save(&script.id, "plot(close)\n").unwrap();
    assert_eq!(kept.script_type, ScriptType::Strategy);
    assert_eq!(store.revisions(&script.id).unwrap().len(), 2);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn save_ends_the_file_in_a_newline() {
    let (mut store, root) = temp_store("newline");
    let script = store
        .create("N", ScriptType::Indicator, None, true)
        .unwrap();
    let saved = store
        .save(&script.id, "//@version=6\nindicator(\"N\")\nplot(close)")
        .unwrap();
    assert!(saved.source.ends_with("plot(close)\n"));
    let path = store.file_path(&script.id).unwrap().unwrap();
    assert!(fs::read_to_string(path).unwrap().ends_with("plot(close)\n"));
    // Already terminated, extra blank lines and empty source are left alone.
    assert_eq!(with_trailing_newline("a\n"), "a\n");
    assert_eq!(with_trailing_newline("a\n\n"), "a\n\n");
    assert_eq!(with_trailing_newline(""), "");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn rename_duplicate_favorite_and_draft_round_trip() {
    let (mut store, root) = temp_store("crud");
    let script = store
        .create("One", ScriptType::Indicator, None, true)
        .unwrap();
    let renamed = store.rename(&script.id, "Two").unwrap();
    assert_eq!(renamed.name, "Two");
    assert_eq!(renamed.id, script.id);
    assert!(root.join("Scripts/Two.pine").exists());
    assert!(!root.join("Scripts/One.pine").exists());
    // Case-only rename.
    assert_eq!(store.rename(&script.id, "TWO").unwrap().name, "TWO");

    let copy = store.duplicate(&script.id).unwrap();
    assert_eq!(copy.name, "TWO copy");
    assert!(!copy.is_favorite);
    assert_ne!(copy.id, script.id);

    store.set_favorite(&script.id, true).unwrap();
    let draft = ScriptDraft {
        script_id: script.id.clone(),
        source: "draft".into(),
        modified_at_ms: 5,
        based_on_revision_id: None,
    };
    store.save_draft(&draft).unwrap();
    assert_eq!(store.draft(&script.id).unwrap(), Some(draft));

    // A fresh store over the same folders sees the same ids and the favorite.
    let mut again = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    let all = again.all_scripts().unwrap();
    let loaded = all.iter().find(|s| s.id == script.id).expect("same id");
    assert!(loaded.is_favorite);
    assert_eq!(loaded.name, "TWO");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn external_files_appear_and_stale_compile_records_drop() {
    let (mut store, root) = temp_store("external");
    let script = store
        .create("Ext", ScriptType::Indicator, None, true)
        .unwrap();
    store
        .save(
            &script.id,
            "//@version=6\nindicator(\"Ext\")\nplot(close)\n",
        )
        .unwrap();
    fs::write(
        root.join("Scripts/Ext.pine"),
        "//@version=6\nindicator(\"Ext\")\nplot(open)\n",
    )
    .unwrap();
    fs::write(
        root.join("Scripts/Outside.pine"),
        "//@version=6\nlibrary(\"Outside\")\n",
    )
    .unwrap();
    let all = store.all_scripts().unwrap();
    assert_eq!(all.len(), 2);
    assert!(
        all.iter()
            .find(|s| s.id == script.id)
            .unwrap()
            .compile_record
            .is_none()
    );
    let outside = all.iter().find(|s| s.name == "Outside").unwrap();
    assert_eq!(outside.script_type, ScriptType::Library);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_folder_imports_whole_and_leaves_the_originals() {
    let (mut store, root) = temp_store("folder");
    let source = root.join("swift");
    fs::create_dir_all(&source).unwrap();
    fs::write(
        source.join("One.pine"),
        "//@version=6\nindicator(\"One\")\n",
    )
    .unwrap();
    fs::write(source.join("Two.pine"), "//@version=6\nlibrary(\"Two\")\n").unwrap();
    fs::write(source.join("notes.txt"), "ignored").unwrap();
    assert_eq!(store.import_folder(&source).unwrap(), 2);
    let all = store.all_scripts().unwrap();
    assert_eq!(all.len(), 2);
    assert!(source.join("One.pine").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn import_and_delete() {
    let (mut store, root) = temp_store("import");
    let outside = root.join("incoming.pine");
    fs::create_dir_all(&root).unwrap();
    fs::write(&outside, "//@version=6\nstrategy(\"x\")\n").unwrap();
    let imported = store.import_file(&outside).unwrap();
    assert_eq!(imported.name, "incoming");
    assert_eq!(imported.script_type, ScriptType::Strategy);
    let binary = root.join("bad.pine");
    fs::write(&binary, [0xff, 0xfe, 0x41]).unwrap();
    // Latin-1 fallback still reads it.
    assert!(store.import_file(&binary).is_ok());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_save_is_refused_when_the_file_changed_outside_since_it_was_read() {
    let (mut store, dir) = temp_store("checked-save");
    let script = store
        .create("Checked", ScriptType::Indicator, None, false)
        .unwrap();
    let read = store.script(&script.id).unwrap().unwrap().source;
    let path = store.file_path(&script.id).unwrap().unwrap();
    // Unchanged: saves.
    let saved = store
        .save_if_unchanged(&script.id, "//@version=6\nindicator(\"A\")\n", &read)
        .unwrap();
    // Another tool rewrites the file.
    fs::write(&path, "//@version=6\nindicator(\"Outside\")\n").unwrap();
    let refused = store.save_if_unchanged(&script.id, "mine\n", &saved.source);
    assert!(matches!(refused, Err(ScriptStoreError::ChangedOnDisk)));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "//@version=6\nindicator(\"Outside\")\n",
        "the outside edit is untouched"
    );
    // A plain save still overwrites, as when the person chose to keep their version.
    store.save(&script.id, "mine\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine\n");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_rewrite_changes_the_files_stamp_and_a_missing_file_has_none() {
    let (mut store, dir) = temp_store("stamp");
    let script = store
        .create("Stamped", ScriptType::Indicator, None, false)
        .unwrap();
    let before = store.file_stamp(&script.id).unwrap();
    assert_eq!(before, store.file_stamp(&script.id).unwrap());
    let path = store.file_path(&script.id).unwrap().unwrap();
    fs::write(
        &path,
        "a much longer text than the template had before\n".repeat(20),
    )
    .unwrap();
    assert_ne!(before, store.file_stamp(&script.id).unwrap());
    assert!(store.file_stamp("no-such-script").is_none());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn every_way_a_name_comes_in_makes_a_file_every_system_accepts() {
    let (mut store, root) = temp_store("portable-names");
    let created = store
        .create("RSI | MACD?", ScriptType::Indicator, None, false)
        .unwrap();
    assert_eq!(created.name, "RSI - MACD-");
    // Another spelling of the same stored name is taken.
    assert!(matches!(
        store.create("RSI : MACD*", ScriptType::Indicator, None, false),
        Err(ScriptStoreError::NameConflict)
    ));
    assert_eq!(store.rename(&created.id, "CON").unwrap().name, "Script CON");

    let id = ScriptStore::fresh_id();
    let adopted = store
        .adopt(&id, "from: elsewhere", "plot(close)\n", false)
        .unwrap();
    assert_eq!(adopted.name, "from- elsewhere");
    // A name that leads out of the library stays inside it.
    let escaped = store
        .adopt(&ScriptStore::fresh_id(), "../evil", "plot(close)\n", false)
        .unwrap();
    assert!(
        root.join(format!("Scripts/{}.pine", escaped.name))
            .is_file()
    );
    assert!(!root.join("evil.pine").exists());
    store
        .update_from_remote(&id, "a/b", "plot(open)\n", false)
        .unwrap();
    assert_eq!(store.script(&id).unwrap().unwrap().name, "a-b");
    assert!(root.join("Scripts/a-b.pine").is_file());
    let _ = std::fs::remove_dir_all(root);
}

/// A file an older version or another tool named stays as it is until it is renamed.
#[cfg(not(windows))]
#[test]
fn a_file_already_named_otherwise_keeps_its_name() {
    let (mut store, root) = temp_store("old-names");
    std::fs::create_dir_all(root.join("Scripts")).unwrap();
    std::fs::write(root.join("Scripts/A | B.pine"), "plot(close)\n").unwrap();
    let found = store.all_scripts().unwrap().remove(0);
    assert_eq!(found.name, "A | B");
    store.save(&found.id, "plot(open)\n").unwrap();
    // Neither an unchanged name nor the same name from another computer renames it.
    store.rename(&found.id, "A | B").unwrap();
    store
        .update_from_remote(&found.id, "A | B", "plot(high)\n", true)
        .unwrap();
    assert!(root.join("Scripts/A | B.pine").is_file());
    // A copy of it is a new file, so it takes a name every system accepts.
    assert_eq!(store.duplicate(&found.id).unwrap().name, "A - B copy");
    let _ = std::fs::remove_dir_all(root);
}

/// Numbering a name that is as long as names get has to make room for the number.
#[test]
fn two_long_names_are_told_apart_by_their_numbers() {
    let (mut store, root) = temp_store("long-names");
    let long = "x".repeat(200);
    let first = store
        .create(&long, ScriptType::Indicator, None, true)
        .unwrap();
    let second = store
        .create("short", ScriptType::Indicator, None, true)
        .unwrap();
    store
        .update_from_remote(&second.id, &long, &first.source, false)
        .unwrap();
    let renamed = store.script(&second.id).unwrap().unwrap().name;
    assert!(renamed.ends_with(" 2") && renamed.len() == 200, "{renamed}");
    let _ = std::fs::remove_dir_all(root);
}

/// The filesystem decides which spellings are one file: APFS takes a precomposed and a decomposed
/// accent for the same, whatever their letters compare as. A new script must not replace either.
#[test]
fn a_new_script_never_replaces_a_file_spelt_another_way() {
    let (mut store, root) = temp_store("spellings");
    let folder = root.join("Scripts");
    std::fs::create_dir_all(&folder).unwrap();
    let existing = folder.join("Cafe\u{301}.pine");
    std::fs::write(&existing, "// mine\n").unwrap();
    let created = store
        .create(
            "Caf\u{e9}",
            ScriptType::Indicator,
            Some("// theirs\n"),
            true,
        )
        .unwrap();
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "// mine\n");
    assert_eq!(store.all_scripts().unwrap().len(), 2, "{}", created.name);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn claiming_a_name_never_takes_a_file_that_is_there() {
    let (store, root) = temp_store("claim");
    let folder = root.join("Scripts");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Mine.pine"), "// mine\n").unwrap();
    // Even when the list of names in use does not know of it.
    assert!(matches!(
        store.claim(
            "Mine",
            Default::default(),
            false,
            ScriptLanguage::Pine,
            ScriptType::Indicator,
        ),
        Err(ScriptStoreError::NameConflict)
    ));
    assert_eq!(
        store
            .claim(
                "Mine",
                Default::default(),
                true,
                ScriptLanguage::Pine,
                ScriptType::Indicator,
            )
            .unwrap(),
        "Mine 2"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("Mine.pine")).unwrap(),
        "// mine\n"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Pine Studio keeps one store open while the chart's indicator picker stars through another:
/// saving or renaming from the older one must not take the star back.
#[test]
fn a_store_that_has_not_rescanned_keeps_a_star_set_elsewhere() {
    let (mut studio, root) = temp_store("stale-star");
    let script = studio
        .create("Starred", ScriptType::Indicator, None, true)
        .unwrap();
    let mut picker = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    picker.set_favorite(&script.id, true).unwrap();

    studio
        .save(&script.id, "indicator(\"x\")\nplot(open)\n")
        .unwrap();
    assert!(studio.script(&script.id).unwrap().unwrap().is_favorite);

    picker.set_favorite(&script.id, false).unwrap();
    studio.rename(&script.id, "Renamed").unwrap();
    assert!(!studio.script(&script.id).unwrap().unwrap().is_favorite);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mql_script_saves_as_mq5_compiles_and_rescans() {
    let (mut store, root) = temp_store("mql");
    let script = store
        .create_with_language(
            "Average",
            ScriptType::Indicator,
            ScriptLanguage::Mql5,
            None,
            true,
        )
        .unwrap();
    assert_eq!(script.language, ScriptLanguage::Mql5);
    let path = store.file_path(&script.id).unwrap().unwrap();
    assert!(path.extension().is_some_and(|ext| ext == "mq5"));
    let valid = r#"#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
double Out[];
int OnInit() { SetIndexBuffer(0, Out, INDICATOR_DATA); return INIT_SUCCEEDED; }
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    for(int i = 0; i < rates_total; i++) Out[i] = close[i];
    return rates_total;
}
"#;
    let saved = store.save(&script.id, valid).unwrap();
    assert_eq!(saved.language, ScriptLanguage::Mql5);
    assert_eq!(saved.script_type, ScriptType::Indicator);
    let record = saved.compile_record.as_ref().unwrap();
    assert_eq!(record.compiler_version, MQL_COMPILER_VERSION);
    assert_eq!(record.status, CompileStatus::Valid);
    assert!(record.diagnostics.is_empty());

    let broken = store.save(&script.id, "int Broken( {\n").unwrap();
    assert_eq!(
        broken.compile_record.as_ref().unwrap().status,
        CompileStatus::Error
    );
    assert!(
        broken
            .compile_record
            .as_ref()
            .unwrap()
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("MQL"))
    );

    let copy = store.duplicate(&script.id).unwrap();
    assert_eq!(copy.language, ScriptLanguage::Mql5);
    let copy_path = store.file_path(&copy.id).unwrap().unwrap();
    assert!(copy_path.extension().is_some_and(|ext| ext == "mq5"));

    let mut reopened = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    let listed = reopened.all_scripts().unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|s| s.language == ScriptLanguage::Mql5));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn mql_templates_compile_and_diagnostics_keep_their_lines() {
    let (mut store, root) = temp_store("mql-template");
    let script = store
        .create_with_language(
            "Template",
            ScriptType::Indicator,
            ScriptLanguage::Mql5,
            None,
            true,
        )
        .unwrap();
    let saved = store.save(&script.id, &script.source).unwrap();
    assert_eq!(
        saved.compile_record.as_ref().unwrap().status,
        CompileStatus::Valid
    );
    let bad = store
        .save(
            &script.id,
            "#property indicator_chart_window\nint OnInit() {\n  int x = ;\n}\n",
        )
        .unwrap();
    let diagnostic = bad
        .compile_record
        .as_ref()
        .unwrap()
        .diagnostics
        .iter()
        .find(|d| d.severity == DiagnosticSeverity::Error)
        .unwrap();
    assert!(diagnostic.code.starts_with("MQL2"), "{}", diagnostic.code);
    assert!(
        diagnostic.range.start.line >= 3,
        "{:?}",
        diagnostic.range.start
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn mql_includes_resolve_from_the_library_folder() {
    let (mut store, root) = temp_store("mql-include");
    fs::create_dir_all(store.scripts_dir()).unwrap();
    fs::write(
        store.scripts_dir().join("helpers.mqh"),
        "double DoubleValue(int x) { return x * 2.0; }\n",
    )
    .unwrap();
    let script = store
        .create_with_language(
            "Include use",
            ScriptType::Indicator,
            ScriptLanguage::Mql5,
            None,
            true,
        )
        .unwrap();
    let included = store
        .save(&script.id, "#property indicator_chart_window\n#include \"helpers.mqh\"\nint OnInit() { double v = DoubleValue(2); return v == 4.0 ? INIT_SUCCEEDED : INIT_FAILED; }\nint OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])\n{\n  return rates_total;\n}\n")
        .unwrap();
    assert_eq!(
        included.compile_record.as_ref().unwrap().status,
        CompileStatus::Valid,
        "{:?}",
        included.compile_record.as_ref().unwrap().diagnostics
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn mql_libraries_are_mqh_files_and_resolve_in_includes() {
    let (mut store, root) = temp_store("mql-library");
    let library = store
        .create_with_language(
            "Helpers",
            ScriptType::Library,
            ScriptLanguage::Mql5,
            Some("double DoubleValue(int x) { return x * 2.0; }\n"),
            false,
        )
        .unwrap();
    assert_eq!(library.script_type, ScriptType::Library);
    assert_eq!(library.language, ScriptLanguage::Mql5);
    let path = store.file_path(&library.id).unwrap().unwrap();
    assert!(path.extension().is_some_and(|ext| ext == "mqh"), "{path:?}");
    let saved = store.save(&library.id, &library.source).unwrap();
    assert_eq!(
        saved.compile_record.as_ref().unwrap().status,
        CompileStatus::Valid
    );

    let indicator = store
        .create_with_language(
            "Uses helper",
            ScriptType::Indicator,
            ScriptLanguage::Mql5,
            None,
            true,
        )
        .unwrap();
    let included = store
        .save(
            &indicator.id,
            "#property indicator_chart_window\n#include \"Helpers.mqh\"\nint OnInit() { double v = DoubleValue(2); return v == 4.0 ? INIT_SUCCEEDED : INIT_FAILED; }\nint OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])\n{\n  return rates_total;\n}\n",
        )
        .unwrap();
    assert_eq!(
        included.compile_record.as_ref().unwrap().status,
        CompileStatus::Valid,
        "{:?}",
        included.compile_record.as_ref().unwrap().diagnostics
    );

    let mut reopened = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    let listed = reopened.all_scripts().unwrap();
    let found = listed
        .iter()
        .find(|script| script.id == library.id)
        .unwrap();
    assert_eq!(found.script_type, ScriptType::Library);
    assert_eq!(found.language, ScriptLanguage::Mql5);

    // Sync can adopt and update a `.mqh` library and convert its extension with its type.
    let synced = store
        .adopt_synced(
            &ScriptStore::fresh_id(),
            "Remote Helpers",
            "double Other(int x) { return x; }\n",
            false,
            ScriptLanguage::Mql5,
            ScriptType::Library,
        )
        .unwrap();
    let synced_path = store.file_path(&synced.id).unwrap().unwrap();
    assert!(synced_path.extension().is_some_and(|ext| ext == "mqh"));
    store
        .update_from_remote_synced(
            &synced.id,
            "Remote Helpers",
            "double Other(int x) { return x + 1; }\n",
            false,
            ScriptLanguage::Mql5,
            ScriptType::Indicator,
        )
        .unwrap();
    let updated_path = store.file_path(&synced.id).unwrap().unwrap();
    assert!(updated_path.extension().is_some_and(|ext| ext == "mq5"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn only_a_save_that_can_run_is_noted_for_the_charts() {
    let (mut store, root) = temp_store("saved");
    let script = store
        .create("Noted", ScriptType::Indicator, None, true)
        .unwrap();
    let good = "//@version=6\nindicator(\"Noted\")\nplot(open)\n";
    store.save(&script.id, good).unwrap();
    store
        .save(&script.id, "//@version=6\nindicator(\"Noted\")\nplot(\n")
        .unwrap();
    // Other tests save too: only this script's note counts.
    let noted: Vec<_> = saved::take()
        .into_iter()
        .filter(|saved| saved.id == script.id)
        .collect();
    assert_eq!(noted.len(), 1);
    assert_eq!(noted[0].source, good);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_loaded_chart_is_offered_the_newest_text_that_compiles() {
    let (mut store, root) = temp_store("current");
    let script = store
        .create("Current", ScriptType::Indicator, None, true)
        .unwrap();
    assert_eq!(saved::current(&script.id).unwrap().source, script.source);
    let good = "//@version=6\nindicator(\"Current\")\nplot(open)\n";
    store.save(&script.id, good).unwrap();
    store
        .save(&script.id, "//@version=6\nindicator(\"Current\")\nplot(\n")
        .unwrap();
    assert_eq!(saved::current(&script.id).unwrap().source, good);

    store.delete(&script.id).unwrap();
    assert_eq!(saved::current(&script.id), None);
    let _ = fs::remove_dir_all(root);
}
