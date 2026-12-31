//! The `process` tool: start, list and stop project processes.

use std::sync::Arc;
use std::time::Duration;

use ark_core::{ActionDescriptor, RiskTier};
use ark_tools::{ActionOutput, Adapter, AdapterError, RunCtx};
use async_trait::async_trait;
use serde_json::{json, Value as Json};

use crate::{By, Info, Processes, Start, State};

pub const START: &str = "process.start";
pub const LIST: &str = "process.list";
pub const STOP: &str = "process.stop";

/// How long a start waits for ready unless the agent asks for less or more, and the most.
const WAIT: u64 = 30;
const MAX_WAIT: u64 = 300;
/// The most a `process.list` waits for one to end: as long as any other wait, so none is better
/// at waiting for a command.
const MAX_WAIT_END: u64 = 900;
/// Output the agent gets of a command that has ended, and of one that still runs: with its
/// start, only enough to show that it lives, and with `process.list {id}`.
const RESULT: usize = 8_000;
const START_TAIL: usize = 2_000;
const READ_TAIL: usize = 6_000;

/// The tool, over a runtime's [`Processes`].
pub struct ProcessTool(pub Processes);

fn bad(action: &str, detail: impl Into<String>) -> AdapterError {
    AdapterError::BadInput {
        action: action.into(),
        detail: detail.into(),
    }
}

fn info_json(i: &Info) -> Json {
    serde_json::to_value(i).unwrap_or(Json::Null)
}

impl ProcessTool {
    /// The last `tail` characters of a command that still runs, the result of one that ended.
    fn shown(&self, info: &Info, tail: usize) -> String {
        match info.state {
            State::Running | State::Ready => self.0.marked_output(&info.id, tail),
            _ => self.0.result(&info.id, RESULT),
        }
        .unwrap_or_default()
    }

    async fn start(&self, input: &Json, ctx: &RunCtx<'_>) -> Result<ActionOutput, AdapterError> {
        let root = ctx
            .workspace
            .clone()
            .ok_or_else(|| bad(START, "there is no project folder to run in"))?;
        let s = |k: &str| {
            input
                .get(k)
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string()
        };
        let command = s("command");
        if let Some(why) = direct_desktop_automation(&command) {
            return Err(bad(START, why));
        }
        let req = Start {
            command,
            folder: s("folder"),
            port: input
                .get("port")
                .and_then(Json::as_u64)
                .and_then(|p| u16::try_from(p).ok()),
            open: input.get("open").and_then(Json::as_str).map(str::to_string),
            owner: ctx.owner.clone(),
            by: match (&ctx.task, &ctx.work) {
                (Some(task), _) => By::Task(task.clone()),
                (None, Some(turn)) => By::Turn(turn.clone()),
                (None, None) => By::NoTask,
            },
        };
        let wait = input
            .get("wait")
            .and_then(Json::as_u64)
            .unwrap_or(WAIT)
            .min(MAX_WAIT);
        let already = self.0.running_like(
            &root,
            req.folder.trim().trim_start_matches("./").trim_matches('/'),
            &req.command,
        );
        let started = self
            .0
            .start(&root, &req)
            .await
            .map_err(|e| AdapterError::Tool(e.to_string()))?;
        let now = self
            .0
            .settle(&started.id, Duration::from_secs(wait))
            .await
            .unwrap_or(started);
        let output = self.shown(&now, START_TAIL);
        let mut out = info_json(&now);
        out["already_running"] = json!(already.is_some());
        out["output"] = json!(output);
        Ok(ActionOutput::json(out).with_command(vec![now.command.clone()]))
    }

    async fn list(&self, input: &Json) -> Result<ActionOutput, AdapterError> {
        if let Some(id) = input
            .get("id")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
        {
            let info = match input.get("wait").and_then(Json::as_u64) {
                Some(secs) => {
                    let wait = Duration::from_secs(secs.min(MAX_WAIT_END));
                    self.0.wait_end(id, wait).await
                }
                None => self.0.get(id),
            }
            .ok_or_else(|| bad(LIST, format!("there is no process `{id}`")))?;
            let mut out = info_json(&info);
            out["output"] = json!(self.shown(&info, READ_TAIL));
            return Ok(ActionOutput::json(out));
        }
        let all: Vec<Json> = self.0.list().iter().map(info_json).collect();
        Ok(ActionOutput::json(json!({ "processes": all })))
    }

    async fn stop(&self, input: &Json) -> Result<ActionOutput, AdapterError> {
        let id = input
            .get("id")
            .and_then(Json::as_str)
            .ok_or_else(|| bad(STOP, "`id` is the process to stop (process.list)"))?;
        let info = self
            .0
            .stop(id)
            .await
            .ok_or_else(|| bad(STOP, format!("there is no process `{id}`")))?;
        Ok(ActionOutput::json(info_json(&info)))
    }
}

