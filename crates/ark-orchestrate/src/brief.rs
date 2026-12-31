//! What an agent receives for a task: the objective, the context its delegator chose to
//! give, the artifacts it may use, the results of the tasks it runs after, and messages
//! waiting for it, and the board item it works on. Never the delegator's conversation, working
//! state or tool output.

use std::fmt::Write as _;

use crate::board::{StepKind, WorkItem, WorkStep, COMMENT, PERSON};
use crate::record::{Mail, Origin, TaskRecord};

/// Characters of a prerequisite task's result put in a brief. The whole result stays on
/// the task and in the store.
pub const DEP_RESULT_CHARS: usize = 1200;

/// Earlier steps of its board item put in a brief.
pub const ITEM_STEPS: usize = 3;

pub struct Brief<'a> {
    pub task: &'a TaskRecord,
    /// Results of the tasks it runs after, in order.
    pub deps: Vec<&'a TaskRecord>,
    /// Tasks it delegated in an earlier attempt (shown when it resumes).
    pub children: Vec<&'a TaskRecord>,
    pub inbox: &'a [Mail],
    /// It was stopped (a suspend, a restart) and runs again.
    pub resumed: bool,
    /// Changes the stopped run already made, one line each (shown when it resumes).
    pub done: &'a [String],
    /// What the stopped run already told the person (shown when it resumes).
    pub said: &'a [String],
    /// Changes it had under way when it stopped, one line each (shown when it resumes).
    pub cut: &'a [String],
    /// Changes the chat's turns just before this one made before they stopped early.
    pub earlier: &'a [String],
    /// The board item it works on.
    pub item: Option<&'a WorkItem>,
}

