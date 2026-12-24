use super::*;
use crate::store::backup::{Error, envelope::MAX_FILE_BYTES, files};
use std::io::Read;
use zeroize::Zeroize;

const MAX_SOURCE: usize = 2 * 1024 * 1024;
const MAX_SCRIPTS: usize = 4096;

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Script {
    pub id: String,
    pub name: String,
    script_type: ScriptType,
    pub source: String,
    latest_revision_id: Option<String>,
    created_at_ms: i64,
    modified_at_ms: i64,
    is_favorite: bool,
    pub draft: Option<ScriptDraft>,
    pub revisions: Vec<ScriptVersion>,
}

impl Drop for Script {
    fn drop(&mut self) {
        self.source.zeroize();
        if let Some(draft) = &mut self.draft {
            draft.source.zeroize();
        }
        for revision in &mut self.revisions {
            revision.source.zeroize();
        }
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

pub(crate) fn valid_source_name(name: &str) -> bool {
    script_name::portable(name).as_deref() == Ok(name)
}

pub(crate) fn validate(scripts: &[Script]) -> std::result::Result<(), Error> {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut bytes = 0usize;
    if scripts.len() > MAX_SCRIPTS {
        return Err(Error::TooLarge);
    }

    for script in scripts {
        if !valid_id(&script.id)
            || !valid_source_name(&script.name)
            || !ids.insert(&script.id)
            || !names.insert(script_name::key(&script.name))
        {
            return Err(Error::ScriptFiles);
        }
        if script.revisions.len() > MAX_REVISIONS {
            return Err(Error::TooLarge);
        }
        let mut revisions = HashSet::new();
        for revision in &script.revisions {
            if revision.script_id != script.id
                || !valid_id(&revision.id)
                || !revisions.insert(&revision.id)
            {
                return Err(Error::Content);
            }
        }
        if script
            .latest_revision_id
            .as_ref()
            .is_some_and(|id| !revisions.contains(id))
        {
            return Err(Error::Content);
        }
        // A draft may name the revision it started from after that one was pruned.
        if script
            .draft
            .as_ref()
            .is_some_and(|draft| draft.script_id != script.id)
        {
            return Err(Error::Content);
        }
        for source in std::iter::once(&script.source)
            .chain(script.draft.iter().map(|draft| &draft.source))
            .chain(script.revisions.iter().map(|revision| &revision.source))
        {
            bytes += source.len();
            if source.len() > MAX_SOURCE || bytes > MAX_FILE_BYTES {
                return Err(Error::TooLarge);
            }
        }
    }
    Ok(())
}

pub(crate) fn exists(path: &Path) -> std::result::Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.file_type().is_symlink() => Err(Error::ScriptFiles),
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn read_file(path: &Path, limit: usize, budget: &mut usize) -> std::result::Result<Vec<u8>, Error> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(Error::ScriptFiles);
    }
    let file = fs::File::open(path)?;
    let limit = limit.min(*budget);
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(Error::TooLarge);
    }
    *budget -= data.len();
    Ok(data)
}

fn json<T: DeserializeOwned>(path: &Path, budget: &mut usize) -> std::result::Result<T, Error> {
    let bytes = zeroize::Zeroizing::new(read_file(path, 2 * MAX_SOURCE, budget)?);
    serde_json::from_slice(&bytes).map_err(|_| Error::Content)
}

fn check_directory(path: &Path) -> std::result::Result<(), Error> {
    if exists(path)? && !path.is_dir() {
        return Err(Error::ScriptFiles);
    }
    Ok(())
}

impl ScriptStore {
    pub(crate) fn backup_roots(&self) -> (&Path, &Path) {
        (&self.scripts_dir, &self.meta_root)
    }

    /// The persisted index defines managed files. Capture must never adopt, rename, seed, write
    /// compiler data or modify attributes in the source installation.
    pub(crate) fn backup_index(&self) -> std::result::Result<HashMap<String, String>, Error> {
        check_directory(&self.scripts_dir)?;
        check_directory(&self.meta_root)?;
        let path = self.index_path();
        if !exists(&path)? {
            return Ok(HashMap::new());
        }
        let mut budget = MAX_FILE_BYTES;
        let index: HashMap<String, String> = json(&path, &mut budget)?;
        let mut names = HashSet::new();
        for (id, name) in &index {
            let Some((stem, _)) = name
                .rsplit_once('.')
                .filter(|(_, suffix)| suffix.eq_ignore_ascii_case(FILE_EXTENSION))
            else {
                return Err(Error::ScriptFiles);
            };
            if !valid_id(id) || !valid_source_name(stem) || !names.insert(script_name::key(stem)) {
                return Err(Error::ScriptFiles);
            }
        }
        Ok(index)
    }