const NO_APPS: &str =
    "project processes do not open or control desktop apps; use the Computer capability";
const NO_VIEWER: &str =
    "project processes do not open a picture in a viewer; read it with files.read";

/// A usability guard for the common mistake seen in the WhatsApp trace. Project processes are
/// intentionally not a sandbox, so this rejects direct forms only and makes no security claim.
fn direct_desktop_automation(command: &str) -> Option<&'static str> {
    fn executable(word: &str) -> &str {
        word.rsplit('/').next().unwrap_or(word)
    }
    let lower = command.trim().to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let mut at = 0;
    if words.get(at).is_some_and(|w| executable(w) == "env") {
        at += 1;
        while words
            .get(at)
            .is_some_and(|w| w.contains('=') && !w.starts_with('='))
        {
            at += 1;
        }
    }
    let refused = match words.get(at).map(|w| executable(w)) {
        // A viewer window helps nobody: the next step would be to look at it, which asks the person.
        Some("open") if only_shows_a_picture(&lower) => return Some(NO_VIEWER),
        Some("osascript") => true,
        Some("open") => words[at + 1..]
            .iter()
            .any(|w| matches!(*w, "-a" | "--application")),
        Some("sh" | "bash" | "zsh") => {
            let rest = words[at + 1..].join(" ");
            rest.contains("osascript")
                || (rest.contains("open")
                    && (rest.contains(" -a ") || rest.contains(" --application ")))
        }
        _ => false,
    };
    refused.then_some(NO_APPS)
}

/// For an `open` command in lower case: one command, on a picture file, not only revealing it (`-R`).
fn only_shows_a_picture(command: &str) -> bool {
    let last = command.trim_end_matches(['"', '\'']);
    [".png", ".jpg", ".jpeg", ".gif", ".webp"]
        .iter()
        .any(|end| last.ends_with(end))
        && !command.contains([';', '&', '|', '<', '>', '\n'])
        && !command.contains("://")
        && !command.split_whitespace().any(|w| w == "-r")
}

#[async_trait]
impl Adapter for ProcessTool {
    fn name(&self) -> &str {
        "process"
    }

    /// A cut result of a command that is still kept: all that is kept of its output. Once it is
    /// not, the line that marks the cut says how to get the lines.
    fn whole_output(&self, action: &str, output: &Json) -> Option<Json> {
        if action != START && action != LIST {
            return None;
        }
        let shown = output.get("output")?.as_str()?;
        let mark = shown.find(" not shown")?;
        let text = |k: &str| output.get(k).and_then(Json::as_str);
        // An id is used again after a restart: the start and the pid tell the command apart.
        let kept = text("id")
            .and_then(|id| self.0.get(id))
            .filter(|i| {
                Some(i.started.as_str()) == text("started")
                    && Some(u64::from(i.pid)) == output["pid"].as_u64()
                    && Some(i.project.as_str()) == text("project")
            })
            .and_then(|i| self.0.marked_output(&i.id, usize::MAX));
        let whole = kept.unwrap_or_else(|| {
            let mut shown = shown.to_string();
            if let Some(end) = shown[mark..].find(']') {
                shown.insert_str(
                    mark + end,
                    "; no longer kept: run the command again so that it prints only them",
                );
            }
            shown
        });
        let mut out = output.clone();
        out["output"] = json!(whole);
        Some(out)
    }

    fn task_ended(&self, task: &str, stopped: bool) {
        self.0.task_ended(task, stopped);
    }

