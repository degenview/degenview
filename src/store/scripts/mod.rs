//! The persistence authority for user-authored scripts, ported from `ScriptStore.swift`.
//!
//! Each script is a plain `<name>.pine` file in `scripts_dir`, so it can be opened, edited or
//! backed up with any tool. Everything a `.pine` file can't carry — the stable id charts
//! reference, favorite flag, revisions, draft, compile cache — lives beside it in
//! `meta_root/<id>/`. A file finds its id through an extended attribute (which survives Finder
//! renames and moves) and falls back to `index.json` (id → file name) for editors whose atomic
//! saves drop extended attributes.

pub mod registry;
pub mod saved;

use crate::clock::now_ms;
use crate::i18n::tr;
use crate::model::pine::script::{
    CompileStatus, LocalScript, SavedScript, ScriptCompileRecord, ScriptDraft, ScriptId,
    ScriptLanguage, ScriptType, ScriptVersion,
};
use crate::model::pine::script_name::{self, EmptyName, FILE_EXTENSION};
use degenview_pine::compiler;
use degenview_pine::syntax::token::{
    Diagnostic, DiagnosticCategory, DiagnosticSeverity, Limits, SourcePosition, SourceRange,
};
use registry::LibraryRegistry;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const COMPILER_VERSION: &str = "pine-local-15";
pub const MQL_COMPILER_VERSION: &str = "mql-local-1";
#[cfg(target_os = "macos")]
pub const ID_ATTRIBUTE: &str = "es.nico.degenview.script-id";
const MAX_REVISIONS: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum ScriptStoreError {
    #[error("The script no longer exists.")]
    MissingScript,
    #[error("A script with that name already exists.")]
    NameConflict,
    #[error("The file isn't a readable text file.")]
    UnreadableFile,
    /// The file was edited outside the app since the app last read it, so saving would overwrite
    /// that edit.
    #[error("The file changed outside the app.")]
    ChangedOnDisk,
    #[error(transparent)]
    Name(#[from] EmptyName),
    #[error("{}", tr!("The script’s file would land outside the library."))]
    OutsideLibrary,
    #[error("{0}")]
    Io(String),
}

impl From<std::io::Error> for ScriptStoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

type Result<T> = std::result::Result<T, ScriptStoreError>;

/// Everything about a script except its name and source, which the `.pine` file owns.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: ScriptId,
    #[serde(rename = "type")]
    script_type: ScriptType,
    #[serde(default)]
    language: ScriptLanguage,
    latest_revision_id: Option<String>,
    created_at_ms: i64,
    modified_at_ms: i64,
    is_favorite: bool,
    compile_record: Option<ScriptCompileRecord>,
}

impl Record {
    fn of(script: &LocalScript) -> Self {
        Self {
            id: script.id.clone(),
            script_type: script.script_type,
            language: script.language,
            latest_revision_id: script.latest_revision_id.clone(),
            created_at_ms: script.created_at_ms,
            modified_at_ms: script.modified_at_ms,
            is_favorite: script.is_favorite,
            compile_record: script.compile_record.clone(),
        }
    }

    fn script(self, name: String, source: String) -> LocalScript {
        LocalScript {
            id: self.id,
            name,
            script_type: self.script_type,
            language: self.language,
            source,
            latest_revision_id: self.latest_revision_id,
            created_at_ms: self.created_at_ms,
            modified_at_ms: self.modified_at_ms,
            is_favorite: self.is_favorite,
            compile_record: self.compile_record,
        }
    }
}

/// What tells that a file was rewritten without reading it: when, and how long.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileStamp {
    modified_ms: i64,
    len: u64,
}

#[cfg(test)]
impl FileStamp {
    pub fn for_test(modified_ms: i64, len: u64) -> Self {
        Self { modified_ms, len }
    }
}

pub struct ScriptStore {
    scripts_dir: PathBuf,
    meta_root: PathBuf,
    metadata: HashMap<ScriptId, LocalScript>,
    /// Script id → file name inside `scripts_dir`; persisted as `index.json`.
    file_names: HashMap<ScriptId, String>,
    loaded: bool,
}

impl ScriptStore {
    /// The folder scripts and their `.mqh` include files live in.
    pub fn scripts_dir(&self) -> &Path {
        &self.scripts_dir
    }

    pub fn new(scripts_dir: PathBuf, meta_root: PathBuf) -> Self {
        Self {
            scripts_dir,
            meta_root,
            metadata: HashMap::new(),
            file_names: HashMap::new(),
            loaded: false,
        }
    }

    /// The store under the app's data directory.
    pub fn default_location() -> Option<Self> {
        let base = crate::paths::data_dir()?;
        Some(Self::new(base.join("Scripts"), base.join("ScriptMetadata")))
    }