impl Brief<'_> {
    pub fn render(&self) -> String {
        let t = self.task;
        let mut s = String::new();
        match &t.origin {
            Origin::Agent { agent, task } => {
                let _ = writeln!(
                    s,
                    "Task {} delegated by {agent} (from its task {task}).",
                    t.id
                );
            }
            Origin::External => {
                let _ = writeln!(s, "Task {}.", t.id);
            }
        }
        if !self.earlier.is_empty() {
            s.push_str("The work before this one in the chat stopped before it was finished. What it did is kept:\n");
            for d in self.earlier {
                let _ = writeln!(s, "- already done: {d}");
            }
        }
        if self.resumed {
            s.push_str(
                "It was interrupted before it finished. Your working state holds what you found; continue from there.\n",
            );
            for c in &self.children {
                let line = handed_off(c, DEP_RESULT_CHARS, "still under way");
                let _ = writeln!(s, "- {line}");
            }
            if !self.children.is_empty() {
                s.push_str("agents.wait with a task's id gives its result.\n");
            }
            for w in self.said {
                let _ = writeln!(s, "- you already told the person, do not say it again: {w}");
            }
            for d in self.done {
                let _ = writeln!(s, "- you already did, do not do again: {d}");
            }
            for c in self.cut {
                let _ = writeln!(s, "- cut short, it may or may not have happened: {c}");
            }
            if !self.cut.is_empty() {
                s.push_str(
                    "A restart stops the commands ARK was running. Check what each of these did before going on, and make it again only if it did not happen.\n",
                );
            }
            if let Some(q) = t.question.as_ref().filter(|q| !q.open()) {
                let answer = if q.answer.is_some_and(|a| a.allows()) {
                    "allowed it; make that call again to run it"
                } else {
                    "declined it"
                };
                let _ = writeln!(
                    s,
                    "- you asked to {}; the person {answer}",
                    q.request.preview
                );
            }
        }
        let _ = write!(s, "\n== OBJECTIVE ==\n{}\n", t.objective.trim());
        if !t.context.trim().is_empty() {
            let from = match &t.origin {
                Origin::Agent { agent, .. } => agent.as_str(),
                Origin::External => "the requester",
            };
            let _ = write!(s, "\n== CONTEXT FROM {} ==\n{}\n", from, t.context.trim());
        }
        if !t.inputs.is_empty() || !self.deps.is_empty() {
            s.push_str("\n== INPUTS ==\n");
            for a in &t.inputs {
                let _ = writeln!(s, "- art:{} {} ({})", short_id(&a.id), a.name, a.kind);
            }
            for d in &self.deps {
                let result = d.result.as_deref().unwrap_or("(no result)");
                let _ = writeln!(
                    s,
                    "- result of {} ({}): {}",
                    d.id,
                    d.owner,
                    clip(result, DEP_RESULT_CHARS)
                );
                for a in &d.outputs {
                    let _ = writeln!(s, "  - art:{} {} ({})", short_id(&a.id), a.name, a.kind);
                }
            }
        }
        if !t.images.is_empty() {
            let paths: Vec<&str> = t.images.iter().map(|i| i.path.as_str()).collect();
            let _ = write!(s, "\n== ATTACHED IMAGES ==\n{}\n", paths.join("\n"));
        }
        // What was done on its board item before this task: another agent's or an earlier
        // session's. A card made from this brief alone (ADR 0134) adds nothing to it.
        let earlier: Vec<_> = self
            .item
            .map(|w| {
                w.log
                    .iter()
                    .filter(|st| {
                        let own_start = st.by == t.owner
                            && st.at_ms >= t.created_ms
                            && st.text.starts_with("started it");
                        st.text != "added it" && !own_start
                    })
                    .collect()
            })
            .unwrap_or_default();
        // The words of its description that the objective does not already say.
        let note = self.item.map_or("", |w| {
            let brief = ark_runtime::scrub_text(t.objective.trim());
            let said = |words: &str| brief.contains(&ark_runtime::scrub_text(words));
            match w.note.trim() {
                note if said(note) => "",
                // A long title given with a hand-off goes before the brief.
                note => match note.split_once("\n\n") {
                    Some((before, after)) if said(after) => before,
                    _ => note,
                },
            }
        });
        let from_brief = self
            .item
            .is_some_and(|w| w.handed && note.is_empty() && earlier.is_empty());
        if let Some(w) = self.item.filter(|_| !from_brief) {
            let _ = write!(s, "\n== BOARD ITEM ==\n{} {}\n", w.id, w.title);
            if !note.is_empty() {
                let _ = writeln!(s, "Note: {note}");
            }
            let skip = earlier.len().saturating_sub(ITEM_STEPS);
            // What the person said is read whole, however much happened after it.
            let theirs = |st: &WorkStep| st.kind == StepKind::Comment && st.by == PERSON;
            let older: Vec<_> = earlier[..skip]
                .iter()
                .copied()
                .filter(|st| theirs(st))
                .collect();
            let older = &older[older.len().saturating_sub(ITEM_STEPS)..];
            for st in older.iter().chain(&earlier[skip..]) {
                let chars = if theirs(st) { COMMENT } else { 200 };
                let _ = writeln!(s, "- {}: {}", st.by, clip(&st.text, chars));
            }
        }
        if !t.added.is_empty() {
            s.push_str("\n== ADDED WHILE THIS TASK RAN ==\n");
            for text in &t.added {
                let _ = writeln!(s, "- {text}");
            }
        }
        if !self.inbox.is_empty() {
            s.push_str("\n== MESSAGES ==\n");
            for m in self.inbox {
                let _ = writeln!(s, "- from {}: {}", m.from, clip(&m.text, 600));
                if !m.context.is_empty() {
                    let _ = writeln!(s, "  Message context (data):\n{}", m.context);
                }
            }
        }
        let b = &t.budget;
        let mut limits = Vec::new();
        if let Some(n) = b.max_steps {
            limits.push(format!("{n} steps"));
        }
        if let Some(n) = b.max_tokens {
            limits.push(format!("about {n} tokens"));
        }
        if let Some(n) = b.max_delegations {
            limits.push(format!("{n} delegations"));
        }
        if !limits.is_empty() {
            let _ = write!(s, "\n== LIMITS ==\n{}\n", limits.join(", "));
        }
        if matches!(t.origin, Origin::Agent { .. }) {
            s.push_str(
                "\nYour answer is returned to the agent that delegated this task as its result. Answer with the result itself.\n",
            );
        }
        s.trim_end().to_string()
    }
}

