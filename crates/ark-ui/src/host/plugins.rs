//! Plugins of a project (ADR 0174): what the person does with them, and what the code of an open
//! one may ask. The page never says which plugin asks: it has a handle, and this knows whose.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ark_interact::ark_orchestrate::board::PERSON;
use ark_sdk::prelude::ark_core::plugin::{suggest, Links, Plugin, PluginError};
use ark_sdk::prelude::ark_core::section::{Currency, Files, Value as Cell};
use ark_store::plugins::{Installed, PluginWrite, PluginsError, Version};
use ark_store::sections::{Batch, RowOp, Search};
use ark_store::Store;
use serde::Deserialize;

use super::*;

const ROWS: usize = 200;
const CHANGES: usize = 100;
/// Open plugins kept. The one unused for longest goes first.
const OPEN: usize = 32;
/// Trials kept: each has a store of its own.
const TRIALS: usize = 4;
const UNUSED: Duration = Duration::from_secs(60 * 60);
const PACE: Duration = Duration::from_secs(10);
const WRITES: usize = 20;
const READS: usize = 60;

/// An open plugin. What it is allowed is read again at every call.
pub(super) struct Open {
    project: String,
    plugin: String,
    /// It runs on this and never on the person's lists.
    trial: Option<Arc<Trial>>,
    used: Instant,
    reads: VecDeque<Instant>,
    writes: VecDeque<Instant>,
}

/// A copy of the lists a plugin is linked to. It goes with its handle.
struct Trial {
    store: Store,
    _dir: tempfile::TempDir,
}

#[derive(Deserialize)]
#[serde(tag = "op", content = "input", rename_all = "snake_case")]
enum Operation {
    List {},
    /// One that waits for the person, whole.
    Offer {
        plugin: String,
    },
    /// Opens a plugin that is not installed, on a copy of the lists. Nothing of it is kept.
    Try {
        plugin: Plugin,
        links: Links,
        #[serde(default)]
        currency: Option<Currency>,
    },
    /// Ends a trial, with its copy.
    Close {
        handle: String,
    },
    /// The links a plugin would get, and what it replaces. Nothing changes.
    Suggest {
        plugin: Plugin,
    },
    /// What `links` leaves out is made, with the plugin or not at all.
    Install {
        plugin: Plugin,
        links: Links,
        #[serde(default)]
        currency: Option<Currency>,
    },
    /// Other links for one that is installed.
    Link {
        plugin: String,
        links: Links,
        #[serde(default)]
        currency: Option<Currency>,
    },
    /// Goes back to the version before.
    Restore {
        plugin: String,
    },
    Remove {
        plugin: String,
    },
    /// What it wrote. `undo_write` of `folder_sections` undoes one, by its key.
    Changes {
        plugin: String,
        /// Those from before this, for the next page.
        #[serde(default)]
        before: Option<u64>,
    },
    /// Undoes all it wrote from `at` on, newest first. One the person changed since stays.
    UndoSince {
        plugin: String,
        at: u64,
    },
    Open {
        plugin: String,
    },
    /// The files of a row of an open plugin, for the page to draw. The code never asks.
    Files {
        handle: String,
        row: String,
        field: String,
    },
    /// The person's own change of them: added, moved, taken out. Undone as any of theirs.
    PutFiles {
        handle: String,
        key: String,
        row: String,
        rev: u64,
        field: String,
        files: Vec<String>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "op", content = "input", rename_all = "snake_case")]
enum Ask {
    Rows {
        role: String,
        #[serde(flatten)]
        by: Search,
    },
    Write(PluginWrite),
}

impl Open {
    /// Counts one more call, or refuses it.
    fn paced(&mut self, write: bool) -> Result<(), PluginError> {
        let now = Instant::now();
        let (calls, most) = match write {
            true => (&mut self.writes, WRITES),
            false => (&mut self.reads, READS),
        };
        while calls.front().is_some_and(|at| now - *at > PACE) {
            calls.pop_front();
        }
        if calls.len() >= most {
            return Err(PluginError::TooFast);
        }
        calls.push_back(now);
        self.used = now;
        Ok(())
    }
}