    /// Always rescans the folder, so files added, edited or renamed outside the app show up.
    /// Newest first.
    pub fn all_scripts(&mut self) -> Result<Vec<LocalScript>> {
        self.rescan()?;
        let mut scripts: Vec<LocalScript> = self.metadata.values().cloned().collect();
        scripts.sort_by(|a, b| {
            b.modified_at_ms
                .cmp(&a.modified_at_ms)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(scripts)
    }

    pub fn script(&mut self, id: &str) -> Result<Option<LocalScript>> {
        self.rescan()?;
        Ok(self.metadata.get(id).cloned())
    }

    /// Creates a script. With `disambiguating` a taken name becomes "name 2"; without it a taken
    /// name is a `NameConflict`.
    pub fn create(
        &mut self,
        requested: &str,
        script_type: ScriptType,
        source: Option<&str>,
        disambiguating: bool,
    ) -> Result<LocalScript> {
        self.create_with_language(
            requested,
            script_type,
            ScriptLanguage::Pine,
            source,
            disambiguating,
        )
    }

    /// Creates a script in the requested language (`.pine` or `.mq5`).
    pub fn create_with_language(
        &mut self,
        requested: &str,
        script_type: ScriptType,
        language: ScriptLanguage,
        source: Option<&str>,
        disambiguating: bool,
    ) -> Result<LocalScript> {
        self.load_if_needed()?;
        let base = script_name::portable(requested)?;
        if !disambiguating && self.is_name_taken(&base, None) {
            return Err(ScriptStoreError::NameConflict);
        }
        let name = self.claim(
            &base,
            self.taken_names(None),
            disambiguating,
            language,
            script_type,
        )?;
        let now = now_ms();
        let id = new_id();
        let script = LocalScript {
            id: id.clone(),
            source: source
                .map(str::to_owned)
                .unwrap_or_else(|| template_for(language, script_type, &name)),
            name,
            script_type,
            language,
            latest_revision_id: None,
            created_at_ms: now,
            modified_at_ms: now,
            is_favorite: false,
            compile_record: None,
        };
        self.write_claimed(&id, &script.name, language, script_type, &script.source)?;
        self.write_record(&Record::of(&script))?;
        self.metadata.insert(id, script.clone());
        self.save_index()?;
        self.publish();
        Ok(script)
    }

    /// Adds a script that already has an identity because it came from another Mac. A taken
    /// name becomes "name 2". The source is saved through the normal path, so it is compiled and
    /// gets a revision like any other save.
    #[allow(dead_code)]
    pub fn adopt(
        &mut self,
        id: &str,
        requested: &str,
        source: &str,
        favorite: bool,
    ) -> Result<LocalScript> {
        self.adopt_with_language(id, requested, source, favorite, ScriptLanguage::Pine)
    }

    #[allow(dead_code)]
    pub fn adopt_with_language(
        &mut self,
        id: &str,
        requested: &str,
        source: &str,
        favorite: bool,
        language: ScriptLanguage,
    ) -> Result<LocalScript> {
        self.adopt_synced(
            id,
            requested,
            source,
            favorite,
            language,
            declared_type_for(source, language),
        )
    }

    /// Adopts a script with the type carried by sync (`.mqh` libraries are MQL5 libraries).
    pub fn adopt_synced(
        &mut self,
        id: &str,
        requested: &str,
        source: &str,
        favorite: bool,
        language: ScriptLanguage,
        script_type: ScriptType,
    ) -> Result<LocalScript> {
        self.load_if_needed()?;
        if self.metadata.contains_key(id) {
            return Err(ScriptStoreError::NameConflict);
        }
        let base = script_name::portable(requested)?;
        let script_type = if language == ScriptLanguage::Pine {
            declared_type_for(source, language)
        } else {
            script_type
        };
        let name = self.claim(&base, self.taken_names(None), true, language, script_type)?;
        let now = now_ms();
        let script = LocalScript {
            id: id.to_owned(),
            name,
            script_type,
            language,
            source: with_trailing_newline(source),
            latest_revision_id: None,
            created_at_ms: now,
            modified_at_ms: now,
            is_favorite: favorite,
            compile_record: None,
        };
        self.write_claimed(id, &script.name, language, script_type, &script.source)?;
        self.write_record(&Record::of(&script))?;
        self.metadata.insert(id.to_owned(), script);
        self.save_index()?;
        self.save(id, source)
    }

    /// Brings an existing script in line with another Mac's version: name, source, favorite.
    /// A name that is taken here by a different script becomes "name 2" rather than failing.
    #[allow(dead_code)]
    pub fn update_from_remote(
        &mut self,
        id: &str,
        requested: &str,
        source: &str,
        favorite: bool,
    ) -> Result<()> {
        self.update_from_remote_with_language(id, requested, source, favorite, ScriptLanguage::Pine)
    }

    #[allow(dead_code)]
    pub fn update_from_remote_with_language(
        &mut self,
        id: &str,
        requested: &str,
        source: &str,
        favorite: bool,
        language: ScriptLanguage,
    ) -> Result<()> {
        let script_type = self
            .metadata
            .get(id)
            .map_or(ScriptType::Indicator, |script| script.script_type);
        self.update_from_remote_synced(id, requested, source, favorite, language, script_type)
    }

    /// Brings an existing script in line with another Mac's version, including its type: a
    /// synced `.mqh` library keeps its extension and type on the receiving Mac.
    pub fn update_from_remote_synced(
        &mut self,
        id: &str,
        requested: &str,
        source: &str,
        favorite: bool,
        language: ScriptLanguage,
        script_type: ScriptType,
    ) -> Result<()> {
        self.load_if_needed()?;
        let mut current = self
            .metadata
            .get(id)
            .cloned()
            .ok_or(ScriptStoreError::MissingScript)?;
        let script_type = if language == ScriptLanguage::Pine {
            declared_type_for(source, language)
        } else {
            script_type
        };
        if current.language != language || current.script_type != script_type {
            let old_name = self.file_names.get(id).cloned().unwrap_or_else(|| {
                format!(
                    "{}.{}",
                    current.name,
                    current.language.extension_for(current.script_type)
                )
            });
            current.language = language;
            current.script_type = script_type;
            let new_name = format!("{}.{}", current.name, language.extension_for(script_type));
            if old_name != new_name {
                let source_path = self.scripts_dir.join(&old_name);
                let dest_path = self.scripts_dir.join(&new_name);
                if source_path.exists() && !dest_path.exists() {
                    let _ = fs::rename(&source_path, &dest_path);
                    self.file_names.insert(id.to_owned(), new_name);
                }
            }
            self.metadata.insert(id.to_owned(), current.clone());
            self.write_record(&Record::of(&current))?;
        }
        // A name the script already has is left alone, whatever it holds.
        let target = if requested == current.name {
            current.name.clone()
        } else {
            let clean = script_name::portable(requested)?;
            if self.is_name_taken(&clean, Some(id)) {
                script_name::numbered(&clean, &self.taken_names(Some(id)))
            } else {
                clean
            }
        };
        if target != current.name {
            self.rename(id, &target)?;
        }
        if with_trailing_newline(source) != current.source {
            self.save(id, source)?;
        }
        if favorite != current.is_favorite {
            self.set_favorite(id, favorite)?;
        }
        Ok(())
    }

    /// A fresh script id, like the one a new script gets.
    #[cfg(test)]
    pub fn fresh_id() -> ScriptId {
        new_id()
    }

    /// Saves a copy as "<name> copy" (disambiguated on conflict): a plain script, not a
    /// favorite, no history.
    pub fn duplicate(&mut self, id: &str) -> Result<LocalScript> {
        let original = self.script(id)?.ok_or(ScriptStoreError::MissingScript)?;
        self.create_with_language(
            &script_name::with_suffix(&original.name, " copy"),
            original.script_type,
            original.language,
            Some(&original.source),
            true,
        )
    }

    /// Copies an outside `.pine` file into the library. The copy is named after the file
    /// (disambiguated on conflict) and typed by the script's own declaration.
    pub fn import_file(&mut self, path: &Path) -> Result<LocalScript> {
        let source = read_source(path).ok_or(ScriptStoreError::UnreadableFile)?;
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let language = language_of_path(path);
        let script_type = script_type_for_path(path, &source, language);
        self.create_with_language(&stem, script_type, language, Some(&source), true)
    }

    /// Copies every `.pine` file in `folder` into the library (names disambiguated), returning
    /// how many arrived. Used once to bring the Swift app's scripts across; the originals stay.
    pub fn import_folder(&mut self, folder: &Path) -> Result<usize> {
        let mut files: Vec<PathBuf> = fs::read_dir(folder)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                is_script_extension(path.extension())
                    && !file_name_of(path).is_some_and(|n| n.starts_with('.'))
            })
            .collect();
        files.sort();
        let mut imported = 0;
        for file in files {
            if self.import_file(&file).is_ok() {
                imported += 1;
            }
        }
        Ok(imported)
    }

