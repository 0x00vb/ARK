//! `ark-bench doctor`: find simple failures in an ARK store's real turns, without a model.
//!
//! It reads `session_turns` (one JSON per finished turn) and `events` (every step of agent
//! work) from a store's `meta.db`, opened read-only so a running app keeps its writer lock.
//! Evidence passes [`ark_store::scrub_text`] and is cut to [`DETAIL_CHARS`].

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

/// The longest piece of evidence a finding carries.
pub const DETAIL_CHARS: usize = 120;
/// A tool result this long after its call is a long wait.
pub const LONG_WAIT_SECS: i64 = 120;
/// How far past the wait it asked for a command may answer.
const WAIT_SLACK_SECS: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Signature {
    /// A one-line reply with no tool call ended the turn, and the person had to push.
    #[serde(rename = "stall.note")]
    StallNote,
    /// Any other turn the person had to push ("y?", "continue").
    #[serde(rename = "stall.nudged")]
    StallNudged,
    /// An interrupted turn the next one did not run again, or the last one an hour later.
    #[serde(rename = "turn.dead")]
    TurnDead,
    /// A one-line reply that says work was done, with no tool call.
    #[serde(rename = "claim.uncalled")]
    ClaimUncalled,
    /// A tool whose result came more than [`LONG_WAIT_SECS`] after its call, past any wait it
    /// asked for.
    #[serde(rename = "tool.long_wait")]
    ToolLongWait,
    /// More than 1 in 5 of a turn's tool calls repeated an earlier one.
    #[serde(rename = "calls.repeated")]
    CallsRepeated,
    /// The model provider had to be asked again.
    #[serde(rename = "provider.retry")]
    ProviderRetry,
    /// A finished turn with no answer.
    #[serde(rename = "answer.empty")]
    AnswerEmpty,
}

