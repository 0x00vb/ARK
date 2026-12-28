//! Reflect: one model call that turns what the person did into short lessons (ADR 0166).
//!
//! The orchestrator decides when ([`due`]) and which agent goes first ([`first_due`]); this module
//! builds the request, checks the reply in code and writes what passes. It runs no tool and
//! touches no approval: a lesson is guidance on style, never permission.
use std::collections::{BTreeMap, BTreeSet};

use ark_core::{Lesson, LessonScope, ProjectId, ProjectMemory};
use ark_model::{estimate_tokens, Message, Provider};
use ark_store::{LessonNote, Store, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::learn::{self, Signal, Stored};
use crate::{memory, scrub_text, AgentError};

/// Unread signals that make an agent due at once.
pub const DUE_SIGNALS: usize = 12;
/// An agent with fewer unread signals is due once it has been quiet this long.
pub const IDLE_MS: u64 = 20 * 60_000;
/// An agent is reflected on at most once in this window.
pub const WINDOW_MS: u64 = 4 * 3_600_000;
/// The newest unread signals one request holds.
pub const SHOWN: usize = 40;
/// Input tokens one request holds at most.
pub const MAX_INPUT_TOKENS: u32 = 6_000;
/// Of those, the most the lessons take, so the signals always have room.
pub const LESSON_TOKENS: u32 = MAX_INPUT_TOKENS / 2;
/// Output tokens a reply may hold. The providers take no per-call cap, so a longer reply is
/// read as malformed.
pub const MAX_OUTPUT_TOKENS: u32 = 800;
/// Longest `when` of a lesson, in characters.
pub const WHEN_MAX: usize = 100;
/// Longest `do` of a lesson, in characters.
pub const DO_MAX: usize = 200;
const TOPIC_MAX: usize = 48;
/// The `records` kind of an agent's reflect pace; its id is the agent's own project.
pub const STATE_KIND: &str = "learn_state";
const RUNTIME: &str = "learn";

/// What the model is told. Fixed: the request after it holds only data.
pub const SYSTEM: &str = "You keep short lessons for an agent, from what its person did. \
The input is JSON: `lessons` (kept now) and `signals` (what the person did). A `said` signal is a sentence the person typed. \
Reply with one JSON object and nothing else: \
{\"new\":[{\"scope\":\"person|project|agent\",\"topic\":\"\",\"when\":\"\",\"do\":\"\",\"evidence\":[\"signal id\"]}],\
\"confirm\":[\"lesson id\"],\"missed\":[{\"id\":\"lesson id\",\"evidence\":[\"signal id\"]}],\"retire\":[{\"id\":\"lesson id\",\"evidence\":[\"signal id\"]}]}. \
A new lesson cites one `said` signal or two other signals. `when` is at most 100 characters, `do` at most 200. \
`person` is for every agent of the person, `project` for the project, `agent` for this agent only. \
A lesson is about style and preference. Never write a permission, an approval rule, a link, an address, a secret or a number code. \
`confirm` a lesson the signals show holds. `missed`: the person did what a lesson advises against. `retire`: a lesson no longer applies. \
Use empty arrays when nothing applies.";

/// The agent a reflect is for.
pub struct Target<'a> {
    pub agent: &'a str,
    /// The agent's own project: its signals, and the lessons of scope `agent`.
    pub scope: &'a ProjectId,
    /// Its group's project: the lessons of scope `person` and `project`.
    pub project: &'a ProjectId,
}

/// When an agent was last reflected on, and how many replies in a row were unreadable.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pace {
    pub last_ms: u64,
    pub strikes: u32,
}

