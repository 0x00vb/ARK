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
    /// The record this bring goes on from.
    older: Vec<File>,
    noted: Vec<File>,
    /// What could not be read or kept, and why: not to be touched.
    unkept: HashMap<String, String>,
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
        let older = if going_on {
            load(&engine, &key)?
        } else {
            Vec::new()
        };
        let (mut noted, mut unkept) = (Vec::new(), HashMap::new());
        for path in paths {
            let mut before = match note(&engine, &project, dir, path) {
                Ok(before) => before,
                Err(e) => {
                    unkept.insert(path.clone(), e.to_string());
                    continue;
                }
            };
            // Still as the last one left it: what was there before that one stands.
            let now = what(before.as_ref().map(|b| &b.entry));
            if let Some(last) = older
                .iter()
                .find(|f| f.path == *path && what(f.after.as_ref()) == now)
            {
                before = last.before.clone();
            }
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
            older,
            noted,
            unkept,
        };
        bring.write(|_| true)?;
        Ok(bring)
    }

    /// For `apply` to ask before it touches a file: its version is kept, or it stays.
    pub(super) fn kept(&self, rel: &str) -> anyhow::Result<()> {
        match self.unkept.get(rel) {
            Some(why) => Err(anyhow::anyhow!("{why}")),
            None => Ok(()),
        }
    }

    /// After `apply`: the record keeps only what was really changed.
    pub(super) fn end(self, applied: &copy::Applied) -> anyhow::Result<()> {
        let changed: HashSet<&String> = applied.written.iter().chain(&applied.deleted).collect();
        self.write(|path| changed.contains(path))
    }

    /// The older files, with those noted now that `changed` in their place.
    fn write(&self, changed: impl Fn(&String) -> bool) -> anyhow::Result<()> {
        let mut files: Vec<File> = self
            .noted
            .iter()
            .filter(|f| changed(&f.path))
            .cloned()
            .collect();
        let new: HashSet<&String> = files.iter().map(|f| &f.path).collect();
        let older: Vec<File> = self
            .older
            .iter()
            .filter(|f| !new.contains(&f.path))
            .cloned()
            .collect();
        files.extend(older);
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
    let before = file.before.as_ref().map(|b| &b.entry);
    let after = file.after.as_ref();
    let now = copy::entry(dir, rel)?;
    // Never applied (the bring stopped first), or already put back.
    if what(now.as_ref()) == what(before) && what(before) != what(after) {
        return Ok(true);
    }
    if what(now.as_ref()) != what(after)
        || copy::parents(dir, rel).is_err()
        || std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir())
    {
        return Ok(false);
    }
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
        Some(before) => restore(engine, &path, before)?,
        None => {
            std::fs::remove_file(&path)?;
            copy::remove_empty_folders(dir, &path);
        }
    }
    done.push(rel.clone());
    Ok(true)
}

/// Make `path` what it was before, whole or not at all.
fn restore(engine: &Engine, path: &Path, before: &Before) -> anyhow::Result<()> {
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
        let found = self
            .copy_key(&chat.place, &project)
            .and_then(|key| load(&self.engine, &key));
        match found {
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
            save(&engine, &pid, &key, failed)?;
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
