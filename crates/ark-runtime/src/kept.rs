//! What outlives a dropped round (ADR 0050): what did not run, what the person added or
//! answered, the calls that changed something and the files written. It has a fixed share of the
//! request; when something does not fit, all of it is kept as evidence and the section says where.

use crate::budget::WorkingSet;
use crate::engine::Engine;
use ark_core::{Invocation, ProjectId, RiskTier};
use ark_model::{estimate_tokens, Keep, Message, ToolCall};
use ark_store::Store;

/// Characters of one stored line, so that reading the evidence shows each one whole.
const LINE: usize = 380;

/// The order in which entries take the share.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rank {
    NotRun,
    Said,
    Change,
    File,
}

/// Entries oldest first, each with how many times it happened.
#[derive(Default)]
pub(crate) struct Kept(Vec<(Rank, String, usize)>);

impl Kept {
    /// A repeat counts once more and counts as the newest.
    pub fn add(&mut self, rank: Rank, text: String) {
        let same = self.0.iter().position(|(r, t, _)| *r == rank && *t == text);
        let before = same.map_or(0, |i| self.0.remove(i).2);
        self.0.push((rank, text, before + 1));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The section, within `share` tokens, newest first within each rank. When some entries do
    /// not fit, also every entry as lines to store under `pointer`.
    pub fn render(&self, share: u32, pointer: &str) -> (String, Option<Vec<String>>) {
        let mut all: Vec<&(Rank, String, usize)> = self.0.iter().rev().collect();
        all.sort_by_key(|(rank, _, _)| *rank);
        let all: Vec<(Rank, String)> = all
            .into_iter()
            .map(|(rank, text, n)| match n {
                1 => (*rank, text.clone()),
                _ => (*rank, format!("{text} ×{n}")),
            })
            .collect();
        let (mut used, mut left) = (0, 0);
        let (mut items, mut files) = (Vec::new(), Vec::new());
        for (rank, text) in &all {
            let cost = estimate_tokens(text) + 1;
            if used + cost > share {
                left += 1;
                continue;
            }
            used += cost;
            match rank {
                Rank::File => files.push(text.as_str()),
                _ => items.push(text.as_str()),
            }
        }
        let mut s = String::new();
        if !items.is_empty() {
            s.push_str(
                "\nWhat did not run, what the person added or answered, and the calls that change \
                 things, newest first:\n",
            );
            s.push_str(&items.join("\n"));
        }
        if !files.is_empty() {
            s.push_str("\nFiles written or edited: ");
            s.push_str(&files.join(", "));
        }
        if left == 0 {
            return (s, None);
        }
        s.push_str(&format!(
            "\n({left} more did not fit here. All of them, in full: \
             get_evidence(invocation=\"{pointer}\", path=\"lines\"); `match` finds one.)"
        ));
        let mut lines = Vec::new();
        for line in all.iter().flat_map(|(_, text)| text.lines()) {
            let chars: Vec<char> = line.chars().collect();
            lines.extend(chars.chunks(LINE).map(|c| c.iter().collect::<String>()));
        }
        (s, Some(lines))
    }
}

/// The result of a call that did not run.
pub(crate) fn not_run(call: &ToolCall, why: impl Into<String>) -> Message {
    Message::tool_result(call, why).kept(Keep::NotRun)
}

impl WorkingSet {
    /// Push a step's round, remembering the files written and, as the registry types them,
    /// the calls that changed something.
    pub(crate) fn push_step(
        &mut self,
        mut round: Vec<Message>,
        written: &[String],
        engine: &Engine,
    ) {
        for m in round.iter_mut().filter(|m| m.keep == Keep::Nothing) {
            let desc = m
                .tool_name
                .as_deref()
                .and_then(|n| engine.registry.descriptor(n));
            if desc.is_some_and(|d| d.risk == RiskTier::Mutate) {
                m.keep = Keep::Change;
            }
        }
        self.wrote(written);
        self.push_round(round);
    }

    /// Store what the last request had no room for, where its section says it is.
    pub(crate) fn store_rest(
        &mut self,
        store: &Store,
        project: &ProjectId,
    ) -> ark_store::Result<()> {
        let Some((id, lines)) = self.take_rest() else {
            return Ok(());
        };
        let mut inv = Invocation::new("task.kept", RiskTier::Read, serde_json::json!({}));
        inv.id = id;
        inv.mark_ok(serde_json::json!({ "lines": lines }));
        store.put_invocation(project, &inv)
    }
}