    /// Where the script's `.pine` file lives inside the library.
    pub fn file_path(&mut self, id: &str) -> Result<Option<PathBuf>> {
        self.load_if_needed()?;
        Ok(self.file_names.get(id).map(|n| self.scripts_dir.join(n)))
    }

    /// When the script's file was last written and how long it is, from its metadata alone: cheap
    /// enough to ask several times a second. `None` if the file is not there.
    pub fn file_stamp(&mut self, id: &str) -> Option<FileStamp> {
        let path = self.file_path(id).ok()??;
        let metadata = fs::metadata(path).ok()?;
        Some(FileStamp {
            modified_ms: system_time_ms(metadata.modified().ok()?),
            len: metadata.len(),
        })
    }

    /// `save`, unless the file is no longer what the caller last read (`expected_disk`): then
    /// nothing is written and the answer is `ChangedOnDisk`. An edit made outside the app is never
    /// silently overwritten by an editor that has not seen it. A file that is gone is saved anew.
    pub fn save_if_unchanged(
        &mut self,
        id: &str,
        source: &str,
        expected_disk: &str,
    ) -> Result<LocalScript> {
        self.load_if_needed()?;
        if let Some(path) = self.file_path(id)?
            && let Some(on_disk) = read_source(&path)
            && with_trailing_newline(&on_disk) != with_trailing_newline(expected_disk)
        {
            return Err(ScriptStoreError::ChangedOnDisk);
        }
        self.save(id, source)
    }

