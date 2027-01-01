//! Turning tool calls into words a person reads. The runtime reports `manuscript.read` with a
//! JSON input; a person wants "Reading chapter-04.md". A consumer labels its own actions;
//! everything else gets a readable default from the action name and its main argument.
//! Every front-end uses the same labels.

use std::sync::Arc;

use ark_sdk::prelude::ark_core::ExecutionMode;
use ark_sdk::prelude::ark_proc::{
    WeakProcesses, LIST as PROCESS_LIST, START as PROCESS_START, STOP as PROCESS_STOP,
};
use ark_sdk::prelude::{ark_exec, ark_files, ApprovalRequest};
use serde_json::Value;

use crate::fmt::clip;

/// A Computer activity phase in words a person can act on. Front-ends draw these words; they do
/// not expose action names or runtime terms.
pub fn computer_activity_line(
    activity: &ark_sdk::prelude::ark_computer::ComputerActivity,
) -> String {
    use ark_sdk::prelude::ark_computer::ActivityPhase;
    match activity.phase {
        ActivityPhase::WaitingPermission => format!("Allow ARK to use {}", activity.app),
        ActivityPhase::WaitingPerson => "Waiting for you to finish".into(),
        ActivityPhase::Acting => format!("Using {}", activity.app),
        ActivityPhase::Verifying => format!("Checking {}", activity.app),
        ActivityPhase::Hazardous => format!("A draft in {} needs attention", activity.app),
        ActivityPhase::Stopped => "Stopped".into(),
        ActivityPhase::Refused => "That action was not allowed".into(),
        ActivityPhase::Failed => format!("Could not use {}", activity.app),
        ActivityPhase::SubmittedUnconfirmed => {
            format!("The message may have sent. Check {}", activity.app)
        }
        ActivityPhase::Confirmed => format!("Confirmed in {}", activity.app),
        ActivityPhase::Idle => String::new(),
    }
}

/// What a chat does with changes, in the words a person reads (never "manual").
pub fn mode_word(mode: ExecutionMode) -> &'static str {
    mode.word()
}

/// Whether an agent may change things with nobody in its chat, in the words a person reads.
pub fn acts_word(alone: bool) -> &'static str {
    if alone {
        ExecutionMode::Auto.word()
    } else {
        ExecutionMode::Manual.word()
    }
}

/// The card's own line for whether an agent is Ask first or Auto (ADR 0181).
pub const ACTS_ROW: &str = "Permissions";

/// The card's line for more chats than [`CHATS_NAMED`] that change the same way.
pub const CHATS_ROW: &str = "In its chats";

/// Chats that change the same way are named on one line up to this many.
pub const CHATS_NAMED: usize = 3;

/// What an agent's row says when the folder it moves to is made when the person allows.
pub const NEW_FOLDER: &str = "New folder";

/// Custom wording for a consumer's tools. Every method is optional; `None` falls back to the
/// default.
pub trait ToolLabeler: Send + Sync {
    /// The activity label for a call, e.g. `Reading chapter-04.md`.
    fn call(&self, _action: &str, _input: &Value) -> Option<String> {
        None
    }
    /// The one-line result under a finished call. `summary` is the runtime's distilled result.
    fn result(&self, _action: &str, _ok: bool, _summary: &str) -> Option<String> {
        None
    }
    /// The one-line call shown when asking for approval, e.g. `$ cargo test --workspace`.
    fn approval(&self, _request: &ApprovalRequest) -> Option<String> {
        None
    }
}

type LabelFn = Arc<dyn Fn(&Value) -> String + Send + Sync>;

/// Per-action labels, matched by exact action name or by `namespace.` prefix.
#[derive(Clone, Default)]
pub struct ActivityLabels {
    exact: Vec<(String, LabelFn)>,
    prefix: Vec<(String, LabelFn)>,
}

impl ActivityLabels {
    pub fn new() -> Self {
        Self::default()
    }

    /// Label one action: `.label("manuscript.read", |i| format!("Reading {}", i["file"]))`.
    pub fn label(
        mut self,
        action: impl Into<String>,
        f: impl Fn(&Value) -> String + Send + Sync + 'static,
    ) -> Self {
        self.exact.push((action.into(), Arc::new(f)));
        self
    }

    /// Label every action in a namespace: `.namespace("notes", |_| "Reading notes".into())`.
    pub fn namespace(
        mut self,
        ns: impl Into<String>,
        f: impl Fn(&Value) -> String + Send + Sync + 'static,
    ) -> Self {
        let mut ns = ns.into();
        if !ns.ends_with('.') {
            ns.push('.');
        }
        self.prefix.push((ns, Arc::new(f)));
        self
    }

    fn find(&self, action: &str) -> Option<&LabelFn> {
        self.exact
            .iter()
            .find(|(a, _)| a == action)
            .map(|(_, f)| f)
            .or_else(|| {
                self.prefix
                    .iter()
                    .find(|(p, _)| action.starts_with(p.as_str()))
                    .map(|(_, f)| f)
            })
    }
}

impl ToolLabeler for ActivityLabels {
    fn call(&self, action: &str, input: &Value) -> Option<String> {
        self.find(action).map(|f| f(input))
    }
}

/// The labeler chain an app uses: consumer labelers first, then the defaults.
#[derive(Clone, Default)]
pub struct Labels {
    labelers: Vec<Arc<dyn ToolLabeler>>,
}

impl Labels {
    pub fn new(labelers: Vec<Arc<dyn ToolLabeler>>) -> Self {
        Labels { labelers }
    }

    pub fn call_label(&self, action: &str, input: &Value) -> String {
        self.labelers
            .iter()
            .find_map(|r| r.call(action, input))
            .or_else(|| runtime_label(action, input))
            .unwrap_or_else(|| default_label(action, input))
    }

    /// What an agent waits for while a call about a command it started runs: what it said the
    /// command is for, else its kind, never its text. `None` for any other call.
    pub fn waiting(&self, action: &str, input: &Value) -> Option<String> {
        match action {
            PROCESS_START if purpose(input).is_some() => self.working(action, input),
            PROCESS_START => {
                let said = command_said(input.get("command")?.as_str()?).1;
                Some(checking(said, &serde_json::json!({ "wait": 1 })))
            }
            PROCESS_LIST if input.get("id").is_some() && input.get("wait").is_some() => {
                Some(self.call_label(action, input))
            }
            _ => None,
        }
    }

    /// What a chat says is going on while a call runs, without its steps: what the agent said
    /// the call is for, else what it waits for.
    pub(crate) fn working(&self, action: &str, input: &Value) -> Option<String> {
        purpose(input)
            .map(|p| clip(&p, 80))
            .or_else(|| self.waiting(action, input))
    }

    pub fn result_detail(&self, action: &str, ok: bool, summary: &str) -> String {
        self.labelers
            .iter()
            .find_map(|r| r.result(action, ok, summary))
            .unwrap_or_else(|| {
                let line = summary.lines().next().unwrap_or("");
                // The version is for the agent's next edit, not for the person.
                if action == ark_exec::RUN {
                    return run_result(summary);
                }
                // Its title, the summary here, is the command: the line above says it.
                if action == "program.execute" && ok {
                    return "Done".into();
                }
                if action.starts_with("process.") {
                    return process_result(summary);
                }
                // What came back is for the agent; the person sees the section itself.
                if action == ark_orchestrate::SECTIONS_OFFER {
                    return "waiting for you to save it".into();
                }
                if action == ark_orchestrate::PLUGINS_OFFER {
                    return "waiting for you to try it".into();
                }
                if action.starts_with("sections.") || action == ark_orchestrate::PLUGINS_GUIDE {
                    return "done".into();
                }
                match action.starts_with("files.") {
                    true => match line.rfind(" (version ") {
                        Some(i) => line[..i].to_string(),
                        None => line.to_string(),
                    },
                    false => line.to_string(),
                }
            })
    }

