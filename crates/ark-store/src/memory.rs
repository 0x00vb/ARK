use ark_core::{Lesson, MemorySource, MemoryState, NoteId, ProjectId, ProjectMemory, SessionId};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use time::OffsetDateTime;

use crate::{Result, Store, StoreError};

const KIND: &str = "project_memory";
const MAX_RECORDS: usize = 512;
/// The most memory records one project keeps.
pub const MEMORY_MAX: usize = MAX_RECORDS;
/// Active lessons one project keeps for each of the three scopes (ADR 0166).
pub const LESSONS_PER_SCOPE: usize = 24;
/// A lesson nobody confirmed for this long is retired when the next one is written.
pub const LESSON_STALE_DAYS: i64 = 90;
/// Times the person may do what a lesson advises against before it is retired.
const LESSON_MISSES: u32 = 2;

pub enum MemoryReview {
    Accept,
    Reject,
    Forget,
}

/// What reflect or the person says about an active lesson (ADR 0166).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LessonNote {
    /// It held: it is not stale, and its misses start again.
    Confirm,
    /// The person did what it advises against; at two it is retired.
    Missed,
    /// It no longer applies: it is rejected, kept for its evidence.
    Retire,
    /// The person asked to forget it: its words are cleared.
    Forget,
}

fn invalid(message: &str) -> StoreError {
    StoreError::Memory(message.into())
}

fn checked_text<'a>(topic: &'a str, body: &'a str) -> Result<(&'a str, &'a str)> {
    let (topic, body) = (topic.trim(), body.trim());
    if topic.is_empty() || topic.len() > 128 || topic.contains(['\n', '\r', '|']) {
        return Err(invalid(
            "topic must be one line of 1 to 128 bytes without |",
        ));
    }
    if body.is_empty() || body.len() > 2000 {
        return Err(invalid("correction must contain 1 to 2000 bytes"));
    }
    Ok((topic, body))
}

fn read(db: &Connection, project: &ProjectId, id: &str) -> Result<ProjectMemory> {
    let raw: Option<String> = db
        .query_row(
            "SELECT json FROM records WHERE kind=?1 AND scope=?2 AND id=?3",
            params![KIND, project.as_str(), id],
            |row| row.get(0),
        )
        .optional()?;
    let memory: ProjectMemory =
        serde_json::from_str(&raw.ok_or_else(|| invalid("memory not found in this project"))?)?;
    if memory.project != *project || memory.id.as_str() != id {
        return Err(invalid("memory scope is invalid"));
    }
    Ok(memory)
}

fn write(db: &Connection, memory: &ProjectMemory) -> Result<()> {
    crate::not_moving(db, &memory.project)?;
    db.execute(
        "INSERT OR REPLACE INTO records(kind,id,scope,updated_at,json) VALUES(?1,?2,?3,?4,?5)",
        params![
            KIND,
            memory.id.as_str(),
            memory.project.as_str(),
            memory.updated_at.to_string(),
            serde_json::to_string(memory)?
        ],
    )?;
    Ok(())
}

fn scoped(db: &Connection, project: &ProjectId) -> Result<Vec<ProjectMemory>> {
    let mut stmt =
        db.prepare("SELECT json FROM records WHERE kind=?1 AND scope=?2 AND COALESCE(json_extract(json, '$.state.kind'),'') NOT IN ('rejected','superseded','forgotten') ORDER BY rowid")?;
    let rows = stmt.query_map(params![KIND, project.as_str()], |row| {
        row.get::<_, String>(0)
    })?;
    let mut out = Vec::new();
    for row in rows {
        if out.len() >= MAX_RECORDS {
            return Err(invalid("project memory limit exceeded"));
        }
        let memory: ProjectMemory = serde_json::from_str(&row?)?;
        if memory.project != *project {
            return Err(invalid("memory scope is invalid"));
        }
        out.push(memory);
    }
    Ok(out)
}