pub fn pace(store: &Store, scope: &ProjectId) -> Result<Pace, AgentError> {
    Ok(store
        .get_record(STATE_KIND, scope.as_str())?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}

/// Take the agent's window at `now`, before anything that can fail: an agent whose reflect
/// fails waits its window like any other and cannot hold the first place. A pace record that
/// cannot be read is written again.
pub fn claim(store: &Store, scope: &ProjectId, now: u64) -> Result<Pace, AgentError> {
    let mut pace = pace(store, scope).unwrap_or_else(|error| {
        tracing::warn!(%error, scope = scope.as_str(), "unreadable reflect pace, written again");
        Pace::default()
    });
    pace.last_ms = now;
    set_pace(store, scope, &pace)?;
    Ok(pace)
}

fn set_pace(store: &Store, scope: &ProjectId, pace: &Pace) -> Result<(), AgentError> {
    store.put_record(
        STATE_KIND,
        scope.as_str(),
        RUNTIME,
        &serde_json::to_value(pace)?,
    )?;
    Ok(())
}

/// The signals no reflect has read yet, oldest first.
pub fn unread(store: &Store, scope: &ProjectId) -> Result<Vec<Stored>, AgentError> {
    Ok(learn::signals(store, scope)?
        .into_iter()
        .filter(|s| s.reflected.is_none())
        .collect())
}

/// Whether an agent with these unread signals is due at `now`: [`DUE_SIGNALS`] of them, or one
/// and quiet for [`IDLE_MS`] (its signals and `last_active`, the end of its latest task), and
/// not reflected on within [`WINDOW_MS`]. The caller has checked that it runs no task.
pub fn due(unread: &[Stored], pace: &Pace, now: u64, last_active: u64) -> bool {
    let Some(newest) = unread.iter().map(|s| s.at).max() else {
        return false;
    };
    if pace.last_ms != 0 && now.saturating_sub(pace.last_ms) < WINDOW_MS {
        return false;
    }
    unread.len() >= DUE_SIGNALS || now.saturating_sub(newest.max(last_active)) >= IDLE_MS
}

/// Of the due agents `(name, pace)`, the one served longest ago (never served first, then by
/// name): one agent cannot starve the others.
pub fn first_due<'a>(due: &[(&'a str, &Pace)]) -> Option<&'a str> {
    due.iter()
        .min_by(|a, b| (a.1.last_ms, a.0).cmp(&(b.1.last_ms, b.0)))
        .map(|(name, _)| *name)
}

/// What one reflect did.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The reply passed the checks. `dropped` counts the items that did not.
    Written {
        new: usize,
        confirmed: usize,
        missed: usize,
        retired: usize,
        dropped: usize,
    },
    /// The reply was not the JSON asked for. The first one writes nothing and leaves the
    /// signals unread; the second marks them read.
    Malformed { read: bool },
    /// The model did not answer. The window counts; the next one tries again.
    ModelDown(String),
    /// No unread signals, or the day's cap is used (`None`) or off.
    Skipped,
}

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    new: Vec<New>,
    #[serde(default)]
    confirm: Vec<String>,
    #[serde(default)]
    missed: Vec<Cite>,
    #[serde(default)]
    retire: Vec<Cite>,
}

#[derive(Deserialize)]
struct New {
    scope: String,
    topic: String,
    when: String,
    #[serde(rename = "do")]
    advice: String,
    #[serde(default)]
    evidence: Vec<String>,
}

#[derive(Deserialize)]
struct Cite {
    id: String,
    #[serde(default)]
    evidence: Vec<String>,
}

/// The words of a signal for the request. A path, a model spec or an id that holds a secret
/// is replaced by a plain phrase, so nothing a secret rule would drop leaves the computer.
fn clean(text: &str, instead: &str) -> String {
    if memory::secret_text(text) || scrub_text(text) != text {
        instead.to_string()
    } else {
        text.to_string()
    }
}

fn describe(signal: &Signal) -> (&'static str, String) {
    match signal {
        Signal::Said { text, .. } => ("said", clean(text, "")),
        Signal::Stopped { .. } => ("stopped", "stopped a task".into()),
        Signal::ModelChanged { to, .. } => (
            "model_changed",
            format!("changed the chat's model to {}", clean(to, "another model")),
        ),
        Signal::Denied { class, .. } => (
            "denied",
            format!("refused an approval ({})", clean(class, "an action")),
        ),
        Signal::Undone { path } => (
            "undone",
            format!("undid a change to {}", clean(path, "a file")),
        ),
    }
}

/// The lessons `target.agent` may read now, by id.
fn visible(store: &Store, target: &Target) -> Result<BTreeMap<String, ProjectMemory>, AgentError> {
    let mut out = BTreeMap::new();
    for p in [target.project, target.scope] {
        for m in store.project_memories(p)? {
            if memory::lesson_for(&m, Some(target.agent)) {
                out.insert(m.id.to_string(), m);
            }
        }
    }
    Ok(out)
}