    pub fn approval_line(&self, request: &ApprovalRequest) -> String {
        // An install asked again says what failed (`crate::installs`).
        let failed = request.input["failed"]
            .as_str()
            .filter(|_| request.action == "acquire_capability");
        if let Some(failed) = failed {
            return failed.into();
        }
        self.labelers
            .iter()
            .find_map(|r| r.approval(request))
            .or_else(|| agents_approval(request))
            .or_else(|| file_approval(&request.action, &request.input))
            .or_else(|| run_approval(&request.action, &request.input))
            .or_else(|| process_approval(&request.action, &request.input))
            .or_else(|| program_approval(&request.action, &request.input))
            .or_else(|| schedule_approval(&request.action, &request.input))
            .or_else(|| image_approval(&request.action, &request.input))
            .or_else(|| vault_approval(&request.action, &request.input))
            .or_else(|| sign_in_approval(&request.action, &request.input))
            .or_else(|| browser_approval(&request.action, &request.input))
            .or_else(|| runtime_label(&request.action, &request.input))
            .unwrap_or_else(|| request.preview.clone())
    }

    /// A retrieval meta-tool (`search_evidence "x"`, `get_evidence inv:…`) in words.
    pub fn retrieval_label(&self, what: &str) -> String {
        if what.starts_with("search_knowledge") {
            "Consulting background knowledge"
        } else if what.starts_with("search_evidence") {
            "Searching gathered evidence"
        } else {
            "Recalling evidence"
        }
        .to_string()
    }

    /// A capability meta-tool in words.
    pub fn capability_label(&self, action: &str) -> String {
        match action {
            "find_capability" => "Looking for a capability",
            "propose_capability" => "Proposing a capability",
            _ => "Acquiring a capability",
        }
        .to_string()
    }
}

/// Names what the change lets ARK use, so a yes to paying per use is a yes to a name.
fn prefer_approval(input: &serde_json::Value) -> String {
    if input["undo"] == true {
        return "Put back the earlier rules for which models ARK chooses. They may allow models \
                billed per use"
            .into();
    }
    let names = |keys: &[&str]| {
        let mut all: Vec<&str> = keys
            .iter()
            .filter_map(|key| input[*key].as_array())
            .flatten()
            .filter_map(|name| name.as_str())
            .collect();
        all.sort_unstable();
        all.dedup();
        all.join(", ")
    };
    let mut said = String::from("Change which models ARK chooses");
    let paid = names(&["paid"]);
    if !paid.is_empty() {
        said += &format!(". It may pay per use for {paid}");
    }
    let models = names(&["plan", "build", "review", "simple"]);
    if !models.is_empty() {
        said += &format!(". Use {models} (billed per use where no plan covers it)");
    }
    said
}

/// "Put 5 agents in Auto" or "Move redagro-cmo to /work/redagro", from the rows the call lists.
/// A row that cannot change is not counted.
fn agents_approval(request: &ApprovalRequest) -> Option<String> {
    if request.action == "agents.prefer" {
        return Some(prefer_approval(&request.input));
    }
    if !matches!(
        request.action.as_str(),
        "agents.permissions" | "agents.move"
    ) {
        return None;
    }
    let rows: Vec<_> = request
        .items
        .iter()
        .filter(|row| !row.chats.is_empty())
        .collect();
    if request.action == "agents.move" {
        return match rows.as_slice() {
            [row] => Some(format!(
                "Move {} to {}",
                row.agent,
                row.chats.first()?.after
            )),
            _ => None,
        };
    }
    let who = match rows.as_slice() {
        [one] => one.shown().to_string(),
        many => format!("{} agents", many.len()),
    };
    let mut after: Vec<&str> = rows
        .iter()
        .flat_map(|row| row.chats.iter().map(|c| c.after.as_str()))
        .collect();
    after.sort_unstable();
    after.dedup();
    Some(match after.as_slice() {
        [only] => format!("Put {who} in {only}"),
        _ => format!("Change {who}"),
    })
}

/// Who asks is in the headline; this says which login, on which site.
fn sign_in_approval(action: &str, input: &Value) -> Option<String> {
    let text = |key: &str| clip(input.get(key).and_then(Value::as_str).unwrap_or(""), 100);
    (action == "browser.sign_in").then(|| {
        let user = match text("user") {
            user if user.is_empty() => user,
            user => format!(" ({user})"),
        };
        format!(
            "Sign in to {} with the login {}{user}\n  Agents can then act as you there, and on sites that use this sign-in, until it is signed out",
            text("site"),
            text("name")
        )
    })
}

/// What a phone, a terminal or a notification says of a `vault.ask`; the window draws a card.
fn vault_approval(action: &str, input: &Value) -> Option<String> {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    (action == "vault.ask").then(|| {
        let what = match text("kind") {
            "token" => "a token",
            _ => "a login",
        };
        format!(
            "Save {what} for {} to the Vault, in the ARK window\n  {}",
            text("site"),
            clip(text("why"), 200)
        )
    })
}

fn image_approval(action: &str, input: &Value) -> Option<String> {
    (action == "image.generate").then(|| {
        format!(
            "Generate an image\n  Prompt: {}",
            clip(
                input.get("prompt").and_then(Value::as_str).unwrap_or(""),
                240
            )
        )
    })
}

/// Arguments that usually name the thing an action works on, in priority order. Only words
/// any domain uses; an application with its own (a process, a cell, a scene) labels its
/// actions with a `ToolLabeler`.
const SUBJECT_KEYS: &[&str] = &[
    "path", "file", "name", "query", "term", "pattern", "command", "cmd", "url", "host", "domain",
    "target", "at", "artifact", "id", "text", "prompt",
];

const VERBS: &[(&[&str], &str)] = &[
    (&["read", "open", "cat", "view", "load"], "Reading"),
    (&["list", "ls", "entries", "tree"], "Listing"),
    (
        &["search", "find", "grep", "query", "lookup", "match"],
        "Searching",
    ),
    (&["save", "write", "put", "store", "append"], "Writing"),
    (
        &["edit", "update", "patch", "replace", "rewrite"],
        "Editing",
    ),
    (
        &["run", "exec", "execute", "shell", "test", "build"],
        "Running",
    ),
    (
        &["count", "wordcount", "measure", "stats", "size"],
        "Measuring",
    ),
    (
        &["fetch", "get", "http", "download", "request", "curl"],
        "Fetching",
    ),
    (
        &["info", "inspect", "describe", "show", "status", "health"],
        "Inspecting",
    ),
    (&["delete", "remove", "rm"], "Deleting"),
    (&["create", "new", "make", "init"], "Creating"),
    (&["trace", "watch", "monitor"], "Tracing"),
    (
        &["analyze", "analyse", "triage", "check", "scan"],
        "Analyzing",
    ),
    (&["compare", "diff"], "Comparing"),
    (&["summarize", "summary"], "Summarizing"),
    (&["extract"], "Extracting"),
];

/// An element as the person reads it: its name, which the tool checks against the number
/// (`“Send”`), or its number when it has no name.
fn element(input: &Value) -> String {
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !name.is_empty() {
        return format!("“{}”", clip(name.trim_matches(['"', '“', '”']), 60));
    }
    match input.get("ref") {
        Some(Value::Number(n)) => format!("element {n}"),
        Some(Value::String(s)) => format!("element {}", s.trim_matches(['[', ']'])),
        _ => "an element".into(),
    }
}

/// When a schedule runs, in words, from the `agents.schedule` input.
fn when_words(input: &Value) -> String {
    let when: ark_orchestrate::When = serde_json::from_value(input.clone()).unwrap_or_default();
    match when.normalized() {
        Ok(w) => match &w.tz {
            Some(tz) => format!("{} ({tz})", w.describe()),
            None => w.describe(),
        },
        Err(_) => String::new(),
    }
}

/// Making or changing standing work, for its approval: when, and in full what every run is
/// handed (its objective and context), since nobody watches the runs. A change names the
/// schedule by what it does and when it runs now (`known`), when that is known.
fn schedule_approval(action: &str, input: &Value) -> Option<String> {
    if action != ark_orchestrate::SCHEDULE {
        return None;
    }
    Some(schedule_line(input, None))
}