fn activate(
    db: &Connection,
    memory: &mut ProjectMemory,
    reviewer: Option<&SessionId>,
) -> Result<()> {
    if scoped(db, &memory.project)?.iter().any(|m| {
        m.id != memory.id
            && m.topic.eq_ignore_ascii_case(&memory.topic)
            && m.state == MemoryState::Active
            && memory.replaces.as_ref() != Some(&m.id)
    }) {
        return Err(invalid(
            "this topic changed; propose an explicit replacement",
        ));
    }
    if let Some(id) = &memory.replaces {
        let mut previous = read(db, &memory.project, id.as_str())?;
        if previous.state != MemoryState::Active {
            return Err(invalid(
                "the previous memory changed; review its current replacement",
            ));
        }
        previous.state = MemoryState::Superseded {
            by: memory.id.clone(),
        };
        previous.updated_at = memory.updated_at;
        write(db, &previous)?;
    }
    memory.state = MemoryState::Active;
    memory.reviewed_by = reviewer.cloned();
    Ok(())
}

/// What an agent move does with the chat, memory and notes of the agent's project.
pub enum Belongings<'a> {
    Keep,
    /// Delete its memory and notes: the other computer has them.
    Purge,
    /// Join what arrived to what is here, by id.
    Arrive {
        session: (&'a str, &'a serde_json::Value),
        memories: &'a [ProjectMemory],
        notes: &'a [ark_core::Note],
    },
}

impl Store {
    /// Active and pending memory only. Retired records remain addressable by exact id.
    pub fn project_memories(&self, project: &ProjectId) -> Result<Vec<ProjectMemory>> {
        scoped(&self.db.lock().unwrap(), project)
    }

