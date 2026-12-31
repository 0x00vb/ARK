//! A usage limit in the middle of a CLI model's run that already used tools: the next model of
//! the chain is told what was done, so nothing is done twice.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ark_core::{ActionDescriptor, RiskTier};
use ark_model::{Cli, CliModel, Fallback, Provider};
use ark_runtime::{AgentProfile, Engine, Harness, HarnessEvent, ModelRouter};
use ark_tools::{ActionOutput, Adapter, Registry, RunCtx};
use serde_json::{json, Value};

/// Each call appends its line to one file.
struct Lines(PathBuf);

#[async_trait::async_trait]
impl Adapter for Lines {
    fn name(&self) -> &str {
        "lines"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        let schema =
            json!({"type":"object","properties":{"line":{"type":"string"}},"required":["line"]});
        vec![
            ActionDescriptor::new("lines.add", "add a line", RiskTier::Mutate)
                .with_input_schema(schema),
        ]
    }
    async fn run(
        &self,
        _action: &str,
        input: Value,
        _c: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0)
            .unwrap();
        writeln!(file, "{}", input["line"].as_str().unwrap_or("")).unwrap();
        Ok(ActionOutput::json(json!({ "added": true })))
    }
}

/// What `codex exec --json` prints for one reply.
fn codex_reply(dir: &Path, name: &str, line: Option<&str>) {
    let reply = match line {
        Some(l) => json!({"action":"call_tools","text":"","tool_calls":[
            {"name":"lines.add","arguments": {"line": l}}]}),
        None => json!({"action":"reply","text":"All three lines are added.","tool_calls":[]}),
    };
    let event = json!({"type":"item.completed","item":{"id":"i","type":"agent_message","text":reply.to_string()}});
    std::fs::write(dir.join(name), format!("{event}\n")).unwrap();
}

fn program(dir: &Path, name: &str, script: &str) -> Arc<dyn Provider> {
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!("#!/bin/sh\n[ \"$1\" = app-server ] && exit 1\nd=$(dirname \"$0\")\n{script}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Arc::new(CliModel::new(Cli::Codex, "").with_program(path))
}

#[tokio::test]
async fn a_limit_after_tools_ran_repeats_none_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for line in ["one", "two", "three"] {
        codex_reply(d, line, Some(line));
    }
    codex_reply(d, "done", None);
    // Adds two lines, then is at its limit.
    let first = program(
        d,
        "first",
        r#"cat > /dev/null
n=$(cat "$d/count" 2>/dev/null || echo 0)
echo $((n + 1)) > "$d/count"
case $n in
0) cat "$d/one" ;;
1) cat "$d/two" ;;
*) echo "You've hit your usage limit." >&2; exit 1 ;;
esac"#,
    );
    // Adds the first line its transcript does not show as added: told nothing, it repeats.
    let second = program(
        d,
        "second",
        r#"input=$(cat)
for l in one two three; do
  case "$input" in
  *"{\"line\":\"$l\"}</tool_call>"*) ;;
  *) cat "$d/$l"; exit ;;
  esac
done
cat "$d/done""#,
    );
    let added = d.join("added");
    let store = tempfile::tempdir().unwrap();
    let engine = Engine::open_with(
        store.path(),
        Registry::new().with(Arc::new(Lines(added.clone()))),
    )
    .unwrap();
    let project = engine.create_project("lines", "").unwrap();
    let chain: Arc<dyn Provider> = Arc::new(Fallback::new(vec![first, second]));
    let mut ids = Vec::new();
    let out = Harness::new(ModelRouter::single(chain))
        .planner(false)
        .critic(false)
        .allow_mutate(true)
        .ask(
            &engine,
            &AgentProfile::builder().core_actions(["lines.add"]).build(),
            &project.id,
            "add the lines one, two and three",
            |e| {
                if let HarnessEvent::ToolCall { id, .. } = e {
                    ids.push(id);
                }
            },
        )
        .await
        .unwrap();
    assert_eq!(out.answer, "All three lines are added.");
    assert_eq!(std::fs::read_to_string(added).unwrap(), "one\ntwo\nthree\n");
    let calls = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), calls, "two calls share an id");
}