/// [`schedule_approval`] for a change of `known`.
pub(crate) fn schedule_line(
    input: &Value,
    known: Option<&ark_orchestrate::ScheduleRecord>,
) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
    let yes = |k: &str| input.get(k).and_then(Value::as_bool) == Some(true);
    let when = when_words(input);
    let mut out = if s("schedule").is_empty() {
        format!("Run on its own {when}")
    } else {
        let mut what = Vec::new();
        if !when.is_empty() {
            what.push(format!("run it {when}"));
        }
        if !s("objective").is_empty() || input.get("context").is_some() {
            what.push("change what it does".to_string());
        }
        if yes("resume") {
            what.push("resume it".to_string());
        }
        if yes("run_now") {
            what.push("run it now".to_string());
        }
        let name = match known {
            Some(k) => format!("\"{}\" ({})", clip(&k.task.objective, 80), k.says),
            None => "a scheduled task".to_string(),
        };
        match what.is_empty() {
            true => format!("Change {name}"),
            false => format!("Change {name}: {}", what.join(", ")),
        }
    };
    if !s("to").is_empty() {
        out.push_str(&format!(", by {}", s("to")));
    }
    // In full: what runs unattended is what the person agrees to.
    for (k, head) in [("objective", "Each run"), ("context", "It is told")] {
        if !s(k).is_empty() {
            out.push_str(&format!("\n  {head}: {}", s(k).replace('\n', "\n    ")));
        }
    }
    match s("if_missed") {
        "skip" => out.push_str("\n  A run missed while the computer is off is let go."),
        "once" if !s("schedule").is_empty() => {
            out.push_str("\n  A run missed while the computer is off runs when it is back.")
        }
        _ => {}
    }
    match input.get("overlap").and_then(Value::as_bool) {
        Some(true) => out.push_str("\n  A run starts even while the last one is still going."),
        Some(false) if !s("schedule").is_empty() => {
            out.push_str("\n  A run waits for the last one to end.")
        }
        _ => {}
    }
    out
}

/// Names the schedule a change is about, from the store, so its approval says which it is.
pub(crate) struct ScheduleNames(pub ark_sdk::Ark);

impl ToolLabeler for ScheduleNames {
    fn approval(&self, request: &ApprovalRequest) -> Option<String> {
        if request.action != ark_orchestrate::SCHEDULE {
            return None;
        }
        let id = request.input.get("schedule").and_then(Value::as_str)?;
        let v = self
            .0
            .engine()
            .store
            .get_record("orch_schedule", id)
            .ok()??;
        let known: ark_orchestrate::ScheduleRecord = serde_json::from_value(v).ok()?;
        Some(schedule_line(&request.input, Some(&known)))
    }
}

/// Says which command a step checks on. Its id means something only to the runtime that runs it.
pub(crate) struct ProcessNames(pub WeakProcesses);

impl ToolLabeler for ProcessNames {
    fn call(&self, action: &str, input: &Value) -> Option<String> {
        if action != PROCESS_LIST {
            return None;
        }
        let id = input.get("id")?.as_str()?;
        let command = self.0.upgrade()?.get(id)?.command;
        Some(checking(command_said(&command).1, input))
    }
}

/// A check's words; one given a `wait` says it waits.
fn checking(said: &str, input: &Value) -> String {
    if input.get("wait").and_then(Value::as_u64).is_some() {
        said.replacen("Checking on", "Waiting for", 1)
    } else {
        said.into()
    }
}

/// Lines of new text an approval shows.
const PREVIEW_LINES: usize = 6;

