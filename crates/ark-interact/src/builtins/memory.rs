use ark_sdk::prelude::ark_core::{MemorySource, MemoryState, ProjectMemory};
use ark_sdk::prelude::ark_runtime;

use crate::{
    command::{Command, Reply},
    interaction::Interaction,
    report::{Report, Row, Table, Tone},
};

pub struct Memory;

/// What reflect used today against its cap (ADR 0166), with dollars when the model has a price.
fn spend_line(ix: &Interaction) -> anyhow::Result<String> {
    use ark_runtime::learn;
    let store = &ix.engine().store;
    let (cap, today) = (
        learn::cap(store)?,
        learn::day(store, ark_os::time::now_ms())?,
    );
    if cap == 0 {
        return Ok("Learning from what you do is off.".into());
    }
    let mut line = format!("Learning today: {} of {cap} tokens", today.tokens());
    if learn::cap_from_env() {
        line.push_str(" (the cap is set by ARK_LEARN_TOKENS)");
    }
    if !today.model.is_empty() {
        line.push_str(&format!(", on {}", today.model));
    }
    if let Some(price) = ix.pricing() {
        line.push_str(&format!(
            ", ${:.4}",
            price.cost(today.prompt, 0, today.completion)
        ));
    }
    line.push_str(if today.tokens() >= cap {
        ". The cap is used: learning resumes tomorrow."
    } else {
        "."
    });
    Ok(line)
}

fn state(memory: &ProjectMemory) -> &'static str {
    match memory.state {
        MemoryState::Pending => "Needs review",
        MemoryState::Active if memory.lesson.is_some() => "Learned",
        MemoryState::Active => "Remembered",
        MemoryState::Rejected => "Rejected",
        MemoryState::Superseded { .. } => "Replaced",
        MemoryState::Forgotten => "Forgotten",
    }
}

fn show(memory: &ProjectMemory) -> Report {
    let mut report = Report::titled("Project memory")
        .field("ID", memory.id.to_string())
        .field("State", state(memory));
    if memory.state == MemoryState::Forgotten {
        return report;
    }
    report = report
        .field("Topic", &memory.topic)
        .text(&memory.body)
        .field(
            "Source",
            match &memory.source {
                MemorySource::Person { session } => format!("Your correction in chat {session}"),
                MemorySource::Agent { invocation } => format!("Suggested from [inv:{invocation}]"),
                MemorySource::Learned { agent } => format!("Learned for {agent} from what you did"),
            },
        );
    if let Some(lesson) = &memory.lesson {
        report = report.field("When", &lesson.when);
    }
    if let Some(id) = &memory.replaces {
        report = report.field("Replaces", id.to_string());
    }
    if let MemoryState::Superseded { by } = &memory.state {
        report = report.action("Show replacement", format!("/memory show {by}"));
    }
    if memory.state == MemoryState::Pending {
        report = report
            .action("Accept", format!("/memory accept {}", memory.id))
            .action("Reject", format!("/memory reject {}", memory.id));
    }
    report.action("Forget", format!("/memory forget {}", memory.id))
}

#[async_trait::async_trait]
impl Command for Memory {
    meta!("memory", "Review and remember project corrections");
    fn usage(&self) -> &str {
        "[show|accept|reject|forget <id> | remember <topic> | <correction> | replace <id> | <correction> | budget <tokens>]"
    }
    async fn run(&self, ix: &mut Interaction, args: &str) -> anyhow::Result<Reply> {
        use ark_runtime::memory::MemoryReview;
        let store = &ix.engine().store;
        let project = &ix.project().id;
        let reviewer = ix.session().id();
        let (verb, rest) = args
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or((args.trim(), ""));
        match verb {
            "" | "list" => {
                let memories = store.project_memories(project)?;
                let mut table = Table::with_header(&["Topic", "State"]);
                for m in memories.iter().filter(|m| matches!(m.state, MemoryState::Active | MemoryState::Pending)) {
                    table.push(Row { cells: vec![if m.topic.starts_with(ark_sdk::prelude::ark_runtime::memory::PERSON_SAID) || m.lesson.is_some() { crate::fmt::clip(&m.body, 80) } else { m.topic.clone() }.into(), state(m).into()], tone: Tone::Normal, command: Some(format!("/memory show {}",m.id)) });
                }
                let mut report = Report::titled("Project memory");
                if table.rows.is_empty() { report = report.text("No project memories yet."); }
                else { report = report.table(table); }
                Ok(report
                    .note("/memory remember topic | correction")
                    .note(spend_line(ix)?)
                    .into())
            }
            "budget" => {
                if !rest.trim().is_empty() {
                    let tokens = rest.trim().parse().map_err(|_| {
                        anyhow::anyhow!("Use /memory budget <tokens>; 0 turns learning off")
                    })?;
                    ark_runtime::learn::set_cap(store, tokens)?;
                }
                Ok(Report::titled("Learning budget").text(spend_line(ix)?).into())
            }
            "show" => Ok(show(&store.project_memory(project, rest.trim())?).into()),
            "remember" | "replace" => {
                let (key, correction) = rest.split_once('|').ok_or_else(|| anyhow::anyhow!("Use /memory {verb} {} | correction", if verb == "remember" { "topic" } else { "id" }))?;
                let previous = if verb == "replace" { Some(store.project_memory(project, key.trim())?) } else { None };
                let topic = previous.as_ref().map(|m| m.topic.as_str()).unwrap_or(key.trim());
                let memory = store.record_memory(project, topic, correction, MemorySource::Person { session: reviewer.clone() }, previous.as_ref().map(|m| m.id.clone()))?;
                Ok(show(&memory).into())
            }
            "forget" if store.project_memory(project, rest.trim())?.lesson.is_some() => {
                ark_runtime::memory::forget_lesson(store, project, rest.trim())?;
                Ok(show(&store.project_memory(project, rest.trim())?).into())
            }
            "accept" | "reject" | "forget" => {
                let review = match verb { "accept" => MemoryReview::Accept, "reject" => MemoryReview::Reject, _ => MemoryReview::Forget };
                Ok(show(&store.review_memory(project, rest.trim(), review, reviewer)?).into())
            }
            _ => anyhow::bail!("Use /memory, /memory budget tokens, /memory show id, /memory remember topic | correction, /memory replace id | correction, /memory accept id, /memory reject id, or /memory forget id"),
        }
    }
}
