//! The one Undo of a bring (ADR 0034, ADR 0052): what the last bring of each project replaced,
//! added and deleted on this computer. A record per file, written before the file is touched,
//! so a bring that stopped half way can be undone too. The versions stay: ARK removes none.

use std::path::Path;
use std::sync::Arc;

use ark_interact::held::HeldChat;
use ark_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::Host;
use crate::copy::{self, Entry, Manifest};

const BROUGHT_KIND: &str = "copy_brought";

#[derive(Serialize, Deserialize)]
struct Brought {
    place: String,
    path: String,
    /// Its version and mode before; `None` when there was no file.
    before: Option<(ArtifactId, u32)>,
    /// As the bring leaves it; `None` when it deletes it.
    after: Option<Entry>,
}

fn record_id(project: &ProjectId, path: &str) -> String {
    format!("{}:{path}", project.as_str())
}

fn records(engine: &Engine, project: &ProjectId) -> anyhow::Result<Vec<Brought>> {
    let found = engine
        .store
        .list_records(BROUGHT_KIND, Some(project.as_str()))?;
    Ok(found
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<_, _>>()?)
}

/// Before a bring touches `rel`: keep its version and record it.
pub(super) fn keep(
    engine: &Engine,
    project: &ProjectId,
    dir: &Path,
    place: &str,
    plan: &Manifest,
    rel: &str,
) -> anyhow::Result<()> {
    let mode = std::fs::symlink_metadata(dir.join(rel)).map(|m| copy::mode_of(&m));
    let version = engine.keep_before(project, rel)?;
    let id = record_id(project, rel);
    // The same bring going on: what was there before it started stands.
    let before = match engine.store.get_record(BROUGHT_KIND, &id)? {
        Some(found) => serde_json::from_value::<Brought>(found)?.before,
        None => version.zip(mode.ok()),
    };
    let brought = Brought {
        place: place.to_string(),
        path: rel.to_string(),
        before,
        after: plan.entries.get(rel).cloned(),
    };
    let value = serde_json::to_value(&brought)?;
    engine
        .store
        .put_record(BROUGHT_KIND, &id, project.as_str(), &value)?;
    Ok(())
}

/// Record what `copy::apply` changes without a `before`: a new file, and a change of mode only.
pub(super) fn keep_unannounced(
    engine: &Engine,
    project: &ProjectId,
    dir: &Path,
    place: &str,
    plan: &Manifest,
    take: &[String],
) -> anyhow::Result<()> {
    for rel in take {
        let unannounced = match dir.join(rel).symlink_metadata() {
            Err(_) => true,
            Ok(m) => {
                m.is_file() && {
                    let now = copy::scan(dir, std::slice::from_ref(rel))?;
                    matches!((now.entries.get(rel), plan.entries.get(rel)),
                    (Some(a), Some(b)) if a.sha256 == b.sha256 && a.mode != b.mode)
                }
            }
        };
        if unannounced {
            keep(engine, project, dir, place, plan, rel)?;
        }
    }
    Ok(())
}

/// A new file the bring refused was not brought: its record goes.
pub(super) fn drop_refused(
    engine: &Engine,
    project: &ProjectId,
    refused: &[(String, String)],
) -> anyhow::Result<()> {
    for (path, _) in refused {
        let id = record_id(project, path);
        if let Some(found) = engine.store.get_record(BROUGHT_KIND, &id)? {
            if serde_json::from_value::<Brought>(found)?.before.is_none() {
                engine.store.delete_record(BROUGHT_KIND, &id)?;
            }
        }
    }
    Ok(())
}

/// Put one file back, when it is still as the bring left it. Answers `false` when it changed
/// since and stays.
fn put_back(
    engine: &Engine,
    project: &ProjectId,
    dir: &Path,
    brought: &Brought,
    done: &mut Vec<String>,
) -> anyhow::Result<bool> {
    let rel = &brought.path;
    let file = dir.join(rel);
    let was = match &brought.before {
        Some((id, mode)) => Some((engine.store.read_blob(id)?, *mode)),
        None => None,
    };
    // By contents and link, as `copy::same`; here a deleted file matches no file.
    let now = copy::scan(dir, std::slice::from_ref(rel))?;
    let now = now.entries.get(rel).map(|e| (&e.sha256, &e.link));
    if now != brought.after.as_ref().map(|e| (&e.sha256, &e.link)) {
        // Never applied (the bring stopped first), or changed since.
        return Ok(std::fs::read(&file).ok() == was.map(|(bytes, _)| bytes));
    }
    // What this removes is kept too. A link has no version.
    if !file.is_symlink() {
        engine.keep_before(project, rel)?;
    }
    match was {
        Some((bytes, mode)) => {
            if let Some(up) = file.parent() {
                std::fs::create_dir_all(up)?;
            }
            // Whole or not at all.
            let tmp = file.with_file_name(format!(".ark-undo-{}", std::process::id()));
            let written = std::fs::write(&tmp, bytes)
                .and_then(|()| copy::set_mode(&tmp, mode))
                .and_then(|()| std::fs::rename(&tmp, &file));
            if let Err(e) = written {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.into());
            }
        }
        None => {
            std::fs::remove_file(&file)?;
            let mut up = file.parent();
            while let Some(p) = up {
                if p == dir || std::fs::remove_dir(p).is_err() {
                    break;
                }
                up = p.parent();
            }
        }
    }
    done.push(rel.clone());
    Ok(true)
}

impl Host {
    /// The files the last bring from this chat's computer can still undo.
    pub(super) fn brought_count(&self, chat: &HeldChat) -> usize {
        match records(&self.engine, &ProjectId(chat.project.clone())) {
            Ok(found) => found.iter().filter(|b| b.place == chat.place).count(),
            Err(e) => {
                tracing::warn!("the last bring could not be read: {e}");
                0
            }
        }
    }

    /// A new bring begins: only the last one of a project is kept.
    pub(super) fn forget_brought(&self, project: &ProjectId) -> anyhow::Result<()> {
        for b in records(&self.engine, project)? {
            self.engine
                .store
                .delete_record(BROUGHT_KIND, &record_id(project, &b.path))?;
        }
        Ok(())
    }

    /// Undo the last bring from this chat's computer. `left`: the files changed since.
    pub(super) async fn place_undo(self: &Arc<Self>, chat: &HeldChat) -> anyhow::Result<Value> {
        let project = ProjectId(chat.project.clone());
        let lock = self.copy_lock("origin", &self.copy_key(&chat.place, &project)?);
        let _guard = lock.lock().await;
        let mut found = records(&self.engine, &project)?;
        found.retain(|b| b.place == chat.place);
        anyhow::ensure!(!found.is_empty(), "there is nothing to undo");
        let dir = self.engine.workspace_dir(&project)?;
        let (engine, pid) = (self.engine.clone(), project.clone());
        let (done, left, failed) = tokio::task::spawn_blocking(move || {
            let (mut done, mut left, mut failed) = (Vec::new(), 0, None);
            for brought in &found {
                let id = record_id(&pid, &brought.path);
                let one = put_back(&engine, &pid, &dir, brought, &mut done).and_then(|back| {
                    engine.store.delete_record(BROUGHT_KIND, &id)?;
                    Ok(back)
                });
                match one {
                    Ok(back) => left += usize::from(!back),
                    // Its record stays: Undo again takes it up.
                    Err(e) => failed = Some(e),
                }
            }
            (done, left, failed)
        })
        .await?;
        self.files_changed(&project, &done);
        match failed {
            Some(e) => Err(e),
            None => Ok(json!({ "left": left })),
        }
    }
}
