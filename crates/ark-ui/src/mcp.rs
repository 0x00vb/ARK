//! ARK as an MCP server over stdio (ADR 0163), for a program the person connected. Its tools
//! become `team` calls on the runtime's operator socket. It holds no runtime of its own: it
//! reaches the one serving the store, opening the app when none does.
//!
//! [`connect`] makes the program's token and [`disconnect`] ends it. The token stays in a
//! file of the store, so it is in no program's configuration or command line.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::access::Tokens;
use crate::remote::{Client, Failure};
use crate::serve::operator::folder;

/// Protocol revisions this server answers, newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// How long the app is given to start.
const OPENING: Duration = Duration::from_secs(30);

/// Starts ARK when nothing serves the store.
pub type Open = Arc<dyn Fn() -> anyhow::Result<()> + Send + Sync>;

/// A program's name: lower case letters, digits and `-`.
fn check_name(program: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !program.is_empty()
            && program.len() <= 40
            && program
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "a program's name is lower case letters, digits and -"
    );
    Ok(())
}

fn token_file(store: &Path, program: &str) -> PathBuf {
    folder(store).join(format!("{program}.token"))
}

/// Connect `program` to the runtime of `store`: a token of its own, replacing its last.
pub fn connect(store: &Path, program: &str) -> anyhow::Result<()> {
    check_name(program)?;
    ark_os::fs::private_dir(&folder(store))?;
    let token = Tokens::in_store(store).create_operator(program)?;
    let path = token_file(store, program);
    ark_os::fs::write_atomic(&path, token.as_bytes())?;
    ark_os::fs::owner_only(&path)?;
    Ok(())
}

/// End `program`'s access. Whether it had any.
pub fn disconnect(store: &Path, program: &str) -> anyhow::Result<bool> {
    check_name(program)?;
    let had = connected(store)?.iter().any(|name| name == program);
    if had {
        Tokens::in_store(store).revoke(program)?;
    }
    match std::fs::remove_file(token_file(store, program)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(had),
    }
}

/// The programs connected to the runtime of `store`.
pub fn connected(store: &Path) -> anyhow::Result<Vec<String>> {
    Ok(Tokens::in_store(store)
        .list()?
        .into_iter()
        .filter(|t| t.scope == crate::access::CredentialScope::Operator)
        .map(|t| t.name)
        .collect())
}

/// Refuse to serve a program ARK itself started, such as an agent running on Claude Code or
/// Codex: it would drive ARK from inside ARK. `marker` is [`ark_os::process::CHILD_MARKER`]'s
/// value and `runtime` the serving process.
fn refuse_child(marker: Option<std::ffi::OsString>, runtime: Option<u32>) -> anyhow::Result<()> {
    // Some programs give their MCP servers a clean environment, so the process tree counts too.
    let child = marker.is_some() || runtime.is_some_and(|pid| ancestors().contains(&pid));
    anyhow::ensure!(
        !child,
        "ARK started this program, so it cannot drive ARK. Connect a program that runs outside ARK."
    );
    Ok(())
}

fn ancestors() -> Vec<u32> {
    ancestors_of(std::process::id())
}

/// The processes above `pid`.
#[cfg(unix)]
pub(crate) fn ancestors_of(mut pid: u32) -> Vec<u32> {
    let mut found = Vec::new();
    while found.len() < 32 {
        let Ok(out) = std::process::Command::new("ps")
            .args(["-o", "ppid=", "-p", &pid.to_string()])
            .output()
        else {
            break;
        };
        match String::from_utf8_lossy(&out.stdout).trim().parse::<u32>() {
            Ok(parent) if parent > 1 => {
                found.push(parent);
                pid = parent;
            }
            _ => break,
        }
    }
    found
}

/// Where there is no `ps`, only the marker tells.
#[cfg(not(unix))]
pub(crate) fn ancestors_of(_pid: u32) -> Vec<u32> {
    Vec::new()
}

struct Server {
    store: PathBuf,
    program: String,
    open: Open,
}

fn endpoint(store: &Path) -> Option<(String, u32)> {
    let bytes = std::fs::read(folder(store).join("endpoint.json")).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    Some((v["addr"].as_str()?.to_string(), v["pid"].as_u64()? as u32))
}