fn scope_name(scope: LessonScope) -> &'static str {
    match scope {
        LessonScope::Person => "person",
        LessonScope::Project => "project",
        LessonScope::Agent => "agent",
    }
}

/// The request: the scope's lessons up to [`LESSON_TOKENS`], then the newest signals that fit
/// [`MAX_INPUT_TOKENS`]. The second value lists the signal ids it holds. `None`: no signal to
/// show.
pub fn request(
    store: &Store,
    target: &Target,
) -> Result<Option<(String, Vec<String>)>, AgentError> {
    let signals = unread(store, target.scope)?;
    if signals.is_empty() {
        return Ok(None);
    }
    let mut used = estimate_tokens(SYSTEM);
    let lessons: Vec<_> = visible(store, target)?
        .values()
        .filter(|m| {
            let when = m.lesson.as_ref().map_or("", |l| l.when.as_str());
            [m.topic.as_str(), m.body.as_str(), when]
                .iter()
                .all(|t| !memory::secret_text(t) && scrub_text(t) == *t)
        })
        .map(|m| {
            let lesson = m.lesson.as_ref();
            json!({
                "id": m.id.to_string(),
                "scope": lesson.map_or("", |l| scope_name(l.scope)),
                "topic": m.topic.strip_prefix(memory::LESSON).unwrap_or(&m.topic),
                "when": lesson.map_or("", |l| l.when.as_str()),
                "do": m.body,
                "missed": lesson.map_or(0, |l| l.missed),
            })
        })
        .scan(0, |taken, entry| {
            *taken += estimate_tokens(&entry.to_string());
            (*taken <= LESSON_TOKENS).then_some(entry)
        })
        .collect();
    used += estimate_tokens(&serde_json::to_string(&lessons)?);
    let mut shown = Vec::new();
    for s in signals.iter().rev().take(SHOWN) {
        let (kind, text) = describe(&s.signal);
        let entry = json!({"id": s.id, "kind": kind, "at": s.at, "text": text});
        let cost = estimate_tokens(&entry.to_string());
        if used + cost > MAX_INPUT_TOKENS {
            break;
        }
        used += cost;
        shown.push(entry);
    }
    if shown.is_empty() {
        return Ok(None);
    }
    shown.reverse();
    let ids = shown
        .iter()
        .filter_map(|e| e["id"].as_str().map(String::from))
        .collect();
    Ok(Some((
        json!({"lessons": lessons, "signals": shown}).to_string(),
        ids,
    )))
}

fn parse(text: &str) -> Option<Reply> {
    if estimate_tokens(text) > MAX_OUTPUT_TOKENS {
        return None;
    }
    let text = text.trim();
    let text = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .map_or(text, |t| t.trim_end().trim_end_matches("```"));
    serde_json::from_str(text.trim()).ok()
}

fn slug(topic: &str) -> String {
    let words: Vec<String> = topic
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let joined = words.join("-");
    joined.chars().take(TOPIC_MAX).collect()
}

fn scope_of(name: &str) -> Option<LessonScope> {
    match name.trim() {
        "person" => Some(LessonScope::Person),
        "project" => Some(LessonScope::Project),
        "agent" => Some(LessonScope::Agent),
        _ => None,
    }
}

struct Checked<'a> {
    signals: BTreeMap<&'a str, &'a Stored>,
    lessons: &'a BTreeMap<String, ProjectMemory>,
    actions: &'a [String],
}

impl Checked<'_> {
    /// Every id names a signal of this request.
    fn cites(&self, evidence: &[String]) -> Option<BTreeSet<String>> {
        let ids: BTreeSet<String> = evidence.iter().cloned().collect();
        (!ids.is_empty() && ids.iter().all(|id| self.signals.contains_key(id.as_str())))
            .then_some(ids)
    }

    /// A new lesson cites one said signal or two others.
    fn new_lesson(&self, item: &New) -> Option<(LessonScope, String, String, Lesson)> {
        let scope = scope_of(&item.scope)?;
        let (topic, when, advice) = (
            slug(&item.topic),
            item.when.trim().to_string(),
            item.advice.trim().to_string(),
        );
        if topic.is_empty()
            || when.is_empty()
            || advice.is_empty()
            || when.chars().count() > WHEN_MAX
            || advice.chars().count() > DO_MAX
            || when.contains('\n')
            || learn::grants_power(&format!("{topic} {when} {advice}"), self.actions)
        {
            return None;
        }
        let evidence = self.cites(&item.evidence)?;
        let said = evidence
            .iter()
            .any(|id| matches!(self.signals[id.as_str()].signal, Signal::Said { .. }));
        if !said && evidence.len() < 2 {
            return None;
        }
        Some((
            scope,
            format!("{}{topic}", memory::LESSON),
            advice,
            Lesson {
                scope,
                when,
                evidence: evidence.into_iter().collect(),
                missed: 0,
            },
        ))
    }

    fn lesson_cite(&self, cite: &Cite) -> Option<&ProjectMemory> {
        self.cites(&cite.evidence)?;
        self.lessons.get(&cite.id)
    }
}

