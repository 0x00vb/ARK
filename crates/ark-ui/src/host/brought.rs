//! The one Undo of a bring (ADR 0034, ADR 0052): what the last bring from a computer replaced,
//! added and deleted in a project here. One record, written before the files are touched, so a
//! bring that stopped half way can be undone too. The versions stay: ARK removes none.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;

use ark_interact::held::HeldChat;
use ark_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::Host;
use crate::copy::{self, Entry, Manifest};

/// Kept under the copy's key: one per project and computer.
const BROUGHT_KIND: &str = "copy_brought";

#[derive(Serialize, Deserialize)]
struct Brought {
    files: Vec<File>,
}

#[derive(Clone, Serialize, Deserialize)]
struct File {
    path: String,
    /// What was there; `None` when nothing was.
    before: Option<Before>,
    /// As the bring leaves it; `None` when it deletes it.
    after: Option<Entry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Before {
    entry: Entry,
    /// The version kept of a file. A link is its target.
    version: Option<ArtifactId>,
}

/// By contents and link, as `copy::same`.
fn what(entry: Option<&Entry>) -> Option<(&str, Option<&str>)> {
    entry.map(|e| (e.sha256.as_str(), e.link.as_deref()))
}

fn load(engine: &Engine, key: &str) -> anyhow::Result<Vec<File>> {
    let Some(found) = engine.store.get_record(BROUGHT_KIND, key)? else {
        return Ok(Vec::new());
    };
    match serde_json::from_value::<Brought>(found) {
        Ok(brought) => Ok(brought.files),
        Err(e) => {
            tracing::warn!("the record of the last bring is damaged, so it has no Undo: {e}");
            Ok(Vec::new())
        }
    }
}

fn save(engine: &Engine, project: &ProjectId, key: &str, files: Vec<File>) -> anyhow::Result<()> {
    if files.is_empty() {
        engine.store.delete_record(BROUGHT_KIND, key)?;
    } else {
        let value = serde_json::to_value(Brought { files })?;
        engine
            .store
            .put_record(BROUGHT_KIND, key, project.as_str(), &value)?;
    }
    Ok(())
}

/// Nothing to put back: never applied, already put back, or gone on both sides.
fn as_before(now: Option<&Entry>, file: &File) -> bool {
    let before = file.before.as_ref().map(|b| &b.entry);
    what(now) == what(before) && (now.is_none() || what(before) != what(file.after.as_ref()))
}

fn never_changed(dir: &Path, file: &File) -> bool {
    copy::entry(dir, &file.path).is_ok_and(|now| as_before(now.as_ref(), file))
}

/// Drop what a cut bring noted and never applied.
pub(super) fn trim(
    engine: &Engine,
    project: &ProjectId,
    key: &str,
    dir: &Path,
) -> anyhow::Result<()> {
    let mut files = load(engine, key)?;
    files.retain(|f| !never_changed(dir, f));
    save(engine, project, key, files)
}

/// What is at `rel`, its version kept.
fn note(
    engine: &Engine,
    project: &ProjectId,
    dir: &Path,
    rel: &str,
) -> anyhow::Result<Option<Before>> {
    let Some(entry) = copy::entry(dir, rel)? else {
        return Ok(None);
    };
    let version = match entry.link {
        None => engine.keep_before(project, rel)?,
        Some(_) => None,
    };
    Ok(Some(Before { entry, version }))
}

/// A bring between its download and the end of `copy::apply`.
pub(super) struct Bring {
    engine: Arc<Engine>,
    project: ProjectId,
    key: String,
    /// The record as it was: it stands when this bring changes nothing.
    previous: Vec<File>,
    /// This bring finishes a cut one, so `previous` is part of it.
    going_on: bool,
    noted: Vec<File>,
    /// Every path asked for, with why it is not to be touched.
    asked: HashMap<String, Option<String>>,
}

impl Bring {
    /// Right before `apply`: note what is at each of `paths` and write the record.
    pub(super) fn begin<'a>(
        engine: Arc<Engine>,
        project: ProjectId,
        key: String,
        dir: &Path,
        plan: &Manifest,
        paths: impl Iterator<Item = &'a String>,
        going_on: bool,
    ) -> anyhow::Result<Bring> {
        let previous = load(&engine, &key)?;
        let (mut noted, mut asked) = (Vec::new(), HashMap::new());
        for path in paths {
            let mut before = match note(&engine, &project, dir, path) {
                Ok(before) => before,
                Err(e) => {
                    let why = format!("its version here could not be kept: {e}");
                    asked.insert(path.clone(), Some(why));
                    continue;
                }
            };
            // Still as the last one left it: what was there before that one stands.
            let now = what(before.as_ref().map(|b| &b.entry));
            if let Some(last) = previous
                .iter()
                .find(|f| going_on && f.path == *path && what(f.after.as_ref()) == now)
            {
                before = last.before.clone();
            }
            asked.insert(path.clone(), None);
            noted.push(File {
                path: path.clone(),
                before,
                after: plan.entries.get(path).cloned(),
            });
        }
        let bring = Bring {
            engine,
            project,
            key,
            previous,
            going_on,
            noted,
            asked,
        };
        bring.write()?;
        Ok(bring)
    }

