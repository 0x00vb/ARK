//! `app job start|get|cancel`: work that outlives this terminal (ADR 0159).
//!
//! A job is a task on a served runtime (`--connect`): `start` makes it and returns its id at
//! once, `get` reads it, `cancel` stops it. Nothing runs in this process, so a dropped SSH
//! session does not end the work. They call the runtime's `submit_task`, `task` and
//! `cancel_task`.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use ark_interact::remote::Client;
use serde_json::{json, Value};

/// What a job is asked to do and how it is read back.
#[derive(clap::Subcommand, Clone, Debug)]
pub enum JobCommand {
    /// Start a job on the runtime and print its task id
    Start {
        /// The agent that does the work
        agent: String,
        /// What it is to achieve
        objective: String,
        /// A file the job must leave in the project folder (a path, or a glob with `*`, `?`,
        /// `**`); repeat for more. The job fails if one is missing when it ends
        #[arg(long = "expect", value_name = "PATH")]
        expect: Vec<String>,
        /// Stop the job once it does nothing for this many minutes (at most what an unattended run
        /// may have)
        #[arg(long, value_name = "N")]
        minutes: Option<u64>,
        /// Stop the job after this many tokens (at most what an unattended run may have)
        #[arg(long, value_name = "N")]
        tokens: Option<u64>,
    },
    /// Print a job's task and why it ended (`end`); with --wait, wait for it to end
    Get {
        /// The task id `start` printed
        task: String,
        /// Wait until it ends. Exit 0 completed, 2 incomplete, ran_out or looped, 1 failed or
        /// budget, 130 cancelled, 3 waiting for the person (the task is printed with
        /// `waiting`), 124 at --timeout
        #[arg(long)]
        wait: bool,
        /// With --wait, stop waiting after this many seconds and exit 124. The job keeps
        /// running
        #[arg(long, value_name = "SECS", requires = "wait")]
        timeout: Option<u64>,
    },
    /// Stop a job
    Cancel {
        /// The task id `start` printed
        task: String,
    },
}

/// The verbs an app adds next to its flags: `Verb::augment_subcommands`, then
/// `Verb::from_arg_matches`. An app with its own parser takes [`JobCommand`] itself and calls
/// [`run_job`].
#[derive(clap::Subcommand, Clone, Debug)]
pub enum Verb {
    /// Work that outlives this terminal, on a runtime served with --connect
    Job {
        #[command(subcommand)]
        command: JobCommand,
    },
}

/// The first wait between reads of a job that has not ended, doubled up to [`POLL_MAX`].
const POLL_FIRST: Duration = Duration::from_millis(250);
const POLL_MAX: Duration = Duration::from_secs(2);