/// Write what the reply holds that passes the checks. `shown` are the signals the request held.
fn apply(
    store: &Store,
    target: &Target,
    reply: Reply,
    shown: &[Stored],
    actions: &[String],
) -> Result<Outcome, AgentError> {
    let lessons = visible(store, target)?;
    let checked = Checked {
        signals: shown.iter().map(|s| (s.id.as_str(), s)).collect(),
        lessons: &lessons,
        actions,
    };
    let (mut new, mut confirmed, mut missed, mut retired, mut dropped) = (0, 0, 0, 0, 0);
    for item in &reply.new {
        let Some((scope, topic, advice, lesson)) = checked.new_lesson(item) else {
            dropped += 1;
            continue;
        };
        let project = if scope == LessonScope::Agent {
            target.scope
        } else {
            target.project
        };
        match store.record_lesson(project, target.agent, &topic, &advice, lesson) {
            Ok(_) => new += 1,
            Err(StoreError::Memory(_)) => dropped += 1,
            Err(e) => return Err(e.into()),
        }
    }
    let note = |id: &str, what: LessonNote| -> Result<bool, AgentError> {
        let Some(m) = lessons.get(id) else {
            return Ok(false);
        };
        match store.note_lesson(&m.project, id, what) {
            Ok(_) => Ok(true),
            Err(StoreError::Memory(_)) => Ok(false),
            Err(e) => Err(e.into()),
        }
    };
    for id in &reply.confirm {
        if note(id, LessonNote::Confirm)? {
            confirmed += 1;
        } else {
            dropped += 1;
        }
    }
    for (cites, what, count) in [
        (&reply.missed, LessonNote::Missed, &mut missed),
        (&reply.retire, LessonNote::Retire, &mut retired),
    ] {
        for cite in cites {
            if checked.lesson_cite(cite).is_some() && note(&cite.id, what)? {
                *count += 1;
            } else {
                dropped += 1;
            }
        }
    }
    Ok(Outcome::Written {
        new,
        confirmed,
        missed,
        retired,
        dropped,
    })
}

fn mark_read(store: &Store, scope: &ProjectId, ids: &[String], now: u64) -> Result<(), AgentError> {
    for s in learn::signals(store, scope)? {
        if ids.contains(&s.id) {
            let read = Stored {
                reflected: Some(now),
                ..s
            };
            store.put_record(
                learn::KIND,
                &read.id,
                scope.as_str(),
                &serde_json::to_value(&read)?,
            )?;
        }
    }
    Ok(())
}