/// What a file change will do, in words, for its approval: the file and the changes, or the
/// start of what a write saves.
fn file_approval(action: &str, input: &Value) -> Option<String> {
    let path = input
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("a file");
    match action {
        ark_files::EDIT => {
            let edits = ark_files::Edit::parse_all(input.get("edits")?).ok()?;
            let mut out = format!("Change {path}:");
            let mut lines = Vec::new();
            for e in &edits {
                lines.push(e.describe());
                // What the edit writes, under it: cells as rows, blocks as their lines.
                match e {
                    ark_files::Edit::Set { rows, .. } | ark_files::Edit::AddSheet { rows, .. } => {
                        if rows.iter().map(Vec::len).sum::<usize>() > 1 {
                            lines.extend(
                                rows.iter()
                                    .map(|r| format!("  {}", row_line(&Value::Array(r.clone())))),
                            );
                        }
                    }
                    ark_files::Edit::Replace { text, .. }
                    | ark_files::Edit::Insert { text, .. }
                        if text.lines().filter(|l| !l.trim().is_empty()).count() > 1
                            || text.chars().count() > 60 =>
                    {
                        lines.extend(
                            text.lines()
                                .filter(|l| !l.trim().is_empty())
                                .map(|l| format!("  {l}")),
                        );
                    }
                    _ => {}
                }
            }
            for l in lines.iter().take(PREVIEW_LINES * 2) {
                let lead = &l[..l.len() - l.trim_start().len()];
                out.push_str(&format!("\n  {lead}{}", clip(l, 160)));
            }
            if lines.len() > PREVIEW_LINES * 2 {
                out.push_str(&format!("\n  … {} more", lines.len() - PREVIEW_LINES * 2));
            }
            Some(out)
        }
        ark_files::WRITE => {
            let mut out =
                format!("Save {path} in the project folder. A file with that name is replaced.");
            let lines: Vec<String> = match (
                input.get("text").and_then(Value::as_str),
                input.get("rows"),
                input.get("sheets"),
            ) {
                (Some(t), _, _) => t
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_string)
                    .collect(),
                (_, Some(Value::Array(rows)), _) => rows.iter().map(row_line).collect(),
                (_, _, Some(Value::Array(sheets))) => sheets
                    .iter()
                    .map(|s| {
                        let n = s.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
                        format!(
                            "sheet {} ({n} rows)",
                            s.get("name").and_then(Value::as_str).unwrap_or("?")
                        )
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for l in lines.iter().take(PREVIEW_LINES) {
                out.push_str(&format!("\n  {}", clip(l, 160)));
            }
            if lines.len() > PREVIEW_LINES {
                out.push_str(&format!("\n  … {} more", lines.len() - PREVIEW_LINES));
            }
            Some(out)
        }
        _ => None,
    }
}

/// A run, for its approval: what runs, where, and what it cannot do, then the program's start.
fn run_approval(action: &str, input: &Value) -> Option<String> {
    if action != ark_exec::RUN {
        return None;
    }
    let code = input.get("code").and_then(Value::as_str).unwrap_or("");
    let lines: Vec<&str> = code.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut out = match purpose(input) {
        Some(p) => format!(
            "{p}\nWith a {}program in the project folder (it can change files there; no network):",
            runtime_name(input)
        ),
        None => format!(
            "Run this {}program in the project folder (it can change files there; no network):",
            runtime_name(input)
        ),
    };
    for l in lines.iter().take(PREVIEW_LINES) {
        out.push_str(&format!("\n  {}", clip(l, 160)));
    }
    if lines.len() > PREVIEW_LINES {
        out.push_str(&format!("\n  … {} more lines", lines.len() - PREVIEW_LINES));
    }
    Some(out)
}

/// What the agent says a run is for (`purpose`), as a sentence: what the person reads first,
/// before the program.
fn purpose(input: &Value) -> Option<String> {
    let p = input.get("purpose").and_then(Value::as_str)?.trim();
    let mut c = p.chars();
    let first = c.next()?;
    Some(clip(
        &(first.to_uppercase().collect::<String>() + c.as_str()),
        160,
    ))
}

/// `Python ` for `{runtime: "python"}`; nothing when the agent left the runtime to the default,
/// which only the tool knows.
fn runtime_name(input: &Value) -> String {
    let r = input.get("runtime").and_then(Value::as_str).unwrap_or("");
    let mut c = r.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str() + " ")
        .unwrap_or_default()
}

/// A run's result in one line: the files it wrote, or how it ended.
fn run_result(summary: &str) -> String {
    let mut lines = summary.lines();
    let first = lines.next().unwrap_or("");
    match lines.next().and_then(|l| l.strip_prefix("wrote ")) {
        Some(files) if first == "exit 0" => format!("Wrote {files}"),
        Some(files) => format!("{first}; wrote {files}"),
        None if first == "exit 0" => "Done".into(),
        None => first.to_string(),
    }
}

/// A command an agent program wants to run (ADR 0043), as a process start reads: one sentence,
/// then the command, whole and as written (a person approves exactly what runs).
fn program_approval(action: &str, input: &Value) -> Option<String> {
    if action != ark_sdk::prelude::ark_runtime::worker::RUN {
        return None;
    }
    let command = input.get("command").and_then(Value::as_str).unwrap_or("");
    Some(format!(
        "Run this in the project folder. Not contained: it runs as you.\n{}",
        as_written(command)
    ))
}

/// A process start, for its approval: the command, where, what it can reach, and the page it
/// will open.
fn process_approval(action: &str, input: &Value) -> Option<String> {
    if action != PROCESS_START {
        return None;
    }
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
    let place = match folder(input) {
        "" => "the project folder".to_string(),
        f => format!("{f} in the project"),
    };
    // One sentence, then the command alone: a card shows the lines after the first as code.
    let then = match s("open") {
        "" => String::new(),
        o => format!(", then open {} in the browser", clip(o, 80)),
    };
    let out = format!(
        "Keep this running in {place}{then}. Not contained: it runs as you.\n{}",
        as_written(s("command"))
    );
    Some(out)
}

/// `folder` as the person reads it: no `./`, no slashes at the ends.
fn folder(input: &Value) -> &str {
    input
        .get("folder")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .trim_start_matches("./")
        .trim_matches('/')
}

/// A command under its approval's sentence: every line of it, nothing cut or joined.
fn as_written(command: &str) -> String {
    let lines: Vec<String> = command.lines().map(|l| format!("  {l}")).collect();
    lines.join("\n")
}

/// A process call's result in one line: `Ready at http://localhost:3000/`.
fn process_result(summary: &str) -> String {
    let first = summary.lines().next().unwrap_or("");
    let said = first.rsplit_once(": ").map(|(_, r)| r).unwrap_or(first);
    let mut c = said.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

fn row_line(row: &Value) -> String {
    match row {
        Value::Array(cells) => cells
            .iter()
            .map(|c| {
                c.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| c.to_string())
            })
            .collect::<Vec<_>>()
            .join(" | "),
        other => other.to_string(),
    }
}

/// A readable label from an action name and its input: `continuity.search {"term":"locket"}`
/// becomes `Searching "locket"`.
/// ARK's own tools that an app may offer (delegation, messages, diagrams), in words.
/// The files of a `browser.upload` by their names, and how many.
fn upload_files(input: &Value) -> (usize, String) {
    let names: Vec<String> = input
        .get("files")
        .and_then(Value::as_array)
        .map(|files| {
            files
                .iter()
                .filter_map(Value::as_str)
                .map(|f| f.rsplit(['/', '\\']).next().unwrap_or(f).to_string())
                .collect()
        })
        .unwrap_or_default();
    (names.len(), clip(&names.join(", "), 160))
}

/// A browser upload, for its approval: how many files and which, given to the page.
fn browser_approval(action: &str, input: &Value) -> Option<String> {
    if action != ark_sdk::prelude::ark_browser::UPLOAD {
        return None;
    }
    let (n, names) = upload_files(input);
    Some(format!(
        "Upload {n} file{} to the page in the browser: {names}",
        if n == 1 { "" } else { "s" }
    ))
}

fn runtime_label(action: &str, input: &Value) -> Option<String> {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim();
    Some(match action {
        ark_sdk::prelude::ark_browser::UPLOAD => {
            let (n, _) = upload_files(input);
            format!("Uploading {n} file{}", if n == 1 { "" } else { "s" })
        }
        ark_sdk::prelude::ark_browser::WAIT => "Waiting before the next step".into(),
        ark_orchestrate::DELEGATE => match s("objective") {
            "" => format!("Delegating to {}", s("to")),
            o => format!("Delegating to {}: {}", s("to"), clip(o, 60)),
        },
        ark_orchestrate::WAIT => "Waiting for delegated work".into(),
        ark_orchestrate::CREATE => format!("Creating agent {}", s("name")),
        ark_orchestrate::MESSAGE => format!("Messaging {}", s("to")),
        ark_orchestrate::WORK_LATER => "Looking into it".into(),
        ark_orchestrate::OPEN_CHAT => format!("Opening a chat: {}", clip(s("title"), 60)),
        ark_orchestrate::START => format!("Starting a conversation with {}", s("to")),
        ark_orchestrate::SCHEDULE => match (s("schedule"), s("to")) {
            ("", "") => format!(
                "Scheduling {} {}",
                clip(s("objective"), 60),
                when_words(input)
            ),
            ("", to) => format!(
                "Scheduling {to} to {} {}",
                clip(s("objective"), 60),
                when_words(input)
            ),
            (id, _) => format!("Changing schedule {id}"),
        }
        .trim_end()
        .to_string(),
        ark_orchestrate::UNSCHEDULE => {
            if input.get("pause").and_then(Value::as_bool) == Some(true) {
                "Pausing a scheduled task".into()
            } else {
                "Stopping a scheduled task".into()
            }
        }
        ark_orchestrate::BOARD_LIST => "Reading the boards".into(),
        ark_orchestrate::BOARD_ADD => {
            let items = input.get("items").and_then(Value::as_array);
            let board = match s("board") {
                b if b.is_empty() || b.starts_with("b-") => "the board".to_string(),
                goal => format!("\"{}\"", clip(goal, 40)),
            };
            match items.map(|a| a.as_slice()) {
                Some([one]) => format!(
                    "Adding \"{}\" to {board}",
                    clip(one.get("title").and_then(Value::as_str).unwrap_or(""), 60)
                ),
                Some(many) => format!("Adding {} items to {board}", many.len()),
                None => format!("Adding to {board}"),
            }
        }
        "vault.ask" => format!(
            "Asking for a {} for {}",
            if s("kind") == "token" {
                "token"
            } else {
                "login"
            },
            clip(s("site"), 60)
        ),
        ark_orchestrate::SECTIONS_LIST => "Reading the sections".into(),
        ark_orchestrate::SECTIONS_READ => format!("Reading {}", clip(s("section"), 40)),
        ark_orchestrate::SECTIONS_WRITE => format!("Writing in {}", clip(s("section"), 40)),
        ark_orchestrate::SECTIONS_OFFER => match s("section") {
            "" => format!("Proposing the section {}", clip(s("title"), 40)),
            section => format!("Proposing a change to {}", clip(section, 40)),
        },
        ark_orchestrate::PLUGINS_GUIDE => "Reading how plugins are made".into(),
        ark_orchestrate::PLUGINS_OFFER => format!("Making {}", clip(s("name"), 40)),
        ark_orchestrate::BOARD_WRITE => format!("Writing the page of {}", s("board")),
        ark_orchestrate::BOARD_UPDATE => match s("state") {
            "done" => format!("Marking {} done", s("item")),
            "doing" => format!("Moving {} to In progress", s("item")),
            "todo" => format!("Moving {} to To do", s("item")),
            _ if !s("blocked").is_empty() => format!("Marking {} blocked", s("item")),
            _ if !s("comment").is_empty() => "Writing a comment".into(),
            _ => format!("Updating {} on the board", s("item")),
        },
        // An agent program's own steps, in its own words ("Read File"); what it changed in
        // the folder, found when the task ends (ADR 0043).
        "program.files" => "Looking at what changed in the folder".into(),
        // An agent program titles its command with the command itself.
        "program.execute" => command_said(s("title")).0.into(),
        a if a.starts_with("program.") && !s("title").is_empty() => s("title").to_string(),
        "computer.apps" => "Listing the open apps".into(),
        "computer.active_window" => {
            "Reading the remembered app's window name and identifier, not its contents or controls"
                .into()
        }
        "computer.look" => format!("Looking at {}", s("app")),
        "computer.open" => format!("Opening {}", s("app")),
        "computer.click" => format!(
            "{} {} in {}",
            if input.get("right").and_then(Value::as_bool) == Some(true) {
                "Right-clicking"
            } else if input.get("double").and_then(Value::as_bool) == Some(true) {
                "Double-clicking"
            } else {
                "Clicking"
            },
            element(input),
            s("app")
        ),
        "computer.type" => format!(
            "Typing \"{}\" into {} in {}",
            clip(s("text"), 60),
            element(input),
            s("app")
        ),
        "computer.draft" => format!(
            "Drafting \"{}\" to {} in {}",
            clip(s("text"), 60),
            s("recipient"),
            s("app")
        ),
        "computer.send" => format!(
            "Sending \"{}\" to {} in {}",
            clip(s("text"), 60),
            s("recipient"),
            s("app")
        ),
        "computer.cancel" => format!("Clearing the draft to {} in {}", s("recipient"), s("app")),
        "computer.keys" => format!("Pressing {} in {}", s("keys"), s("app")),
        "computer.menu" => match s("path").trim() {
            "" => format!("Reading the menus of {}", s("app")),
            p => format!(
                "Choosing {} in {}",
                p.split(['>', '›'])
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join(" › "),
                s("app")
            ),
        },
        "computer.see" => format!("Taking a picture of {}'s window", s("app")),
        "computer.point" => {
            let how = if input.get("right").and_then(Value::as_bool) == Some(true) {
                "Right-clicking"
            } else if input.get("double").and_then(Value::as_bool) == Some(true) {
                "Double-clicking"
            } else {
                "Clicking"
            };
            match s("what").trim() {
                "" => format!("{how} a spot in {}", s("app")),
                w => format!("{how} {} in {}", clip(w, 60), s("app")),
            }
        }
        "computer.scroll" => format!(
            "Scrolling {} in {}",
            if s("direction") == "up" { "up" } else { "down" },
            s("app")
        ),
        PROCESS_START => format!(
            "{}{}",
            purpose(input).map_or_else(|| command_said(s("command")).0.into(), |p| clip(&p, 80)),
            match folder(input) {
                "" => String::new(),
                f => format!(" in {f}"),
            }
        ),
        PROCESS_LIST => match s("id") {
            "" => "Checking on the commands".into(),
            _ => checking(CHECKING, input),
        },
        PROCESS_STOP => "Stopping a command".into(),
        ark_exec::RUN => purpose(input).map_or_else(|| "Running code".into(), |p| clip(&p, 80)),
        "diagram.create" => match s("title") {
            "" => "Drawing a diagram".into(),
            t => format!("Drawing \"{}\"", clip(t, 60)),
        },
        "diagram.read" => "Reading a diagram".into(),
        ark_files::LIST => match s("path").trim_matches(['.', '/']) {
            "" => "Looking in the project folder".into(),
            p => format!("Looking in {p}"),
        },
        ark_files::READ => match (s("sheet"), s("range")) {
            ("", "") => format!("Reading {}", s("path")),
            (sheet, "") => format!("Reading {} › {sheet}", s("path")),
            ("", range) => format!("Reading {} {range}", s("path")),
            (sheet, range) => format!("Reading {} › {sheet} {range}", s("path")),
        },
        ark_files::SEARCH => format!("Searching for \"{}\"", clip(s("query"), 60)),
        ark_files::WRITE => format!("Writing {}", s("path")),
        ark_files::EDIT => format!("Editing {}", s("path")),
        _ => return None,
    })
}

/// A command in plain words: while it runs, and when a step checks on it.
type Said = (&'static str, &'static str);
const CHECKING: &str = "Checking on a command";
const TESTS: Said = ("Running the tests", "Checking on the tests");
const BUILD: Said = ("Building", "Checking on the build");
/// For the commands a check does not name.
const fn unnamed(running: &'static str) -> Said {
    (running, CHECKING)
}

/// What a command does, where its own first words make it certain.
const COMMANDS: &[(&str, Said)] = &[
    ("cargo test", TESTS),
    ("cargo nextest", TESTS),
    ("npm test", TESTS),
    ("npm run test", TESTS),
    ("pnpm test", TESTS),
    ("yarn test", TESTS),
    ("bun test", TESTS),
    ("go test", TESTS),
    ("node --test", TESTS),
    ("pytest", TESTS),
    ("python -m pytest", TESTS),
    ("python3 -m pytest", TESTS),
    ("cargo build", BUILD),
    ("npm run build", BUILD),
    ("pnpm build", BUILD),
    ("pnpm run build", BUILD),
    ("yarn build", BUILD),
    ("bun run build", BUILD),
    ("go build", BUILD),
    ("grep", unnamed("Searching")),
    ("rg", unnamed("Searching")),
    ("find", unnamed("Searching")),
    ("cat", unnamed("Reading files")),
    ("head", unnamed("Reading files")),
    ("tail", unnamed("Reading files")),
    ("sed -n", unnamed("Reading files")),
    ("git commit", unnamed("Saving a version")),
];
/// Options that make a program of the table change files.
const CHANGES: &[(&str, &str)] = &[
    ("find", "-delete"),
    ("find", "-exec"),
    ("find", "-ok"),
    ("find", "-fprint"),
    ("sed", "-i"),
    ("sort", "-o"),
];
/// What only trims the output piped into it.
const FILTERS: &[&str] = &["head", "tail", "wc", "sort", "uniq", "cut"];

/// A command in plain words, never a program's name. The command as written stays in the
/// opened step and in its approval.
fn command_said(command: &str) -> Said {
    const OTHER: Said = ("Running a command", CHECKING);
    let Some(commands) = simple_commands(command) else {
        return OTHER;
    };
    let mut said = None;
    for (piped, words) in &commands {
        let mut words: Vec<&str> = words
            .iter()
            .map(String::as_str)
            .skip_while(|w| w.contains('=') && !w.starts_with('-'))
            .collect();
        let Some(first) = words.first_mut() else {
            continue;
        };
        *first = first.rsplit('/').next().unwrap_or(first);
        let program = words[0];
        // `-C folder` says where, not what.
        if program == "git" && words.get(1) == Some(&"-C") && words.len() > 2 {
            words.drain(1..3);
        }
        if CHANGES
            .iter()
            .any(|(p, o)| *p == program && words.iter().any(|w| w.starts_with(o)))
        {
            return OTHER;
        }
        if program == "cd"
            || words.starts_with(&["git", "add"])
            || (*piped && FILTERS.contains(&program))
        {
            continue;
        }
        let Some((_, does)) = COMMANDS.iter().find(|(start, _)| {
            let mut words = words.iter();
            start.split(' ').all(|s| words.next() == Some(&s))
        }) else {
            return OTHER;
        };
        if said.is_some_and(|said| said != *does) {
            return OTHER;
        }
        said = Some(*does);
    }
    said.unwrap_or(OTHER)
}

/// The commands of a shell line, each as its words and whether it reads a pipe. `None` when the
/// line does what its words do not show: writes a file, or runs a command inside another.
fn simple_commands(line: &str) -> Option<Vec<(bool, Vec<String>)>> {
    let mut line = line.replace("\\\n", " ");
    for quiet in ["2>&1", "2>/dev/null", ">/dev/null", "> /dev/null"] {
        line = line.replace(quiet, " ");
    }
    // The end of the line closes its last command.
    line.push('\n');
    let mut commands = Vec::new();
    let (mut words, mut word) = (Vec::new(), String::new());
    let (mut quote, mut piped) = (None, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => word.push(c),
            (_, '`') => return None,
            (_, '$') if chars.peek() == Some(&'(') => return None,
            (_, '\\') => word.extend(chars.next()),
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => quote = Some(c),
            (None, '<' | '>' | '(') => return None,
            (None, c) if c.is_whitespace() || matches!(c, ';' | '&' | '|') => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                if matches!(c, '\n' | ';' | '&' | '|') {
                    let pipe = c == '|' && chars.next_if_eq(&'|').is_none();
                    if !words.is_empty() {
                        commands.push((piped, std::mem::take(&mut words)));
                    }
                    piped = pipe;
                }
            }
            (None, c) => word.push(c),
        }
    }
    quote.is_none().then_some(commands)
}

