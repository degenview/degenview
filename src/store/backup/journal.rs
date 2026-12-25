use super::*;
use crate::model::pine::script_name;
use crate::store::scripts::backup::{exists, valid_id, valid_source_name};
use std::collections::HashSet;
use std::io::{Read, Write};

const JOURNAL: &str = ".backup-restore.json";
const STAGE: &str = ".backup-stage";
const A: &str = "Before restore.dgvbackup";
const B: &str = "Before restore (2).dgvbackup";
const PENDING: &str = "recovery.dgvbackup";
const MAX_PLAN: u64 = 4 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub id: String,
    sources: Moves,
    metadata: Moves,
    recovery: String,
    remove_previous: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Moves {
    old: Vec<String>,
    new: Vec<String>,
}

pub(super) fn pending(directory: &Path) -> Result<bool, Error> {
    exists(&directory.join(JOURNAL))
}

fn matches_path(path: &Path, other: &Path) -> bool {
    other.canonicalize().is_ok_and(|other| other == path)
}

pub(super) fn within_profile(directory: &Path, path: &Path) -> Result<bool, Error> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let root = directory.canonicalize()?;
    Ok(parent.canonicalize()?.starts_with(&root)
        || path.canonicalize().is_ok_and(|path| path.starts_with(root)))
}

pub(super) fn recovery_path(directory: &Path, input: &Path) -> Result<PathBuf, Error> {
    let input = input.canonicalize()?;
    let first = directory.join(A);
    let second = directory.join(B);
    for path in [&first, &second] {
        // Reserved recovery paths must never be symlinks.
        exists(path)?;
    }
    if input.starts_with(directory.canonicalize()?)
        && !matches_path(&input, &first)
        && !matches_path(&input, &second)
    {
        return Err(Error::ScriptFiles);
    }
    Ok(if matches_path(&input, &first) {
        second
    } else {
        first
    })
}

fn private_directory(path: &Path) -> Result<(), Error> {
    files::private_directory(path)?;
    files::sync_dir(path.parent().unwrap())?;
    Ok(())
}

pub(super) fn check_collisions(scripts: &ScriptStore, incoming: &[Script]) -> Result<(), Error> {
    let (source_root, meta_root) = scripts.backup_roots();
    let index = scripts.backup_index()?;
    let managed_files: HashSet<_> = index.values().map(String::as_str).collect();
    let wanted_files: HashSet<_> = incoming
        .iter()
        .map(|script| script_name::key(&script.name))
        .collect();
    if exists(source_root)? {
        for entry in fs::read_dir(source_root)? {
            let entry = entry?;
            let name = entry.file_name();
            if managed_files.contains(name.to_str().unwrap_or_default()) {
                if !entry.file_type()?.is_file() {
                    return Err(Error::ScriptFiles);
                }
            } else if Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pine"))
                && Path::new(&name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| wanted_files.contains(&script_name::key(stem)))
            {
                return Err(Error::ScriptFiles);
            }
        }
    }
    for script in incoming {
        if !index.contains_key(&script.id) && exists(&meta_root.join(&script.id))? {
            return Err(Error::ScriptFiles);
        }
    }
    Ok(())
}

pub(super) fn prepare(
    directory: &Path,
    scripts: &ScriptStore,
    review: &Review,
) -> Result<Plan, Error> {
    if pending(directory)? {
        return Err(Error::Recovery(directory.to_owned()));
    }
    check_collisions(scripts, &review.incoming.scripts)?;
    let (source_root, meta_root) = scripts.backup_roots();
    for root in [source_root, meta_root] {
        if !exists(root)? {
            private_directory(root)?;
        }
        let stage = root.join(STAGE);
        // A crash before publishing a journal can only leave staging files.
        discard_stage(&stage)?;
        private_directory(&stage)?;
        private_directory(&stage.join("new"))?;
        private_directory(&stage.join("old"))?;
    }
    let source_new = source_root.join(STAGE).join("new");
    let meta_new = meta_root.join(STAGE).join("new");
    let mut staged = ScriptStore::new(source_new, meta_new);
    staged.stage_backup(&review.incoming.scripts)?;
    let old = scripts.backup_index()?;
    let new = staged.backup_index()?;
    let mut meta_old: Vec<_> = old.keys().cloned().collect();
    if exists(&meta_root.join("index.json"))? {
        meta_old.push("index.json".into());
    }
    let mut meta_new: Vec<_> = new.keys().cloned().collect();
    meta_new.push("index.json".into());
    let recovery = review
        .recovery
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(Error::Content)?;
    let previous = directory.join(other_recovery(recovery));
    let input = review.input.canonicalize()?;
    if matches_path(&input, &review.recovery) {
        return Err(Error::Changed);
    }
    let mut plan = Plan {
        id: operation_id()?,
        sources: Moves {
            old: old.into_values().collect(),
            new: new.into_values().collect(),
        },
        metadata: Moves {
            old: meta_old,
            new: meta_new,
        },
        recovery: recovery.into(),
        remove_previous: !matches_path(&input, &previous),
    };
    for group in [&mut plan.sources, &mut plan.metadata] {
        group.old.sort();
        group.new.sort();
    }
    let stage = directory.join(STAGE);
    discard_stage(&stage)?;
    private_directory(&stage)?;
    backup::write(&stage.join(PENDING), &review.local, &review.passphrase)?;
    let body = serde_json::to_vec(&plan).map_err(|_| Error::Content)?;
    files::publish(&directory.join(JOURNAL), |file| file.write_all(&body))?;
    Ok(plan)
}