impl Server {
    /// A client of the running runtime, opening ARK first when none answers.
    async fn client(&self) -> anyhow::Result<Client> {
        let token = std::fs::read_to_string(token_file(&self.store, &self.program)).map_err(|_| {
            anyhow::anyhow!(
                "{} is not connected to ARK. The person connects it with `ark-desktop mcp install {}`.",
                self.program,
                self.program
            )
        })?;
        let token = token.trim();
        let mut opened = false;
        let until = tokio::time::Instant::now() + OPENING;
        loop {
            if let Some((addr, pid)) = endpoint(&self.store) {
                let client = Client::new(&addr, token);
                match client.call("projects", json!({})).await {
                    Ok(_) => {
                        refuse_child(None, Some(pid))?;
                        return Ok(client);
                    }
                    Err(e) => match e.downcast_ref::<Failure>() {
                        Some(Failure::FromInside(_)) => return Err(e),
                        Some(Failure::TokenRefused { .. }) => anyhow::bail!(
                            "ARK no longer accepts this program. The person connects it again in ARK."
                        ),
                        _ => {}
                    },
                }
            }
            if !opened {
                (self.open)()?;
                opened = true;
            }
            anyhow::ensure!(
                tokio::time::Instant::now() < until,
                "ARK did not answer. Open ARK and try again."
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn call(&self, tool: &str, mut args: Value) -> anyhow::Result<Value> {
        let op = match tool {
            "team_setup" => "set",
            "team_status" => "status",
            "send_task" => "send",
            "plan_work" => "plan",
            "get_result" => "result",
            "schedule_task" => "schedule",
            other => anyhow::bail!("there is no tool `{other}`"),
        };
        if !args.is_object() {
            args = json!({});
        }
        let map = args.as_object_mut().expect("an object");
        let project = map.remove("project").unwrap_or_default();
        let mut params = match op {
            "set" => json!({ "input": args }),
            _ => args,
        };
        if op == "result" && params.get("wait_secs").is_none() {
            params["wait_secs"] = json!(45);
        }
        params["op"] = json!(op);
        params["project"] = project;
        self.client().await?.call("team", params).await
    }

    /// The answer to one message; `None` for a notification.
    async fn answer(&self, message: Value) -> Option<Value> {
        let id = message.get("id").cloned()?;
        let method = message["method"].as_str()?;
        let result = match method {
            "initialize" => {
                let asked = message["params"]["protocolVersion"].as_str();
                let version = VERSIONS
                    .into_iter()
                    .find(|v| Some(*v) == asked)
                    .unwrap_or(VERSIONS[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "ark", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "ARK runs teams of agents on the person's computer. Set up a team with team_setup, follow it with team_status and get_result. You cannot approve anything: when an agent waits for the person, tell them to answer in ARK.",
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({ "tools": tools() }),
            "tools/call" => {
                let tool = message["params"]["name"].as_str().unwrap_or("");
                let args = message["params"]["arguments"].clone();
                let (text, failed) = match self.call(tool, args).await {
                    Ok(value) => (value.to_string(), false),
                    Err(error) => (format!("{error:#}"), true),
                };
                json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
            }
            _ => {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("no method `{method}`") },
                }))
            }
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }
}

/// Serve MCP on standard input and output until input ends, for `program` and the runtime of
/// `store`.
pub async fn serve(store: &Path, program: &str, open: Open) -> anyhow::Result<()> {
    check_name(program)?;
    refuse_child(
        std::env::var_os(ark_os::process::CHILD_MARKER),
        endpoint(store).map(|(_, pid)| pid),
    )?;
    let server = Server {
        store: store.to_path_buf(),
        program: program.to_string(),
        open,
    };
    run(
        Arc::new(server),
        tokio::io::BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
    )
    .await
}

/// Requests are answered as they finish, so a waiting `get_result` holds up nothing.
async fn run<R, W>(server: Arc<Server>, input: R, output: W) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let output = Arc::new(tokio::sync::Mutex::new(output));
    let mut lines = input.lines();
    let mut running = tokio::task::JoinSet::new();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let (server, output) = (server.clone(), output.clone());
        running.spawn(async move {
            let answer = match serde_json::from_str::<Value>(&line) {
                Ok(message) => server.answer(message).await,
                Err(_) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": "not JSON" },
                })),
            };
            if let Some(answer) = answer {
                let mut out = output.lock().await;
                let _ = out.write_all(format!("{answer}\n").as_bytes()).await;
                let _ = out.flush().await;
            }
        });
        while running.try_join_next().is_some() {}
    }
    while running.join_next().await.is_some() {}
    Ok(())
}