/// A turn's error as both front-ends show it. A reply the model could not fix (ADR 0050)
/// reads in the person's words; its detail stays in the turn's record for the model.
pub fn person_error(error: &str) -> String {
    if error.starts_with(ark_sdk::prelude::ark_runtime::UNUSABLE_REPLY) {
        "The model's reply could not be used.".to_string()
    } else {
        error.to_string()
    }
}

pub fn default_label(action: &str, input: &Value) -> String {
    let (ns, verb) = action.split_once('.').unwrap_or((action, action));
    let verb_l = verb.to_ascii_lowercase();
    let gerund = VERBS.iter().find_map(|(words, g)| {
        words
            .iter()
            .any(|w| verb_l == *w || verb_l.starts_with(w) || (w.len() >= 4 && verb_l.ends_with(w)))
            .then_some(*g)
    });
    let subject = subject(input);
    match (gerund, subject) {
        (Some(g), Some((key, s))) => {
            if matches!(key, "query" | "term" | "pattern") {
                format!("{g} \"{s}\"")
            } else {
                format!("{g} {s}")
            }
        }
        (Some(g), None) => format!("{g} {}", ns.replace(['_', '-'], " ")),
        (None, Some((_, s))) => format!("{} · {s}", humanize(action)),
        (None, None) => humanize(action),
    }
}