fn told(version: &Version) -> Value {
    let Plugin {
        id,
        name,
        icon,
        version: number,
        source,
        home,
        from,
        tables,
        ..
    } = &version.plugin;
    json!({ "id": id, "name": name, "icon": icon, "version": number, "source": source,
        "home": home, "from": from, "tables": tables, "links": version.links })
}

fn refusal(done: Result<Value, PluginsError>) -> anyhow::Result<Value> {
    match done {
        Err(PluginsError::Refused(why)) => Ok(json!({ "refused": why })),
        done => Ok(done?),
    }
}

impl Host {
    fn plugins_of(&self, project: &str) -> anyhow::Result<Orchestrator> {
        let top = self
            .engine
            .store
            .get_project(&ProjectId(project.to_string()))?
            .filter(|p| p.parent.is_none())
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
        self.siblings.project_orchestrator(&top.id)
    }

    /// The person's own: no agent action comes here.
    pub(super) fn folder_plugins(&self, project: &str, params: &Value) -> anyhow::Result<Value> {
        let operation = serde_json::from_value(json!({
            "op": params["op"],
            "input": params.get("input").cloned().unwrap_or_else(|| json!({})),
        }))?;
        let o = self.plugins_of(project)?;
        let (store, scope) = (&self.engine.store, project);
        // An open window lists the plugins again after this too.
        let changes = !matches!(
            operation,
            Operation::List {}
                | Operation::Offer { .. }
                | Operation::Try { .. }
                | Operation::Close { .. }
                | Operation::Suggest { .. }
                | Operation::Changes { .. }
                | Operation::Open { .. }
                | Operation::Files { .. }
        );
        let done = match operation {
            Operation::List {} => store.plugins(scope).map(|plugins| {
                let row = |installed: &Installed| {
                    let mut row = told(&installed.now);
                    row["before"] = json!(installed.before.as_ref().map(|v| &v.plugin.version));
                    // What going back gives is a changed one too, not the original.
                    let changed = installed
                        .before
                        .as_ref()
                        .is_some_and(|v| v.plugin.from.is_some());
                    row["before_changed"] = json!(changed);
                    if let Err(PluginsError::Refused(why)) =
                        store.plugin_tables(scope, &installed.now.plugin.id)
                    {
                        row["refused"] = json!(why);
                    }
                    row
                };
                json!({ "plugins": plugins.iter().map(row).collect::<Vec<_>>() })
            }),
            Operation::Offer { plugin } => store.plugin_offers(scope).and_then(|offers| {
                let mut offers = offers.into_iter();
                let offer = offers.find(|offer| offer.plugin.id == plugin);
                Ok(json!(offer.ok_or(PluginError::UnknownPlugin(plugin))?))
            }),
            Operation::Try {
                plugin,
                links,
                currency,
            } => {
                let dir = tempfile::tempdir()?;
                let trial = Store::open(dir.path())?;
                let id = plugin.id.clone();
                let part = store.try_plugin(scope, plugin, links, currency, &trial);
                part.and_then(|part| {
                    let trial = Trial {
                        store: trial,
                        _dir: dir,
                    };
                    let mut answer = self.open_plugin(project, &id, Some(Arc::new(trial)))?;
                    answer["part"] = json!(part);
                    Ok(answer)
                })
            }
            Operation::Close { handle } => {
                let mut open = self.plugins_open.lock().unwrap();
                open.retain(|at, open| {
                    *at != handle || open.project != project || open.trial.is_none()
                });
                Ok(json!({}))
            }
            Operation::Suggest { plugin } => (|| {
                plugin.check().map_err(PluginsError::Refused)?;
                let installed = store.plugins(scope)?;
                let old = installed.iter().find(|i| i.now.plugin.id == plugin.id);
                if old.is_some_and(|old| old.now.plugin.origin() != plugin.origin()) {
                    return Err(PluginError::OtherSource(plugin.id).into());
                }
                let mut links = suggest(&plugin, &store.sections(scope)?);
                // What the person picked before stays picked.
                for (role, bound) in old.iter().flat_map(|old| &old.now.links) {
                    if plugin.table(role).is_ok() {
                        let kept = links.entry(role.clone()).or_default();
                        if kept.section != bound.section {
                            *kept = bound.clone();
                        } else {
                            kept.fields.extend(bound.fields.clone());
                            kept.options.extend(bound.options.clone());
                        }
                    }
                }
                Ok(json!({ "links": links, "installed": old.map(|old| told(&old.now)) }))
            })(),
            Operation::Install {
                plugin,
                links,
                currency,
            } => {
                let id = plugin.id.clone();
                let done = store.install_plugin(scope, plugin, links, currency);
                done.map(|done| self.closed(project, &id, told(&done.now)))
            }
            Operation::Link {
                plugin,
                links,
                currency,
            } => {
                let done = store.link_plugin(scope, &plugin, links, currency);
                done.map(|done| self.closed(project, &plugin, told(&done.now)))
            }
            Operation::Restore { plugin } => {
                let done = store.restore_plugin(scope, &plugin);
                done.map(|done| self.closed(project, &plugin, told(&done.now)))
            }
            Operation::Remove { plugin } => {
                let done = store.remove_plugin(scope, &plugin);
                done.map(|()| self.closed(project, &plugin, json!({})))
            }
            Operation::Changes { plugin, before } => {
                let before = before.unwrap_or(u64::MAX);
                let changes = store.plugin_changes(scope, &plugin, before, CHANGES);
                changes.map(|changes| json!({ "changes": changes }))
            }
            Operation::UndoSince { plugin, at } => {
                let undone = store.undo_plugin_since(scope, &plugin, at);
                undone.map(|(undone, stay)| json!({ "undone": undone, "stay": stay }))
            }
            Operation::Open { plugin } => self.open_plugin(project, &plugin, None),
            Operation::Files { handle, row, field } => {
                self.opened(project, &handle).and_then(|(plugin, trial)| {
                    let store = trial.as_ref().map_or(&**store, |t| &t.store);
                    let held = store.plugin_files(scope, &plugin, &row, &field)?;
                    // What would be added in a trial lands in the project's own folder.
                    Ok(
                        json!({ "files": held.files, "rev": held.rev, "section": held.section,
                        "edit": held.edit && trial.is_none(), "trial": trial.is_some() }),
                    )
                })
            }
            Operation::PutFiles {
                handle,
                key,
                row,
                rev,
                field,
                files,
            } => self.opened(project, &handle).and_then(|(plugin, trial)| {
                if trial.is_some() {
                    return Err(PluginError::ReadOnly(field).into());
                }
                let held = store.plugin_files(scope, &plugin, &row, &field)?;
                if !held.edit {
                    return Err(PluginError::ReadOnly(field).into());
                }
                let files = (!files.is_empty()).then_some(Cell::File(Files(files)));
                let op = RowOp::Set {
                    row,
                    rev,
                    values: [(held.field, files)].into(),
                };
                let by = PERSON.to_string();
                let batch = Batch {
                    key,
                    by,
                    ops: vec![op],
                };
                store.write_rows(scope, &batch)?;
                Ok(json!({ "section": held.section }))
            }),
        };
        if changes && done.is_ok() {
            o.change_sections(PERSON, |_, _| Ok(()))?;
        }
        refusal(done)
    }