    fn summary(&self) -> Option<&str> {
        Some("run the project's own commands with the person's shell: tests, builds, dev servers")
    }

    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![
            ActionDescriptor::new(
                START,
                "Run a command in the project with the person's own shell, programs and settings (their PATH: cargo, npm, python and the rest): the project's tests, a build, a dev server, a watcher. It keeps running after this call; the person sees its output and can stop it. Answers once it is ready (a local address in its output answers), has ended (with its exit code), or `wait` passed, with the end of its output; `process.list` with its id reads more. For tests or a build, pass a `wait` long enough for it to end. To show the person its page, pass `open`.",
                RiskTier::Mutate,
            )
            // Its answer is the command's output and exit code: running it is also looking at
            // what it did, so the turn is not asked to check it again (ADR 0108).
            .volatile()
            // "Always in this project" covers this command in this folder, never another.
            .grant_per(START, &["command", "folder"])
            .with_input_schema(json!({
                "type": "object", "required": ["command"],
                "properties": {
                    "command": { "type": "string", "description": "the command line, as typed in a terminal (\"npm run dev\")" },
                    "purpose": { "type": "string", "description": "give it on every call: what it is for, in a few words the person understands (no code words), e.g. \"run the sign-in tests\"" },
                    "folder": { "type": "string", "description": "where to run it, inside the project (\"web\"); default the project folder" },
                    "port": { "type": "integer", "description": "a port that answers when it is ready, when its output prints no address" },
                    "open": { "type": "string", "description": "a path to open in the person's browser view once ready (\"/home\")" },
                    "wait": { "type": "integer", "description": format!("seconds to wait for ready, default {WAIT}, at most {MAX_WAIT}") }
                }
            })),
            ActionDescriptor::new(
                LIST,
                "The project processes: each one's state and address. With `id`, that one with the end of its output (errors, the address). If a command must end before your next step, add `wait`: it answers the moment the command ends; wait again while it runs.",
                RiskTier::Observe,
            )
            .volatile()
            .waits()
            .with_input_schema(json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "wait": { "type": "integer", "description": format!("with `id`: seconds to wait for it to end, at most {MAX_WAIT_END}") }
                }
            })),
            ActionDescriptor::new(
                STOP,
                "Stop a process ARK started, with everything it started.",
                RiskTier::Observe,
            )
            .volatile()
            .with_input_schema(json!({
                "type": "object", "required": ["id"],
                "properties": { "id": { "type": "string" } }
            })),
        ]
    }

    async fn run(
        &self,
        action: &str,
        input: Json,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        match action {
            START => self.start(&input, ctx).await,
            LIST => self.list(&input).await,
            STOP => self.stop(&input).await,
            _ => Err(AdapterError::UnknownAction(action.into())),
        }
    }
}

/// What the agent reads of a process call: its state, address and the end of its output.
pub fn distill() -> ark_runtime::distill::Distiller {
    Arc::new(|action: &str, out: &Json| {
        if ![START, LIST, STOP].contains(&action) {
            return None;
        }
        if let Some(all) = out.get("processes").and_then(Json::as_array) {
            if all.is_empty() {
                return Some(("no processes".into(), Vec::new()));
            }
            let lines: Vec<String> = all.iter().map(line).collect();
            return Some((lines.join("\n"), Vec::new()));
        }
        let mut t = line(out);
        if out["already_running"] == true {
            t.push_str(" (it was already running)");
        }
        if state_of(out) == Some(State::Running) && action == START {
            t.push_str(
                "; no address answers yet (process.list with its id shows its output later; add `wait` to answer when it ends)",
            );
        }
        if let Some(o) = out.get("output").and_then(Json::as_str).map(str::trim_end) {
            if !o.is_empty() {
                t.push_str(&format!("\noutput:\n{o}"));
            }
        }
        Some((t, Vec::new()))
    })
}

/// The state a process had in an action's answer.
pub fn state_of(p: &Json) -> Option<State> {
    serde_json::from_value(p.get("state")?.clone()).ok()
}

/// `p1 npm run dev (in web): ready at http://localhost:3000/`
fn line(p: &Json) -> String {
    let s = |k: &str| p.get(k).and_then(Json::as_str).unwrap_or("");
    let mut t = format!("{} {}", s("id"), s("command"));
    if !s("folder").is_empty() {
        t.push_str(&format!(" (in {})", s("folder")));
    }
    t.push_str(": ");
    t.push_str(&match state_of(p) {
        Some(State::Ready) => format!("ready at {}", s("url")),
        Some(State::Exited) => format!("ended, exit {}", p["code"].as_i64().unwrap_or(-1)),
        Some(State::Stopped) => "stopped".into(),
        _ if !s("url").is_empty() => format!("running, address {}", s("url")),
        _ => "running".into(),
    });
    t
}

#[cfg(all(test, unix))]
mod wait_tests {
    use super::*;
    use crate::Shell;
    use std::time::Instant;

    async fn run(command: &str) -> (tempfile::TempDir, ProcessTool, String) {
        let dir = tempfile::tempdir().unwrap();
        let shell = Shell::fixed("/bin/sh", std::env::vars_os().collect());
        let processes = Processes::with_shell(dir.path().join("store"), shell).unwrap();
        let start = Start {
            command: command.into(),
            ..Default::default()
        };
        let id = processes.start(dir.path(), &start).await.unwrap().id;
        (dir, ProcessTool(processes), id)
    }

    async fn state(tool: &ProcessTool, input: Json) -> Json {
        let answer = tokio::time::timeout(Duration::from_secs(20), tool.list(&input));
        answer.await.unwrap().unwrap().output["state"].clone()
    }

    #[tokio::test]
    async fn a_wait_answers_when_the_command_ends() {
        let (_dir, tool, id) = run("sleep 1").await;
        assert_eq!(
            state(&tool, json!({ "id": id, "wait": 60 })).await,
            "exited"
        );
        assert!(tool.actions().iter().any(|a| a.waits));
    }