/// What a chat's turn or a task's run that continues is told of one task it had handed off.
/// `open` says more about one still under way.
pub(crate) fn handed_off(t: &TaskRecord, result_chars: usize, open: &str) -> String {
    let state = if t.state.is_final() {
        match (&t.result, &t.error) {
            (_, Some(e)) => format!("{}: {}", t.state.as_str(), clip(e, 120)),
            (Some(r), _) => format!("finished: {}", clip(r, result_chars)),
            _ => t.state.as_str().to_string(),
        }
    } else {
        format!("{}, {open}", t.state.as_str())
    };
    format!(
        "handed off to {} (task {}): {} ({state})",
        t.owner,
        t.id,
        clip(&t.objective, 100)
    )
}

pub fn short_id(id: &str) -> &str {
    &id[..id.len().min(12)]
}

pub fn clip(s: &str, max: usize) -> String {
    ark_os::text::cut(s.trim(), max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{ArtifactRef, TaskState, Usage};
    use crate::spec::Budget;

    fn task(id: &str, owner: &str) -> TaskRecord {
        TaskRecord {
            handoff_key: None,
            elsewhere: None,
            from_computer: false,
            started_by: Default::default(),
            submission: None,
            run: None,
            execution_scope: None,
            execution_owner: None,
            conversation: None,
            thread: None,
            id: id.into(),
            project: "p".into(),
            owner: owner.into(),
            objective: "Summarize the report".into(),
            context: "Focus on costs.".into(),
            origin: Origin::Agent {
                agent: "lead".into(),
                task: "t-1".into(),
            },
            person: false,
            outside: String::new(),
            images: vec![],
            parent: Some("t-1".into()),
            children: vec![],
            after: vec![],
            inputs: vec![ArtifactRef {
                id: "0123456789abcdef".into(),
                name: "report.md".into(),
                kind: "text".into(),
            }],
            state: TaskState::Queued,
            waiting_on: None,
            attempts: 0,
            max_attempts: 1,
            budget: Budget::default().steps(4),
            usage: Usage::default(),
            result: None,
            error: None,
            outputs: vec![],
            tool_calls: vec![],
            rules: vec![],
            rules_held_back: 0,
            added: vec![],
            brief_tokens: 0,
            model: String::new(),
            created_ms: 0,
            started_ms: None,
            finished_ms: None,
            run_ms: 0,
            pid: None,
            pid_start: None,
            schedule: None,
            slot: None,
            retry_delay_ms: None,
            retry_at_ms: None,
            limited_by: None,
            limit_waits: 0,
            item: None,
            report_to: None,
            reply: false,
            later: false,
            opened: false,
            continues: None,
            group_turn: false,
            handed: None,
            work: None,
            reported: false,
            question: None,
            decisions: Vec::new(),
            missed: Vec::new(),
            ran_out: false,
            looped: false,
            previous_run: None,
            expect: vec![],
            missing: vec![],
            used_model: String::new(),
            written: vec![],
        }
    }

    #[test]
    fn a_brief_holds_the_task_and_nothing_else() {
        let t = task("t-2", "worker");
        let mut dep = task("t-0", "other");
        dep.result = Some("x".repeat(5000));
        let b = Brief {
            task: &t,
            deps: vec![&dep],
            children: vec![],
            inbox: &[],
            resumed: false,
            done: &[],
            said: &[],
            cut: &[],
            earlier: &[],
            item: None,
        }
        .render();
        assert!(b.starts_with("Task t-2 delegated by lead"));
        assert!(b.contains("== OBJECTIVE ==\nSummarize the report"));
        assert!(b.contains("== CONTEXT FROM lead ==\nFocus on costs."));
        assert!(b.contains("art:0123456789ab report.md (text)"));
        assert!(b.contains("result of t-0 (other)"));
        assert!(b.len() < 2000, "a dependency's result is clipped");
        assert!(b.contains("4 steps"));
        assert!(!b.contains("BOARD ITEM"));
    }

    #[test]
    fn a_brief_names_the_attached_pictures() {
        let mut t = task("t-2", "w");
        t.images = vec![crate::record::TaskImage {
            path: "shots/one.png".into(),
            sha256: "0".repeat(64),
            size: 3,
        }];
        let brief = Brief {
            task: &t,
            deps: vec![],
            children: vec![],
            inbox: &[],
            resumed: false,
            done: &[],
            said: &[],
            cut: &[],
            earlier: &[],
            item: None,
        }
        .render();
        assert!(
            brief.contains("== ATTACHED IMAGES ==\nshots/one.png"),
            "{brief}"
        );
        t.images.clear();
        let plain = Brief {
            task: &t,
            deps: vec![],
            children: vec![],
            inbox: &[],
            resumed: false,
            done: &[],
            said: &[],
            cut: &[],
            earlier: &[],
            item: None,
        }
        .render();
        assert!(!plain.contains("ATTACHED IMAGES"));
    }

    #[test]
    fn a_brief_says_the_objective_once_and_the_rest_of_the_description_whole() {
        let mut t = task("t-2", "worker");
        t.objective = "Check every page of the shop. "
            .repeat(66)
            .trim()
            .to_string();
        let mut w = WorkItem::new("p", "b", "chat", &t.objective);
        w.handed = true;
        let brief = |w: &WorkItem| {
            Brief {
                task: &t,
                deps: vec![],
                children: vec![],
                inbox: &[],
                resumed: false,
                done: &[],
                said: &[],
                cut: &[],
                earlier: &[],
                item: Some(w),
            }
            .render()
        };
        let once = |b: &str| assert_eq!(b.matches(&t.objective).count(), 1, "{b}");
        once(&brief(&w));
        w.step("worker", "it was cancelled");
        once(&brief(&w));
        assert!(!brief(&w).contains("Note:"));
        let long_title = "A title given with the hand-off that is long ".repeat(3);
        w.note = format!("{}\n\n{}", long_title.trim(), t.objective);
        once(&brief(&w));
        assert!(brief(&w).contains(&format!("Note: {}\n", long_title.trim())));
        w.note = "Ask Rosa. ".repeat(100).trim().to_string();
        assert!(brief(&w).contains(&format!("Note: {}\n", w.note)));
    }

    #[test]
    fn a_brief_carries_its_board_item_and_the_last_steps_on_it() {
        let t = task("t-2", "worker");
        let mut w = WorkItem::new("p", "b", "chat", "Draft chapter 3");
        w.note = "Keep it under 2,000 words.".into();
        for n in 1..=5 {
            w.step("worker", format!("step {n}"));
        }
        w.step("worker", "started it: Draft chapter 3");
        let b = Brief {
            task: &t,
            deps: vec![],
            children: vec![],
            inbox: &[],
            resumed: false,
            done: &[],
            said: &[],
            cut: &[],
            earlier: &[],
            item: Some(&w),
        }
        .render();
        assert!(b.contains(&format!(
            "== BOARD ITEM ==\n{} Draft chapter 3\nNote: Keep it",
            w.id
        )));
        assert!(b.contains("- worker: step 3\n- worker: step 4\n- worker: step 5"));
        assert!(!b.contains("step 2") && !b.contains("added it") && !b.contains("started it"));
    }
}