    /// The plugin of an open handle of this project, and the trial it runs on.
    fn opened(
        &self,
        project: &str,
        handle: &str,
    ) -> Result<(String, Option<Arc<Trial>>), PluginsError> {
        let mut open = self.plugins_open.lock().unwrap();
        let found = open.get_mut(handle).filter(|open| open.project == project);
        let found = found.ok_or(PluginError::Ended)?;
        found.used = Instant::now();
        Ok((found.plugin.clone(), found.trial.clone()))
    }

    /// Ends the open ones of a plugin that changed.
    fn closed(&self, project: &str, plugin: &str, answer: Value) -> Value {
        let mut open = self.plugins_open.lock().unwrap();
        open.retain(|_, open| open.project != project || open.plugin != plugin);
        answer
    }

    fn open_plugin(
        &self,
        project: &str,
        id: &str,
        trial: Option<Arc<Trial>>,
    ) -> Result<Value, PluginsError> {
        let store = trial.as_ref().map_or(&*self.engine.store, |t| &t.store);
        let tables = store.plugin_tables(project, id)?;
        let mut plugins = store.plugins(project)?.into_iter();
        let version = plugins.find(|p| p.now.plugin.id == id).map(|p| p.now);
        let version = version.ok_or_else(|| PluginError::UnknownPlugin(id.to_string()))?;
        let handle = uuid::Uuid::new_v4().to_string();
        let mut answer = told(&version);
        answer["handle"] = json!(handle);
        answer["code"] = json!(version.plugin.code);
        answer["decimals"] = json!(super::sections::decimals(tables.iter().cloned()));
        // Its tables in its own words: no name or id of the person's sections.
        answer["shapes"] = json!(tables);
        let mut open = self.plugins_open.lock().unwrap();
        open.retain(|_, open| open.used.elapsed() < UNUSED);
        let trials = open.values().filter(|open| open.trial.is_some()).count();
        let full = trial.is_some() && trials >= TRIALS;
        if full || open.len() >= OPEN {
            let may_go = open
                .iter()
                .filter(|(_, open)| !full || open.trial.is_some());
            let oldest = may_go.min_by_key(|(_, open)| open.used);
            if let Some(oldest) = oldest.map(|(handle, _)| handle.clone()) {
                open.remove(&oldest);
            }
        }
        let new = Open {
            project: project.to_string(),
            plugin: id.to_string(),
            trial,
            used: Instant::now(),
            reads: VecDeque::new(),
            writes: VecDeque::new(),
        };
        open.insert(handle, new);
        Ok(answer)
    }

