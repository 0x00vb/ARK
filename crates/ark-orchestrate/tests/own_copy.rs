//! Two agents at once in one repository each work in a folder and on a branch of their own
//! (ADR 0190). Real repositories in temporary folders, a scripted model.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_model::{Completion, Message, MockProvider, Provider, ToolCall, ToolDef, Usage};
use ark_orchestrate::*;
use ark_runtime::own_copy::Bring;
use ark_sdk::prelude::*;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

/// Runs the script between `[[` and `]]` of its request in its folder, then answers. `write PATH`
/// writes that file with the tool every agent has. A request
/// with "wait" answers once the test lets it.
struct Model {
    go: Semaphore,
    ran: Semaphore,
    briefs: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl Provider for Model {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        _: &[ToolDef],
    ) -> ark_model::Result<Completion> {
        let brief = messages
            .iter()
            .rfind(|m| m.content.contains("[["))
            .map(|m| m.content.clone())
            .unwrap_or_default();
        let script = brief.split("[[").nth(1).and_then(|s| s.split("]]").next());
        let call = |name: &str, arguments: Value| Completion {
            content: String::new(),
            tool_calls: vec![ToolCall {
                id: "c".into(),
                name: name.into(),
                arguments,
            }],
            usage: Usage::measured(10, 5),
        };
        let called = messages.iter().any(|m| m.tool_call_id.is_some());
        if !called {
            self.briefs.lock().unwrap().push(brief.clone());
            if brief.contains("slow") {
                self.ran.add_permits(1);
                self.go.acquire().await.unwrap().forget();
            }
            if brief.contains("hand on") {
                let (to, what) = match brief {
                    _ if brief.contains("hand on twice") => ("tester", "hand on to writer"),
                    _ if brief.contains("to writer") => ("writer", "part"),
                    _ => ("tester", "part"),
                };
                let objective = format!("{what} {{{}}}", script.unwrap_or(""));
                let objective = objective.replace("{", "[[").replace("}", "]]");
                return Ok(call(
                    "agents.delegate",
                    json!({ "to": to, "objective": objective }),
                ));
            }
            if let Some(path) = script.and_then(|script| script.strip_prefix("write ")) {
                let input = json!({ "path": path, "text": "by the agent\n" });
                return Ok(call("files.write", input));
            }
            return Ok(call(
                "repo.sh",
                json!({ "script": script.unwrap_or("true") }),
            ));
        }
        if brief.contains("wait") {
            self.ran.add_permits(1);
            self.go.acquire().await.unwrap().forget();
        }
        Ok(Completion {
            content: "Done.".into(),
            tool_calls: vec![],
            usage: Usage::measured(10, 5),
        })
    }

    fn describe(&self) -> String {
        "m".into()
    }
}

/// Its world's list of the scripts that failed: one for all tests would hand a test the failures of
/// another, such as the scripts a restart runs a second time.
struct Repo(Arc<Mutex<Vec<String>>>);