    /// Every memory of `project`, the rejected, superseded and forgotten ones too.
    pub fn all_memories(&self, project: &ProjectId) -> Result<Vec<ProjectMemory>> {
        let db = self.db.lock().unwrap();
        let mut stmt =
            db.prepare("SELECT json FROM records WHERE kind=?1 AND scope=?2 ORDER BY rowid")?;
        let rows = stmt.query_map(params![KIND, project.as_str()], |row| {
            row.get::<_, String>(0)
        })?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    /// The one write of an agent move (ADR 0114): `put` and `delete` records and what the
    /// agent knows in its own project `scope`, all or nothing.
    pub fn move_agent(
        &self,
        scope: &ProjectId,
        put: &[(&str, &str, &str, &serde_json::Value)],
        delete: &[(&str, &str)],
        belongings: Belongings,
    ) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = crate::rfc(OffsetDateTime::now_utc());
        for (kind, id) in delete {
            tx.execute(
                "DELETE FROM records WHERE kind=?1 AND id=?2",
                params![kind, id],
            )?;
        }
        for (kind, id, owner, value) in put {
            tx.execute(
                "INSERT OR REPLACE INTO records(kind,id,scope,updated_at,json) VALUES(?1,?2,?3,?4,?5)",
                params![kind, id, owner, now, serde_json::to_string(value)?],
            )?;
        }
        match belongings {
            Belongings::Keep => {}
            Belongings::Purge => {
                tx.execute(
                    "DELETE FROM records WHERE kind=?1 AND scope=?2",
                    params![KIND, scope.as_str()],
                )?;
                tx.execute("DELETE FROM notes WHERE project_id=?1", [scope.as_str()])?;
            }
            Belongings::Arrive {
                session: (chat, record),
                memories,
                notes,
            } => {
                tx.execute(
                    "INSERT OR REPLACE INTO sessions(id, project_id, updated_at, json) VALUES(?1, ?2, ?3, ?4)",
                    params![chat, scope.as_str(), now, serde_json::to_string(record)?],
                )?;
                for memory in memories {
                    // A forgotten memory has no topic and no words left to check.
                    if memory.state != MemoryState::Forgotten {
                        checked_text(&memory.topic, &memory.body)?;
                    }
                    let mut memory = memory.clone();
                    memory.project = scope.clone();
                    write(&tx, &memory)?;
                }
                for note in notes {
                    crate::write_note(&tx, scope, note)?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn project_memory(&self, project: &ProjectId, id: &str) -> Result<ProjectMemory> {
        read(&self.db.lock().unwrap(), project, id)
    }

    /// A person's correction is active; an agent's suggestion always waits for review.
    /// Replacement and its predecessor's retirement are one transaction.
    pub fn record_memory(
        &self,
        project: &ProjectId,
        topic: &str,
        body: &str,
        source: MemorySource,
        replaces: Option<NoteId>,
    ) -> Result<ProjectMemory> {
        let (topic, body) = checked_text(topic, body)?;
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let project_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)",
            [project.as_str()],
            |row| row.get(0),
        )?;
        if !project_exists {
            return Err(invalid("project not found"));
        }
        match &source {
            MemorySource::Person { session } => {
                let valid: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND project_id=?2)",
                    params![session.as_str(), project.as_str()],
                    |row| row.get(0),
                )?;
                if !valid {
                    return Err(invalid("source chat not found in this project"));
                }
            }
            MemorySource::Agent { invocation } => {
                let valid: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM invocations WHERE id=?1 AND project_id=?2)",
                    params![invocation.as_str(), project.as_str()],
                    |row| row.get(0),
                )?;
                if !valid {
                    return Err(invalid("source call not found in this project"));
                }
            }
            MemorySource::Learned { .. } => {
                return Err(invalid("a lesson is written with record_lesson"))
            }
        }
        let records = scoped(&tx, project)?;
        for existing in &records {
            if existing.topic.eq_ignore_ascii_case(topic)
                && existing.body == body
                && existing.replaces == replaces
            {
                if let MemorySource::Person { session } = &source {
                    let mut existing = existing.clone();
                    if existing.state == MemoryState::Pending {
                        existing.updated_at = OffsetDateTime::now_utc();
                        activate(&tx, &mut existing, Some(session))?;
                        write(&tx, &existing)?;
                        tx.commit()?;
                    }
                    return Ok(existing);
                }
                if existing.state == MemoryState::Pending {
                    return Ok(existing.clone());
                }
            }
        }
        if records.len() >= MAX_RECORDS
            && !(replaces.is_some() && matches!(source, MemorySource::Person { .. }))
        {
            return Err(invalid(
                "project has 512 active or pending memories; review or forget one first",
            ));
        }
        if let Some(id) = &replaces {
            let previous = read(&tx, project, id.as_str())?;
            if previous.state != MemoryState::Active || !previous.topic.eq_ignore_ascii_case(topic)
            {
                return Err(invalid(
                    "replacement must name an active memory with the same topic",
                ));
            }
        } else if records
            .iter()
            .any(|m| m.topic.eq_ignore_ascii_case(topic) && m.state == MemoryState::Active)
        {
            return Err(invalid(
                "this topic already has a memory; replace it explicitly",
            ));
        }
        let now = OffsetDateTime::now_utc();
        let mut memory = ProjectMemory {
            id: NoteId::new(),
            project: project.clone(),
            topic: topic.into(),
            body: body.into(),
            source,
            state: MemoryState::Pending,
            replaces,
            reviewed_by: None,
            lesson: None,
            created_at: now,
            updated_at: now,
        };
        if let MemorySource::Person { session } = &memory.source {
            let reviewer = session.clone();
            activate(&tx, &mut memory, Some(&reviewer))?;
        }
        write(&tx, &memory)?;
        tx.commit()?;
        Ok(memory)
    }

    pub fn review_memory(
        &self,
        project: &ProjectId,
        id: &str,
        review: MemoryReview,
        reviewer: &SessionId,
    ) -> Result<ProjectMemory> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut memory = read(&tx, project, id)?;
        let valid: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND project_id=?2)",
            params![reviewer.as_str(), project.as_str()],
            |row| row.get(0),
        )?;
        if !valid {
            return Err(invalid("review chat not found in this project"));
        }
        memory.updated_at = OffsetDateTime::now_utc();
        match review {
            MemoryReview::Forget => {
                memory.topic.clear();
                memory.body.clear();
                memory.state = MemoryState::Forgotten;
                memory.reviewed_by = Some(reviewer.clone());
            }
            MemoryReview::Accept if memory.state == MemoryState::Active => return Ok(memory),
            MemoryReview::Reject if memory.state == MemoryState::Rejected => return Ok(memory),
            MemoryReview::Accept | MemoryReview::Reject if memory.state != MemoryState::Pending => {
                return Err(invalid("only a pending memory can be reviewed"))
            }
            MemoryReview::Accept => {
                if scoped(&tx, project)?.iter().any(|m| {
                    m.topic.eq_ignore_ascii_case(&memory.topic)
                        && m.state == MemoryState::Active
                        && memory.replaces.as_ref() != Some(&m.id)
                }) {
                    return Err(invalid(
                        "this topic changed; propose an explicit replacement",
                    ));
                }
                activate(&tx, &mut memory, Some(reviewer))?;
            }
            MemoryReview::Reject => {
                memory.state = MemoryState::Rejected;
                memory.reviewed_by = Some(reviewer.clone());
            }
        }
        write(&tx, &memory)?;
        tx.commit()?;
        Ok(memory)
    }
}