    /// What the code of an open plugin asks.
    pub(super) fn plugin_call(&self, handle: &str, params: &Value) -> anyhow::Result<Value> {
        let ask = serde_json::from_value::<Ask>(params.clone());
        let opened = {
            let mut open = self.plugins_open.lock().unwrap();
            open.retain(|_, open| open.used.elapsed() < UNUSED);
            let opened = open.get_mut(handle).ok_or(PluginError::Ended);
            opened.and_then(|open| {
                open.paced(matches!(ask, Ok(Ask::Write(_))))?;
                Ok((
                    open.project.clone(),
                    open.plugin.clone(),
                    open.trial.clone(),
                ))
            })
        };
        let (project, plugin, trial) = match opened {
            Ok(opened) => opened,
            Err(why) => return Ok(json!({ "refused": why })),
        };
        let store = trial.as_ref().map_or(&*self.engine.store, |t| &t.store);
        let Ok(ask) = ask else {
            return Ok(json!({ "refused": PluginError::Unreadable }));
        };
        match ask {
            Ask::Rows { role, by } => {
                let found = store.plugin_rows(&project, &plugin, &role, &by, ROWS);
                refusal(found.and_then(|found| {
                    serde_json::to_value(found).map_err(|e| ark_store::StoreError::from(e).into())
                }))
            }
            Ask::Write(write) => {
                let now = ark_os::time::now_ms();
                let added = store.write_plugin_rows(&project, &plugin, &write, now);
                if added.is_ok() && trial.is_none() {
                    let by = format!("plugin {plugin}");
                    self.plugins_of(&project)?
                        .change_sections(&by, |_, _| Ok(()))?;
                }
                refusal(added.map(|added| json!({ "added": added })))
            }
        }
    }
}