fn other_recovery(name: &str) -> &'static str {
    if name == A { B } else { A }
}

impl Plan {
    pub(super) fn install(&self, directory: &Path) -> Result<(), Error> {
        self.install_steps(directory, || Ok(()))
    }

    pub(super) fn install_steps(
        &self,
        directory: &Path,
        mut after_rename: impl FnMut() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let scripts = scripts(directory);
        let (source_root, meta_root) = scripts.backup_roots();
        for (root, moves) in [(source_root, &self.sources), (meta_root, &self.metadata)] {
            let stage = root.join(STAGE);
            for name in &moves.old {
                files::rename_new(&root.join(name), &stage.join("old").join(name))?;
                after_rename()?;
            }
            for name in &moves.new {
                let target = root.join(name);
                if exists(&target)? {
                    return Err(Error::ScriptFiles);
                }
                files::rename_new(&stage.join("new").join(name), &target)?;
                after_rename()?;
            }
        }
        Ok(())
    }

    pub(super) fn verify_installed(
        &self,
        directory: &Path,
        expected_old: &[Script],
        expected_new: &[Script],
    ) -> Result<(), Error> {
        let scripts = scripts(directory);
        let (source, meta) = scripts.backup_roots();
        let originals =
            ScriptStore::new(source.join(STAGE).join("old"), meta.join(STAGE).join("old"));
        if originals.backup_scripts()? != expected_old || scripts.backup_scripts()? != expected_new
        {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), Error> {
        if !valid_id(&self.id) || !matches!(self.recovery.as_str(), A | B) {
            return Err(Error::Content);
        }
        for names in [&self.sources.old, &self.sources.new] {
            if names.iter().any(|name| {
                !name.rsplit_once('.').is_some_and(|(stem, ext)| {
                    valid_source_name(stem) && ext.eq_ignore_ascii_case("pine")
                })
            }) || names.iter().collect::<HashSet<_>>().len() != names.len()
            {
                return Err(Error::Content);
            }
        }
        for names in [&self.metadata.old, &self.metadata.new] {
            if names
                .iter()
                .any(|name| name != "index.json" && !valid_id(name))
                || names.iter().collect::<HashSet<_>>().len() != names.len()
            {
                return Err(Error::Content);
            }
        }
        Ok(())
    }
}

pub(super) fn recover(directory: &Path, store: &Store) -> Result<(), Error> {
    recover_inner(directory, store).map_err(|_| Error::Recovery(directory.to_owned()))
}

fn recover_inner(directory: &Path, store: &Store) -> Result<(), Error> {
    let journal = directory.join(JOURNAL);
    if !exists(&journal)? || !journal.is_file() {
        return Err(Error::Content);
    }
    let mut body = Vec::new();
    File::open(&journal)?
        .take(MAX_PLAN + 1)
        .read_to_end(&mut body)?;
    if body.len() as u64 > MAX_PLAN {
        return Err(Error::TooLarge);
    }
    let plan: Plan = serde_json::from_slice(&body).map_err(|_| Error::Content)?;
    plan.validate()?;
    let scripts = scripts(directory);
    let (source_root, meta_root) = scripts.backup_roots();
    let stage = directory.join(STAGE);
    if commit_marker(store)?.as_deref() == Some(&plan.id) {
        let recovery = directory.join(&plan.recovery);
        if exists(&stage.join(PENDING))? {
            files::rename(&stage.join(PENDING), &recovery)?;
        } else if !exists(&recovery)? {
            return Err(Error::Content);
        }
        if plan.remove_previous {
            let previous = directory.join(other_recovery(&plan.recovery));
            if exists(&previous)? {
                fs::remove_file(previous)?;
            }
        }
    } else {
        for (root, moves) in [(meta_root, &plan.metadata), (source_root, &plan.sources)] {
            let stage = root.join(STAGE);
            for path in [
                root.to_owned(),
                stage.clone(),
                stage.join("new"),
                stage.join("old"),
            ] {
                if !exists(&path)? || !path.is_dir() {
                    return Err(Error::ScriptFiles);
                }
            }
            // Move installed files back into staging. Their presence there marks that step
            // complete after a second interruption, even once an old file has been restored.
            for name in &moves.new {
                let staged = stage.join("new").join(name);
                if !exists(&staged)? {
                    files::rename(&root.join(name), &staged)?;
                }
            }
            for name in &moves.old {
                let saved = stage.join("old").join(name);
                if exists(&saved)? {
                    let target = root.join(name);
                    if exists(&target)? {
                        return Err(Error::Changed);
                    }
                    files::rename_new(&saved, &target)?;
                }
            }
        }
    }

    // Only the durable pre-restore or committed state can reach here. Staging cleanup after
    // deleting the journal can be retried without touching any live file.
    files::sync_dir(directory)?;
    fs::remove_file(&journal)?;
    files::sync_dir(directory)?;
    cleanup(directory);
    Ok(())
}

pub(super) fn cleanup(directory: &Path) {
    let scripts = scripts(directory);
    let (source_root, meta_root) = scripts.backup_roots();
    for root in [source_root, meta_root, directory] {
        if exists(root).is_ok_and(|exists| exists) {
            let _ = discard_stage(&root.join(STAGE));
        }
    }
}

fn discard_stage(stage: &Path) -> Result<(), Error> {
    if exists(stage)? {
        fs::remove_dir_all(stage)?;
        files::sync_dir(stage.parent().unwrap())?;
    }
    Ok(())
}

fn operation_id() -> Result<String, Error> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| Error::Random)?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}