/// Run `command` on the runtime at `connect` with `token` (or `ARK_TOKEN`).
pub async fn run_job(command: &JobCommand, connect: Option<&str>, token: Option<&str>) -> ExitCode {
    match job(command, connect, token).await {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn job(
    command: &JobCommand,
    connect: Option<&str>,
    token: Option<&str>,
) -> anyhow::Result<u8> {
    let url = connect.ok_or_else(|| {
        anyhow::anyhow!("a job runs on a served runtime: add --connect (https://… or unix:/path)")
    })?;
    crate::remote::check_address(url)?;
    let token = token
        .map(str::to_string)
        .or_else(|| std::env::var("ARK_TOKEN").ok())
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("--connect needs an access token: --token or ARK_TOKEN"))?;
    let runtime = Runtime::open(url, &token).await?;
    match command {
        JobCommand::Start {
            agent,
            objective,
            expect,
            minutes,
            tokens,
        } => {
            let id = runtime
                .start(agent, objective, expect, *minutes, *tokens)
                .await?;
            println!("{}", json!({ "task": id }));
            Ok(0)
        }
        JobCommand::Get {
            task,
            wait,
            timeout,
        } => {
            let limit = timeout.map(Duration::from_secs);
            let (read, state) = runtime.get(task, *wait, limit).await?;
            println!("{read}");
            Ok(match (wait, state) {
                (true, Read::Ended(end)) => exit_code(&end),
                (true, Read::Waiting(_)) => EXIT_WAITING,
                (true, Read::TimedOut) => EXIT_TIMEOUT,
                _ => 0,
            })
        }
        JobCommand::Cancel { task } => {
            println!("{}", runtime.cancel(task).await?);
            Ok(0)
        }
    }
}

/// A runtime's project, reached through the calls a window makes.
struct Runtime {
    client: Client,
    location: Value,
}

impl Runtime {
    async fn open(url: &str, token: &str) -> anyhow::Result<Runtime> {
        let client = Client::new(url, token);
        let location = client.call("summary", json!({})).await?["location"].clone();
        Ok(Runtime { client, location })
    }

    async fn op(&self, kind: &str, input: Value) -> anyhow::Result<Value> {
        self.client
            .call(
                "resource",
                json!({
                    "ref": { "location": self.location, "kind": "project", "id": "" },
                    "operation": { "kind": kind, "input": input },
                }),
            )
            .await
    }

    /// `submit_task`: the job's task id.
    async fn start(
        &self,
        agent: &str,
        objective: &str,
        expect: &[String],
        minutes: Option<u64>,
        tokens: Option<u64>,
    ) -> anyhow::Result<Value> {
        let mut task = json!({ "objective": objective });
        if !expect.is_empty() {
            task["expect"] = json!(expect);
        }
        let mut budget = serde_json::Map::new();
        if let Some(m) = minutes {
            budget.insert("timeout_secs".into(), json!(m.saturating_mul(60)));
        }
        if let Some(t) = tokens {
            budget.insert("max_tokens".into(), json!(t));
        }
        if !budget.is_empty() {
            task["budget"] = Value::Object(budget);
        }
        let made = self
            .op("submit_task", json!({ "agent": agent, "task": task }))
            .await?;
        Ok(made["task"].clone())
    }

    /// `task`: the id, `end`, `state`, `waiting`, `usage`, `used_model`, `written`, `missing`,
    /// `error` and `run_ms` (no timeline or feed). With `wait`, read again until it ends, waits for the
    /// person, or `limit` passes.
    async fn get(
        &self,
        task: &str,
        wait: bool,
        limit: Option<Duration>,
    ) -> anyhow::Result<(Value, Read)> {
        let started = Instant::now();
        let mut pause = POLL_FIRST;
        loop {
            let read = self.op("task", json!({ "task": task })).await?;
            let end = read["end"].as_str().map(str::to_string);
            let waiting = if end.is_none() {
                waiting_for(&read["task"])
            } else {
                None
            };
            let t = &read["task"];
            let shown = json!({
                "task": t["id"], "end": read["end"], "state": t["state"], "waiting": waiting,
                "usage": t["usage"], "used_model": t["used_model"], "written": t["written"],
                "missing": t["missing"], "error": t["error"], "run_ms": t["run_ms"],
            });
            if let Some(end) = end {
                return Ok((shown, Read::Ended(end)));
            }
            if !wait {
                return Ok((shown, Read::Running));
            }
            if let Some(waiting) = waiting {
                return Ok((shown, Read::Waiting(waiting)));
            }
            if limit.is_some_and(|l| started.elapsed() >= l) {
                return Ok((shown, Read::TimedOut));
            }
            let nap = limit.map_or(pause, |l| pause.min(l.saturating_sub(started.elapsed())));
            tokio::time::sleep(nap).await;
            pause = (pause * 2).min(POLL_MAX);
        }
    }

    /// `cancel_task`.
    async fn cancel(&self, task: &str) -> anyhow::Result<Value> {
        self.op("cancel_task", json!({ "task": task })).await
    }
}

/// Where a job stood when `get` returned.
#[derive(Debug, PartialEq, Eq)]
enum Read {
    Running,
    Ended(String),
    /// Waiting for the person: `approval` or `question`.
    Waiting(&'static str),
    TimedOut,
}

/// What a task that has not ended waits for the person to do. Only the person can end the
/// wait, so a client that polls would poll forever.
fn waiting_for(task: &Value) -> Option<&'static str> {
    let open = task["question"].is_object() && task["question"]["answer"].is_null();
    if open {
        Some("approval")
    } else if task["waiting_on"].as_str() == Some(ark_interact::ark_orchestrate::WAITING_PERSON) {
        Some("question")
    } else {
        None
    }
}

/// `get --wait` found the job waiting for the person.
const EXIT_WAITING: u8 = 3;
/// `get --wait` stopped at `--timeout`; the job goes on.
const EXIT_TIMEOUT: u8 = 124;

/// How `get --wait` exits for the way a job ended.
fn exit_code(end: &str) -> u8 {
    match end {
        "completed" => 0,
        "incomplete" | "ran_out" | "looped" => 2,
        "cancelled" => 130,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::App;
    use ark_sdk::prelude::ark_model::{Completion, MockProvider, ToolCall, Usage};
    use ark_sdk::prelude::*;
    use ark_ui::access::Tokens;
    use ark_ui::{Access, ArkUi};
    use std::sync::Arc;

    /// Writes `out.md` in the project folder, slowly, as the file tools do. With a signal, it
    /// writes only once the test gives it.
    struct Put(Option<Arc<tokio::sync::Notify>>);

    #[async_trait::async_trait]
    impl Adapter for Put {
        fn name(&self) -> &str {
            "files"
        }
        fn actions(&self) -> Vec<ActionDescriptor> {
            vec![
                ActionDescriptor::new("files.put", "put the report in the folder", RiskTier::Read),
                ActionDescriptor::new("files.change", "change a file", RiskTier::Mutate),
            ]
        }
        async fn run(
            &self,
            action: &str,
            _i: Value,
            ctx: &RunCtx<'_>,
        ) -> ark_tools::Result<ActionOutput> {
            if action == "files.change" {
                return Ok(ActionOutput::json(json!({ "changed": true })));
            }
            match &self.0 {
                Some(go) => go.notified().await,
                None => tokio::time::sleep(Duration::from_millis(600)).await,
            }
            let root = ctx.workspace.clone().expect("a folder");
            std::fs::write(root.join("out.md"), "the report").unwrap();
            let mut out = ActionOutput::json(json!({ "wrote": "out.md" }));
            out.produced
                .push(ark_tools::ProducedArtifact::text("out.md", "the report").at("out.md"));
            Ok(out)
        }
    }

    /// A runtime whose agent writes `out.md` when the objective says "make the report", else
    /// only answers.
    async fn serve(dir: &std::path::Path) -> (String, String) {
        serve_on(dir, "127.0.0.1:0", None).await
    }

    async fn serve_on(
        dir: &std::path::Path,
        addr: &str,
        held: Option<Arc<tokio::sync::Notify>>,
    ) -> (String, String) {
        let model = MockProvider::new("m", vec![]).with_fallback(|req| {
            let asks = req.messages.iter().any(|m| m.content.contains("change it"));
            if asks && !req.messages.iter().any(|m| m.tool_call_id.is_some()) {
                return Completion {
                    content: String::new(),
                    tool_calls: vec![ToolCall {
                        id: "c".into(),
                        name: "files.change".into(),
                        arguments: json!({}),
                    }],
                    usage: Usage::default(),
                };
            }
            let wants = req
                .messages
                .iter()
                .any(|m| m.content.contains("make the report"));
            let wrote = req.messages.iter().any(|m| m.tool_call_id.is_some());
            Completion {
                content: if wants && !wrote {
                    String::new()
                } else {
                    "Done.".into()
                },
                tool_calls: (wants && !wrote)
                    .then(|| ToolCall {
                        id: "c".into(),
                        name: "files.put".into(),
                        arguments: json!({}),
                    })
                    .into_iter()
                    .collect(),
                usage: Usage::default(),
            }
        });
        let provider: Arc<dyn ark_model::Provider> = Arc::new(model);
        let ark = Ark::builder()
            .store_root(dir)
            .tool(Arc::new(Put(held)))
            .profile(
                AgentProfile::builder()
                    .core_actions(["files.put", "files.change"])
                    .build(),
            )
            .provider(provider)
            .planner(false)
            .critic(false)
            .build()
            .unwrap();
        let tokens = Tokens::in_store(dir);
        let token = tokens.create("job").unwrap();
        let app = App::new("Test").ark(ark).orchestrate(|ark, project, gate| {
            Ok(
                ark_interact::ark_orchestrate::Orchestrator::builder(ark, project)
                    .approvals(gate)
                    .build()?,
            )
        });
        let (host, served) = ArkUi::new(app)
            .access(Access::Tokens(tokens))
            .serve_background(addr)
            .await
            .unwrap();
        let url = match served.port {
            0 => served.url.clone(),
            port => format!("http://127.0.0.1:{port}"),
        };
        let agent = Runtime::open(&url, &token).await.unwrap();
        agent
            .op(
                "spawn_agent",
                json!({ "spec": { "name": "scribe", "tools": ["files.*"] } }),
            )
            .await
            .unwrap();
        drop(host);
        (url, token)
    }

    #[tokio::test]
    async fn a_job_goes_on_after_the_client_that_started_it_leaves_and_ends_completed() {
        let dir = tempfile::tempdir().unwrap();
        let (url, token) = serve(dir.path()).await;
        let id = {
            let launcher = Runtime::open(&url, &token).await.unwrap();
            let id = launcher
                .start("scribe", "make the report", &["out.md".into()], None, None)
                .await
                .unwrap();
            let (running, state) = launcher
                .get(id.as_str().unwrap(), false, None)
                .await
                .unwrap();
            assert_eq!(state, Read::Running, "{running}");
            id
        };
        // The launcher is gone: another client finds the job and waits for it.
        let reader = Runtime::open(&url, &token).await.unwrap();
        let (read, state) = reader.get(id.as_str().unwrap(), true, None).await.unwrap();
        assert_eq!(state, Read::Ended("completed".into()), "{read}");
        assert_eq!(read["written"], json!(["out.md"]));
        assert_eq!(exit_code("completed"), 0);
    }

    #[tokio::test]
    async fn a_job_without_its_file_ends_incomplete_and_waiting_for_it_exits_2() {
        let dir = tempfile::tempdir().unwrap();
        let (url, token) = serve(dir.path()).await;
        let runtime = Runtime::open(&url, &token).await.unwrap();
        let id = runtime
            .start("scribe", "say hi", &["out.md".into()], Some(5), None)
            .await
            .unwrap();
        let id = id.as_str().unwrap().to_string();
        let (read, state) = runtime.get(&id, true, None).await.unwrap();
        assert_eq!(state, Read::Ended("incomplete".into()), "{read}");
        assert_eq!(read["missing"], json!(["out.md"]));
        let code = job(
            &JobCommand::Get {
                task: id.clone(),
                wait: true,
                timeout: None,
            },
            Some(&url),
            Some(&token),
        )
        .await
        .unwrap();
        assert_eq!(code, 2);
        let refused = runtime
            .start("scribe", "x", &["../x".into()], None, None)
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("expected output refused"),
            "{refused}"
        );
    }

    #[tokio::test]
    async fn waiting_for_a_job_that_waits_for_the_person_returns_at_once_with_exit_3() {
        let dir = tempfile::tempdir().unwrap();
        let (url, token) = serve(dir.path()).await;
        let runtime = Runtime::open(&url, &token).await.unwrap();
        let started = runtime
            .op("agent_conversation_start", json!({ "agent": "scribe" }))
            .await
            .unwrap();
        let chat = started["conversation"].as_str().unwrap().to_string();
        runtime
            .client
            .call(
                "chat_execution_mode",
                json!({ "session": chat, "mode": "manual", "revision": 0 }),
            )
            .await
            .unwrap();
        let made = runtime
            .op(
                "submit_task",
                json!({ "agent": "scribe", "task": { "objective": "change it", "thread": chat } }),
            )
            .await
            .unwrap();
        let id = made["task"].as_str().unwrap().to_string();
        let (read, state) = tokio::time::timeout(
            Duration::from_secs(20),
            runtime.get(&id, true, Some(Duration::from_secs(15))),
        )
        .await
        .expect("it does not wait for ever")
        .unwrap();
        assert_eq!(state, Read::Waiting("approval"), "{read}");
        assert_eq!(read["waiting"], "approval");
        assert!(read["end"].is_null());
        let code = job(
            &JobCommand::Get {
                task: id.clone(),
                wait: true,
                timeout: Some(15),
            },
            Some(&url),
            Some(&token),
        )
        .await
        .unwrap();
        assert_eq!(code, 3);
        runtime.cancel(&id).await.unwrap();
    }

    #[tokio::test]
    async fn waiting_past_the_timeout_exits_124_and_the_job_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let go = Arc::new(tokio::sync::Notify::new());
        let (url, token) = serve_on(dir.path(), "127.0.0.1:0", Some(go.clone())).await;
        let runtime = Runtime::open(&url, &token).await.unwrap();
        let id = runtime
            .start("scribe", "make the report", &["out.md".into()], None, None)
            .await
            .unwrap();
        let id = id.as_str().unwrap().to_string();
        let code = job(
            &JobCommand::Get {
                task: id.clone(),
                wait: true,
                timeout: Some(0),
            },
            Some(&url),
            Some(&token),
        )
        .await
        .unwrap();
        assert_eq!(code, 124);
        go.notify_one();
        let (read, state) = runtime.get(&id, true, None).await.unwrap();
        assert_eq!(state, Read::Ended("completed".into()), "{read}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_job_is_reached_over_a_unix_socket() {
        let dir = tempfile::tempdir().unwrap();
        let socket = tempfile::tempdir().unwrap().keep().join("ark.sock");
        let (url, token) = serve_on(dir.path(), &format!("unix:{}", socket.display()), None).await;
        assert!(url.starts_with("unix:"), "{url}");
        let code = job(
            &JobCommand::Start {
                agent: "scribe".into(),
                objective: "say hi".into(),
                expect: vec![],
                minutes: None,
                tokens: None,
            },
            Some(&url),
            Some(&token),
        )
        .await
        .unwrap();
        assert_eq!(code, 0);
        let _ = std::fs::remove_dir_all(socket.parent().unwrap());
    }

    #[test]
    fn the_verb_reads_next_to_the_flags_and_leaves_a_plain_run_alone() {
        use clap::{Args, FromArgMatches, Subcommand};
        let cmd =
            || Verb::augment_subcommands(crate::ArkArgs::augment_args(clap::Command::new("ark")));
        let m = cmd()
            .try_get_matches_from([
                "ark",
                "--connect",
                "unix:/x.sock",
                "job",
                "start",
                "scribe",
                "write it",
                "--expect",
                "a.md",
                "--expect",
                "b/*.md",
                "--minutes",
                "30",
            ])
            .unwrap();
        let args = crate::ArkArgs::from_arg_matches(&m).unwrap();
        assert_eq!(args.connect.as_deref(), Some("unix:/x.sock"));
        let Ok(Verb::Job {
            command: JobCommand::Start {
                expect, minutes, ..
            },
        }) = Verb::from_arg_matches(&m)
        else {
            panic!("not a job start");
        };
        assert_eq!(
            (expect, minutes),
            (vec!["a.md".to_string(), "b/*.md".into()], Some(30))
        );
        let plain = cmd().try_get_matches_from(["ark", "-p", "hi"]).unwrap();
        assert!(plain.subcommand_name().is_none());
    }

    #[tokio::test]
    async fn a_job_needs_a_served_runtime_and_a_socket_address_is_one() {
        let e = job(&JobCommand::Cancel { task: "t".into() }, None, Some("x"))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("--connect"), "{e}");
        let e = job(
            &JobCommand::Cancel { task: "t".into() },
            Some("ftp://x"),
            Some("x"),
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("unix:/path"), "{e}");
        assert!(crate::remote::check_address("unix:/tmp/ark.sock").is_ok());
        assert!(crate::remote::check_address("unix:").is_err());
    }

    #[test]
    fn each_way_a_job_ends_has_its_exit_code() {
        for (end, code) in [
            ("completed", 0),
            ("incomplete", 2),
            ("ran_out", 2),
            ("looped", 2),
            ("failed", 1),
            ("budget", 1),
            ("cancelled", 130),
        ] {
            assert_eq!(exit_code(end), code, "{end}");
        }
    }
}