    /// Saves new source under the script's current name. The type follows the script's own
    /// declaration; while the source has no single declaration (mid-edit) it keeps the old one.
    pub fn save(&mut self, id: &str, source: &str) -> Result<LocalScript> {
        self.load_if_needed()?;
        let source = with_trailing_newline(source);
        let source = source.as_str();
        let mut script = self
            .metadata
            .get(id)
            .cloned()
            .ok_or(ScriptStoreError::MissingScript)?;
        // Invalid source saves too; its errors are recorded in the compile record.
        let (diagnostics, script_type, pine_version, compiler_version) = compile_source(
            source,
            script.language,
            script.script_type,
            Some(&self.scripts_dir),
        );
        let status = CompileStatus::of(&diagnostics);
        let now = now_ms();
        if source != script.source || script.latest_revision_id.is_none() {
            let revision = ScriptVersion {
                id: new_id(),
                script_id: id.to_owned(),
                created_at_ms: now,
                source: source.to_owned(),
                compile_status: status,
            };
            self.write_revision(&revision)?;
            script.latest_revision_id = Some(revision.id);
        }
        if let Some(kind) = script_type {
            script.script_type = kind;
        }
        script.source = source.to_owned();
        script.modified_at_ms = now;
        self.keep_stored_favorite(&mut script);
        script.compile_record = Some(ScriptCompileRecord {
            source_hash: hash_source(source),
            compiler_version,
            pine_version,
            status,
            diagnostics,
            compiled_at_ms: now,
        });
        self.write_file(
            id,
            &script.name,
            script.language,
            script.script_type,
            source,
        )?;
        self.write_record(&Record::of(&script))?;
        let _ = fs::remove_file(self.dir(id).join("draft.json"));
        self.metadata.insert(id.to_owned(), script.clone());
        self.save_index()?;
        self.prune_revisions(id, MAX_REVISIONS);
        self.publish();
        // A chart goes on running what it has while the saved source cannot run.
        if status != CompileStatus::Error {
            saved::note(SavedScript {
                id: script.id.clone(),
                name: script.name.clone(),
                source: script.source.clone(),
            });
        }
        Ok(script)
    }

    /// Renames the script's file and nothing else: source, revisions and draft are untouched.
    pub fn rename(&mut self, id: &str, new_name: &str) -> Result<LocalScript> {
        self.load_if_needed()?;
        let mut script = self
            .metadata
            .get(id)
            .cloned()
            .ok_or(ScriptStoreError::MissingScript)?;
        if new_name == script.name {
            return Ok(script);
        }
        let clean = script_name::portable(new_name)?;
        if clean == script.name {
            return Ok(script);
        }
        if self.is_name_taken(&clean, Some(id)) {
            return Err(ScriptStoreError::NameConflict);
        }
        self.rename_file(id, &clean, script.language, script.script_type)?;
        script.name = clean;
        script.modified_at_ms = now_ms();
        self.keep_stored_favorite(&mut script);
        self.write_record(&Record::of(&script))?;
        self.metadata.insert(id.to_owned(), script.clone());
        self.save_index()?;
        self.publish();
        Ok(script)
    }

    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> Result<()> {
        self.load_if_needed()?;
        let script = self
            .metadata
            .get_mut(id)
            .ok_or(ScriptStoreError::MissingScript)?;
        script.is_favorite = favorite;
        let fresh = Record::of(script);
        // Only the star changes: the rest of the record may be newer than this store's last scan.
        let mut record: Record = read_json(&self.record_path(id)).unwrap_or(fresh);
        record.is_favorite = favorite;
        self.write_record(&record)
    }

    /// Takes the star from the record on disk before `script` is written over it: another
    /// `ScriptStore` (the chart's indicator picker, sync) may have changed it since this one last
    /// scanned.
    fn keep_stored_favorite(&self, script: &mut LocalScript) {
        if let Some(record) = read_json::<Record>(&self.record_path(&script.id)) {
            script.is_favorite = record.is_favorite;
        }
    }

    pub fn save_draft(&mut self, draft: &ScriptDraft) -> Result<()> {
        self.load_if_needed()?;
        if !self.metadata.contains_key(&draft.script_id) {
            return Err(ScriptStoreError::MissingScript);
        }
        let dir = self.dir(&draft.script_id);
        fs::create_dir_all(&dir)?;
        atomic_write_json(draft, &dir.join("draft.json"))
    }

    pub fn draft(&mut self, id: &str) -> Result<Option<ScriptDraft>> {
        self.load_if_needed()?;
        Ok(read_json(&self.dir(id).join("draft.json")))
    }