    #[tokio::test]
    async fn a_wait_gives_the_start_of_the_result_too() {
        let (_dir, tool, id) = run("sleep 1; seq 1 3000").await;
        let input = json!({ "id": id, "wait": 60 });
        let out = tool.list(&input).await.unwrap().output;
        let shown = out["output"].as_str().unwrap();
        assert!(
            shown.trim_start().starts_with("1\n2\n") || shown.starts_with("1\r\n"),
            "{shown}"
        );
        assert!(shown.contains("lines not shown"), "{shown}");
    }

    #[tokio::test]
    async fn a_wait_answers_at_its_limit_and_no_wait_at_once() {
        let (_dir, tool, id) = run("sleep 60").await;
        let at = Instant::now();
        assert_eq!(state(&tool, json!({ "id": id })).await, "running");
        assert!(at.elapsed() < Duration::from_secs(1));
        let at = Instant::now();
        assert_eq!(
            state(&tool, json!({ "id": id, "wait": 1 })).await,
            "running"
        );
        assert!(at.elapsed() >= Duration::from_secs(1));
        tool.0.stop_all().await;
    }

    #[tokio::test]
    async fn a_wait_for_the_end_may_last_15_minutes() {
        let (_dir, tool, id) = run("sleep 60").await;
        // Paused, the clock jumps to the next timer: the limit itself, with no real wait.
        tokio::time::pause();
        let at = tokio::time::Instant::now();
        let out = tool.list(&json!({ "id": id, "wait": 3600 })).await;
        assert_eq!(out.unwrap().output["state"], "running");
        assert_eq!(at.elapsed().as_secs(), MAX_WAIT_END);
        tokio::time::resume();
        tool.0.stop_all().await;
    }

    #[tokio::test]
    async fn a_stop_ends_a_wait() {
        let (_dir, tool, id) = run("sleep 60").await;
        let stop = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            tool.0.stop(&id).await;
        };
        let (state, ()) = tokio::join!(state(&tool, json!({ "id": id, "wait": 60 })), stop);
        assert_eq!(state, "stopped");
    }
}

#[cfg(test)]
mod guard_tests {
    use super::direct_desktop_automation;

    #[test]
    fn common_direct_desktop_commands_use_computer_instead() {
        for command in [
            "open -a WhatsApp",
            "/usr/bin/open --application WhatsApp",
            "osascript -e 'tell application \"WhatsApp\" to activate'",
            "/usr/bin/env LANG=C /usr/bin/osascript script.scpt",
            "env FOO=bar open -a WhatsApp",
            "sh -c 'open -a WhatsApp'",
            "/bin/zsh -c '/usr/bin/osascript -e x'",
        ] {
            assert!(direct_desktop_automation(command).is_some(), "{command}");
        }
        for command in [
            "cargo test",
            "npm run dev",
            "openapi generate",
            "echo osascript",
        ] {
            assert!(direct_desktop_automation(command).is_none(), "{command}");
        }
    }
}

#[cfg(test)]
mod picture_guard_tests {
    use super::direct_desktop_automation;

    #[test]
    fn opening_a_picture_points_to_files_read() {
        for command in [
            "open a.png",
            "open -a Preview a.png",
            "/usr/bin/open 'out/My Shot.JPG'",
        ] {
            let why = direct_desktop_automation(command);
            assert!(why.is_some_and(|w| w.contains("files.read")), "{command}");
        }
        for command in [
            "open https://x",
            "open https://x/a.png",
            "open .",
            "open -R a.png",
            "open a.png && npm test",
            "npm run open",
        ] {
            assert_eq!(direct_desktop_automation(command), None, "{command}");
        }
    }
}

#[cfg(test)]
mod distill_tests {
    use super::*;
    use serde_json::json;

    fn distilled(action: &str, out: Json) -> String {
        distill()(action, &out).unwrap().0
    }

    #[test]
    fn the_agent_reads_each_state_in_words() {
        let p = |state: &str| json!({"id": "p1", "command": "npm run dev", "folder": "web", "state": state, "url": "http://localhost:3000/", "code": 2});
        assert_eq!(
            distilled(LIST, p("ready")),
            "p1 npm run dev (in web): ready at http://localhost:3000/"
        );
        assert_eq!(
            distilled(LIST, p("exited")),
            "p1 npm run dev (in web): ended, exit 2"
        );
        assert_eq!(
            distilled(LIST, p("stopped")),
            "p1 npm run dev (in web): stopped"
        );
        assert_eq!(
            distilled(LIST, p("running")),
            "p1 npm run dev (in web): running, address http://localhost:3000/"
        );
    }

    #[test]
    fn a_start_still_running_says_no_address_answers() {
        let out = json!({"id": "p1", "command": "npm run dev", "folder": "", "state": "running"});
        assert_eq!(
            distilled(START, out),
            "p1 npm run dev: running; no address answers yet (process.list with its id shows its output later; add `wait` to answer when it ends)"
        );
    }
}
