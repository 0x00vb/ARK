use crate::{AgentRecord, AgentState, OrchError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentContact {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub role: String,
    pub state: AgentState,
    pub created_ms: u64,
    pub updated_ms: u64,
}

/// Read identities without opening conversations, resolving models or starting work.
pub fn agent_contacts(
    store: &ark_store::Store,
    project: &str,
) -> Result<Vec<AgentContact>, OrchError> {
    let mut contacts = Vec::new();
    for value in store.list_records(crate::orchestrator::AGENT, Some(project))? {
        let record: AgentRecord = serde_json::from_value(value)?;
        if record.project != project {
            return Err(OrchError::NotAllowed(
                "agent belongs to another project".into(),
            ));
        }
        if !record.is_colleague() {
            continue;
        }
        contacts.push(AgentContact {
            name: record.name,
            title: record.spec.title,
            description: record.spec.description,
            role: record.spec.role,
            state: record.state,
            created_ms: record.created_ms,
            updated_ms: record.updated_ms,
        });
    }
    contacts.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(contacts)
}

/// Mark the agent each schedule made for itself (`own_agent`) as [`AgentKind::ForSchedule`] in
/// every project of `store`, for records from before the kind was kept. A host runs it once at
/// start, so lists that read agent records without loading a project see the kind (ADR 0120).
/// Returns how many it marked.
pub fn mark_schedule_agents(store: &ark_store::Store) -> Result<usize, OrchError> {
    let mut marked = 0;
    for project in store.list_projects()? {
        let scope = project.id.as_str();
        let own: Vec<String> = store
            .list_records(crate::schedule::SCHEDULE, Some(scope))?
            .into_iter()
            .filter(|s| s["own_agent"] == true)
            .filter_map(|s| s["agent"].as_str().map(str::to_string))
            .collect();
        if own.is_empty() {
            continue;
        }
        for value in store.list_records(crate::orchestrator::AGENT, Some(scope))? {
            let Ok(mut record) = serde_json::from_value::<AgentRecord>(value) else {
                continue;
            };
            if record.is_colleague() && own.contains(&record.name) {
                record.kind = crate::record::AgentKind::ForSchedule;
                let id = format!("{scope}/{}", record.name);
                store.put_record(
                    crate::orchestrator::AGENT,
                    &id,
                    scope,
                    &serde_json::to_value(&record)?,
                )?;
                marked += 1;
            }
        }
    }
    Ok(marked)
}