    pub(crate) fn backup_scripts(&self) -> std::result::Result<Vec<Script>, Error> {
        let index = self.backup_index()?;
        if index.len() > MAX_SCRIPTS {
            return Err(Error::TooLarge);
        }
        let mut budget = MAX_FILE_BYTES;
        let mut scripts = Vec::new();
        for (id, filename) in index {
            let path = self.scripts_dir.join(&filename);
            let name = path
                .file_stem()
                .and_then(|name| name.to_str())
                .ok_or(Error::ScriptFiles)?;
            let source = super::decode_source(read_file(&path, MAX_SOURCE, &mut budget)?);
            if read_id(&path).is_some_and(|attribute| attribute != id) {
                return Err(Error::Changed);
            }
            check_directory(&self.dir(&id))?;
            let record: Record = json(&self.record_path(&id), &mut budget)?;
            if record.id != id {
                return Err(Error::Content);
            }
            let draft_path = self.dir(&id).join("draft.json");
            let draft = if exists(&draft_path)? {
                Some(json(&draft_path, &mut budget)?)
            } else {
                None
            };
            let revision_dir = self.dir(&id).join("Revisions");
            check_directory(&revision_dir)?;
            let mut revisions: Vec<ScriptVersion> = Vec::new();
            if exists(&revision_dir)? {
                for entry in fs::read_dir(revision_dir)? {
                    let path = entry?.path();
                    if path.extension().is_some_and(|ext| ext == "json") {
                        if revisions.len() == MAX_REVISIONS {
                            return Err(Error::TooLarge);
                        }
                        let revision: ScriptVersion = json(&path, &mut budget)?;
                        if path.file_stem().and_then(|stem| stem.to_str()) != Some(&revision.id) {
                            return Err(Error::Content);
                        }
                        revisions.push(revision);
                    }
                }
            }
            revisions.sort_by(|a, b| a.id.cmp(&b.id));
            scripts.push(Script {
                id,
                name: name.into(),
                script_type: record.script_type,
                source,
                latest_revision_id: record.latest_revision_id,
                created_at_ms: record.created_at_ms,
                modified_at_ms: record.modified_at_ms,
                is_favorite: record.is_favorite,
                draft,
                revisions,
            });
        }
        scripts.sort_by(|a, b| a.id.cmp(&b.id));
        validate(&scripts)?;
        Ok(scripts)
    }

    /// Write only into private, empty staging directories. Use the same names, record and
    /// revision writers the live library uses, and omit compiler data.
    pub(crate) fn stage_backup(&mut self, scripts: &[Script]) -> std::result::Result<(), Error> {
        validate(scripts)?;
        for script in scripts {
            let file = self.file_for_name(&script.name);
            let mut claimed = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file)?;
            use std::io::Write;
            claimed.write_all(script.source.as_bytes())?;
            write_id(&script.id, &file);
            // The library sorts by the file's time as well as the record's.
            claimed.set_modified(
                std::time::UNIX_EPOCH
                    + std::time::Duration::from_millis(script.modified_at_ms.max(0) as u64),
            )?;
            claimed.sync_all()?;
            self.file_names.insert(
                script.id.clone(),
                file_name_of(&file).ok_or(Error::ScriptFiles)?,
            );
            self.write_record(&Record {
                id: script.id.clone(),
                script_type: script.script_type,
                latest_revision_id: script.latest_revision_id.clone(),
                created_at_ms: script.created_at_ms,
                modified_at_ms: script.modified_at_ms,
                is_favorite: script.is_favorite,
                compile_record: None,
            })
            .map_err(|_| Error::ScriptFiles)?;
            if let Some(draft) = &script.draft {
                atomic_write_json(draft, &self.dir(&script.id).join("draft.json"))
                    .map_err(|_| Error::ScriptFiles)?;
            }
            for revision in &script.revisions {
                self.write_revision(revision)
                    .map_err(|_| Error::ScriptFiles)?;
            }
        }
        self.save_index().map_err(|_| Error::ScriptFiles)?;
        sync_tree(&self.meta_root)?;
        files::sync_dir(&self.scripts_dir)?;
        Ok(())
    }
}

fn sync_tree(path: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            sync_tree(&entry.path())?;
        } else {
            fs::File::open(entry.path())?.sync_all()?;
        }
    }
    files::sync_dir(path)
}