impl Signature {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StallNote => "stall.note",
            Self::StallNudged => "stall.nudged",
            Self::TurnDead => "turn.dead",
            Self::ClaimUncalled => "claim.uncalled",
            Self::ToolLongWait => "tool.long_wait",
            Self::CallsRepeated => "calls.repeated",
            Self::ProviderRetry => "provider.retry",
            Self::AnswerEmpty => "answer.empty",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Place {
    Turn { chat: String, index: u32 },
    Step { task: String, action: String },
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Turn { chat, index } => write!(f, "chat {chat} turn {index}"),
            Self::Step { task, action } => write!(f, "task {task} {action}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub signature: Signature,
    pub place: Place,
    pub at: String,
    pub detail: String,
}

/// What a scan found, and how many rows it could not read (bad JSON, a missing or malformed
/// time). A store without one of the tables reads as empty there.
#[derive(Debug, Default, Serialize)]
pub struct Scan {
    pub findings: Vec<Finding>,
    pub unreadable: usize,
}

/// Scan the store at `path` (a store folder or its `meta.db`). With `since`, rows older than it
/// are skipped. Findings come sorted by signature, then time.
pub fn scan(path: &Path, since: Option<OffsetDateTime>) -> Result<Scan> {
    let file = if path.is_dir() {
        path.join("meta.db")
    } else {
        path.to_path_buf()
    };
    let db = open(&file)?;
    let mut out = Scan::default();
    if has_table(&db, "session_turns")? {
        turns(&db, since, &mut out)?;
    }
    if has_table(&db, "events")? {
        steps(&db, since, &mut out)?;
    }
    out.findings
        .sort_by(|a, b| (a.signature, &a.at).cmp(&(b.signature, &b.at)));
    Ok(out)
}

/// Read-only, so a running app keeps its writer lock.
fn open(file: &Path) -> Result<Connection> {
    anyhow::ensure!(file.exists(), "no store at {}", file.display());
    let db = Connection::open_with_flags(
        file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("open {} read-only", file.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(db)
}

fn has_table(db: &Connection, name: &str) -> Result<bool> {
    Ok(db
        .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")?
        .exists([name])?)
}

fn instant(at: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(at, &Rfc3339).ok()
}

fn turns(db: &Connection, since: Option<OffsetDateTime>, out: &mut Scan) -> Result<()> {
    let mut stmt =
        db.prepare("SELECT session_id, idx, json FROM session_turns ORDER BY session_id, idx")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut chats: Vec<(String, Vec<(u32, Value)>)> = Vec::new();
    for row in rows {
        let (chat, index, json) = row?;
        let (Ok(index), Ok(turn)) = (u32::try_from(index), serde_json::from_str::<Value>(&json))
        else {
            out.unreadable += 1;
            continue;
        };
        match chats.last_mut() {
            Some((last, list)) if *last == chat => list.push((index, turn)),
            _ => chats.push((chat, vec![(index, turn)])),
        }
    }
    for (chat, list) in &chats {
        for (n, (index, turn)) in list.iter().enumerate() {
            let at = text(turn, "at");
            let Some(when) = instant(at) else {
                out.unreadable += 1;
                continue;
            };
            if since.is_some_and(|s| when < s) {
                continue;
            }
            let next = list.get(n + 1).map(|(_, t)| t);
            let place = Place::Turn {
                chat: chat.clone(),
                index: *index,
            };
            let stale = OffsetDateTime::now_utc() - when > time::Duration::HOUR;
            for (signature, detail) in turn_findings(turn, next, stale) {
                out.findings.push(Finding {
                    signature,
                    place: place.clone(),
                    at: at.to_string(),
                    detail: evidence(&detail),
                });
            }
        }
    }
    Ok(())
}

fn turn_findings(turn: &Value, next: Option<&Value>, stale: bool) -> Vec<(Signature, String)> {
    let metrics = &turn["metrics"];
    let count = |key: &str| metrics[key].as_u64().unwrap_or(0);
    let answer = text(turn, "answer");
    let incomplete = turn["incomplete"].as_bool().unwrap_or(false);
    let cancelled = turn["cancelled"].as_bool().unwrap_or(false);
    let no_calls = count("tool_calls") == 0;
    let one_line = ark_runtime::reads_as_note(answer);
    let asked = answer.trim_end().ends_with(['?', '\u{ff1f}']);
    let mut out = Vec::new();
    match next.map(|t| text(t, "input")) {
        Some(push) if is_nudge(push) && !incomplete && !cancelled && !asked => {
            if no_calls && one_line {
                out.push((Signature::StallNote, answer.to_string()));
            } else {
                out.push((Signature::StallNudged, format!("then: {push}")));
            }
        }
        _ => {}
    }
    // The same request next means it ran again. With no next turn, it may still resume.
    let left = next.map_or(stale, |t| text(t, "input") != text(turn, "input"));
    if incomplete && left {
        out.push((Signature::TurnDead, text(turn, "input").to_string()));
    }
    if no_calls && one_line && !cancelled && claims_work(answer) {
        out.push((Signature::ClaimUncalled, answer.to_string()));
    }
    if count("duplicate_tool_calls").saturating_mul(5) > count("tool_calls") {
        out.push((
            Signature::CallsRepeated,
            format!(
                "{} repeated of {}",
                count("duplicate_tool_calls"),
                count("tool_calls")
            ),
        ));
    }
    if count("provider_retries") > 0 {
        out.push((
            Signature::ProviderRetry,
            format!("{} retries", count("provider_retries")),
        ));
    }
    if answer.trim().is_empty() && !cancelled && !incomplete {
        out.push((Signature::AnswerEmpty, text(turn, "input").to_string()));
    }
    out
}

fn steps(db: &Connection, since: Option<OffsetDateTime>, out: &mut Scan) -> Result<()> {
    let mut stmt = db.prepare(
        "SELECT at, json FROM events WHERE stream LIKE 'orch:%' \
         AND (json LIKE '%\"tool_call\"%' OR json LIKE '%\"tool_result\"%') ORDER BY seq",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut open = HashMap::new();
    for row in rows {
        let (at, json) = row?;
        let (Some(when), Ok(value)) = (instant(&at), serde_json::from_str::<Value>(&json)) else {
            out.unreadable += 1;
            continue;
        };
        let event = &value["event"];
        let key = (
            text(&value, "task").to_string(),
            text(event, "id").to_string(),
        );
        match text(event, "type") {
            "tool_call" => {
                let what = event["input"]["command"]
                    .as_str()
                    .map_or_else(|| event["input"].to_string(), str::to_string);
                let action = text(event, "action").to_string();
                if let Some(limit) = long_after(&action, &event["input"]) {
                    open.insert(key, (when, limit, action, what));
                }
            }
            "tool_result" => {
                if let Some((start, limit, action, what)) = open.remove(&key) {
                    let secs = (when - start).whole_seconds();
                    if secs > limit && since.is_none_or(|s| when >= s) {
                        out.findings.push(Finding {
                            signature: Signature::ToolLongWait,
                            place: Place::Step {
                                task: key.0,
                                action,
                            },
                            at,
                            detail: evidence(&format!("{secs}s: {what}")),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The seconds after which a call's result is a long wait. A wait the call asked for is not
/// one; `None` when waiting is all the call does.
fn long_after(action: &str, input: &Value) -> Option<i64> {
    match action {
        "browser.wait" | "agents.delegate" | "agents.wait" => None,
        "process.start" | "process.list" => {
            let asked = input["wait"].as_i64().unwrap_or(0);
            Some(asked.saturating_add(WAIT_SLACK_SECS).max(LONG_WAIT_SECS))
        }
        _ => Some(LONG_WAIT_SECS),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

/// The person's words only push the agent on: "y?", "sigue", "continue". English and Spanish.
fn is_nudge(input: &str) -> bool {
    const PUSHES: &[&str] = &[
        "y",
        "and",
        "sigue",
        "segui",
        "seguí",
        "continua",
        "continuá",
        "continue",
        "go on",
        "dale",
        "ok",
        "entonces",
        "y entonces",
        "hacelo",
        "do it",
        "keep going",
    ];
    let words = input
        .trim()
        .trim_end_matches(['?', '!', '.', '\u{ff1f}'])
        .trim()
        .to_lowercase();
    input.trim().chars().count() <= 20 && PUSHES.contains(&words.as_str())
}

/// A reply that says work was done, in English or Spanish.
fn claims_work(answer: &str) -> bool {
    const DONE: &[&str] = &[
        "opened",
        "done",
        "created",
        "updated",
        "merged",
        "deployed",
        "saved",
        "sent",
        "fixed",
        "listo",
        "hecho",
        "abrí",
        "creé",
        "actualicé",
        "guardé",
        "envié",
        "arreglé",
    ];
    let first = answer
        .trim()
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("")
        .to_lowercase();
    DONE.contains(&first.as_str()) || answer.trim().to_lowercase().starts_with("i've ")
}

fn evidence(text: &str) -> String {
    let clean = ark_store::scrub_text(&text.replace('\n', " "));
    let mut cut: String = clean.chars().take(DETAIL_CHARS).collect();
    if clean.chars().count() > DETAIL_CHARS {
        cut.push('\u{2026}');
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store(turns: &[(&str, u32, Value)], events: &[(&str, Value)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("meta.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE session_turns(session_id TEXT NOT NULL, idx INTEGER NOT NULL, json TEXT NOT NULL, text_len INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(session_id, idx));
             CREATE TABLE events(seq INTEGER PRIMARY KEY AUTOINCREMENT, stream TEXT NOT NULL, at TEXT NOT NULL, json TEXT NOT NULL);",
        )
        .unwrap();
        for (chat, idx, turn) in turns {
            db.execute(
                "INSERT INTO session_turns(session_id, idx, json) VALUES(?1, ?2, ?3)",
                rusqlite::params![chat, idx, turn.to_string()],
            )
            .unwrap();
        }
        for (at, event) in events {
            db.execute(
                "INSERT INTO events(stream, at, json) VALUES('orch:p', ?1, ?2)",
                rusqlite::params![at, event.to_string()],
            )
            .unwrap();
        }
        dir
    }

    fn turn(input: &str, answer: &str, calls: u64, at: &str) -> Value {
        json!({"input": input, "answer": answer, "cancelled": false, "at": at,
               "metrics": {"tool_calls": calls, "duplicate_tool_calls": 0, "provider_retries": 0}})
    }

    fn step(kind: &str, id: &str, command: &str) -> Value {
        json!({"type": "agent", "task": "t-1", "agent": "ceo",
               "event": {"type": kind, "id": id, "action": "process.start", "input": {"command": command}}})
    }

    fn seeded() -> tempfile::TempDir {
        const AT: &str = "2026-12-25T05:00:00Z";
        let mut repeated = turn("clean the repo", "Cleaned 3 files.\n\nAll good.", 6, AT);
        repeated["metrics"]["duplicate_tool_calls"] = json!(2);
        let mut retried = turn("summarize the doc", "Summary:\n\n- one\n- two", 1, AT);
        retried["metrics"]["provider_retries"] = json!(1);
        let mut dead = turn("build the page", "", 0, AT);
        dead["incomplete"] = json!(true);
        store(
            &[
                (
                    "a",
                    0,
                    turn(
                        "mergea y manda a prod",
                        "Reviso el estado de git y las reglas de deploy antes de mergear.",
                        0,
                        AT,
                    ),
                ),
                (
                    "a",
                    1,
                    turn("y?", "Merged PR 154.\n\nDeploy started.", 5, AT),
                ),
                (
                    "b",
                    0,
                    turn("fix the tests", "Fixed two tests.\n\nRan the suite.", 3, AT),
                ),
                (
                    "b",
                    1,
                    turn("continue", "All tests pass now.\n\nNothing left.", 2, AT),
                ),
                ("c", 0, dead),
                ("c", 1, turn("open the board", "Opened split view.", 0, AT)),
                ("c", 2, repeated),
                ("c", 3, retried),
                ("c", 4, turn("write the report", "", 4, AT)),
            ],
            &[
                (
                    "2026-12-25T05:13:27Z",
                    step("tool_call", "x", "gh run watch 51730092836 --interval 20"),
                ),
                ("2026-12-25T05:19:40Z", step("tool_result", "x", "")),
                ("2026-12-25T05:20:00Z", step("tool_call", "y", "git status")),
                ("2026-12-25T05:20:01Z", step("tool_result", "y", "")),
            ],
        )
    }

    fn signatures(found: &[Finding]) -> Vec<&'static str> {
        found.iter().map(|f| f.signature.as_str()).collect()
    }

    #[test]
    fn one_seeded_case_per_signature_is_found_and_nothing_else() {
        let dir = seeded();
        let found = scan(dir.path(), None).unwrap().findings;
        assert_eq!(
            signatures(&found),
            [
                "stall.note",
                "stall.nudged",
                "turn.dead",
                "claim.uncalled",
                "tool.long_wait",
                "calls.repeated",
                "provider.retry",
                "answer.empty",
            ]
        );
        assert_eq!(
            found[0].place,
            Place::Turn {
                chat: "a".into(),
                index: 0
            }
        );
        assert!(found[0].detail.starts_with("Reviso el estado de git"));
        assert_eq!(
            found[4].detail,
            "373s: gh run watch 51730092836 --interval 20"
        );
    }

    #[test]
    fn a_clean_store_has_no_findings() {
        let dir = store(
            &[
                (
                    "a",
                    0,
                    turn(
                        "how many files?",
                        "There are 12 files.",
                        1,
                        "2026-12-25T05:00:00Z",
                    ),
                ),
                (
                    "a",
                    1,
                    turn(
                        "rename them",
                        "Renamed 12 files.\n\nChecked the list.",
                        13,
                        "2026-12-25T05:01:00Z",
                    ),
                ),
            ],
            &[],
        );
        assert!(scan(dir.path(), None).unwrap().findings.is_empty());
    }

    #[test]
    fn an_interrupted_turn_that_ran_again_is_not_dead() {
        const AT: &str = "2026-12-25T05:00:00Z";
        let mut cut = turn("build it", "", 0, AT);
        cut["incomplete"] = json!(true);
        let again = turn("build it", "Built the page.\n\nOpened it.", 2, AT);
        let dir = store(&[("a", 0, cut), ("a", 1, again)], &[]);
        assert!(scan(dir.path(), None).unwrap().findings.is_empty());
    }

    #[test]
    fn repeats_are_reported_only_above_one_in_five_calls() {
        const AT: &str = "2026-12-25T05:00:00Z";
        let mut at_limit = turn("clean it", "Cleaned.\n\nAll good.", 10, AT);
        at_limit["metrics"]["duplicate_tool_calls"] = json!(2);
        let mut above = at_limit.clone();
        above["metrics"]["duplicate_tool_calls"] = json!(3);
        let dir = store(&[("a", 0, at_limit), ("b", 0, above)], &[]);
        let found = scan(dir.path(), None).unwrap().findings;
        assert_eq!(signatures(&found), ["calls.repeated"]);
        assert_eq!(found[0].detail, "3 repeated of 10");
    }

    #[test]
    fn an_interrupted_last_turn_is_dead_after_an_hour() {
        let now = OffsetDateTime::now_utc().format(&Rfc3339).unwrap();
        let mut old = turn("build it", "", 0, "2020-01-01T00:00:00Z");
        old["incomplete"] = json!(true);
        let mut fresh = turn("ship it", "", 0, &now);
        fresh["incomplete"] = json!(true);
        let dir = store(&[("a", 0, old), ("b", 0, fresh)], &[]);
        let found = scan(dir.path(), None).unwrap().findings;
        assert_eq!(signatures(&found), ["turn.dead"]);
        assert_eq!(found[0].detail, "build it");
    }

    #[test]
    fn a_secret_in_a_turn_never_reaches_the_output() {
        let key = "sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcd";
        let token = "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let mut dead = turn(
            &format!("PASSWORD=hunter2hunter2 {token} deploy with {key}"),
            "",
            0,
            "2026-12-25T05:00:00Z",
        );
        dead["incomplete"] = json!(true);
        let dir = store(
            &[
                ("a", 0, dead),
                (
                    "a",
                    1,
                    turn("y?", "Deployed.\n\nDone.", 2, "2026-12-25T05:01:00Z"),
                ),
            ],
            &[],
        );
        let out = serde_json::to_string(&scan(dir.path(), None).unwrap()).unwrap();
        assert!(out.contains("turn.dead"), "{out}");
        assert!(
            !out.contains("stall.nudged"),
            "a dead turn is not also a push: {out}"
        );
        for secret in [key, token, "hunter2hunter2"] {
            assert!(!out.contains(secret), "{secret} leaked: {out}");
        }
    }

    #[test]
    fn rows_older_than_since_are_skipped_and_newer_ones_kept() {
        let dir = seeded();
        let since = OffsetDateTime::parse("2026-12-25T05:15:00Z", &Rfc3339).unwrap();
        let found = scan(dir.path(), Some(since)).unwrap().findings;
        // The long wait ended at 05:19:40; every turn is from 05:00.
        assert_eq!(signatures(&found), ["tool.long_wait"]);
        let same_second = OffsetDateTime::parse("2026-12-25T05:19:40.000001Z", &Rfc3339).unwrap();
        assert!(scan(dir.path(), Some(same_second))
            .unwrap()
            .findings
            .is_empty());
    }

    #[test]
    fn an_answer_to_a_question_or_after_a_stop_is_not_a_push() {
        const AT: &str = "2026-12-25T05:00:00Z";
        let mut stopped = turn("build it", "Building the page now.\n\nStep one.", 2, AT);
        stopped["cancelled"] = json!(true);
        let dir = store(
            &[
                ("a", 0, turn("deploy", "Deploy to prod or staging?", 0, AT)),
                (
                    "a",
                    1,
                    turn("ok", "Deployed to prod.\n\nChecked the site.", 3, AT),
                ),
                ("b", 0, stopped),
                (
                    "b",
                    1,
                    turn("continue", "Built the page.\n\nOpened it.", 2, AT),
                ),
            ],
            &[],
        );
        assert!(scan(dir.path(), None).unwrap().findings.is_empty());
    }

    #[test]
    fn a_bad_row_is_counted_and_the_rest_still_read() {
        let dir = store(
            &[(
                "a",
                0,
                turn(
                    "open the board",
                    "Opened split view.",
                    0,
                    "2026-12-25T05:00:00Z",
                ),
            )],
            &[],
        );
        let db = Connection::open(dir.path().join("meta.db")).unwrap();
        db.execute_batch(
            "INSERT INTO session_turns(session_id, idx, json) VALUES('b', 0, 'not json');
             INSERT INTO session_turns(session_id, idx, json) VALUES('c', 0, '{\"answer\":\"x\",\"at\":\"yesterday\"}');
             INSERT INTO events(stream, at, json) VALUES('orch:p', 'soon', '{\"type\":\"tool_call\"}');",
        )
        .unwrap();
        let out = scan(dir.path(), None).unwrap();
        assert_eq!(signatures(&out.findings), ["claim.uncalled"]);
        assert_eq!(out.unreadable, 3);
    }

    #[test]
    fn a_store_without_the_events_table_reads_its_turns() {
        let dir = seeded();
        Connection::open(dir.path().join("meta.db"))
            .unwrap()
            .execute_batch("DROP TABLE events;")
            .unwrap();
        let found = scan(dir.path(), None).unwrap().findings;
        assert_eq!(found.len(), 7);
        assert!(!signatures(&found).contains(&"tool.long_wait"));
    }

    #[test]
    fn a_secret_in_a_long_running_command_never_reaches_the_output() {
        let token = "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        let command = format!("GITHUB_TOKEN={token} gh run watch 1");
        let dir = store(
            &[],
            &[
                ("2026-12-25T05:00:00Z", step("tool_call", "x", &command)),
                ("2026-12-25T05:05:00Z", step("tool_result", "x", "")),
            ],
        );
        let out = serde_json::to_string(&scan(dir.path(), None).unwrap()).unwrap();
        assert!(out.contains("tool.long_wait"), "{out}");
        assert!(!out.contains(token), "{out}");
    }

    #[test]
    fn a_wait_the_call_asked_for_is_not_a_long_wait() {
        let call = |id: &str, action: &str, input: Value| {
            json!({"type": "agent", "task": "t-1", "agent": "ceo",
                   "event": {"type": "tool_call", "id": id, "action": action, "input": input}})
        };
        let dir = store(
            &[],
            &[
                (
                    "2026-12-25T05:00:00Z",
                    call(
                        "a",
                        "process.start",
                        json!({"command": "cargo test", "wait": 300}),
                    ),
                ),
                (
                    "2026-12-25T05:00:00Z",
                    call("b", "process.list", json!({"id": "p1", "wait": 300})),
                ),
                (
                    "2026-12-25T05:00:00Z",
                    call("c", "browser.wait", json!({"seconds": 600})),
                ),
                (
                    "2026-12-25T05:00:00Z",
                    call("d", "agents.delegate", json!({"to": "engineer"})),
                ),
                (
                    "2026-12-25T05:00:00Z",
                    call(
                        "e",
                        "process.start",
                        json!({"command": "stuck", "wait": 30}),
                    ),
                ),
                ("2026-12-25T05:05:00Z", step("tool_result", "a", "")),
                ("2026-12-25T05:05:00Z", step("tool_result", "b", "")),
                ("2026-12-25T05:05:00Z", step("tool_result", "c", "")),
                ("2026-12-25T05:05:00Z", step("tool_result", "d", "")),
                ("2026-12-25T05:05:00Z", step("tool_result", "e", "")),
            ],
        );
        let found = scan(dir.path(), None).unwrap().findings;
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].detail, "300s: stuck");
    }

    #[test]
    fn a_wal_store_of_a_closed_app_opens() {
        let dir = seeded();
        {
            let db = Connection::open(dir.path().join("meta.db")).unwrap();
            db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        }
        assert!(!dir.path().join("meta.db-shm").exists());
        assert_eq!(scan(dir.path(), None).unwrap().findings.len(), 8);
    }

    #[test]
    fn it_reads_while_another_connection_writes() {
        let dir = seeded();
        let writer = Connection::open(dir.path().join("meta.db")).unwrap();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; BEGIN IMMEDIATE;")
            .unwrap();
        assert_eq!(scan(dir.path(), None).unwrap().findings.len(), 8);
        writer.execute_batch("COMMIT;").unwrap();
    }
}