#[async_trait::async_trait]
impl Adapter for Repo {
    fn name(&self) -> &str {
        "repo"
    }
    fn actions(&self) -> Vec<ActionDescriptor> {
        vec![ActionDescriptor::new(
            "repo.sh",
            "run a script in the working folder",
            RiskTier::Read,
        )]
    }
    async fn run(
        &self,
        _: &str,
        input: Value,
        ctx: &RunCtx<'_>,
    ) -> ark_tools::Result<ActionOutput> {
        let out = Command::new("sh")
            .arg("-ec")
            .arg(input["script"].as_str().unwrap())
            .current_dir(ctx.workspace.as_ref().expect("a working folder"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
        if !out.status.success() {
            self.0
                .lock()
                .unwrap()
                .push(format!("{} :: {said}", input["script"]));
        }
        Ok(ActionOutput::json(json!({ "said": said })))
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository with one commit on `main` and a change the person has not committed.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path();
    git(at, &["init", "-q", "-b", "main"]);
    git(at, &["config", "user.name", "Ana"]);
    git(at, &["config", "user.email", "ana@example.com"]);
    std::fs::write(at.join("cart.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(at.join("notes.txt"), "saved\n").unwrap();
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "start"]);
    std::fs::write(at.join("notes.txt"), "the person is writing this\n").unwrap();
    dir
}

struct World {
    o: Orchestrator,
    m: Arc<Model>,
    failed: Arc<Mutex<Vec<String>>>,
}

async fn world(store: &Path, folder: &Path) -> World {
    let m = Arc::new(Model {
        go: Semaphore::new(0),
        ran: Semaphore::new(0),
        briefs: Mutex::default(),
    });
    let failed = Arc::<Mutex<Vec<String>>>::default();
    let ark = Ark::builder()
        .store_root(store)
        .tool(Arc::new(Repo(failed.clone())))
        .files(true)
        .provider(Arc::new(MockProvider::new("unused", vec![])))
        .planner(false)
        .critic(false)
        .build()
        .unwrap();
    let known = ark.engine().store.list_projects().unwrap();
    let project = match known.into_iter().find(|p| p.name == "shop") {
        Some(project) => project,
        None => {
            let made = ark.create_project("shop", "").unwrap();
            ark.engine().set_workspace(&made.id, folder).unwrap()
        }
    };
    let mm = m.clone();
    let o = Orchestrator::builder(&ark, &project)
        .configure_models(move |b| b.provider("m", mm as Arc<dyn Provider>))
        .build()
        .unwrap();
    for agent in ["coder", "tester", "writer"] {
        if o.agent(agent).is_none() {
            let spec = AgentSpec::new(agent)
                .model("m")
                .tools(["repo.*", "files.*"]);
            let spec = spec.allow_mutate(true);
            let spec = match agent {
                "coder" => spec.delegates_to(["tester"]),
                "tester" => spec.delegates_to(["writer"]),
                _ => spec,
            };
            o.spawn(spec).await.unwrap();
        }
    }
    World { o, m, failed }
}

impl World {
    fn folder(&self, agent: &str) -> PathBuf {
        self.o.chat_folder(agent, None).unwrap()
    }

    fn chat_folder(&self, agent: &str, chat: &str) -> PathBuf {
        self.o.chat_folder(agent, Some(chat)).unwrap()
    }

    /// `coder` starts on `script` in the person's folder and stays at work.
    async fn coder_at_work(&self, script: &str) -> String {
        let task = self
            .o
            .submit("coder", said(&format!("wait [[{script}]]")))
            .unwrap();
        self.m.ran.acquire().await.unwrap().forget();
        task
    }

    async fn done(&self, agent: &str, text: &str) -> TaskRecord {
        let done = self.o.run(agent, said(text)).await.unwrap();
        assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
        assert_eq!(
            *self.failed.lock().unwrap(),
            Vec::<String>::new(),
            "a script of a test failed"
        );
        done
    }

    /// One message in a chat of `agent` that is not its first.
    async fn done_in(&self, agent: &str, chat: &str, text: &str) -> TaskRecord {
        let mut spec = said(text);
        spec.thread = Some(chat.into());
        let done = self.o.run(agent, spec).await.unwrap();
        assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
        assert_eq!(
            *self.failed.lock().unwrap(),
            Vec::<String>::new(),
            "a script of a test failed"
        );
        done
    }

    fn persons(&self) -> PathBuf {
        self.o.chat_folder("coder", Some("no such chat")).unwrap()
    }

    async fn let_go(&self, task: &str) {
        self.m.go.add_permits(1);
        let done = self.o.wait(task).await.unwrap();
        assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
        assert_eq!(
            *self.failed.lock().unwrap(),
            Vec::<String>::new(),
            "a script of a test failed"
        );
    }
}

fn said(text: &str) -> TaskSpec {
    let mut spec = TaskSpec::new(text);
    spec.person = true;
    spec
}

async fn until(what: &str, holds: impl Fn() -> bool) {
    for _ in 0..500 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

const QTY: &str = "git switch -q -c qty; echo four >> cart.txt; git commit -q -m qty cart.txt";
const LABEL: &str =
    "git switch -q -c label; echo label > label.txt; git add label.txt; git commit -q -m label";

#[tokio::test(flavor = "multi_thread")]
async fn two_agents_at_once_end_on_two_branches_from_main() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let main = git(repo.path(), &["rev-parse", "main"]);

    let coder = w.coder_at_work(QTY).await;
    w.done("tester", &format!("[[{LABEL}]]")).await;
    w.let_go(&coder).await;

    assert_eq!(git(repo.path(), &["rev-parse", "qty^"]), main);
    assert_eq!(git(repo.path(), &["rev-parse", "label^"]), main);
    assert_eq!(git(repo.path(), &["branch", "--show-current"]), "qty");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("notes.txt")).unwrap(),
        "the person is writing this\n"
    );
    assert_eq!(
        w.folder("coder"),
        ark_os::dirs::canonicalize(repo.path()).unwrap()
    );
    let own = w.folder("tester");
    assert_eq!(git(&own, &["branch", "--show-current"]), "label");
    assert_eq!(
        std::fs::read_to_string(own.join("notes.txt")).unwrap(),
        "saved\n",
        "a copy starts from what is committed"
    );
    let briefs = w.m.briefs.lock().unwrap().clone();
    let told = |brief: &str| brief.contains("copy of the person's repository");
    assert!(
        !told(&briefs[0]),
        "one alone is told nothing: {}",
        briefs[0]
    );
    assert!(told(&briefs[1]), "{}", briefs[1]);
    assert!(briefs[1].contains("on branch ark/tester"), "{}", briefs[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_agent_alone_works_in_the_persons_folder() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    w.done("coder", &format!("[[{QTY}]]")).await;
    w.done("tester", "[[git branch --show-current > where.txt]]")
        .await;
    assert_eq!(
        std::fs::read_to_string(repo.path().join("where.txt")).unwrap(),
        "qty\n"
    );
    assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn work_handed_on_stays_with_the_agent_that_handed_it() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    w.done("coder", "hand on [[echo part > part.txt]]").await;
    assert!(repo.path().join("part.txt").exists());
    assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn unmerged_work_stays_and_is_brought_whole() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", &format!("[[{LABEL}; echo loose > loose.txt]]"))
        .await;
    let own = w.folder("tester");

    let seen = w.o.agent_copy("tester", None).await.unwrap().unwrap();
    assert_eq!(seen.look.branch, "label");
    assert_eq!(seen.look.into, "main");
    assert_eq!(seen.look.bring, Bring::Ready);
    let paths: Vec<&str> = seen.look.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["label.txt", "loose.txt"]);
    assert!(seen.look.files[0]
        .diff
        .as_ref()
        .is_some_and(|diff| diff.contains("+label")));
    assert!(w.o.agent_copy("coder", None).await.unwrap().is_none());

    w.let_go(&coder).await;
    // Its next message, now that nobody else is at work, still finds its earlier work.
    w.done("tester", "[[test -f loose.txt]]").await;
    assert!(
        own.join("loose.txt").exists(),
        "unsaved work is not removed"
    );

    let brought =
        w.o.bring_agent("tester", None, &seen.look.seen)
            .await
            .unwrap();
    assert_eq!(brought, 2);
    for file in ["label.txt", "loose.txt"] {
        assert!(repo.path().join(file).exists(), "{file}");
    }
    assert_eq!(git(repo.path(), &["branch", "--show-current"]), "main");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("notes.txt")).unwrap(),
        "the person is writing this\n"
    );
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), "M notes.txt");
    assert!(!own.exists(), "brought and unused, the copy goes");
    assert_eq!(
        w.folder("tester"),
        ark_os::dirs::canonicalize(repo.path()).unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conflict_or_an_unsaved_file_is_named_and_changes_nothing() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done(
        "tester",
        "[[echo agent > notes.txt; git commit -q -m notes notes.txt]]",
    )
    .await;
    w.let_go(&coder).await;

    let look = w.o.agent_copy("tester", None).await.unwrap().unwrap().look;
    let files = vec!["notes.txt".to_string()];
    assert_eq!(
        look.bring,
        Bring::Unsaved {
            files: files.clone()
        }
    );
    assert!(w.o.bring_agent("tester", None, &look.seen).await.is_err());

    git(repo.path(), &["commit", "-q", "-a", "-m", "mine"]);
    let head = git(repo.path(), &["rev-parse", "HEAD"]);
    let stale =
        w.o.bring_agent("tester", None, &look.seen)
            .await
            .unwrap_err();
    assert!(stale.to_string().contains("Look again"), "{stale}");
    let look = w.o.agent_copy("tester", None).await.unwrap().unwrap().look;
    assert_eq!(look.bring, Bring::Conflict { files });
    let refused =
        w.o.bring_agent("tester", None, &look.seen)
            .await
            .unwrap_err();
    assert!(refused.to_string().contains("notes.txt"), "{refused}");
    assert_eq!(git(repo.path(), &["rev-parse", "HEAD"]), head);
    assert_eq!(git(repo.path(), &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(repo.path().join("notes.txt")).unwrap(),
        "the person is writing this\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_file_of_the_person_is_never_written_over() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    std::fs::write(repo.path().join(".git/info/exclude"), "local.env\n").unwrap();
    std::fs::write(repo.path().join("local.env"), "mine\n").unwrap();
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done(
        "tester",
        "[[echo theirs > local.env; git add -f local.env; git commit -q -m env]]",
    )
    .await;
    w.let_go(&coder).await;
    let look = w.o.agent_copy("tester", None).await.unwrap().unwrap().look;
    assert_eq!(
        look.bring,
        Bring::Unsaved {
            files: vec!["local.env".into()]
        }
    );
    assert!(w.o.bring_agent("tester", None, &look.seen).await.is_err());
    assert_eq!(
        std::fs::read_to_string(repo.path().join("local.env")).unwrap(),
        "mine\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn work_on_both_sides_is_joined() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", &format!("[[{LABEL}]]")).await;
    w.let_go(&coder).await;
    std::fs::write(repo.path().join("cart.txt"), "zero\none\ntwo\nthree\n").unwrap();
    git(repo.path(), &["commit", "-q", "-m", "mine", "cart.txt"]);
    let mine = git(repo.path(), &["rev-parse", "HEAD"]);
    let look = w.o.agent_copy("tester", None).await.unwrap().unwrap().look;
    assert_eq!(
        w.o.bring_agent("tester", None, &look.seen).await.unwrap(),
        1
    );
    assert_eq!(git(repo.path(), &["rev-parse", "HEAD^1"]), mine);
    assert_eq!(
        git(repo.path(), &["log", "-1", "--format=%an %s"]),
        "Ana Merge branch 'label'"
    );
    assert!(repo.path().join("label.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_with_nothing_of_its_own_goes_when_the_agent_stops() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    std::fs::write(repo.path().join("brief.txt"), "attached\n").unwrap();
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done(
        "tester",
        "read brief.txt [[cat brief.txt; mkdir node_modules]]",
    )
    .await;
    until("the copy and its branch are gone", || {
        git(repo.path(), &["branch"]) == "* main"
    })
    .await;
    assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 1);
    assert!(repo.path().join("brief.txt").exists());
    w.let_go(&coder).await;
}

#[test]
fn a_restart_goes_on_in_the_same_copy() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let runtime = || {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    };
    let first = runtime();
    let (own, tester) = first.block_on(async {
        let w = world(store.path(), repo.path()).await;
        w.coder_at_work(QTY).await;
        let tester =
            w.o.submit("tester", said(&format!("wait [[{LABEL}]]")))
                .unwrap();
        w.m.ran.acquire().await.unwrap().forget();
        (w.folder("tester"), tester)
    });
    first.shutdown_background();
    assert_ne!(own, ark_os::dirs::canonicalize(repo.path()).unwrap());

    runtime().block_on(async {
        let w = world(store.path(), repo.path()).await;
        w.m.go.add_permits(8);
        let done = w.o.wait(&tester).await.unwrap();
        assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
        assert_eq!(w.folder("tester"), own);
        let main = git(repo.path(), &["rev-parse", "main"]);
        assert_eq!(git(repo.path(), &["rev-parse", "label^"]), main);
        assert_eq!(git(repo.path(), &["rev-parse", "qty^"]), main);
        assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 2);
        assert!(w.o.agent_copy("tester", None).await.unwrap().is_some());
        // The scripts run a second time, and only their branch being there may stop them.
        for said in w.failed.lock().unwrap().iter() {
            assert!(said.contains("already exists"), "{said}");
        }
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_a_copy_cannot_be_made_of_are_shared_as_before() {
    let plain = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    git(empty.path(), &["init", "-q", "-b", "main"]);
    let several = repo();
    let inner = several.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    git(&inner, &["init", "-q"]);
    for folder in [plain.path(), empty.path(), several.path()] {
        let store = tempfile::tempdir().unwrap();
        let w = world(store.path(), folder).await;
        let coder = w.coder_at_work("true").await;
        w.done("tester", "[[echo here > here.txt]]").await;
        assert!(folder.join("here.txt").exists(), "{}", folder.display());
        w.let_go(&coder).await;
        let told = w.m.briefs.lock().unwrap()[1].contains("Another agent is working in this same");
        assert_eq!(told, folder != plain.path());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detached_folder_gives_a_copy_and_takes_nothing_until_it_has_a_branch() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    git(repo.path(), &["checkout", "-q", "--detach"]);
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", &format!("[[{LABEL}]]")).await;
    w.let_go(&coder).await;
    let look = w.o.agent_copy("tester", None).await.unwrap().unwrap().look;
    assert_eq!(look.bring, Bring::NoBranch);
    assert!(w.o.bring_agent("tester", None, &look.seen).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_file_where_the_agent_made_a_folder_stays() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    std::fs::write(repo.path().join(".git/info/exclude"), "data\n").unwrap();
    std::fs::write(repo.path().join("data"), "mine\n").unwrap();
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done(
        "tester",
        "[[mkdir data; echo x > data/x.txt; git add -f data/x.txt; git commit -q -m data]]",
    )
    .await;
    w.let_go(&coder).await;
    let look = w.o.agent_copy("tester", None).await.unwrap().unwrap().look;
    assert_eq!(
        look.bring,
        Bring::Unsaved {
            files: vec!["data".into()]
        }
    );
    assert!(w.o.bring_agent("tester", None, &look.seen).await.is_err());
    assert_eq!(
        std::fs::read_to_string(repo.path().join("data")).unwrap(),
        "mine\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_brought_under_an_agent_at_work_and_a_cancel_frees_the_folder() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", &format!("[[{LABEL}]]")).await;
    let copy = w.o.agent_copy("tester", None).await.unwrap().unwrap();
    assert!(copy.working);
    let refused = w.o.bring_agent("tester", None, &copy.look.seen).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("An agent is working"), "{refused}");
    assert!(!repo.path().join("label.txt").exists());

    w.o.cancel(&coder).unwrap();
    w.o.wait(&coder).await.unwrap();
    w.o.bring_agent("tester", None, &copy.look.seen)
        .await
        .unwrap();
    w.done("tester", "[[echo here > here.txt]]").await;
    assert!(repo.path().join("here.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_persons_own_branch_stays_when_the_copy_goes() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    git(repo.path(), &["branch", "agent/billing"]);
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", "[[git switch -q agent/billing]]").await;
    until("ARK's branch is gone and the person's is there", || {
        git(repo.path(), &["branch"]) == "agent/billing\n* main"
    })
    .await;
    assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 1);
    w.let_go(&coder).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_names_another_repository_is_not_followed() {
    let (store, repo, other) = (tempfile::tempdir().unwrap(), repo(), self::repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", &format!("[[{LABEL}]]")).await;
    let own = w.folder("tester");
    w.let_go(&coder).await;
    let elsewhere = format!("gitdir: {}\n", other.path().join(".git").display());
    std::fs::write(own.join(".git"), elsewhere).unwrap();
    assert!(w.o.agent_copy("tester", None).await.unwrap().is_none());
    assert!(own.join("label.txt").exists(), "its files stay");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_writes_in_its_copy_and_not_outside_it() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", "[[write mine.txt]]").await;
    let own = w.folder("tester");
    assert!(own.join("mine.txt").exists());
    assert!(!repo.path().join("mine.txt").exists());
    let persons = ark_os::dirs::canonicalize(repo.path()).unwrap();
    std::os::unix::fs::symlink(&persons, own.join("link")).unwrap();
    for path in [
        "../beside.txt".to_string(),
        "link/through.txt".to_string(),
        persons.join("absolute.txt").display().to_string(),
    ] {
        w.done("tester", &format!("[[write {path}]]")).await;
    }
    for written in [
        own.with_file_name("beside.txt"),
        persons.join("through.txt"),
        persons.join("absolute.txt"),
    ] {
        assert!(!written.exists(), "{}", written.display());
    }
    w.let_go(&coder).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_inside_the_repository_shares_the_folder() {
    let repo = repo();
    let w = world(&repo.path().join("store"), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", "[[echo here > here.txt]]").await;
    assert!(repo.path().join("here.txt").exists());
    assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 1);
    w.let_go(&coder).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bring_cut_before_a_restart_leaves_the_files_as_they_are() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    git(repo.path(), &["checkout", "-q", "-b", "next"]);
    std::fs::write(repo.path().join("cart.txt"), "half of it\n").unwrap();
    std::fs::write(repo.path().join("extra.txt"), "whole\n").unwrap();
    git(repo.path(), &["add", "extra.txt"]);
    git(
        repo.path(),
        &["commit", "-q", "-m", "work", "cart.txt", "extra.txt"],
    );
    let target = git(repo.path(), &["rev-parse", "HEAD"]);
    git(repo.path(), &["checkout", "-q", "main"]);
    let marker = "refs/worktree/ark-bringing";
    git(repo.path(), &["update-ref", marker, &target]);
    let from = "refs/worktree/ark-bringing-from";
    git(repo.path(), &["update-ref", from, "HEAD"]);
    std::fs::write(repo.path().join("cart.txt"), "half").unwrap();
    std::fs::write(repo.path().join("extra.txt"), "whole\n").unwrap();

    let w = world(store.path(), repo.path()).await;
    w.done("coder", "[[cp cart.txt seen.txt]]").await;
    let seen = std::fs::read_to_string(repo.path().join("seen.txt")).unwrap();
    // Any of it may be the person's doing since the restart.
    assert_eq!(seen, "half");
    assert!(repo.path().join("extra.txt").exists());
    let notes = std::fs::read_to_string(repo.path().join("notes.txt")).unwrap();
    assert_eq!(notes, "the person is writing this\n");
    assert!(git(repo.path(), &["for-each-ref", "refs/worktree"]).contains("ark-bringing"));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_chats_of_one_agent_at_once_keep_their_work_apart() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let main = git(repo.path(), &["rev-parse", "main"]);
    let second = w.o.start_thread("coder").unwrap();

    let first = w.coder_at_work(QTY).await;
    let more = "; echo loose > loose.txt";
    w.done_in("coder", &second, &format!("[[{LABEL}{more}]]"))
        .await;
    assert_eq!(git(repo.path(), &["rev-parse", "qty^"]), main);
    assert_eq!(git(repo.path(), &["rev-parse", "label^"]), main);
    assert_eq!(w.folder("coder"), w.persons());
    let own = w.chat_folder("coder", &second);
    assert_ne!(own, w.persons());

    // Each next message, also while the other chat works, finds its own work and no other.
    let is = |name: &str| format!("test \"$(git branch --show-current)\" = {name}");
    w.done_in(
        "coder",
        &second,
        &format!("[[{}; test -f loose.txt]]", is("label")),
    )
    .await;
    w.let_go(&first).await;
    let first = w.coder_at_work(&is("qty")).await;
    w.done_in("coder", &second, &format!("[[{}]]", is("label")))
        .await;
    w.let_go(&first).await;
    assert!(!repo.path().join("loose.txt").exists());

    assert!(w.o.agent_copy("coder", None).await.unwrap().is_none());
    let seen =
        w.o.agent_copy("coder", Some(&second))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(seen.look.branch, "label");
    let brought =
        w.o.bring_agent("coder", Some(&second), &seen.look.seen)
            .await;
    assert_eq!(brought.unwrap(), 2);
    assert!(repo.path().join("loose.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_with_unfinished_work_in_the_persons_folder_stays_there() {
    for (work, finds) in [
        ("echo mine > mine.txt", "test -f mine.txt"),
        (QTY, "grep -q four cart.txt"),
        ("rm cart.txt", "test ! -f cart.txt"),
    ] {
        let (store, repo) = (tempfile::tempdir().unwrap(), repo());
        let w = world(store.path(), repo.path()).await;
        w.done("tester", &format!("[[{work}]]")).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let coder = w.coder_at_work("echo other > other.txt").await;
        w.done("tester", &format!("[[{finds}]]")).await;
        assert_eq!(w.folder("tester"), w.persons(), "{work}");
        let told = w.m.briefs.lock().unwrap()[2].contains("Another agent is working in this same");
        assert!(told, "{work}");
        // A chat that left nothing there gets a copy, whatever the others left.
        w.done("writer", "[[true > none.txt]]").await;
        assert_ne!(w.folder("writer"), w.persons(), "{work}");
        w.let_go(&coder).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_work_is_merged_starts_again_from_the_default_branch() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    w.done("tester", &format!("[[{LABEL}]]")).await;
    git(repo.path(), &["switch", "-q", "main"]);
    git(repo.path(), &["merge", "-q", "label"]);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let coder = w.coder_at_work("echo other > other.txt").await;
    w.done("tester", "[[test -f label.txt; echo next > next.txt]]")
        .await;
    assert_ne!(w.folder("tester"), w.persons());
    assert!(!repo.path().join("next.txt").exists());
    w.let_go(&coder).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn work_handed_on_twice_stays_in_the_copy_of_the_chat_that_asked() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let second = w.o.start_thread("coder").unwrap();
    let first = w.coder_at_work("true").await;
    w.done_in("coder", &second, "hand on twice [[echo part > part.txt]]")
        .await;
    let own = w.chat_folder("coder", &second);
    assert_ne!(own, w.persons());
    assert!(own.join("part.txt").exists());
    assert!(!repo.path().join("part.txt").exists());
    assert_eq!(w.folder("tester"), w.persons());
    assert_eq!(w.folder("writer"), w.persons());
    assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 2);
    w.let_go(&first).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn handed_work_stays_with_the_parent_in_the_persons_folder() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    w.done("writer", "[[echo w > w.txt]]").await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let coder =
        w.o.submit("coder", said("slow hand on [[echo part > part.txt]]"))
            .unwrap();
    w.m.ran.acquire().await.unwrap().forget();
    let writer =
        w.o.submit("writer", said("wait [[test -f w.txt]]"))
            .unwrap();
    w.m.ran.acquire().await.unwrap().forget();
    w.m.go.add_permits(1);
    let done = w.o.wait(&coder).await.unwrap();
    assert_eq!(done.state, TaskState::Done, "{:?}", done.error);
    let trees = git(repo.path(), &["worktree", "list"]);
    let here = repo.path().join("part.txt").exists();
    w.let_go(&writer).await;
    assert!(
        here,
        "the parent works in the person's folder, its part went to:\n{trees}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_message_finds_the_file_left_in_the_persons_folder() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    w.done("writer", "[[echo w > w.txt]]").await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let coder =
        w.o.submit("coder", said("slow wait hand on [[echo part > part.txt]]"))
            .unwrap();
    w.m.ran.acquire().await.unwrap().forget();
    let writer =
        w.o.submit("writer", said("wait [[test -f w.txt]]"))
            .unwrap();
    w.m.ran.acquire().await.unwrap().forget();
    w.m.go.add_permits(1);
    w.m.ran.acquire().await.unwrap().forget();
    // The parent, still in the person's folder, writes a file of its own there.
    assert_eq!(w.folder("writer"), w.persons());
    std::fs::write(repo.path().join("mine.txt"), "parent\n").unwrap();
    w.m.go.add_permits(2);
    w.o.wait(&writer).await.unwrap();
    w.o.wait(&coder).await.unwrap();
    let next =
        w.o.run("coder", said("[[test -f mine.txt]]"))
            .await
            .unwrap();
    assert_eq!(next.state, TaskState::Done);
    assert!(
        w.folder("coder").join("mine.txt").exists(),
        "the next message works in {} and lacks its own file",
        w.folder("coder").display()
    );
    assert_eq!(*w.failed.lock().unwrap(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn run_again_does_not_move_into_the_busy_persons_folder() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    let tester = w.o.submit("tester", said("wait [[true]]")).unwrap();
    w.m.ran.acquire().await.unwrap().forget();
    assert_eq!(git(repo.path(), &["worktree", "list"]).lines().count(), 2);
    w.o.cancel(&tester).unwrap();
    w.o.wait(&tester).await.unwrap();
    until("the clean copy goes", || {
        git(repo.path(), &["worktree", "list"]).lines().count() == 1
    })
    .await;
    w.o.retry(&tester).unwrap();
    w.m.ran.acquire().await.unwrap().forget();
    let trees = git(repo.path(), &["worktree", "list"]).lines().count();
    w.m.go.add_permits(2);
    w.o.wait(&tester).await.unwrap();
    w.o.wait(&coder).await.unwrap();
    assert_eq!(
        trees, 2,
        "run again works in the folder another agent works in"
    );
    assert_eq!(*w.failed.lock().unwrap(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_work_of_a_chat_that_was_deleted_is_kept() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let w = world(store.path(), repo.path()).await;
    let coder = w.coder_at_work("true").await;
    w.done("tester", &format!("[[{LABEL}; echo loose > loose.txt]]"))
        .await;
    let (own, chat) = (w.folder("tester"), w.o.default_thread("tester").unwrap());
    let db = rusqlite::Connection::open(store.path().join("meta.db")).unwrap();
    db.execute("DELETE FROM sessions WHERE id=?1", [&chat])
        .unwrap();
    w.done("tester", "[[echo new > new.txt]]").await;
    assert!(
        !own.join("new.txt").exists(),
        "the new chat's first message wrote into the deleted chat's copy"
    );
    w.let_go(&coder).await;
    assert_ne!(w.o.default_thread("tester").unwrap(), chat);
    assert_ne!(w.folder("tester"), own, "a new chat is new work");
    let loose = std::fs::read_to_string(own.join("loose.txt")).unwrap();
    assert_eq!(loose, "loose\n");
    let seen =
        w.o.agent_copy("tester", Some(&chat))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(seen.look.branch, "label");
    assert_eq!(seen.look.files.len(), 2);
}