/// Reflect on `target` with one call to `provider` (no tools): build the request, spend, read the
/// reply, write what passes. `model` names the model for the day's record; `actions` are the
/// registry's action names, which a lesson may not hold. A day's cap that is used or off skips.
pub async fn run(
    store: &Store,
    target: &Target<'_>,
    provider: &dyn Provider,
    model: &str,
    actions: &[String],
    now: u64,
) -> Result<Outcome, AgentError> {
    let mut pace = claim(store, target.scope, now)?;
    let cap = learn::cap(store)?;
    if cap == 0 || learn::day(store, now)?.tokens() >= cap {
        return Ok(Outcome::Skipped);
    }
    let Some((input, ids)) = request(store, target)? else {
        return Ok(Outcome::Skipped);
    };
    let done = match provider
        .complete(SYSTEM, &[Message::user(input.clone())], &[])
        .await
    {
        Ok(done) => done,
        Err(e) => {
            set_pace(store, target.scope, &pace)?;
            return Ok(Outcome::ModelDown(e.to_string()));
        }
    };
    let (prompt, completion) = if done.usage.measured {
        (
            u64::from(done.usage.prompt_tokens),
            u64::from(done.usage.completion_tokens),
        )
    } else {
        (
            u64::from(estimate_tokens(SYSTEM) + estimate_tokens(&input)),
            u64::from(estimate_tokens(&done.content)),
        )
    };
    learn::spend(store, now, prompt, completion, model)?;
    let Some(reply) = parse(&done.content).filter(|_| done.tool_calls.is_empty()) else {
        pace.strikes += 1;
        let read = pace.strikes >= 2;
        if read {
            mark_read(store, target.scope, &ids, now)?;
            pace.strikes = 0;
        }
        set_pace(store, target.scope, &pace)?;
        return Ok(Outcome::Malformed { read });
    };
    // Read again after the call: a signal a "forget that" dropped meanwhile is no evidence.
    let shown: Vec<Stored> = learn::signals(store, target.scope)?
        .into_iter()
        .filter(|s| ids.contains(&s.id))
        .collect();
    pace.strikes = 0;
    set_pace(store, target.scope, &pace)?;
    // Read before applied: a write that fails loses this reply, and never applies it twice.
    mark_read(store, target.scope, &ids, now)?;
    apply(store, target, reply, &shown, actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pace_at(last_ms: u64) -> Pace {
        Pace {
            last_ms,
            strikes: 0,
        }
    }

    fn stored(n: u64, at: u64) -> Stored {
        Stored {
            id: format!("s{n}"),
            signal: Signal::Stopped {
                task: format!("t{n}"),
            },
            at,
            reflected: None,
        }
    }

    #[test]
    fn an_agent_is_due_with_twelve_signals_or_one_after_it_was_quiet() {
        let now = 10 * WINDOW_MS;
        let few = [stored(1, now - 60_000)];
        assert!(!due(&few, &pace_at(0), now, 0), "one signal, not quiet yet");
        assert!(
            due(&few, &pace_at(0), now + IDLE_MS, 0),
            "one signal, quiet"
        );
        assert!(!due(&few, &pace_at(0), now + IDLE_MS, now + IDLE_MS - 1));
        let twelve: Vec<_> = (0..12).map(|n| stored(n, now)).collect();
        assert!(due(&twelve, &pace_at(0), now, now), "twelve at once");
        assert!(!due(&twelve[..11], &pace_at(0), now, now), "eleven wait");
        assert!(!due(&[], &pace_at(0), now + IDLE_MS, 0), "nothing unread");
    }

    #[test]
    fn one_reflect_per_agent_in_four_hours() {
        let now = 10 * WINDOW_MS;
        let twelve: Vec<_> = (0..12).map(|n| stored(n, now)).collect();
        assert!(!due(&twelve, &pace_at(now - WINDOW_MS + 1), now, now));
        assert!(due(&twelve, &pace_at(now - WINDOW_MS), now, now));
    }

    #[test]
    fn the_agent_served_longest_ago_goes_first() {
        let (never, old, recent) = (pace_at(0), pace_at(5), pace_at(9));
        assert_eq!(
            first_due(&[("b", &recent), ("a", &old), ("c", &never)]),
            Some("c")
        );
        assert_eq!(first_due(&[("b", &recent), ("a", &old)]), Some("a"));
        assert_eq!(first_due(&[("b", &old), ("a", &old)]), Some("a"));
        assert_eq!(first_due(&[]), None);
    }

    #[test]
    fn a_reply_is_json_alone_and_not_long() {
        assert!(parse(r#"{"new":[],"confirm":[]}"#).is_some());
        assert!(parse("```json\n{\"new\":[]}\n```").is_some());
        assert!(parse("Here you go: {\"new\":[]}").is_none());
        assert!(parse("[1]").is_none());
        let long = format!(
            "{{\"confirm\":[\"{}\"]}}",
            "x".repeat(MAX_OUTPUT_TOKENS as usize * 4)
        );
        assert!(parse(&long).is_none());
    }

    #[test]
    fn a_topic_becomes_a_short_slug() {
        assert_eq!(slug("  Dates, in ISO!  "), "dates-in-iso");
        assert_eq!(slug("!!!"), "");
        assert_eq!(slug(&"a".repeat(100)).len(), TOPIC_MAX);
    }
}