    /// Forgets the unsaved text kept beside a script, so it reopens as saved.
    pub fn discard_draft(&mut self, id: &str) -> Result<()> {
        self.load_if_needed()?;
        match fs::remove_file(self.dir(id).join("draft.json")) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Newest first.
    pub fn revisions(&mut self, id: &str) -> Result<Vec<ScriptVersion>> {
        self.load_if_needed()?;
        let mut versions: Vec<ScriptVersion> = fs::read_dir(self.dir(id).join("Revisions"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| read_json(&e.path()))
            .collect();
        versions.sort_by_key(|v| std::cmp::Reverse(v.created_at_ms));
        Ok(versions)
    }

    /// Moves the script's file to the Trash (so it can be recovered) and drops its metadata.
    pub fn delete(&mut self, id: &str) -> Result<()> {
        self.load_if_needed()?;
        if !self.metadata.contains_key(id) {
            return Ok(());
        }
        if let Some(file_name) = self.file_names.get(id) {
            let file = self.scripts_dir.join(file_name);
            if file.exists() && trash(&file).is_err() {
                fs::remove_file(&file)?;
            }
        }
        let _ = fs::remove_dir_all(self.dir(id));
        self.metadata.remove(id);
        self.file_names.remove(id);
        self.save_index()?;
        saved::forget(id);
        self.publish();
        Ok(())
    }

    /// Writes a copy of the script to `destination`. The id attribute does not travel with it.
    pub fn export(&mut self, id: &str, destination: &Path) -> Result<()> {
        let script = self.script(id)?.ok_or(ScriptStoreError::MissingScript)?;
        atomic_write(destination, script.source.as_bytes())?;
        Ok(())
    }

    // MARK: Scanning

    fn load_if_needed(&mut self) -> Result<()> {
        if self.loaded { Ok(()) } else { self.rescan() }
    }

    /// Rebuilds the in-memory catalog from the `.pine` files on disk.
    fn rescan(&mut self) -> Result<()> {
        fs::create_dir_all(&self.scripts_dir)?;
        fs::create_dir_all(&self.meta_root)?;
        if !self.loaded {
            self.file_names = read_json(&self.index_path()).unwrap_or_default();
        }

        let mut files: Vec<(PathBuf, Option<ScriptId>)> = fs::read_dir(&self.scripts_dir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                is_script_extension(p.extension())
                    && !p
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .map(|p| {
                let id = read_id(&p);
                (p, id)
            })
            .collect();
        // A Finder duplicate copies the extended attribute too. The file the index already
        // knows under that id keeps it; any other claimant gets a new id.
        let known = |entry: &(PathBuf, Option<ScriptId>)| {
            entry.1.as_ref().is_some_and(|id| {
                self.file_names.get(id).map(String::as_str) == file_name_of(&entry.0).as_deref()
            })
        };
        files.sort_by(|a, b| {
            known(b)
                .cmp(&known(a))
                .then_with(|| file_name_of(&a.0).cmp(&file_name_of(&b.0)))
        });
        let ids_by_name: HashMap<String, ScriptId> = self
            .file_names
            .iter()
            .map(|(id, name)| (name.clone(), id.clone()))
            .collect();

        let mut scripts: HashMap<ScriptId, LocalScript> = HashMap::new();
        let mut names: HashMap<ScriptId, String> = HashMap::new();
        for (path, attribute_id) in files {
            let Some(source) = read_source(&path) else {
                continue;
            };
            let Some(file_name) = file_name_of(&path) else {
                continue;
            };
            let mut id = attribute_id.clone();
            if id.as_ref().is_none_or(|i| scripts.contains_key(i)) {
                id = ids_by_name.get(&file_name).cloned();
            }
            if id.as_ref().is_none_or(|i| scripts.contains_key(i)) {
                id = Some(new_id());
            }
            let script_id = id.unwrap_or_else(new_id);
            if attribute_id.as_deref() != Some(script_id.as_str()) {
                write_id(&script_id, &path);
            }

            let file_modified = fs::metadata(&path)
                .and_then(|m| m.modified())
                .map(system_time_ms)
                .unwrap_or_else(|_| now_ms());
            let mut record: Record = match read_json(&self.record_path(&script_id)) {
                Some(existing) => existing,
                None => {
                    let created = fs::metadata(&path)
                        .and_then(|m| m.created())
                        .map(system_time_ms)
                        .unwrap_or_else(|_| now_ms());
                    let language = language_of_path(&path);
                    let fresh = Record {
                        id: script_id.clone(),
                        script_type: script_type_for_path(&path, &source, language),
                        language,
                        latest_revision_id: None,
                        created_at_ms: created,
                        modified_at_ms: file_modified,
                        is_favorite: false,
                        compile_record: None,
                    };
                    let _ = self.write_record(&fresh);
                    fresh
                }
            };
            record.language = language_of_path(&path);
            record.script_type = script_type_for_path(&path, &source, record.language);
            // Edited outside the app: the cached diagnostics describe another source.
            if record
                .compile_record
                .as_ref()
                .is_some_and(|c| c.source_hash != hash_source(&source))
            {
                record.compile_record = None;
            }
            record.modified_at_ms = record.modified_at_ms.max(file_modified);
            let display = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            scripts.insert(script_id.clone(), record.script(display, source));
            names.insert(script_id, file_name);
        }

        self.metadata = scripts;
        let index_changed = names != self.file_names;
        self.file_names = names;
        self.loaded = true;
        if index_changed {
            self.save_index()?;
        }
        self.publish();
        Ok(())
    }

    fn publish(&self) {
        let scripts: Vec<LocalScript> = self.metadata.values().cloned().collect();
        // Libraries first: the other scripts may import them.
        LibraryRegistry::publish(&scripts);
        saved::publish(&scripts);
    }

    // MARK: Files

    fn index_path(&self) -> PathBuf {
        self.meta_root.join("index.json")
    }

    fn dir(&self, id: &str) -> PathBuf {
        self.meta_root.join(id)
    }

    fn record_path(&self, id: &str) -> PathBuf {
        self.dir(id).join("script.json")
    }

    fn file_for_name(
        &self,
        name: &str,
        language: ScriptLanguage,
        script_type: ScriptType,
    ) -> PathBuf {
        self.scripts_dir
            .join(format!("{name}.{}", language.extension_for(script_type)))
    }

    /// Defense in depth behind [`script_name::portable`]: a file must land directly in the library.
    fn assert_inside_library(&self, path: &Path) -> Result<()> {
        if path.parent() == Some(self.scripts_dir.as_path()) {
            Ok(())
        } else {
            Err(ScriptStoreError::OutsideLibrary)
        }
    }

    fn write_file(
        &mut self,
        id: &str,
        name: &str,
        language: ScriptLanguage,
        script_type: ScriptType,
        source: &str,
    ) -> Result<()> {
        let path = self.file_for_name(name, language, script_type);
        self.assert_inside_library(&path)?;
        atomic_write(&path, source.as_bytes())?;
        // An atomic write replaces the file, dropping the previous extended attributes.
        write_id(id, &path);
        if let Some(file_name) = file_name_of(&path) {
            self.file_names.insert(id.to_owned(), file_name);
        }
        Ok(())
    }

    /// Makes the empty file a new script will be written to, and returns the name it took. The
    /// filesystem has the last word on which names are one file (APFS takes a precomposed and a
    /// decomposed accent for the same), so the file is created only if there is none, and with
    /// `disambiguating` a refused name is numbered further. `taken` are the names known to be in use.
    fn claim(
        &self,
        base: &str,
        mut taken: HashSet<String>,
        disambiguating: bool,
        language: ScriptLanguage,
        script_type: ScriptType,
    ) -> Result<String> {
        loop {
            let name = if disambiguating {
                script_name::numbered(base, &taken)
            } else {
                base.to_owned()
            };
            let path = self.file_for_name(&name, language, script_type);
            self.assert_inside_library(&path)?;
            match fs::File::create_new(&path) {
                Ok(_) => return Ok(name),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A name already in `taken` coming back would never end.
                    if !disambiguating || !taken.insert(script_name::key(&name)) {
                        return Err(ScriptStoreError::NameConflict);
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Writes a new script into the file [`Self::claim`] made for it, which goes again if that
    /// fails.
    fn write_claimed(
        &mut self,
        id: &str,
        name: &str,
        language: ScriptLanguage,
        script_type: ScriptType,
        source: &str,
    ) -> Result<()> {
        self.write_file(id, name, language, script_type, source)
            .inspect_err(|_| {
                let _ = fs::remove_file(self.file_for_name(name, language, script_type));
            })
    }

    fn rename_file(
        &mut self,
        id: &str,
        name: &str,
        language: ScriptLanguage,
        script_type: ScriptType,
    ) -> Result<()> {
        let Some(old_name) = self.file_names.get(id).cloned() else {
            return Ok(());
        };
        let source = self.scripts_dir.join(&old_name);
        let destination = self.file_for_name(name, language, script_type);
        self.assert_inside_library(&destination)?;
        if !source.exists() {
            return Ok(());
        }
        let new_file_name = file_name_of(&destination).unwrap_or_default();
        if script_name::key(&old_name) == script_name::key(&new_file_name) {
            // Only case or the spelling of an accent changes: where the volume takes the two
            // for one file, the destination "exists".
            let temporary = self.scripts_dir.join(format!(".renaming-{id}"));
            fs::rename(&source, &temporary)?;
            fs::rename(&temporary, &destination)?;
        } else {
            if destination.exists() {
                return Err(ScriptStoreError::NameConflict);
            }
            fs::rename(&source, &destination)?;
        }
        self.file_names.insert(id.to_owned(), new_file_name);
        Ok(())
    }

    fn save_index(&self) -> Result<()> {
        atomic_write_json(&self.file_names, &self.index_path())
    }

    fn write_record(&self, record: &Record) -> Result<()> {
        fs::create_dir_all(self.dir(&record.id))?;
        atomic_write_json(record, &self.record_path(&record.id))
    }

    fn write_revision(&self, revision: &ScriptVersion) -> Result<()> {
        let dir = self.dir(&revision.script_id).join("Revisions");
        fs::create_dir_all(&dir)?;
        atomic_write_json(revision, &dir.join(format!("{}.json", revision.id)))
    }

    fn prune_revisions(&mut self, id: &str, keeping: usize) {
        let Ok(revisions) = self.revisions(id) else {
            return;
        };
        for revision in revisions.into_iter().skip(keeping) {
            let _ = fs::remove_file(self.dir(id).join(format!("Revisions/{}.json", revision.id)));
        }
    }

    // MARK: Names

    /// The names no new script can have, as [`script_name::key`]s: those of the files in the
    /// library, from the folder's listing alone, without reading any of them.
    pub fn names_in_use(&self) -> HashSet<String> {
        self.taken_names(None)
    }

    /// The keys of the names in use: catalog scripts plus every file on disk (files not yet in the
    /// catalog still occupy their names).
    fn taken_names(&self, excluding: Option<&str>) -> HashSet<String> {
        let mut taken: HashSet<String> = self
            .metadata
            .values()
            .filter(|s| Some(s.id.as_str()) != excluding)
            .map(|s| script_name::key(&s.name))
            .collect();
        let own = excluding.and_then(|id| self.file_names.get(id));
        for entry in fs::read_dir(&self.scripts_dir)
            .into_iter()
            .flatten()
            .flatten()
        {
            let file = entry.file_name().to_string_lossy().into_owned();
            if Some(&file) != own {
                taken.insert(script_name::key(&stem(&file)));
            }
        }
        taken
    }

    fn is_name_taken(&self, name: &str, excluding: Option<&str>) -> bool {
        self.taken_names(excluding)
            .contains(&script_name::key(name))
    }
}

fn is_script_extension(extension: Option<&std::ffi::OsStr>) -> bool {
    extension.is_some_and(|ext| {
        ext.eq_ignore_ascii_case(FILE_EXTENSION)
            || ext.eq_ignore_ascii_case("mq5")
            || ext.eq_ignore_ascii_case("mqh")
    })
}

fn language_of_path(path: &Path) -> ScriptLanguage {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mq5") || ext.eq_ignore_ascii_case("mqh"))
    {
        ScriptLanguage::Mql5
    } else {
        ScriptLanguage::Pine
    }
}

fn script_type_for_path(path: &Path, source: &str, language: ScriptLanguage) -> ScriptType {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mqh"))
    {
        ScriptType::Library
    } else {
        declared_type_for(source, language)
    }
}

pub(crate) fn declared_type_for(source: &str, language: ScriptLanguage) -> ScriptType {
    match language {
        ScriptLanguage::Pine => declared_type(source),
        ScriptLanguage::Mql5 => ScriptType::Indicator,
    }
}

fn mql_position(source: &str, byte: usize) -> SourcePosition {
    let byte = byte.min(source.len());
    let prefix = source.get(..byte).unwrap_or("");
    let line = 1 + prefix.bytes().filter(|b| *b == b'\n').count();
    let column = prefix
        .rsplit('\n')
        .next()
        .map_or(1, |line| line.chars().count() + 1);
    SourcePosition::new(line, column, prefix.encode_utf16().count())
}

fn mql_diagnostic(diagnostic: &degenview_mql::Diagnostic, source: &str) -> Diagnostic {
    let severity = match diagnostic.severity {
        degenview_mql::Severity::Error => DiagnosticSeverity::Error,
        degenview_mql::Severity::Warning => DiagnosticSeverity::Warning,
        degenview_mql::Severity::Info | degenview_mql::Severity::Hint => {
            DiagnosticSeverity::Warning
        }
    };
    let category = match diagnostic.code.id().as_bytes().get(3) {
        Some(b'1' | b'2') => DiagnosticCategory::Syntax,
        Some(b'3') => DiagnosticCategory::Semantic,
        Some(b'4') => DiagnosticCategory::Runtime,
        Some(b'7') => DiagnosticCategory::Unsupported,
        _ => DiagnosticCategory::Semantic,
    };
    Diagnostic {
        code: diagnostic.code.id().to_owned(),
        severity,
        category,
        message: diagnostic.message.clone(),
        range: SourceRange::new(
            mql_position(source, diagnostic.span.start as usize),
            mql_position(source, diagnostic.span.end as usize),
        ),
    }
}

fn compile_source(
    source: &str,
    language: ScriptLanguage,
    script_type: ScriptType,
    scripts_dir: Option<&Path>,
) -> (Vec<Diagnostic>, Option<ScriptType>, Option<i64>, String) {
    match language {
        ScriptLanguage::Pine => {
            let compiled = compiler::compile(source, Limits::default(), &LibraryRegistry);
            let kind = if compiled.diagnostics.iter().any(|d| d.code == "PINE3001") {
                None
            } else {
                Some(compiled.declaration.script_type.into())
            };
            (
                compiled.diagnostics,
                kind,
                compiled.declaration.pine_version,
                COMPILER_VERSION.to_owned(),
            )
        }
        ScriptLanguage::Mql5 => {
            let resolver = |path: &str, _including: &str| -> Option<String> {
                let dir = scripts_dir?;
                let name = Path::new(path).file_name()?.to_str()?;
                let candidate = dir.join(name);
                std::fs::read_to_string(candidate).ok()
            };
            let root_name = if script_type == ScriptType::Library {
                "library.mqh"
            } else {
                "indicator.mq5"
            };
            let options = degenview_mql::ParseOptions {
                files: &resolver,
                root_name,
                ..degenview_mql::ParseOptions::default()
            };
            let parsed = degenview_mql::parse(source, &options);
            let checked = parsed.check();
            let mut diagnostics: Vec<Diagnostic> = parsed
                .diagnostics
                .iter()
                .map(|diagnostic| mql_diagnostic(diagnostic, source))
                .collect();
            diagnostics.extend(
                checked
                    .diagnostics
                    .iter()
                    .map(|diagnostic| mql_diagnostic(diagnostic, source)),
            );
            (
                diagnostics,
                Some(if script_type == ScriptType::Library {
                    ScriptType::Library
                } else {
                    ScriptType::Indicator
                }),
                None,
                MQL_COMPILER_VERSION.to_owned(),
            )
        }
    }
}

fn template_for(language: ScriptLanguage, script_type: ScriptType, title: &str) -> String {
    match language {
        ScriptLanguage::Pine => template(script_type, title),
        ScriptLanguage::Mql5 if script_type == ScriptType::Library => {
            "// MQL5 include file\n".to_owned()
        }
        ScriptLanguage::Mql5 => "// MQL5 indicator\n#property indicator_chart_window\n\nint OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])\n{\n   return(rates_total);\n}\n".to_owned(),
    }
}

/// `source` ending in a newline: saved scripts always do, so files stay POSIX text and diffs
/// stay clean. Empty source stays empty; extra trailing newlines are the author's.
pub fn with_trailing_newline(source: &str) -> String {
    let mut text = source.to_owned();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// The starter source for a new script of `script_type`.
pub fn template(script_type: ScriptType, title: &str) -> String {
    let safe = title.replace('"', "'");
    match script_type {
        ScriptType::Indicator => {
            format!("//@version=6\nindicator(\"{safe}\", overlay=true)\nplot(close)\n")
        }
        ScriptType::Strategy => format!("//@version=6\nstrategy(\"{safe}\", overlay=true)\n"),
        ScriptType::Library => format!("//@version=6\nlibrary(\"{safe}\")\n"),
    }
}

/// The type a script's own declaration gives (indicator when it has none).
pub fn declared_type(source: &str) -> ScriptType {
    compiler::compile(source, Limits::default(), &LibraryRegistry)
        .declaration
        .script_type
        .into()
}

/// A stable SHA-256 hash of a script's source, shared by compile-cache and alert identity.
pub fn hash_source(source: &str) -> String {
    use sha2::{Digest, Sha256};

    format!("{:x}", Sha256::digest(source.as_bytes()))
}

fn stem(file_name: &str) -> String {
    Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.to_owned())
}

fn file_name_of(path: &Path) -> Option<String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

fn system_time_ms(time: std::time::SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// UTF-8 (with or without BOM), UTF-16 LE/BE with BOM (as MetaEditor writes), falling back to
/// ISO Latin-1.
fn read_source(path: &Path) -> Option<String> {
    let data = fs::read(path).ok()?;
    if let Some(rest) = data.strip_prefix(&[0xFF, 0xFE]) {
        return Some(decode_utf16(rest, u16::from_le_bytes));
    }
    if let Some(rest) = data.strip_prefix(&[0xFE, 0xFF]) {
        return Some(decode_utf16(rest, u16::from_be_bytes));
    }
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&data);
    Some(match String::from_utf8(data.to_vec()) {
        Ok(text) => text,
        Err(error) => error.into_bytes().iter().map(|&b| b as char).collect(),
    })
}

fn decode_utf16(bytes: &[u8], decode: fn([u8; 2]) -> u16) -> String {
    let units = (0..bytes.len() / 2).map(|index| decode([bytes[index * 2], bytes[index * 2 + 1]]));
    char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Writes beside `path` and moves over it. Each write has a temporary file of its own: libraries
/// are opened more than once (a frame's, an import's on a worker), over the same folder.
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        WRITES.fetch_add(1, Ordering::Relaxed)
    ));
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, bytes)
        .and_then(|()| fs::rename(&temporary, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        })
}

fn atomic_write_json<T: Serialize>(value: &T, path: &Path) -> Result<()> {
    let bytes =
        serde_json::to_vec_pretty(value).map_err(|e| ScriptStoreError::Io(e.to_string()))?;
    atomic_write(path, &bytes)?;
    Ok(())
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// 32 random-looking hex digits. `RandomState` is seeded from the OS, so no RNG crate is needed.
fn new_id() -> ScriptId {
    use std::hash::{BuildHasher, Hasher};
    let state = std::collections::hash_map::RandomState::new();
    let mut parts = [0u64; 2];
    for part in &mut parts {
        let mut hasher = state.build_hasher();
        hasher.write_u64(now_ms() as u64);
        hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        *part = hasher.finish();
    }
    format!("{:016x}{:016x}", parts[0], parts[1])
}

/// Moves `file` into `~/.Trash` (the app's own `Trash` folder off macOS), keeping a recoverable
/// copy under a free name.
fn trash(file: &Path) -> std::io::Result<()> {
    let trash_dir = if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".Trash"))
    } else {
        crate::paths::data_dir().map(|dir| dir.join("Trash"))
    }
    .ok_or_else(|| std::io::Error::other("no home directory"))?;
    fs::create_dir_all(&trash_dir)?;
    let file_name = file_name_of(file).unwrap_or_default();
    let base = stem(&file_name);
    let extension = Path::new(&file_name)
        .extension()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_else(|| FILE_EXTENSION.to_owned());
    let mut target = trash_dir.join(format!("{base}.{extension}"));
    let mut n = 2;
    while target.exists() {
        target = trash_dir.join(format!("{base} {n}.{extension}"));
        n += 1;
    }
    fs::rename(file, target)
}

#[cfg(target_os = "macos")]
fn read_id(path: &Path) -> Option<ScriptId> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let attribute = CString::new(ID_ATTRIBUTE).ok()?;
    let mut buffer = [0u8; 64];
    // SAFETY: both strings are NUL-terminated and `buffer` is valid for `buffer.len()` bytes.
    let length = unsafe {
        libc::getxattr(
            path.as_ptr(),
            attribute.as_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            0,
            0,
        )
    };
    if length <= 0 {
        return None;
    }
    let text = std::str::from_utf8(&buffer[..length as usize]).ok()?;
    (text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_owned())
}

#[cfg(target_os = "macos")]
fn write_id(id: &str, path: &Path) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let (Ok(path), Ok(attribute)) = (
        CString::new(path.as_os_str().as_bytes()),
        CString::new(ID_ATTRIBUTE),
    ) else {
        return;
    };
    // SAFETY: both strings are NUL-terminated and `id` is valid for `id.len()` bytes.
    unsafe {
        libc::setxattr(
            path.as_ptr(),
            attribute.as_ptr(),
            id.as_ptr().cast(),
            id.len(),
            0,
            0,
        );
    }
}

#[cfg(not(target_os = "macos"))]
fn read_id(_path: &Path) -> Option<ScriptId> {
    None
}

#[cfg(not(target_os = "macos"))]
fn write_id(_id: &str, _path: &Path) {}

#[cfg(test)]
mod tests;