    /// For `apply` to ask before it touches a path: it was noted, or it stays.
    pub(super) fn asked(&self, rel: &str) -> Result<(), String> {
        match self.asked.get(rel) {
            Some(None) => Ok(()),
            Some(Some(why)) => Err(why.clone()),
            None => Err("it was not asked for".into()),
        }
    }

    /// After `apply`: the record keeps only what was really changed. `None`: it failed, so what
    /// is no longer as before is what it changed.
    pub(super) fn end(mut self, dir: &Path, applied: Option<&copy::Applied>) -> anyhow::Result<()> {
        // Forgotten meanwhile (a turn started): it stays forgotten.
        if load(&self.engine, &self.key)?.is_empty() {
            return Ok(());
        }
        match applied {
            Some(applied) => {
                let changed: HashSet<&String> =
                    applied.written.iter().chain(&applied.deleted).collect();
                self.noted.retain(|f| changed.contains(&f.path));
            }
            None => self.noted.retain(|f| !never_changed(dir, f)),
        }
        self.write()
    }

    /// The files noted now, over the previous ones when going on from them.
    fn write(&self) -> anyhow::Result<()> {
        let mut files = self.noted.clone();
        if files.is_empty() {
            files = self.previous.clone();
        } else if self.going_on {
            let new: HashSet<&String> = self.noted.iter().map(|f| &f.path).collect();
            let older = self.previous.iter().filter(|f| !new.contains(&f.path));
            files.extend(older.cloned());
        }
        save(&self.engine, &self.project, &self.key, files)
    }
}

/// Put one file back, when it is still as the bring left it. Answers `false` when it changed
/// since and stays.
fn put_back(
    engine: &Engine,
    project: &ProjectId,
    dir: &Path,
    file: &File,
    done: &mut Vec<String>,
) -> anyhow::Result<bool> {
    let rel = &file.path;
    let path = dir.join(rel);
    let after = file.after.as_ref();
    let now = copy::entry(dir, rel)?;
    if as_before(now.as_ref(), file) {
        return Ok(true);
    }
    if what(now.as_ref()) != what(after)
        || copy::parents(dir, rel).is_err()
        || std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir())
    {
        return Ok(false);
    }
    // Looked at again right before the file is replaced or removed.
    let still = || -> anyhow::Result<()> {
        let now = copy::entry(dir, rel)?;
        anyhow::ensure!(
            what(now.as_ref()) == what(after),
            "{rel}: {}",
            copy::CHANGED
        );
        Ok(())
    };
    // What this replaces is kept too, and it is what was kept that must be as the bring left it.
    if now.is_some_and(|e| e.link.is_none()) {
        if let Some(kept) = engine.keep_before(project, rel)? {
            let sha256 = copy::hex(&Sha256::digest(engine.store.read_blob(&kept)?));
            if after.is_none_or(|e| e.sha256 != sha256) {
                return Ok(false);
            }
        }
    }
    match &file.before {
        Some(before) => restore(engine, &path, before, &still)?,
        None => {
            still()?;
            std::fs::remove_file(&path)?;
            copy::remove_empty_folders(dir, &path);
        }
    }
    done.push(rel.clone());
    Ok(true)
}