fn tools() -> Value {
    let text = |d: &str| json!({ "type": "string", "description": d });
    let project = text("Project name or id. Omit for the one open in ARK.");
    let names = json!({ "type": "array", "items": { "type": "string" } });
    let task = json!({
        "type": "object",
        "properties": {
            "title": text("What to do, in one line."),
            "agent": text("Agent name, or \"you\" for the person."),
            "details": text("More about it."),
            "due": text("A day (2026-12-28) or a time (2026-12-28T15:00:00+01:00[Europe/Madrid]). A time starts it then."),
            "after": { "type": "array", "items": { "type": "string" }, "description": "Titles of tasks that must finish first." },
        },
        "required": ["title"],
    });
    let when = json!({
        "type": "object",
        "description": "One of: every_minutes (15 or more); at \"HH:MM\" every day or on days [\"mon\",...]; date \"YYYY-MM-DD\" with at, once.",
        "properties": {
            "every_minutes": { "type": "integer" },
            "at": text("HH:MM"),
            "days": names,
            "date": text("YYYY-MM-DD"),
            "tz": text("IANA time zone. Omit for the computer's."),
        },
    });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
        })
    };
    json!([
        tool(
            "team_setup",
            "Make or update a team of agents in ARK and give it its first work. Only `goal` is needed: ARK then makes one lead agent that forms the team. Or name the agents and their roles. Calling again with the same names changes the team and never duplicates it. Returns what was made, changed and left alone, and the ids of the tasks it started. All input is checked before anything changes.",
            json!({
                "project": text("Project name. It is created when new. Omit for the one open in ARK."),
                "goal": text("What the team is for."),
                "team": text("The team's name. Omit for the project's."),
                "agents": { "type": "array", "maxItems": 8, "items": {
                    "type": "object",
                    "properties": {
                        "name": text("Letters, digits, - _ . only."),
                        "role": text("One line on what it does."),
                        "goal": text("What it should reach."),
                        "instructions": text("How it should work."),
                        "model": text("An ARK model id. Omit to use the person's."),
                        "folder": text("Full path of an existing folder it works in."),
                        "works_with": { "description": "\"everyone\" (default), \"nobody\", or a list of agent names." },
                    },
                    "required": ["name"],
                }},
                "rules": { "type": "array", "items": { "type": "string" }, "description": "Rules every agent follows." },
                "tasks": { "type": "array", "items": task },
                "schedules": { "type": "array", "items": {
                    "type": "object",
                    "properties": { "agent": text("Agent name."), "task": text("What to do each time."), "when": when },
                    "required": ["agent", "task", "when"],
                }},
            }),
            &[],
        ),
        tool(
            "team_status",
            "How a project's team stands: agents, which of them wait for the person in ARK, the board, your schedules, and your unfinished and last 10 finished tasks (get_result reads any older one by its id).",
            json!({ "project": project }),
            &[],
        ),
        tool(
            "send_task",
            "Give one agent a task now. Returns a task id for get_result.",
            json!({
                "project": project,
                "agent": text("Agent name."),
                "task": text("What to do."),
                "title": text("A short name for its ticket."),
                "after": { "type": "array", "items": { "type": "string" }, "description": "Task ids that must finish first." },
            }),
            &["agent", "task"],
        ),
        tool(
            "plan_work",
            "Add tasks to the project's board, with owners, due times and what blocks them. Tasks of an agent start when they can.",
            json!({ "project": project, "tasks": { "type": "array", "items": task } }),
            &["tasks"],
        ),
        tool(
            "get_result",
            "The result of a task, waiting up to wait_secs (at most 50). state is done, failed, cancelled, or working when it is not finished: call again. not_finished means it stopped before the work was done: read the result and send the rest again. waiting_for_person means the person must answer in ARK.",
            json!({
                "task": text("Task id."),
                "project": project,
                "wait_secs": { "type": "integer", "maximum": 50 },
            }),
            &["task"],
        ),
        tool(
            "schedule_task",
            "Have an agent do a task at set times (give agent, task and when), or pause a schedule you made (give schedule and action).",
            json!({
                "project": project,
                "agent": text("Agent name."),
                "task": text("What to do each time."),
                "when": when,
                "schedule": text("Schedule id, to pause it."),
                "action": { "type": "string", "enum": ["pause"] },
            }),
            &[],
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_ark_started_is_refused() {
        assert!(refuse_child(Some("1".into()), None).is_err());
        assert!(refuse_child(None, None).is_ok());
        // The test runner is an ancestor of this process, as ARK is of its own children.
        #[cfg(unix)]
        assert!(refuse_child(None, Some(ancestors()[0])).is_err());
        assert!(refuse_child(None, Some(std::process::id())).is_ok());
    }
}