impl Store {
    /// Write a lesson learned for `agent` (ADR 0166). It is active at once: a person's sentence
    /// on the same topic is never replaced, a lesson on it is, with the same words it is
    /// left as it is. A project keeps [`LESSONS_PER_SCOPE`] active lessons for each scope;
    /// lessons nobody confirmed for [`LESSON_STALE_DAYS`] are retired first.
    pub fn record_lesson(
        &self,
        project: &ProjectId,
        agent: &str,
        topic: &str,
        body: &str,
        lesson: Lesson,
    ) -> Result<ProjectMemory> {
        let (topic, body) = checked_text(topic, body)?;
        if agent.trim().is_empty() {
            return Err(invalid("a lesson names the agent it is for"));
        }
        if crate::grants_power(&format!("{topic}\n{}\n{body}", lesson.when), &[]) {
            return Err(invalid(
                "a lesson is guidance on style, not a permission, a place or a secret",
            ));
        }
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let project_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)",
            [project.as_str()],
            |row| row.get(0),
        )?;
        if !project_exists {
            return Err(invalid("project not found"));
        }
        let now = OffsetDateTime::now_utc();
        let stale = now - time::Duration::days(LESSON_STALE_DAYS);
        for mut old in scoped(&tx, project)? {
            if old.lesson.is_some() && old.state == MemoryState::Active && old.updated_at < stale {
                old.state = MemoryState::Rejected;
                old.updated_at = now;
                write(&tx, &old)?;
            }
        }
        let records = scoped(&tx, project)?;
        let previous = records
            .iter()
            .find(|m| m.topic.eq_ignore_ascii_case(topic) && m.state == MemoryState::Active);
        if let Some(previous) = previous {
            let Some(held) = &previous.lesson else {
                return Err(invalid("this topic already has a memory of the person's"));
            };
            if previous.body == body && held.scope == lesson.scope && held.when == lesson.when {
                return Ok(previous.clone());
            }
        }
        let same_scope = records
            .iter()
            .filter(|m| {
                m.state == MemoryState::Active
                    && m.lesson.as_ref().is_some_and(|l| l.scope == lesson.scope)
                    && previous.is_none_or(|p| p.id != m.id)
            })
            .count();
        if same_scope >= LESSONS_PER_SCOPE {
            return Err(invalid(
                "this scope already has 24 lessons; retire one first",
            ));
        }
        if previous.is_none() && records.len() >= MAX_RECORDS {
            return Err(invalid(
                "project has 512 active or pending memories; review or forget one first",
            ));
        }
        let mut memory = ProjectMemory {
            id: NoteId::new(),
            project: project.clone(),
            topic: topic.into(),
            body: body.into(),
            source: MemorySource::Learned {
                agent: agent.trim().into(),
            },
            state: MemoryState::Pending,
            replaces: previous.map(|p| p.id.clone()),
            reviewed_by: None,
            lesson: Some(Lesson {
                missed: 0,
                ..lesson
            }),
            created_at: now,
            updated_at: now,
        };
        activate(&tx, &mut memory, None)?;
        write(&tx, &memory)?;
        tx.commit()?;
        Ok(memory)
    }

    /// Say what happened to the active lesson `id`: see [`LessonNote`].
    pub fn note_lesson(
        &self,
        project: &ProjectId,
        id: &str,
        note: LessonNote,
    ) -> Result<ProjectMemory> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut memory = read(&tx, project, id)?;
        let Some(lesson) = memory.lesson.as_mut() else {
            return Err(invalid("that memory is not a lesson"));
        };
        if memory.state != MemoryState::Active {
            return Err(invalid("that lesson is retired"));
        }
        memory.updated_at = OffsetDateTime::now_utc();
        match note {
            LessonNote::Confirm => lesson.missed = 0,
            LessonNote::Missed => {
                lesson.missed += 1;
                if lesson.missed >= LESSON_MISSES {
                    memory.state = MemoryState::Rejected;
                }
            }
            LessonNote::Retire => memory.state = MemoryState::Rejected,
            LessonNote::Forget => {
                memory.topic.clear();
                memory.body.clear();
                memory.state = MemoryState::Forgotten;
            }
        }
        write(&tx, &memory)?;
        tx.commit()?;
        Ok(memory)
    }
}