/// Make `path` what it was before, whole or not at all.
fn restore(
    engine: &Engine,
    path: &Path,
    before: &Before,
    still: &dyn Fn() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if let Some(up) = path.parent() {
        std::fs::create_dir_all(up)?;
    }
    let tmp = path.with_file_name(format!(".ark-undo-{}", uuid::Uuid::new_v4().simple()));
    let written = (|| {
        match (&before.entry.link, &before.version) {
            #[cfg(unix)]
            (Some(target), _) => std::os::unix::fs::symlink(target, &tmp)?,
            (None, Some(version)) => {
                let bytes = engine.store.read_blob(version)?;
                let mut new = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&tmp)?;
                new.write_all(&bytes)?;
                copy::set_mode(&tmp, before.entry.mode)?;
            }
            _ => anyhow::bail!("what was there cannot be put back on this system"),
        }
        still()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

impl Host {
    /// The files the last bring from this chat's computer can still undo.
    pub(super) fn brought_count(&self, chat: &HeldChat) -> usize {
        let project = ProjectId(chat.project.clone());
        // No key: that computer never answered, so nothing was brought from it.
        let Ok(key) = self.copy_key(&chat.place, &project) else {
            return 0;
        };
        match load(&self.engine, &key) {
            Ok(files) => files.len(),
            Err(e) => {
                tracing::warn!("the last bring could not be read: {e}");
                0
            }
        }
    }

    /// The work went on: the last bring from this chat's computer can no longer be undone.
    pub(super) fn forget_brought(&self, chat: &HeldChat) {
        let project = ProjectId(chat.project.clone());
        let forgotten = self.copy_key(&chat.place, &project).and_then(|key| {
            self.engine.store.delete_record(BROUGHT_KIND, &key)?;
            Ok(())
        });
        if let Err(e) = forgotten {
            tracing::warn!("the last bring could not be forgotten: {e}");
        }
    }

    /// Undo the last bring from this chat's computer. `left`: the files changed since.
    pub(super) async fn place_undo(self: &Arc<Self>, chat: &HeldChat) -> anyhow::Result<Value> {
        let project = ProjectId(chat.project.clone());
        let key = self.copy_key(&chat.place, &project)?;
        let lock = self.copy_lock("origin", &key);
        let _guard = lock.lock().await;
        let found = load(&self.engine, &key)?;
        anyhow::ensure!(!found.is_empty(), "there is nothing to undo");
        let dir = self.engine.workspace_dir(&project)?;
        let (engine, pid) = (self.engine.clone(), project.clone());
        let (done, left, failed) = tokio::task::spawn_blocking(move || {
            let (mut done, mut left, mut failed, mut error) = (Vec::new(), 0, Vec::new(), None);
            for file in found {
                match put_back(&engine, &pid, &dir, &file, &mut done) {
                    Ok(back) => left += usize::from(!back),
                    // It stays in the record: Undo again takes it up.
                    Err(e) => {
                        failed.push(file);
                        error = Some(e);
                    }
                }
            }
            // Forgotten meanwhile (a turn started): it stays forgotten.
            if !load(&engine, &key)?.is_empty() {
                save(&engine, &pid, &key, failed)?;
            }
            anyhow::Ok((done, left, error))
        })
        .await??;
        self.files_changed(&project, &done);
        match failed {
            Some(e) => Err(e),
            None => Ok(json!({ "left": left })),
        }
    }
}