fn subject(input: &Value) -> Option<(&'static str, String)> {
    let obj = input.as_object()?;
    for key in SUBJECT_KEYS {
        if let Some(v) = obj.get(*key) {
            let s = match v {
                Value::String(s) if !s.trim().is_empty() => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            return Some((key, clip(&s, 60)));
        }
    }
    None
}

fn humanize(action: &str) -> String {
    let s = action.replace(['.', '_'], " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_command_row_says_what_the_command_is_for() {
        let input =
            json!({ "command": "make x", "folder": "web", "purpose": "build the sign-in page" });
        assert_eq!(
            runtime_label(PROCESS_START, &input).as_deref(),
            Some("Build the sign-in page in web")
        );
    }

    #[test]
    fn a_change_of_model_rules_names_what_may_be_billed() {
        let input = json!({ "paid": ["openrouter"], "build": ["openai:gpt-5"] });
        assert_eq!(
            prefer_approval(&input),
            "Change which models ARK chooses. It may pay per use for openrouter. \
             Use openai:gpt-5 (billed per use where no plan covers it)"
        );
    }

    #[test]
    fn undoing_a_change_of_model_rules_says_it_may_allow_paying() {
        let said = prefer_approval(&json!({ "undo": true }));
        assert!(
            said.ends_with("They may allow models billed per use"),
            "{said}"
        );
    }

    fn agents_request(rows: &[(&str, &str, &str)]) -> ApprovalRequest {
        use ark_sdk::prelude::ark_core::{ApprovalItem, ItemChange};
        ApprovalRequest {
            invocation: None,
            project: None,
            action: "agents.permissions".into(),
            summary: "change agents".into(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input: json!({}),
            class: "agents.permissions".into(),
            preview: String::new(),
            agent: Some("Alfred".into()),
            task: None,
            ask_each_time: true,
            person_only: false,
            cut_short: false,
            items: rows
                .iter()
                .map(|(agent, before, after)| ApprovalItem {
                    agent: (*agent).into(),
                    title: String::new(),
                    look: String::new(),
                    place: None,
                    chats: if after.is_empty() {
                        Vec::new()
                    } else {
                        vec![ItemChange {
                            title: String::new(),
                            before: (*before).into(),
                            after: (*after).into(),
                        }]
                    },
                    more: 0,
                    note: None,
                })
                .collect(),
        }
    }

    #[test]
    fn a_change_to_agents_reads_as_one_line_that_counts_the_rows_that_can_change() {
        let l = Labels::new(Vec::new());
        let line = |rows: &[(&str, &str, &str)]| l.approval_line(&agents_request(rows));
        assert_eq!(
            line(&[("redagro-cmo", "Ask first", "Auto")]),
            "Put redagro-cmo in Auto"
        );
        assert_eq!(
            line(&[
                ("a", "Ask first", "Auto"),
                ("b", "Ask first", "Auto"),
                ("c", "", "")
            ]),
            "Put 2 agents in Auto"
        );
        assert_eq!(
            line(&[("a", "Auto", "Ask first"), ("b", "Ask first", "Auto")]),
            "Change 2 agents"
        );
        assert_eq!(
            line(&[("a", acts_word(false), acts_word(true))]),
            "Put a in Auto"
        );
        assert_eq!(mode_word(ExecutionMode::Manual), "Ask first");
    }

    #[test]
    fn a_move_of_an_agent_reads_as_one_line_with_its_new_folder() {
        let l = Labels::new(Vec::new());
        let mut request = agents_request(&[("redagro-cmo", "/work/old", "/work/redagro")]);
        request.action = "agents.move".into();
        assert_eq!(
            l.approval_line(&request),
            "Move redagro-cmo to /work/redagro"
        );
    }

    #[test]
    fn image_generation_approval_exposes_the_prompt() {
        let line = Labels::new(Vec::new()).approval_line(&ApprovalRequest {
            invocation: None,
            project: None,
            action: "image.generate".into(),
            summary: "generate one image".into(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input: json!({"prompt": "a blue square on white"}),
            class: "image.generate".into(),
            preview: "image.generate(…)".into(),
            agent: None,
            task: None,
            ask_each_time: true,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        });
        assert!(line.contains("a blue square on white"), "{line}");
    }

    #[test]
    fn a_file_change_asks_with_what_it_writes() {
        let l = Labels::new(Vec::new());
        let req = ApprovalRequest {
            invocation: None,
            project: None,
            action: "files.edit".into(),
            summary: String::new(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input: json!({ "path": "sales.xlsx", "edits": [
                { "cell": "B4", "value": 150 },
                { "add_sheet": "Summary", "rows": [["Total", "=SUM(Sales!B2:B9)"], ["Best", "North"]] }
            ] }),
            class: "files.edit".into(),
            preview: String::new(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        };
        assert_eq!(
            l.approval_line(&req),
            "Change sales.xlsx:\n  B4 = 150\n  add sheet Summary (2 rows)\n    Total | =SUM(Sales!B2:B9)\n    Best | North"
        );
        assert_eq!(
            l.call_label("files.read", &json!({"path": "sales.xlsx", "sheet": "Q1"})),
            "Reading sales.xlsx › Q1"
        );
        assert_eq!(
            l.result_detail(
                "files.edit",
                true,
                "saved sales.xlsx: B4 = 150 (version 1f2e)"
            ),
            "saved sales.xlsx: B4 = 150"
        );
    }

    #[test]
    fn a_run_asks_with_its_program_and_says_what_it_wrote() {
        let l = Labels::new(Vec::new());
        let code = "import pandas as pd\n\ndf = pd.read_excel('sales.xlsx')\nprint(df.sum())";
        let req = ApprovalRequest {
            invocation: None,
            project: None,
            action: ark_exec::RUN.into(),
            summary: String::new(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input: json!({ "code": code, "runtime": "python" }),
            class: ark_exec::RUN.into(),
            preview: String::new(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        };
        assert_eq!(
            l.approval_line(&req),
            "Run this Python program in the project folder (it can change files there; no network):\n  import pandas as pd\n  df = pd.read_excel('sales.xlsx')\n  print(df.sum())"
        );
        assert_eq!(
            l.call_label(ark_exec::RUN, &json!({ "code": code, "runtime": "python" })),
            "Running code"
        );
        assert_eq!(
            l.call_label(ark_exec::RUN, &json!({ "code": code })),
            "Running code"
        );
        let said =
            json!({ "code": code, "runtime": "python", "purpose": "total the sales per region" });
        assert_eq!(
            l.call_label(ark_exec::RUN, &said),
            "Total the sales per region"
        );
        assert_eq!(
            l.approval_line(&ApprovalRequest {
                input: said,
                ..req.clone()
            }),
            "Total the sales per region\nWith a Python program in the project folder (it can change files there; no network):\n  import pandas as pd\n  df = pd.read_excel('sales.xlsx')\n  print(df.sum())"
        );
        let done = "exit 0\nwrote chart.png, summary.csv\nstdout:\n12";
        assert_eq!(
            l.result_detail(ark_exec::RUN, true, done),
            "Wrote chart.png, summary.csv"
        );
        assert_eq!(
            l.result_detail(ark_exec::RUN, true, "exit 1\nstderr:\nKeyError"),
            "exit 1"
        );
        assert_eq!(
            l.result_detail(ark_exec::RUN, true, "exit 0\nstdout:\n12"),
            "Done"
        );
    }

    #[test]
    fn a_step_says_what_a_command_does_in_plain_words() {
        let l = Labels::new(Vec::new());
        for (command, said) in [
            ("cd web && npm test", "Running the tests"),
            (
                "RUST_LOG=debug cargo test -p x 2>&1 | tail -5",
                "Running the tests",
            ),
            ("npm run build", "Building"),
            ("grep -rnE 'a|b;c' src | head -20", "Searching"),
            ("sed -n 1,20p a.rs; cat b.rs", "Reading files"),
            (
                "git -C ark add -A && git -C ark commit -m 'a > b'",
                "Saving a version",
            ),
            (
                "git -C ark show --stat HEAD; git status",
                "Running a command",
            ),
            ("cat a.txt > b.txt", "Running a command"),
            ("cargo test && rm -rf target", "Running a command"),
            ("find . -name x -delete", "Running a command"),
            ("grep -l x . | xargs rm", "Running a command"),
            ("", "Running a command"),
        ] {
            for (action, key) in [("process.start", "command"), ("program.execute", "title")] {
                assert_eq!(
                    l.call_label(action, &json!({ key: command })),
                    said,
                    "{command}"
                );
            }
        }
    }

    #[test]
    fn a_closed_step_names_no_process_id_or_program() {
        let l = Labels::new(Vec::new());
        let id = json!({ "id": "p1" });
        assert_eq!(l.call_label("process.list", &id), "Checking on a command");
        let wait = json!({ "id": "p1", "wait": 60 });
        assert_eq!(l.call_label("process.list", &wait), "Waiting for a command");
        assert_eq!(
            l.waiting("process.list", &wait).as_deref(),
            Some("Waiting for a command")
        );
        assert_eq!(l.waiting("process.list", &id), None);
        assert_eq!(l.waiting("files.read", &wait), None);
        for (command, words) in [
            ("cargo test -p x", "Waiting for the tests"),
            ("sed -n 1p a.rs", "Waiting for a command"),
            ("scripts/turn.sh web", "Waiting for a command"),
        ] {
            let start = json!({ "command": command });
            assert_eq!(l.waiting("process.start", &start).as_deref(), Some(words));
        }
        let start = json!({ "command": "make x", "purpose": "build the sign-in page" });
        assert_eq!(
            l.waiting("process.start", &start).as_deref(),
            Some("Build the sign-in page")
        );
        assert_eq!(
            l.working("process.list", &wait),
            l.waiting("process.list", &wait)
        );
        assert_eq!(l.working("files.read", &json!({ "path": "a.md" })), None);
        assert_eq!(l.call_label("process.stop", &id), "Stopping a command");
        assert_eq!(
            l.result_detail("process.start", true, "p1 grep \"a: b\" x: ended, exit 0"),
            "Ended, exit 0"
        );
        assert_eq!(l.result_detail("program.execute", true, "npm test"), "Done");
    }

    #[test]
    fn an_approval_shows_the_whole_command_as_written() {
        let command = format!("echo '{}'  &&\nrm -rf target", "a".repeat(300));
        let req = ApprovalRequest {
            invocation: None,
            project: None,
            action: "process.start".into(),
            summary: String::new(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input: json!({ "command": command }),
            class: String::new(),
            preview: String::new(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        };
        let asked = Labels::new(Vec::new()).approval_line(&req);
        let (_, shown) = asked.split_once('\n').unwrap();
        assert_eq!(shown, format!("  {}", command.replace('\n', "\n  ")));
    }

    #[test]
    fn a_process_start_asks_with_its_command_and_folder() {
        let l = Labels::new(vec![]);
        let input = json!({ "command": "npm  run dev", "folder": "./web/", "open": "/home" });
        let req = ApprovalRequest {
            invocation: None,
            project: None,
            action: "process.start".into(),
            summary: String::new(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input: input.clone(),
            class: "process.start:npm run dev@./web/".into(),
            preview: String::new(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        };
        assert_eq!(
            l.approval_line(&req),
            "Keep this running in web in the project, then open /home in the browser. Not contained: it runs as you.\n  npm  run dev"
        );
        assert_eq!(
            l.call_label("process.start", &input),
            "Running a command in web"
        );
        assert_eq!(
            l.result_detail(
                "process.start",
                true,
                "p1 npm run dev (in web): ready at http://localhost:3000/\noutput:\n..."
            ),
            "Ready at http://localhost:3000/"
        );
        assert_eq!(
            l.call_label("process.list", &json!({ "id": "p1" })),
            "Checking on a command"
        );
        assert_eq!(
            l.call_label("process.stop", &json!({ "id": "p1" })),
            "Stopping a command"
        );
    }

    #[test]
    fn a_schedule_approval_shows_when_and_all_each_run_is_handed() {
        let l = Labels::new(Vec::new());
        let req = |input: Value| ApprovalRequest {
            invocation: None,
            project: None,
            action: ark_orchestrate::SCHEDULE.into(),
            summary: String::new(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input,
            class: ark_orchestrate::SCHEDULE.into(),
            preview: String::new(),
            agent: None,
            task: None,
            ask_each_time: true,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        };
        assert_eq!(
            l.approval_line(&req(json!({
                "objective": "Recount the stock in stock.xlsx, update the counts and summarize the changes",
                "context": "The counts are on the sheet Inventory.",
                "at": "02:00", "tz": "Europe/Madrid"
            }))),
            "Run on its own every day at 02:00 (Europe/Madrid)\n  Each run: Recount the stock in stock.xlsx, update the counts and summarize the changes\n  It is told: The counts are on the sheet Inventory."
        );
        assert_eq!(
            l.approval_line(&req(
                json!({ "schedule": "s-1a2b3c4d", "at": "03:00", "resume": true })
            )),
            "Change a scheduled task: run it every day at 03:00, resume it"
        );
        // Long instructions are shown whole, never cut: they run with nobody watching.
        let long = format!(
            "Count the stock. {}",
            "Then check the shelves again. ".repeat(60)
        );
        let line = l.approval_line(&req(
            json!({ "objective": "Count", "context": long.trim(), "at": "02:00" }),
        ));
        assert!(line.ends_with("Then check the shelves again."), "{line}");
        assert!(line.len() > 1800);
        let known: ark_orchestrate::ScheduleRecord = serde_json::from_value(json!({
            "id": "s-1", "project": "p", "agent": "a", "task": { "objective": "Recount the stock" },
            "when": { "at": "02:00" }, "says": "every day at 02:00", "created_ms": 0
        }))
        .unwrap();
        assert_eq!(
            schedule_line(&json!({ "schedule": "s-1", "run_now": true }), Some(&known)),
            "Change \"Recount the stock\" (every day at 02:00): run it now"
        );
        assert_eq!(
            l.call_label(
                ark_orchestrate::UNSCHEDULE,
                &json!({ "schedule": "s-1", "pause": true })
            ),
            "Pausing a scheduled task"
        );
    }

    #[test]
    fn scheduling_and_the_computer_read_naturally() {
        let l = Labels::new(Vec::new());
        assert_eq!(
            l.approval_line(&ApprovalRequest {
                invocation: None,
                project: None,
                action: "computer.active_window".into(),
                summary: String::new(),
                risk: ark_sdk::prelude::RiskTier::Mutate,
                input: json!({}),
                class: "computer.active_window".into(),
                preview: String::new(),
                agent: None,
                task: None,
                ask_each_time: true,
                person_only: false,
                cut_short: false,
                items: Vec::new(),
            }),
            "Reading the remembered app's window name and identifier, not its contents or controls"
        );
        assert_eq!(
            l.call_label(
                "agents.schedule",
                &json!({ "to": "news", "objective": "summarize the news", "at": "8:30", "days": ["weekdays"] })
            ),
            "Scheduling news to summarize the news every weekday at 08:30"
        );
        assert_eq!(
            l.call_label(
                "computer.type",
                &json!({ "app": "Notes", "ref": 3, "name": "Title", "text": "Plan", "submit": true })
            ),
            "Typing \"Plan\" into “Title” in Notes"
        );
        assert_eq!(
            l.call_label(
                "computer.send",
                &json!({ "app": "Messages", "recipient": "Lara", "text": "Hola" })
            ),
            "Sending \"Hola\" to Lara in Messages"
        );
        assert_eq!(
            l.call_label(
                "computer.click",
                &json!({ "app": "Mail", "ref": "[2]", "name": "Send" })
            ),
            "Clicking “Send” in Mail"
        );
        assert_eq!(
            l.call_label(
                "computer.click",
                &json!({ "app": "Mail", "ref": 2, "name": "" })
            ),
            "Clicking element 2 in Mail"
        );
        assert_eq!(
            l.call_label(
                "computer.click",
                &json!({ "app": "Finder", "ref": 4, "name": "report.pdf", "double": true })
            ),
            "Double-clicking “report.pdf” in Finder"
        );
        assert_eq!(
            l.call_label(
                "computer.menu",
                &json!({ "app": "Pages", "path": "File > Export To›PDF…" })
            ),
            "Choosing File › Export To › PDF… in Pages"
        );
        assert_eq!(
            l.call_label("computer.menu", &json!({ "app": "Pages" })),
            "Reading the menus of Pages"
        );
        assert_eq!(
            l.call_label(
                "computer.scroll",
                &json!({ "app": "WhatsApp", "direction": "up" })
            ),
            "Scrolling up in WhatsApp"
        );
        assert_eq!(
            l.call_label("computer.see", &json!({ "app": "Spotify" })),
            "Taking a picture of Spotify's window"
        );
        assert_eq!(
            l.call_label(
                "computer.point",
                &json!({ "app": "Spotify", "x": 640, "y": 788, "what": "the play button" })
            ),
            "Clicking the play button in Spotify"
        );
    }

    #[test]
    fn runtime_tools_read_naturally() {
        let l = Labels::new(Vec::new());
        assert_eq!(
            l.call_label(
                "agents.delegate",
                &json!({ "to": "reader-a", "objective": "read the spring review" })
            ),
            "Delegating to reader-a: read the spring review"
        );
        assert_eq!(
            l.call_label("agents.message", &json!({ "to": "lead", "text": "x" })),
            "Messaging lead"
        );
        assert_eq!(
            l.call_label("work.later", &json!({ "brief": "read the filings" })),
            "Looking into it"
        );
        assert_eq!(
            l.call_label(
                "agents.open_chat",
                &json!({ "model": "opus", "title": "Review", "brief": "x" })
            ),
            "Opening a chat: Review"
        );

        assert_eq!(
            l.call_label(
                "agents.start",
                &json!({ "to": "reviewer", "objective": "Review" })
            ),
            "Starting a conversation with reviewer"
        );
        assert_eq!(
            l.call_label("diagram.create", &json!({ "title": "Themes" })),
            "Drawing \"Themes\""
        );
    }

    #[test]
    fn a_browser_upload_asks_with_the_names_of_its_files() {
        let request = |files: Value| ApprovalRequest {
            invocation: None,
            project: None,
            action: "browser.upload".into(),
            summary: String::new(),
            risk: ark_sdk::prelude::RiskTier::Mutate,
            input: json!({ "files": files }),
            class: "browser.upload".into(),
            preview: "browser.upload(files=[...])".into(),
            agent: None,
            task: None,
            ask_each_time: false,
            person_only: false,
            cut_short: false,
            items: Vec::new(),
        };
        let labels = Labels::new(Vec::new());
        assert_eq!(
            labels.approval_line(&request(json!(["media/out/a.jpg", "b.mp4"]))),
            "Upload 2 files to the page in the browser: a.jpg, b.mp4"
        );
        assert_eq!(
            labels.approval_line(&request(json!(["a.jpg"]))),
            "Upload 1 file to the page in the browser: a.jpg"
        );
        assert_eq!(
            labels.call_label("browser.upload", &json!({ "files": ["a.jpg", "b.jpg"] })),
            "Uploading 2 files"
        );
    }

    #[test]
    fn default_labels_read_naturally() {
        assert_eq!(
            default_label("manuscript.read", &json!({ "file": "chapter-04.md" })),
            "Reading chapter-04.md"
        );
        assert_eq!(
            default_label("continuity.search", &json!({ "term": "locket" })),
            "Searching \"locket\""
        );
        assert_eq!(
            default_label("manuscript.list", &json!({})),
            "Listing manuscript"
        );
        assert_eq!(
            default_label("code.exec", &json!({ "command": "cargo test" })),
            "Running cargo test"
        );
        assert_eq!(
            default_label("manuscript.wordcount", &json!({ "file": "ch1.md" })),
            "Measuring ch1.md"
        );
        assert_eq!(
            default_label("calc.eval", &json!({ "expr": "6*7" })),
            "Calc eval"
        );
    }

    #[test]
    fn consumer_labels_win_over_defaults() {
        let labels = ActivityLabels::new()
            .label("manuscript.save", |i| {
                format!("Saving {}", i["file"].as_str().unwrap_or("?"))
            })
            .namespace("notes", |_| "Working in the notes".into());
        let a = Labels::new(vec![Arc::new(labels)]);
        assert_eq!(
            a.call_label("manuscript.save", &json!({ "file": "ch4.md" })),
            "Saving ch4.md"
        );
        assert_eq!(
            a.call_label("notes.tidy", &json!({})),
            "Working in the notes"
        );
        assert_eq!(
            a.call_label("manuscript.read", &json!({ "file": "x" })),
            "Reading x"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_step_that_checks_on_a_command_says_which() {
        use ark_sdk::prelude::ark_proc::{Processes, Start};
        let dir = tempfile::tempdir().unwrap();
        let processes = Processes::open(dir.path().join("processes")).unwrap();
        let l = Labels::new(vec![Arc::new(ProcessNames(processes.downgrade()))]);
        let label = |id: &str| l.call_label("process.list", &json!({ "id": id }));
        // The folder is empty, so cargo ends at once: the words come from the command.
        for (command, said) in [
            ("cargo test", "Checking on the tests"),
            ("cargo build", "Checking on the build"),
            ("sleep 1", "Checking on a command"),
        ] {
            let start = Start {
                command: command.into(),
                ..Default::default()
            };
            let id = processes.start(dir.path(), &start).await.unwrap().id;
            assert_eq!(label(&id), said, "{command}");
            let waiting = l.call_label("process.list", &json!({ "id": id, "wait": 60 }));
            let expected = said.replace("Checking on", "Waiting for");
            assert_eq!(waiting, expected, "{command}");
        }
        assert_eq!(label("gone"), "Checking on a command");
        processes.stop_all().await;
    }
}
