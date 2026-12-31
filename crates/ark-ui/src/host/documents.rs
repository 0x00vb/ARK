//! The documents of a project: those in its folder and in the own folder of each of its agents.

use std::path::PathBuf;

use ark_interact::ark_orchestrate::{agent_chat_scope, AgentState, Orchestrator};
use ark_sdk::prelude::ark_files::{Look, Paper};
use ark_sdk::prelude::ark_runtime::Engine;

use super::*;

/// The newest ones, for one screen. Search finds the others.
const DOCUMENTS: usize = 200;

impl Host {
    pub(super) async fn folder_documents(
        self: &Arc<Self>,
        project: &str,
        params: &Value,
    ) -> anyhow::Result<Value> {
        let search = params["search"].as_str().unwrap_or_default();
        let designs = params["designs"] == true;
        if let Some(place) = params["place"].as_str().filter(|place| !place.is_empty()) {
            return self.placed_documents(project, place, search, designs).await;
        }
        let top = self
            .engine
            .store
            .get_project(&ProjectId(project.to_string()))?
            .filter(|p| p.parent.is_none())
            .ok_or_else(|| anyhow::anyhow!("there is no project `{project}` here"))?;
        let o = self.siblings.project_orchestrator(&top.id)?;
        of(&o, &self.engine, search, designs).await
    }
}

/// The chat that opens the files of `project`: its newest, else, when only its agents have chats,
/// the anchor a joined computer was given (it may act on no other chat here), or the one to
/// stand on, stored only once something is said.
pub(super) fn chat_of(engine: &Engine, project: &ProjectId) -> anyhow::Result<String> {
    if let Some(newest) = chats(&engine.store, project)?.into_iter().next() {
        return Ok(newest);
    }
    if let Some(anchor) = super::hub::anchor_of(engine, project)? {
        return Ok(anchor);
    }
    let made = ark_sdk::prelude::ark_runtime::Session::unsaid(engine, project)?;
    Ok(made.id().to_string())
}

/// The chats of `project`, newest first.
fn chats(store: &ark_store::Store, project: &ProjectId) -> ark_store::Result<Vec<String>> {
    let chats = store.list_sessions(Some(project))?;
    let id = |chat: &Value| chat["id"].as_str().map(str::to_string);
    Ok(chats.iter().filter_map(id).collect())
}

/// `documents` newest first, `more` for how many others there were, `whole` false when some
/// folders were not looked at. `session` is the chat that opens the file: one of the project, or
/// of the agent whose own folder it is in (ADR 0124).
/// With `designs` its HTML designs, not its documents.
pub(super) async fn of(
    o: &Orchestrator,
    engine: &Engine,
    search: &str,
    designs: bool,
) -> anyhow::Result<Value> {
    let project = &o.project().id;
    let mut folders = vec![(engine.workspace_dir(project)?, chat_of(engine, project)?)];
    for agent in o.agents() {
        if agent.state == AgentState::Terminated {
            continue;
        }
        let chats = match agent.session {
            Some(main) => vec![main],
            None => chats(&engine.store, &ProjectId(agent.scope))?,
        };
        for session in chats {
            let Some(scope) = agent_chat_scope(engine, project.as_str(), &session)? else {
                continue;
            };
            // An agent whose folder is gone has no documents; the others still show.
            match engine.workspace_dir(&scope) {
                Ok(folder) if folders.iter().any(|(have, _)| *have == folder) => {}
                Ok(folder) => folders.push((folder, session)),
                Err(_) => {}
            }
            break;
        }
    }
    let mut look = match designs {
        true => Look::designs(search),
        false => Look::new(search),
    };
    tokio::task::spawn_blocking(move || {
        let mut found: Vec<(Paper, String, PathBuf)> = Vec::new();
        for (folder, session) in folders {
            let under = look.under(&folder);
            found.extend(
                under
                    .into_iter()
                    .map(|document| (document, session.clone(), folder.clone())),
            );
        }
        found.sort_by(|(a, ..), (b, ..)| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
        let more = found.len().saturating_sub(DOCUMENTS);
        found.truncate(DOCUMENTS);
        let documents: Vec<Value> = found
            .into_iter()
            .map(|(document, session, folder)| {
                json!({
                    "path": document.path,
                    "kind": document.kind.as_str(),
                    "modified": document.modified,
                    "folder": folder,
                    "session": session,
                })
            })
            .collect();
        json!({ "documents": documents, "more": more, "whole": look.whole })
    })
    .await
    .map_err(Into::into)
}
