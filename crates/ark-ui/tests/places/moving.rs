//! A moves an agent to B and back (ADR 0114). Every write of a move, on both stores, and every
//! call, is cut: by an error, and by killing the process that was in it. After each cut at most
//! one computer can run the agent's schedule and one has all of it; the person then asks again
//! or takes the one way out, and the move ends with the agent in one place.

use super::*;

/// What the link in front of B does with one call.
#[derive(Clone)]
pub(super) enum Fate {
    Pass,
    /// B is asked once the test says so.
    Hold(Arc<tokio::sync::Notify>),
    /// B does it and its answer never arrives.
    Lose,
    /// B is never asked and nothing comes back.
    Cut,
    /// B is never asked; this is answered for it.
    Answer(Value),
    /// Nothing comes back for a while, after B was asked or without asking it.
    Hang {
        ask: bool,
    },
}

type Rule = Arc<std::sync::Mutex<Option<Box<dyn FnMut(&str) -> Fate + Send>>>>;

/// A link to B that can lose or forge an answer. Each request has its own connection.
pub(super) struct Proxy {
    pub(super) port: u16,
    to: Arc<std::sync::atomic::AtomicU16>,
    rule: Rule,
    /// Calls that met something other than passing.
    pub(super) met: Arc<AtomicUsize>,
}

impl Proxy {
    pub(super) async fn start(to: u16) -> Proxy {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let to = Arc::new(std::sync::atomic::AtomicU16::new(to));
        let rule: Rule = Arc::default();
        let met = Arc::new(AtomicUsize::new(0));
        let (upstream, rules, count) = (to.clone(), rule.clone(), met.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let upstream = upstream.load(Ordering::SeqCst);
                let (rules, count) = (rules.clone(), count.clone());
                tokio::spawn(async move { relay(client, upstream, rules, count).await.ok() });
            }
        });
        Proxy {
            port,
            to,
            rule,
            met,
        }
    }

    pub(super) fn rule(&self, rule: impl FnMut(&str) -> Fate + Send + 'static) {
        *self.rule.lock().unwrap() = Some(Box::new(rule));
    }

    /// Calls of a move named in `calls` meet `fate`, every time.
    fn always(&self, calls: &'static [&'static str], fate: Fate) {
        self.rule(move |body| match calls.iter().any(|c| is_call(body, c)) {
            true => fate.clone(),
            false => Fate::Pass,
        });
    }

    fn heal(&self) {
        *self.rule.lock().unwrap() = None;
    }
}

fn is_call(body: &str, call: &str) -> bool {
    body.contains(&format!(r#""call":"{call}""#))
}

async fn relay(
    mut client: tokio::net::TcpStream,
    to: u16,
    rules: Rule,
    met: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut got = Vec::new();
    let mut chunk = [0u8; 65536];
    let head_end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        match client.read(&mut chunk).await? {
            0 => return Ok(()),
            n => got.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&got[..head_end]).into_owned();
    let length: usize = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(str::to_string)
        })
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    while got.len() < head_end + 4 + length {
        match client.read(&mut chunk).await? {
            0 => return Ok(()),
            n => got.extend_from_slice(&chunk[..n]),
        }
    }
    let body = String::from_utf8_lossy(&got[head_end + 4..]).into_owned();
    let fate = rules
        .lock()
        .unwrap()
        .as_mut()
        .map_or(Fate::Pass, |rule| rule(&body));
    if !matches!(fate, Fate::Pass) {
        met.fetch_add(1, Ordering::SeqCst);
    }
    let forwards = match &fate {
        Fate::Cut => return Ok(()),
        Fate::Answer(answer) => {
            let answer = answer.to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
            return client.write_all(reply.as_bytes()).await;
        }
        Fate::Hang { ask } => *ask,
        Fate::Hold(go) => {
            go.notified().await;
            true
        }
        Fate::Pass | Fate::Lose => true,
    };
    let mut request = got.clone();
    if !head.to_ascii_lowercase().contains("upgrade") {
        request.splice(head_end..head_end, *b"\r\nconnection: close");
    }
    if forwards {
        let mut server = tokio::net::TcpStream::connect(("127.0.0.1", to)).await?;
        server.write_all(&request).await?;
        match fate {
            Fate::Pass | Fate::Hold(_) => {
                tokio::io::copy_bidirectional(&mut client, &mut server).await?;
                return Ok(());
            }
            Fate::Lose => {
                let mut unread = Vec::new();
                server.read_to_end(&mut unread).await?;
                return Ok(());
            }
            _ => {}
        }
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    Ok(())
}

/// A host in a runtime of its own, so that all of it goes when it is stopped.
struct Up {
    host: Arc<Host>,
    port: u16,
    stop: Option<(
        tokio::sync::oneshot::Sender<()>,
        std::thread::JoinHandle<()>,
    )>,
}

impl Up {
    fn new(
        make: impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = (Arc<Host>, u16)>>>
            + Send
            + 'static,
    ) -> Up {
        let (tx, rx) = std::sync::mpsc::channel();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async move {
                tx.send(make().await).unwrap();
                stopped.await.ok();
            });
            rt.shutdown_background();
        });
        let (host, port) = rx.recv().unwrap();
        Up {
            host,
            port,
            stop: Some((stop, thread)),
        }
    }

    fn b(dir: std::path::PathBuf) -> Up {
        Up::new(move || {
            Box::pin(async move {
                let (b, served) = ArkUi::new(app(&dir, "B", Arc::default()))
                    .access(Access::Tokens(Tokens::in_store(&dir)))
                    .serve_background("127.0.0.1:0")
                    .await
                    .unwrap();
                (b, served.port)
            })
        })
    }

    /// A with B as a computer it keeps, which the person can remove.
    fn a_keeping(dir: std::path::PathBuf, port: u16, token: String) -> Up {
        Up::new(move || {
            Box::pin(async move {
                let (a, _) = ArkUi::new(app(&dir, "A", Arc::default()))
                    .computers(ark_ui::computers::ComputerSetup {
                        contract: Arc::new(NoProgram),
                        build: Arc::new(|_| anyhow::bail!("no build")),
                        secrets: Arc::new(ark_sdk::prelude::ark_connect::MemorySecrets::default()),
                        ssh_config: None,
                    })
                    .keep_computer("vps", &format!("http://127.0.0.1:{port}"), &token)
                    .open()
                    .await
                    .unwrap();
                (a, 0)
            })
        })
    }

    fn a(dir: std::path::PathBuf, link: &'static str, port: u16, token: String) -> Up {
        Up::new(move || Box::pin(async move { (open_a(&dir, link, port, &token).await, 0) }))
    }
}

impl Drop for Up {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.stop.take() {
            stop.send(()).ok();
            thread.join().ok();
        }
    }
}

async fn open_a(dir: &std::path::Path, link: &str, port: u16, token: &str) -> Arc<Host> {
    let (a, _) = ArkUi::new(app(dir, "A", Arc::default()))
        .link(link, &format!("http://127.0.0.1:{port}"), token)
        .open()
        .await
        .unwrap();
    a
}

async fn link_up(a: &Arc<Host>, link: &str) {
    until("the link to answer", async || {
        a.links().state(link) == Some(ark_interact::links::State::Ok)
    })
    .await;
}

/// The child processes of the rows that kill one. Run by those rows only.
#[tokio::test(flavor = "multi_thread")]
async fn moving_child() {
    let Ok(role) = std::env::var("ARK_MOVE_CHILD") else {
        return;
    };
    let dir = std::path::PathBuf::from(std::env::var("ARK_MOVE_DIR").unwrap());
    let signals = std::path::PathBuf::from(std::env::var("ARK_MOVE_SIGNALS").unwrap());
    let say = |name: &str, what: &str| {
        std::fs::write(signals.join("tmp"), what).unwrap();
        std::fs::rename(signals.join("tmp"), signals.join(name)).unwrap();
    };
    let _host = if role == "b" {
        let (b, served) = ArkUi::new(app(&dir, "B", Arc::default()))
            .access(Access::Tokens(Tokens::in_store(&dir)))
            .serve_background("127.0.0.1:0")
            .await
            .unwrap();
        say("up", &served.port.to_string());
        b
    } else {
        let port = std::env::var("ARK_MOVE_PORT").unwrap().parse().unwrap();
        let a = open_a(&dir, "vps", port, &std::env::var("ARK_MOVE_TOKEN").unwrap()).await;
        link_up(&a, "vps").await;
        say("up", "");
        while !signals.join("go").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let ask = serde_json::from_str(&std::env::var("ARK_MOVE_ASK").unwrap()).unwrap();
        let said = a.call("agent_move", ask).await;
        say("said", &format!("{said:?}"));
        a
    };
    std::future::pending::<()>().await;
}

struct Child {
    process: std::process::Child,
    signals: tempfile::TempDir,
}

impl Child {
    async fn start(role: &str, dir: &std::path::Path, more: &[(&str, String)]) -> Child {
        let signals = tempfile::tempdir().unwrap();
        let spawn = || {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "moving::moving_child", "--nocapture"])
                .env("ARK_MOVE_CHILD", role)
                .env("ARK_MOVE_DIR", dir)
                .env("ARK_MOVE_SIGNALS", signals.path())
                .envs(more.iter().map(|(k, v)| (*k, v)))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut process = spawn();
        let up = signals.path().join("up");
        // A process of its own starts a whole runtime, and the one it takes over from may
        // still be letting the store go: one that stopped is started again.
        for _ in 0..600 {
            if up.exists() {
                return Child { process, signals };
            }
            if process.try_wait().unwrap().is_some() {
                process = spawn();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        process.kill().ok();
        process.wait().ok();
        panic!("never: the child to be up");
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.signals.path().join(name)).ok()
    }

    fn kill(mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.process.kill().ok();
        self.process.wait().ok();
    }
}

/// A, and B behind a proxy that can cut the calls of a move.
struct World {
    dirs: [tempfile::TempDir; 2],
    a: Option<Up>,
    b: Option<Up>,
    proxy: Proxy,
    token: String,
}

impl World {
    async fn new() -> World {
        let dirs = [(); 2].map(|_| tempfile::tempdir().unwrap());
        let token = Tokens::in_store(dirs[1].path()).create("laptop").unwrap();
        let b = Up::b(dirs[1].path().into());
        let proxy = Proxy::start(b.port).await;
        let mut world = World {
            dirs,
            a: None,
            b: Some(b),
            proxy,
            token,
        };
        world.open_a("vps").await;
        world
    }

    async fn open_a(&mut self, link: &'static str) {
        self.a = None;
        let dir = self.dirs[0].path().into();
        self.a = Some(Up::a(dir, link, self.proxy.port, self.token.clone()));
        link_up(self.a(), link).await;
    }

    fn open_b(&mut self) {
        self.b = None;
        let b = Up::b(self.dirs[1].path().into());
        self.proxy.to.store(b.port, Ordering::SeqCst);
        self.b = Some(b);
    }

    fn a(&self) -> &Arc<Host> {
        &self.a.as_ref().expect("A is up").host
    }

    fn b(&self) -> &Arc<Host> {
        &self.b.as_ref().expect("B is up").host
    }

    async fn ask(&self, agent: &str, mut ask: Value) -> Result<Value, String> {
        ask["agent"] = json!(agent);
        ask["project"] = json!(project_of(self.a()).await);
        self.a()
            .call("agent_move", ask)
            .await
            .map_err(|e| format!("{e:#}"))
    }

    async fn to(&self, place: Option<&str>) -> Result<Value, String> {
        self.ask("scout", json!({ "place": place })).await
    }

    /// The `agents` rows of `scout`, as the sidebar of `host` lists them.
    async fn rows(host: &Arc<Host>) -> Vec<Value> {
        let all = host.call("agents", json!({"all":true})).await.unwrap();
        all.as_array()
            .unwrap()
            .iter()
            .filter(|r| r["name"] == "scout")
            .cloned()
            .collect()
    }

    fn db(&self, i: usize) -> rusqlite::Connection {
        let db = rusqlite::Connection::open(self.dirs[i].path().join("meta.db")).unwrap();
        db.busy_timeout(Duration::from_secs(10)).unwrap();
        db
    }

    fn records(&self, i: usize, kind: &str) -> Vec<(String, Value)> {
        let db = self.db(i);
        let mut q = db
            .prepare("SELECT id, json FROM records WHERE kind=?1")
            .unwrap();
        let rows = q
            .query_map([kind], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .unwrap();
        rows.map(|r| {
            let (id, json) = r.unwrap();
            (id, serde_json::from_str(&json).unwrap())
        })
        .collect()
    }

    fn scope_of(&self, i: usize, kind: &str, id: &str) -> String {
        self.db(i)
            .query_row(
                "SELECT scope FROM records WHERE kind=?1 AND id=?2",
                [kind, id],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// What computer `i` has of `agent`, while it is alive there.
    fn has(&self, i: usize, agent: &str) -> Option<Has> {
        let record = self
            .records(i, "orch_agent")
            .into_iter()
            .map(|(_, r)| r)
            .find(|r| r["name"] == agent && r["state"] != "terminated")?;
        let scope = record["scope"].as_str().unwrap().to_string();
        let store = ark_store::Store::open(self.dirs[i].path()).unwrap();
        let id = ark_sdk::prelude::ark_core::ProjectId(scope.clone());
        let memories = store.all_memories(&id).unwrap();
        let mode = record["session"].as_str().and_then(|s| {
            let session = store.get_session(s).unwrap()?;
            session["execution_mode"].as_str().map(str::to_string)
        });
        let mut notes: Vec<String> = store
            .list_notes(&id)
            .unwrap()
            .into_iter()
            .map(|n| n.body)
            .collect();
        notes.sort();
        let mine: Vec<Value> = self
            .records(i, "orch_schedule")
            .into_iter()
            .map(|(_, s)| s)
            .filter(|s| s["agent"] == agent)
            .collect();
        let ids = |paused: bool| {
            mine.iter()
                .filter(|s| !paused || s["paused"] != true)
                .map(|s| s["id"].as_str().unwrap().to_string())
                .collect()
        };
        Some(Has {
            away: self
                .records(i, "agent_away")
                .iter()
                .any(|(k, _)| *k == scope),
            schedules: ids(false),
            unpaused: ids(true),
            notes,
            memories: (
                memories.iter().filter(|m| !m.body.is_empty()).count(),
                memories.iter().filter(|m| m.body.is_empty()).count(),
            ),
            mode,
        })
    }

    /// The computers that can run the schedule now, read from their stores.
    fn runners(&self, schedule: &str) -> Vec<usize> {
        (0..2)
            .filter(|i| {
                self.has(*i, "scout")
                    .is_some_and(|h| !h.away && h.unpaused.iter().any(|s| s == schedule))
            })
            .collect()
    }

    /// At most `most` computers run the schedule, and one that has the agent has all of it.
    fn check(&self, schedule: &str, most: usize, row: &str) {
        let runners = self.runners(schedule);
        assert!(runners.len() <= most, "{row}: {runners:?} can run it");
        // A move that goes on by itself may end between two reads. The one that gives lets go only
        // after the other has all of it, so each computer is read after the other: 0, 1, 0.
        let all: Vec<Option<Has>> = [0, 1, 0].map(|i| self.has(i, "scout")).into();
        assert!(
            all.iter().flatten().any(|h| h.complete(schedule)),
            "{row}: nobody has all of it: {all:?}"
        );
    }

    /// Runs the schedules of `scout` that `host` lets run, and says how many did.
    async fn run_on(host: &Arc<Host>) -> usize {
        let mut ran = 0;
        let projects = host.call("projects", json!({})).await.unwrap();
        for project in projects.as_array().unwrap() {
            let project = project["id"].as_str().unwrap().to_string();
            for row in schedules(host, &project).await {
                if row["agent"] != "scout" || row["state"] == "paused" {
                    continue;
                }
                let run = host
                    .call(
                        "folder_schedule",
                        json!({"project": project, "op": "run", "input": {"schedule": row["id"]}}),
                    )
                    .await;
                if run.is_ok() {
                    ran += 1;
                    until("the run to end", async || {
                        schedules(host, &project)
                            .await
                            .iter()
                            .all(|s| s["agent"] != "scout" || s["state"] != "running")
                    })
                    .await;
                }
            }
        }
        ran
    }

    async fn run_all(&self) -> usize {
        Self::run_on(self.a()).await + Self::run_on(self.b()).await
    }

    /// No move, no call owed, nothing asleep.
    fn quiet(&self) -> bool {
        self.records(0, "agent_move").is_empty()
            && self.records(0, "agent_owed").is_empty()
            && (0..2).all(|i| {
                self.records(i, "agent_arrival")
                    .iter()
                    .all(|(_, a)| a["is"] != "asleep")
            })
    }
}

async fn schedules(host: &Arc<Host>, project: &str) -> Vec<Value> {
    host.call(
        "folder_schedule",
        json!({"project": project, "op": "list", "input": {}}),
    )
    .await
    .unwrap()
    .as_array()
    .cloned()
    .unwrap_or_default()
}

#[derive(Debug)]
struct Has {
    away: bool,
    schedules: Vec<String>,
    unpaused: Vec<String>,
    notes: Vec<String>,
    /// With words, and forgotten.
    memories: (usize, usize),
    mode: Option<String>,
}

impl Has {
    fn complete(&self, schedule: &str) -> bool {
        self.schedules.iter().any(|s| s == schedule)
            && self.notes.iter().any(|n| n == "keep it short")
            && self.memories == (1, 1)
            && self.mode.as_deref() == Some("manual")
    }
}

/// `scout` on A with all a move carries: a schedule, a note, a memory and a forgotten one,
/// and a chat that asks first. Returns its schedule.
async fn furnished(world: &World) -> String {
    use ark_sdk::prelude::ark_core::*;
    let a = world.a();
    let project = project_of(a).await;
    resource_call(
        a,
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    let daily = json!({ "at": "09:00", "days": ["weekdays"], "tz": "UTC" });
    a.call(
        "folder_schedule",
        json!({"project": project, "op": "set", "input": {"agent": "scout", "objective": "report", "when": daily}}),
    )
    .await
    .unwrap();
    let record = world.records(0, "orch_agent").remove(0).1;
    let scope = ProjectId(record["scope"].as_str().unwrap().into());
    let chat = record["session"].as_str().expect("its chat").to_string();
    let store = ark_store::Store::open(world.dirs[0].path()).unwrap();
    store
        .put_note(
            &scope,
            &Note::new(NoteKind::Note, "keep it short", Author::Agent),
        )
        .unwrap();
    let mut session = store.get_session(&chat).unwrap().unwrap();
    session["execution_mode"] = json!("manual");
    session["execution_mode_revision"] = json!(1);
    store.put_session(&chat, &scope, &session).unwrap();
    let person = SessionId(chat);
    let said = MemorySource::Person {
        session: person.clone(),
    };
    store
        .record_memory(&scope, "tone", "warm", said.clone(), None)
        .unwrap();
    let gone = store
        .record_memory(&scope, "old", "to forget", said, None)
        .unwrap();
    store
        .review_memory(
            &scope,
            gone.id.as_str(),
            ark_store::MemoryReview::Forget,
            &person,
        )
        .unwrap();
    world.has(0, "scout").unwrap().schedules[0].clone()
}

/// Where a move is cut.
#[derive(Clone, Copy, Debug)]
enum At {
    /// A write of one computer's store: none of its transaction is saved.
    Write {
        on: usize,
        delete: bool,
        table: &'static str,
        when: &'static str,
    },
    /// A call to B that never arrives, or whose answer is lost.
    Call { name: &'static str, lose: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// The same is asked again.
    Again,
    /// Cancel, or use it here, while B does not answer.
    WayOut,
}

/// Every write and call of a move, out to B or back from it.
fn cuts(back: bool) -> Vec<At> {
    let mut cuts = Vec::new();
    let mut write = |on, delete, table, when| {
        cuts.push(At::Write {
            on,
            delete,
            table,
            when,
        })
    };
    const A: usize = 0;
    const B: usize = 1;
    // The computer that has the agent, and the one it goes to.
    let (holder, dest) = if back { (B, A) } else { (A, B) };
    write(
        A,
        false,
        "records",
        "kind='agent_move' AND json_extract(json,'$.step')='taking'",
    );
    write(
        A,
        false,
        "records",
        "kind='agent_move' AND json_extract(json,'$.step')='starting'",
    );
    write(A, true, "records", "kind='agent_move'");
    write(
        holder,
        false,
        "records",
        "kind='agent_away' AND json_extract(json,'$.stay')='held'",
    );
    write(
        holder,
        false,
        "records",
        "kind='agent_away' AND json_extract(json,'$.stay')='sealed'",
    );
    write(holder, false, "records", "kind='orch_agent'");
    write(holder, true, "records", "kind='orch_schedule'");
    write(holder, true, "records", "kind='project_memory'");
    write(holder, true, "notes", "1");
    for state in ["asleep", "awake"] {
        write(
            dest,
            false,
            "records",
            if state == "asleep" {
                "kind='agent_arrival' AND json_extract(json,'$.is')='asleep'"
            } else {
                "kind='agent_arrival' AND json_extract(json,'$.is')='awake'"
            },
        );
    }
    for kind in [
        "kind='orch_agent'",
        "kind='orch_schedule'",
        "kind='project_memory'",
    ] {
        write(dest, false, "records", kind);
    }
    write(dest, false, "sessions", "1");
    write(dest, false, "notes", "1");
    write(A, back, "records", "kind='placed_agent'");
    write(A, false, "records", "kind='agent_owed'");
    write(A, true, "records", "kind='agent_owed'");
    let calls: &[&str] = if back {
        &["hold", "seal", "stop"]
    } else {
        &["take", "start"]
    };
    for name in calls {
        for lose in [false, true] {
            cuts.push(At::Call { name, lose });
        }
    }
    cuts
}

/// The trigger that stops a write: with an error, or for ever, until the process is killed.
fn trigger(world: &World, cut: At, hang: bool) {
    let At::Write {
        on,
        delete,
        table,
        when,
    } = cut
    else {
        return;
    };
    let stop = if hang {
        "SELECT (WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c) SELECT count(*) FROM c);"
    } else {
        "SELECT RAISE(ABORT, 'cut-here');"
    };
    let row = if delete { "OLD" } else { "NEW" };
    let when = when
        .replace("kind=", &format!("{row}.kind="))
        .replace("(json,", &format!("({row}.json,"));
    let ops: &[&str] = if delete {
        &["DELETE"]
    } else {
        &["INSERT", "UPDATE"]
    };
    for op in ops {
        world
            .db(on)
            .execute_batch(&format!(
                "CREATE TRIGGER cut_{op} BEFORE {op} ON {table} WHEN {when} BEGIN {stop} END;"
            ))
            .unwrap();
    }
}

fn untrigger(world: &World) {
    for i in 0..2 {
        world
            .db(i)
            .execute_batch("DROP TRIGGER IF EXISTS cut_INSERT; DROP TRIGGER IF EXISTS cut_UPDATE; DROP TRIGGER IF EXISTS cut_DELETE")
            .unwrap();
    }
}

/// Whether a write has held the store of `on` long enough to be the one that never ends.
async fn stuck(world: &World, on: usize) -> bool {
    let db = world.db(on);
    db.busy_timeout(Duration::ZERO).unwrap();
    for _ in 0..8 {
        if db.execute_batch("BEGIN IMMEDIATE; ROLLBACK").is_ok() {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    true
}

/// Ask with the cut in place, and kill the process that was in it.
async fn kill_at(world: &mut World, cut: At, victim: usize, target: Option<&str>, row: &str) {
    let ask = json!({"agent":"scout","project":project_of(world.a()).await,"place":target});
    let a_dir = world.dirs[0].path().to_path_buf();
    let b_dir = world.dirs[1].path().to_path_buf();
    let (mut a, mut b) = (None, None);
    if victim == 1 {
        world.b = None;
        let child = Child::start("b", &b_dir, &[]).await;
        let port = child.read("up").unwrap().parse().unwrap();
        world.proxy.to.store(port, Ordering::SeqCst);
        b = Some(child);
        link_up(world.a(), "vps").await;
    } else {
        world.a = None;
        let more = [
            ("ARK_MOVE_PORT", world.proxy.port.to_string()),
            ("ARK_MOVE_TOKEN", world.token.clone()),
            ("ARK_MOVE_ASK", ask.to_string()),
        ];
        a = Some(Child::start("a", &a_dir, &more).await);
    }
    match cut {
        At::Write { .. } => trigger(world, cut, true),
        At::Call { name, lose } => {
            let ask_b = lose;
            world.proxy.rule(move |body| match is_call(body, name) {
                true => Fate::Hang { ask: ask_b },
                false => Fate::Pass,
            });
        }
    }
    let met = world.proxy.met.load(Ordering::SeqCst);
    let asking = match &a {
        Some(child) => {
            std::fs::write(child.signals.path().join("go"), "").unwrap();
            None
        }
        None => {
            let host = world.a().clone();
            Some(tokio::spawn(async move {
                host.call("agent_move", ask).await.ok();
            }))
        }
    };
    let mut reached = false;
    for _ in 0..200 {
        reached = match cut {
            At::Write { on, .. } => stuck(world, on).await,
            At::Call { .. } => world.proxy.met.load(Ordering::SeqCst) > met,
        };
        if reached {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(reached, "{row}: the cut was never met");
    if let At::Call { lose: true, .. } = cut {
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    if let Some(child) = a {
        child.kill();
    }
    if let Some(child) = b {
        child.kill();
    }
    if let Some(asking) = asking {
        asking.abort();
    }
    world.proxy.always(&[], Fate::Pass);
    untrigger(world);
    if victim == 1 {
        // A stops too, so that what it does next is what a later ask does.
        world.a = None;
        world.open_b();
    }
}

/// One row: `scout` moves to B (or back), the move is cut, the person does `then`.
async fn one_row(back: bool, cut: At, kill: bool, then: Then) {
    let row = format!("back={back} kill={kill} {cut:?} {then:?}");
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    let target = (!back).then_some("vps");
    if back {
        world.to(Some("vps")).await.unwrap();
        world.check(&schedule, 1, &row);
    }
    if kill {
        let victim = match cut {
            At::Write { on, .. } => on,
            // The one that waits for the answer, or the one that would give it.
            At::Call { lose, .. } => usize::from(lose),
        };
        kill_at(&mut world, cut, victim, target, &row).await;
        // Before anything is started again, both stores hold the rules.
        world.check(&schedule, 1, &row);
        if then == Then::WayOut {
            // B does not answer while the person decides.
            world.proxy.rule(|body| match body.contains("agent_carry") {
                true => Fate::Cut,
                false => Fate::Pass,
            });
        }
        world.open_a("vps").await;
    } else {
        match cut {
            At::Write { .. } => trigger(&world, cut, false),
            At::Call { name, lose } => world.proxy.rule(move |body| match is_call(body, name) {
                true if lose => Fate::Lose,
                true => Fate::Cut,
                false => Fate::Pass,
            }),
        }
        let met = world.proxy.met.load(Ordering::SeqCst);
        let said = world.to(target).await;
        match cut {
            At::Write { .. } => assert!(
                said.as_ref().is_err_and(|e| e.contains("cut-here")) || !world.quiet(),
                "{row}: the cut was never met: {said:?}"
            ),
            At::Call { .. } => assert!(
                world.proxy.met.load(Ordering::SeqCst) > met,
                "{row}: the cut was never met: {said:?}"
            ),
        }
        world.check(&schedule, 1, &row);
        assert!(world.run_all().await <= 1, "{row}: after the cut");
    }

    let mut home = usize::from(!back);
    let mut target = target;
    if then == Then::WayOut {
        world.proxy.rule(|body| match body.contains("agent_carry") {
            true => Fate::Cut,
            false => Fate::Pass,
        });
        untrigger(&world);
        let mut taken = None;
        for _ in 0..5 {
            let Some((_, m)) = world.records(0, "agent_move").pop() else {
                break;
            };
            let use_here = m["step"] == "starting";
            let ask = if use_here {
                json!({"use_here": true})
            } else {
                json!({"cancel": true})
            };
            match world.ask("scout", ask).await {
                Ok(_) => {
                    taken = Some(use_here);
                    break;
                }
                // A retry in flight moved it past what the person saw.
                Err(e) if e.contains("look again") => {}
                Err(e) => panic!("{row}: no way out: {e}"),
            }
        }
        if let Some(use_here) = taken {
            assert!(
                world.records(0, "agent_move").is_empty(),
                "{row}: still waiting"
            );
            // Cancel puts it where it came from, "use it here" on this computer.
            home = if use_here { 0 } else { usize::from(back) };
            target = (home == 1).then_some("vps");
            // B may run its copy until it hears, which is what the person was told.
            let most = if use_here { 2 } else { 1 };
            world.check(&schedule, most, &row);
            assert!(World::run_on(world.a()).await <= 1, "{row}: here");
        }
    } else {
        untrigger(&world);
        world.check(&schedule, 1, &row);
    }

    world.proxy.heal();
    link_up(world.a(), "vps").await;
    let mut said = Ok(json!({}));
    for _ in 0..60 {
        said = world.to(target).await;
        if said.as_ref().is_ok_and(|s| s["waiting"].is_null()) && world.quiet() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        said.as_ref().is_ok_and(|s| s["waiting"].is_null()) && world.quiet(),
        "{row}: never ended: {said:?} {:?} {:?}",
        world.records(0, "agent_move"),
        world.records(0, "agent_owed")
    );
    world.check(&schedule, 1, &row);
    assert_eq!(world.runners(&schedule), [home], "{row}: who runs it");
    let has = world.has(home, "scout").expect("scout at home");
    assert!(!has.away && has.complete(&schedule), "{row}: {has:?}");
    if let Some(other) = world.has(1 - home, "scout") {
        assert!(
            other.unpaused.is_empty(),
            "{row}: a second copy that runs: {other:?}"
        );
    }
    assert_eq!(world.run_all().await, 1, "{row}: after it ended");
}

async fn table(back: bool, kill: bool) {
    let mut failed = Vec::new();
    let mut n = 0;
    for cut in cuts(back) {
        for then in [Then::Again, Then::WayOut] {
            n += 1;
            let row = std::panic::AssertUnwindSafe(one_row(back, cut, kill, then));
            if let Err(panic) = futures::FutureExt::catch_unwind(row).await {
                let said = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                failed.push(format!("{cut:?} {then:?}: {said}"));
            }
        }
    }
    println!("back={back} kill={kill}: {n} rows, {} failed", failed.len());
    assert!(
        failed.is_empty(),
        "{} of {n}:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_out_cut_by_an_error_at_each_write_and_call() {
    table(false, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_back_cut_by_an_error_at_each_write_and_call() {
    table(true, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_out_cut_by_killing_at_each_write_and_call() {
    table(false, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_back_cut_by_killing_at_each_write_and_call() {
    table(true, true).await;
}

/// An agent made on B in this project's replica there, as A sees it: B's row and record.
async fn spawn_there(world: &World, name: &str) -> (Value, Value) {
    resource_call(
        world.a(),
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"other"}}),
    )
    .await
    .unwrap();
    world.ask("other", json!({"place":"vps"})).await.unwrap();
    let anchor = row_of(
        &world.a().call("agents", json!({"all":true})).await.unwrap(),
        "other",
    )
    .unwrap();
    let mine = world
        .records(0, "orch_agent")
        .into_iter()
        .map(|(_, r)| r)
        .find(|r| r["name"] == name);
    let spec = mine.map_or(json!({"name": name}), |r| r["spec"].clone());
    let made = world
        .a()
        .call(
            "resource",
            json!({
                "ref": { "location": anchor["location"], "kind": "project", "id": "" },
                "operation": { "kind": "spawn_agent", "input": {"spec": spec} },
            }),
        )
        .await
        .unwrap();
    (anchor, made)
}

/// Asks until the move has ended.
async fn ended(world: &World, place: Option<&str>) {
    for _ in 0..80 {
        let said = world.to(place).await;
        if said.is_ok_and(|s| s["waiting"].is_null()) && world.quiet() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "never ended: {:?} {:?}",
        world.records(0, "agent_move"),
        world.records(0, "agent_owed")
    );
}

/// Nothing of a refused move is left, and `scout` still runs where it was.
async fn untouched(world: &World, schedule: &str) {
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert_eq!(world.runners(schedule), [0]);
    assert!(world.has(0, "scout").unwrap().complete(schedule));
    assert_eq!(World::run_on(world.a()).await, 1);
}

/// An older computer refuses the report by its name: the Usage page gets plain words, whether
/// the computer is linked (`unknown method`) or joined (its scope refuses).
#[tokio::test(flavor = "multi_thread")]
async fn a_held_chat_on_an_older_computer_asks_to_update_it_for_usage() {
    let world = World::new().await;
    world
        .a()
        .call("new_session", json!({ "place": "vps" }))
        .await
        .unwrap();
    for (refusal, words) in [
        (
            "unknown method `chat_plan_usage`",
            "vps runs an older version that cannot do this",
        ),
        (
            "`chat_plan_usage` is not open to the runtime this computer joined",
            "Update ARK on vps to do this from here",
        ),
    ] {
        world
            .proxy
            .rule(move |body| match body.contains("chat_plan_usage") {
                true => Fate::Answer(json!({"ok": false, "error": refusal})),
                false => Fate::Pass,
            });
        let said = world.a().call("plan_usage", json!({})).await.unwrap_err();
        assert_eq!(said.to_string(), words);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_is_refused_changes_nothing() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    for (call, answer, words) in [
        (
            "take",
            json!({"ok": false, "error": "unknown variant `agent_carry`"}),
            "Update ARK on vps",
        ),
        (
            "take",
            json!({"ok": true, "result": {"is": "refused", "why": "the disk there is full"}}),
            "On vps: the disk there is full",
        ),
    ] {
        world.proxy.rule(move |body| match is_call(body, call) {
            true => Fate::Answer(answer.clone()),
            false => Fate::Pass,
        });
        let said = world.to(Some("vps")).await.unwrap_err();
        assert!(said.contains(words), "{said}");
        world.proxy.heal();
        untouched(&world, &schedule).await;
    }

    // A schedule tied to something here cannot travel.
    // A run reads as over before its end is written, and that write would undo the edit below.
    until("the end of the last run to be written", async || {
        let (_, row) = world.records(0, "orch_schedule").remove(0);
        row["counted"] == row["last_task"]
    })
    .await;
    let store = ark_store::Store::open(world.dirs[0].path()).unwrap();
    let (id, mut row) = world.records(0, "orch_schedule").remove(0);
    let whole = row.clone();
    row["task"]["after"] = json!(["t-1"]);
    let project = world.scope_of(0, "orch_schedule", &id);
    store
        .put_record("orch_schedule", &id, &project, &row)
        .unwrap();
    let mut world = world;
    world.open_a("vps").await;
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(
        said.contains("\"report\"") && said.contains("wait for"),
        "{said}"
    );
    assert!(world.quiet());
    store
        .put_record("orch_schedule", &id, &project, &whole)
        .unwrap();
    world.open_a("vps").await;

    // The name is taken there.
    spawn_there(&world, "scout").await;
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(said.contains("On vps"), "{said}");
    assert!(world.quiet() && !world.has(0, "scout").unwrap().away);
    assert_eq!(World::run_on(world.a()).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_while_a_chat_turn_runs_is_refused() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    let sent = resource_call(
        world.a(),
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"stall it"}}),
    )
    .await
    .unwrap();
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(said.contains("is working"), "{said}");
    assert!(world.quiet() && world.records(0, "agent_away").is_empty());
    assert_eq!(world.runners(&schedule), [0]);
    let task = resource_call(
        world.a(),
        "project",
        "task",
        "",
        json!({"task": sent["task"]}),
    )
    .await
    .unwrap();
    assert_ne!(task["task"]["state"], "cancelled");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clicks_move_it_once_and_two_round_trips_lose_nothing() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    for _ in 0..2 {
        let (one, two) = tokio::join!(world.to(Some("vps")), world.to(Some("vps")));
        one.unwrap();
        two.unwrap();
        assert_eq!(world.runners(&schedule), [1]);
        assert!(world.has(1, "scout").unwrap().complete(&schedule));
        let rows = World::rows(world.a()).await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["place"], "vps", "{rows:?}");
        let (one, two) = tokio::join!(world.to(None), world.to(None));
        one.unwrap();
        two.unwrap();
        assert_eq!(world.runners(&schedule), [0]);
        assert!(world.has(0, "scout").unwrap().complete(&schedule));
    }
    assert!(world.quiet());
    assert_eq!(world.run_all().await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn use_it_here_is_said_until_the_other_computer_hears_it_even_under_a_new_name() {
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    // B takes it and starts it; A never hears.
    world.proxy.always(&["start"], Fate::Lose);
    assert_eq!(world.to(Some("vps")).await.unwrap()["waiting"], "vps");
    let rows = World::rows(world.a()).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["move"]["action"], "use_here", "{rows:?}");
    world.proxy.always(&["start", "stop"], Fate::Cut);
    world.ask("scout", json!({"use_here": true})).await.unwrap();
    let rows = World::rows(world.a()).await;
    let here = rows.iter().find(|r| r["place"].is_null()).expect("here");
    assert_eq!(here["also_on"], "vps", "{rows:?}");
    assert!(here["move"].is_null(), "{rows:?}");
    assert_eq!(world.runners(&schedule), [0, 1], "what the person was told");

    // The link is added again under another name.
    world.proxy.heal();
    world.open_a("nas").await;
    until("the stop to arrive", async || world.quiet()).await;
    assert_eq!(world.runners(&schedule), [0]);
    let there = world.has(1, "scout").expect("kept as an ordinary agent");
    assert!(!there.away && there.complete(&schedule), "{there:?}");
    let rows = World::rows(world.a()).await;
    assert!(rows.iter().all(|r| r["also_on"].is_null()), "{rows:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_moved_on_before_it_heard_is_said_until_dismissed() {
    let world = World::new().await;
    furnished(&world).await;
    world.proxy.always(&["start"], Fate::Lose);
    world.to(Some("vps")).await.unwrap();
    world.proxy.always(&["start", "stop"], Fate::Cut);
    world.ask("scout", json!({"use_here": true})).await.unwrap();
    // B moves its own copy further before it hears.
    let (_, record) = world
        .records(1, "orch_agent")
        .into_iter()
        .find(|(_, r)| r["name"] == "scout")
        .unwrap();
    let scope = record["scope"].as_str().unwrap();
    let mut world = world;
    world.b = None;
    let (project, _) = world.records(1, "orch_agent")[0]
        .0
        .split_once('/')
        .map(|(p, a)| (p.to_string(), a.to_string()))
        .unwrap();
    ark_store::Store::open(world.dirs[1].path())
        .unwrap()
        .put_record(
            "agent_away",
            scope,
            &project,
            &json!({"id":"onward","agent":"scout","project":project,"to":"nas","stay":"sealed"}),
        )
        .unwrap();
    world.open_b();
    world.proxy.heal();
    link_up(world.a(), "vps").await;
    // B answers that it cannot say: the line stays, however often it is listed.
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let rows = World::rows(world.a()).await;
        assert!(rows.iter().any(|r| r["also_on"] == "vps"), "{rows:?}");
    }
    world.ask("scout", json!({"dismiss": true})).await.unwrap();
    let rows = World::rows(world.a()).await;
    assert!(rows.iter().all(|r| r["also_on"].is_null()), "{rows:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_with_no_move_is_let_go_on_the_computer_that_holds_it() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    // Bringing it back, B holds it, and then A is gone for good.
    world.proxy.always(&["hold"], Fate::Lose);
    assert_eq!(world.to(None).await.unwrap()["waiting"], "vps");
    let mut world = world;
    world.a = None;
    let rows = World::rows(world.b()).await;
    assert_eq!(rows[0]["move"]["action"], "cancel", "{rows:?}");
    assert_eq!(world.runners(&schedule), Vec::<usize>::new());
    let project = rows[0]["project"].as_str().unwrap();
    world
        .b()
        .call(
            "agent_move",
            json!({"agent":"scout","project":project,"cancel":true}),
        )
        .await
        .unwrap();
    assert_eq!(world.runners(&schedule), [1]);
    assert_eq!(World::run_on(world.b()).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_on_a_computer_that_is_gone_is_taken_off_the_list() {
    let mut world = World::new().await;
    furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    world.b = None;
    let project = project_of(world.a()).await;
    until("the link to fail", async || {
        world.a().links().state("vps") != Some(ark_interact::links::State::Ok)
    })
    .await;
    world
        .a()
        .call(
            "agent_end",
            json!({"agent":"scout","project":project,"forget":true}),
        )
        .await
        .unwrap();
    assert!(World::rows(world.a()).await.is_empty());
    assert!(world.records(0, "placed_agent").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_an_older_ark_left_half_done_ends_nobody() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    let project = project_of(world.a()).await;
    // As ARK 0.76.2 could leave it: on both computers, and placed here.
    let (anchor, there) = spawn_there(&world, "scout").await;
    ark_store::Store::open(world.dirs[0].path())
        .unwrap()
        .put_record(
            "placed_agent",
            &format!("{project}:scout"),
            &project,
            &json!({
                "project": project, "place": "vps", "session": anchor["session"],
                "record": there, "folder": null, "own_folder": false,
            }),
        )
        .unwrap();
    world.to(Some("vps")).await.unwrap();
    let said = world.to(None).await.unwrap_err();
    assert!(
        said.contains("another agent") && !said.contains("there"),
        "{said}"
    );
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert!(world.has(0, "scout").unwrap().complete(&schedule));
    assert!(world.has(1, "scout").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_to_a_full_computer_is_refused() {
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    let project = project_of(world.a()).await;
    resource_call(
        world.a(),
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"other"}}),
    )
    .await
    .unwrap();
    let daily = json!({ "at": "09:00", "days": ["weekdays"], "tz": "UTC" });
    world
        .a()
        .call(
            "folder_schedule",
            json!({"project": project, "op": "set", "input": {"agent": "other", "objective": "report", "when": daily}}),
        )
        .await
        .unwrap();
    world.ask("other", json!({"place":"vps"})).await.unwrap();
    world.b = None;
    let (id, row) = world
        .records(1, "orch_schedule")
        .into_iter()
        .find(|(_, s)| s["agent"] == "other")
        .unwrap();
    let there = world.scope_of(1, "orch_schedule", &id);
    let store = ark_store::Store::open(world.dirs[1].path()).unwrap();
    for n in 0..49 {
        let mut copy = row.clone();
        let name = format!("filler-{n}");
        copy["id"] = json!(name);
        store
            .put_record("orch_schedule", &name, &there, &copy)
            .unwrap();
    }
    world.open_b();
    link_up(world.a(), "vps").await;
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(said.contains("no room"), "{said}");
    assert!(world.records(0, "agent_move").is_empty());
    assert!(!world.has(0, "scout").unwrap().away);
    assert_eq!(world.runners(&schedule), [0]);
}

/// Changes a stored record of computer `i` and starts that computer again.
async fn rewrite(
    world: &mut World,
    i: usize,
    kind: &str,
    agent: &str,
    change: impl Fn(&mut Value),
) {
    let (id, mut row) = world
        .records(i, kind)
        .into_iter()
        .find(|(_, r)| r["name"] == agent || r["agent"] == agent)
        .unwrap();
    let scope = world.scope_of(i, kind, &id);
    change(&mut row);
    if i == 0 {
        world.a = None;
    } else {
        world.b = None;
    }
    ark_store::Store::open(world.dirs[i].path())
        .unwrap()
        .put_record(kind, &id, &scope, &row)
        .unwrap();
    if i == 0 {
        world.open_a("vps").await;
    } else {
        world.open_b();
        link_up(world.a(), "vps").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_arrived_from_a_computer_that_is_gone_can_be_used_where_it_is() {
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    // B saves it; A seals its copy and is lost before B hears `start`.
    world.proxy.always(&["start"], Fate::Cut);
    assert_eq!(world.to(Some("vps")).await.unwrap()["waiting"], "vps");
    world.a = None;
    let rows = World::rows(world.b()).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["move"]["action"], "use_here", "{rows:?}");
    assert!(rows[0]["move"]["on"]
        .as_str()
        .is_some_and(|n| !n.is_empty()));
    let project = rows[0]["project"].as_str().unwrap();
    world
        .b()
        .call(
            "agent_move",
            json!({"agent":"scout","project":project,"use_here":true}),
        )
        .await
        .unwrap();
    assert_eq!(world.runners(&schedule), [1]);
    assert!(world.has(1, "scout").unwrap().complete(&schedule));
    assert_eq!(World::run_on(world.b()).await, 1);
    let rows = World::rows(world.b()).await;
    assert!(rows.len() == 1 && rows[0]["move"].is_null(), "{rows:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_way_out_stays_when_the_computer_is_removed() {
    for (cut, ask) in [
        ("start", json!({"use_here": true})),
        ("take", json!({"cancel": true})),
    ] {
        let mut world = World::new().await;
        let schedule = furnished(&world).await;
        world.a = None;
        let dir = world.dirs[0].path().into();
        world.a = Some(Up::a_keeping(dir, world.proxy.port, world.token.clone()));
        link_up(world.a(), "vps").await;
        world.proxy.rule(move |body| match is_call(body, cut) {
            true => Fate::Cut,
            false => Fate::Pass,
        });
        assert_eq!(world.to(Some("vps")).await.unwrap()["waiting"], "vps");
        world
            .a()
            .call("computer_remove", json!({"name":"vps","here_only":true}))
            .await
            .unwrap();
        world.ask("scout", ask).await.expect(cut);
        assert_eq!(world.runners(&schedule), [0], "{cut}");
        assert_eq!(World::run_on(world.a()).await, 1, "{cut}");
        // The line about that computer goes with it.
        let rows = World::rows(world.a()).await;
        assert!(rows.len() == 1 && rows[0]["also_on"].is_null(), "{rows:?}");
        assert!(rows[0]["move"].is_null(), "{rows:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_the_other_computer_lacks_refuses_the_way_out_only() {
    fake_ollama();
    for (model, words) in [
        ("ollama:no-such-model:1b", "ollama no-such-model 1b"),
        ("nowhere:big", "nowhere big"),
        ("agent:nowhere:small", "nowhere small"),
    ] {
        let mut world = World::new().await;
        let schedule = furnished(&world).await;
        let lacking = |r: &mut Value| r["spec"]["model"] = json!(model);
        rewrite(&mut world, 0, "orch_agent", "scout", lacking).await;
        let said = world.to(Some("vps")).await.unwrap_err();
        assert!(said.contains("On vps") && said.contains(words), "{said}");
        assert!(!said.contains("agent:"), "{said}");
        assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
        assert_eq!(world.runners(&schedule), [0]);

        let plain = |r: &mut Value| r["spec"]["model"] = Value::Null;
        rewrite(&mut world, 0, "orch_agent", "scout", plain).await;
        world.to(Some("vps")).await.unwrap();
        rewrite(&mut world, 1, "orch_agent", "scout", lacking).await;
        // It comes home with it all the same: that computer may be going away.
        world.to(None).await.unwrap();
        assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
        assert_eq!(world.runners(&schedule), [0], "{words}");
        let records = world.records(0, "orch_agent");
        assert_eq!(records[0].1["spec"]["model"], model, "{records:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_the_other_computer_lacks_refuses_the_move_back() {
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    rewrite(&mut world, 1, "orch_agent", "scout", |r| {
        r["spec"]["profile_name"] = json!("only-there")
    })
    .await;
    let said = world.to(None).await.unwrap_err();
    assert!(said.contains("no profile"), "{said}");
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert_eq!(world.runners(&schedule), [1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_allowed_for_an_agent_is_not_given_to_another_of_its_name() {
    let world = World::new().await;
    furnished(&world).await;
    let project = project_of(world.a()).await;
    let allow = |world: &World, i: usize, project: &str| {
        let class = "vault-sign-in:example.com@agent:scout";
        ark_store::Store::open(world.dirs[i].path())
            .unwrap()
            .put_record(
                "approval_grant",
                &format!("{project}/{class}"),
                project,
                &json!({"class":class,"action":"sign in","preview":"","granted_at":"2026-12-29T00:00:00Z"}),
            )
            .unwrap();
    };
    let granted = |world: &World, i: usize| world.records(i, "approval_grant").len();
    allow(&world, 0, &project);
    world.to(Some("vps")).await.unwrap();
    // The same agent coming back keeps what it was allowed.
    world.to(None).await.unwrap();
    assert_eq!(granted(&world, 0), 1);
    world.to(Some("vps")).await.unwrap();
    // Taken off the list here, and a new one of its name is made.
    world
        .a()
        .call(
            "agent_end",
            json!({"agent":"scout","project":project,"forget":true}),
        )
        .await
        .unwrap();
    resource_call(
        world.a(),
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    assert_eq!(granted(&world, 0), 0, "asked again");

    // Another computer's scout arrives where one of that name was allowed.
    let world = World::new().await;
    furnished(&world).await;
    let (_, there) = spawn_there(&world, "scout").await;
    let there = there["project"].as_str().unwrap().to_string();
    let location = row_of(
        &world.a().call("agents", json!({"all":true})).await.unwrap(),
        "other",
    )
    .unwrap()["location"]
        .clone();
    world
        .a()
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": "terminate_agent", "input": {"agent": "scout"} },
            }),
        )
        .await
        .unwrap();
    allow(&world, 1, &there);
    world.to(Some("vps")).await.unwrap();
    assert_eq!(granted(&world, 1), 0, "asked again there");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sealed_copy_is_replaced_only_by_the_agent_it_became() {
    let mut world = World::new().await;
    furnished(&world).await;
    spawn_there(&world, "scout").await;
    // B's own scout went on to a third computer and is not deleted yet.
    let (_, record) = world
        .records(1, "orch_agent")
        .into_iter()
        .find(|(_, r)| r["name"] == "scout")
        .unwrap();
    let project = record["project"].as_str().unwrap().to_string();
    world.b = None;
    ark_store::Store::open(world.dirs[1].path())
        .unwrap()
        .put_record(
            "agent_away",
            record["scope"].as_str().unwrap(),
            &project,
            &json!({"id":"onward","agent":"scout","project":project,"to":"nas","stay":"sealed"}),
        )
        .unwrap();
    world.open_b();
    link_up(world.a(), "vps").await;
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(said.contains("another agent"), "{said}");
    assert!(world.quiet() && !world.records(1, "agent_away").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_id_kept_there_for_another_agent_is_not_overwritten() {
    for kind in ["orch_schedule", "project_memory"] {
        let mut world = World::new().await;
        let schedule = furnished(&world).await;
        spawn_there(&world, "keeper").await;
        let (_, keeper) = world
            .records(1, "orch_agent")
            .into_iter()
            .find(|(_, r)| r["name"] == "keeper")
            .unwrap();
        let (id, mut row) = world.records(0, kind).remove(0);
        let scope = if kind == "orch_schedule" {
            row["agent"] = json!("keeper");
            row["project"] = keeper["project"].clone();
            keeper["project"].clone()
        } else {
            row["project"] = keeper["scope"].clone();
            keeper["scope"].clone()
        };
        world.b = None;
        ark_store::Store::open(world.dirs[1].path())
            .unwrap()
            .put_record(kind, &id, scope.as_str().unwrap(), &row)
            .unwrap();
        world.open_b();
        link_up(world.a(), "vps").await;
        let said = world.to(Some("vps")).await.unwrap_err();
        assert!(said.contains("On vps"), "{kind}: {said}");
        assert!(world.quiet());
        assert_eq!(world.runners(&schedule), [0]);
        let kept = world.records(1, kind).into_iter().find(|(k, _)| *k == id);
        assert_eq!(kept.unwrap().1, row, "{kind}");
    }
}

/// Makes one call of a move on B, through a chat A holds there.
async fn carried(world: &World, location: &Value, call: Value) -> Value {
    world
        .a()
        .call(
            "resource",
            json!({
                "ref": { "location": location, "kind": "project", "id": "" },
                "operation": { "kind": "agent_carry", "input": call },
            }),
        )
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_that_arrives_after_its_release_is_refused() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    let location = World::rows(world.a()).await[0]["location"].clone();
    carried(
        &world,
        &location,
        json!({"call":"release","id":"late","agent":"scout"}),
    )
    .await;
    let said = carried(
        &world,
        &location,
        json!({"call":"hold","id":"late","agent":"scout","to":"laptop","runtime":""}),
    )
    .await;
    assert_eq!(said["is"], "refused", "{said}");
    assert_eq!(world.runners(&schedule), [1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_ark_is_refused_before_anything_is_copied() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    let before = world.b().call("projects", json!({})).await.unwrap();
    world.proxy.rule(|body| match body.contains(r#""hello""#) {
        true => Fate::Answer(json!({"ok": true, "result": {}})),
        false => Fate::Pass,
    });
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(said.contains("Update ARK on vps"), "{said}");
    assert!(world.proxy.met.load(Ordering::SeqCst) > 0);
    assert_eq!(world.b().call("projects", json!({})).await.unwrap(), before);
    assert!(world.quiet());
    assert_eq!(world.runners(&schedule), [0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_from_one_computer_to_another_goes_through_this_one() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    let said = world.to(Some("lab")).await.unwrap_err();
    assert!(said.contains("bring it here first"), "{said}");
    assert!(world.quiet());
    assert_eq!(world.runners(&schedule), [1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_start_is_said_on_the_row() {
    let world = World::new().await;
    furnished(&world).await;
    world.proxy.always(
        &["start"],
        Fate::Answer(
            json!({"ok": true, "result": {"is": "refused", "why": "the disk there is full"}}),
        ),
    );
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(said.contains("the disk there is full"), "{said}");
    let rows = World::rows(world.a()).await;
    assert_eq!(
        rows[0]["move"]["why"], "On vps: the disk there is full",
        "{rows:?}"
    );
    assert_eq!(rows[0]["move"]["action"], "use_here", "{rows:?}");
    // It stops answering: nothing is known of a reason any more.
    world.proxy.always(&["start"], Fate::Cut);
    assert_eq!(world.to(Some("vps")).await.unwrap()["waiting"], "vps");
    let rows = World::rows(world.a()).await;
    assert!(rows[0]["move"]["why"].is_null(), "{rows:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_with_a_budgeted_schedule_moves_the_budget_too() {
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    rewrite(&mut world, 0, "orch_schedule", "scout", |s| {
        s["task"]["budget"] = json!({"max_tokens": 1000, "timeout_secs": 60})
    })
    .await;
    world.to(Some("vps")).await.unwrap();
    assert_eq!(world.runners(&schedule), [1]);
    let there = world.records(1, "orch_schedule").remove(0).1;
    assert_eq!(there["task"]["budget"]["max_tokens"], 1000, "{there}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_waits_is_tried_again_only_after_a_pause() {
    let world = World::new().await;
    furnished(&world).await;
    let tries = Arc::new(AtomicUsize::new(0));
    for (call, ask) in [
        ("take", json!({ "place": "vps" })),
        // A call owed after a move ended.
        ("stop", json!({ "cancel": true })),
    ] {
        let count = tries.clone();
        world.proxy.rule(move |body| {
            if is_call(body, call) {
                count.fetch_add(1, Ordering::SeqCst);
                return Fate::Cut;
            }
            match call == "stop" && is_call(body, "take") {
                true => Fate::Cut,
                false => Fate::Pass,
            }
        });
        world.ask("scout", ask).await.unwrap();
        tries.store(0, Ordering::SeqCst);
        let mut events = world.a().subscribe();
        tokio::time::sleep(Duration::from_secs(3)).await;
        let tried = tries.load(Ordering::SeqCst);
        assert!(tried <= 2, "{call}: tried {tried} times");
        let mut told = 0;
        while let Ok(event) = events.try_recv() {
            told += usize::from(event["kind"] == "attention");
        }
        assert_eq!(told, 0, "{call}: nothing a person sees changed");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_agent_is_made_under_the_name_of_one_placed_elsewhere() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    let make = || {
        resource_call(
            world.a(),
            "project",
            "spawn_agent",
            "",
            json!({"spec":{"name":"scout"}}),
        )
    };
    world.to(Some("vps")).await.unwrap();
    let said = make().await.unwrap_err().to_string();
    assert!(said.contains("scout") && said.contains("vps"), "{said}");
    // The return waits at the seal.
    world.proxy.always(&["seal"], Fate::Cut);
    assert_eq!(world.to(None).await.unwrap()["waiting"], "vps");
    make().await.unwrap_err();
    world.proxy.heal();
    ended(&world, None).await;
    assert_eq!(world.runners(&schedule), [0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_return_whose_start_is_refused_wakes_the_other_copy() {
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    world.proxy.always(&["seal"], Fate::Cut);
    assert_eq!(world.to(None).await.unwrap()["waiting"], "vps");
    // What it needs is gone here before it starts.
    let (id, mut row) = world
        .records(0, "agent_arrival")
        .into_iter()
        .find(|(_, r)| r["is"] == "asleep")
        .unwrap();
    let scope = world.scope_of(0, "agent_arrival", &id);
    row["bundle"]["spec"]["profile_name"] = json!("gone");
    world.a = None;
    ark_store::Store::open(world.dirs[0].path())
        .unwrap()
        .put_record("agent_arrival", &id, &scope, &row)
        .unwrap();
    world.proxy.heal();
    world.open_a("vps").await;
    until("the move to be given up", async || world.quiet()).await;
    assert_eq!(world.runners(&schedule), [1]);
    assert!(world.has(1, "scout").unwrap().complete(&schedule));
    let rows = World::rows(world.a()).await;
    assert!(rows.len() == 1 && rows[0]["place"] == "vps", "{rows:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_agent_arrives_paused() {
    let world = World::new().await;
    furnished(&world).await;
    let pause = |host: &Arc<Host>, location: Value| {
        let host = host.clone();
        async move {
            host.call(
                "resource",
                json!({
                    "ref": { "location": location, "kind": "project", "id": "" },
                    "operation": { "kind": "suspend_agent", "input": {"agent": "scout"} },
                }),
            )
            .await
        }
    };
    let state = |i: usize| {
        let records = world.records(i, "orch_agent").into_iter();
        records
            .map(|(_, r)| r)
            .find(|r| r["name"] == "scout" && r["state"] != "terminated")
            .map(|r| r["state"].clone())
    };
    resource_call(
        world.a(),
        "project",
        "suspend_agent",
        "",
        json!({"agent":"scout"}),
    )
    .await
    .unwrap();
    world.to(Some("vps")).await.unwrap();
    assert_eq!(state(1), Some(json!("suspended")));
    world.to(None).await.unwrap();
    assert_eq!(state(0), Some(json!("suspended")));
    // While it is on its way, what travels is settled: it is not paused then.
    resource_call(
        world.a(),
        "project",
        "resume_agent",
        "",
        json!({"agent":"scout"}),
    )
    .await
    .unwrap();
    world.proxy.always(&["take"], Fate::Cut);
    world.to(Some("vps")).await.unwrap();
    let location = World::rows(world.a()).await[0]["location"].clone();
    let said = match location.is_null() {
        true => resource_call(
            world.a(),
            "project",
            "suspend_agent",
            "",
            json!({"agent":"scout"}),
        )
        .await
        .map_err(|e| e.to_string()),
        false => pause(world.a(), location).await.map_err(|e| e.to_string()),
    };
    assert!(said.unwrap_err().contains("being moved"));
    let resumed = resource_call(
        world.a(),
        "project",
        "resume_agent",
        "",
        json!({"agent":"scout"}),
    )
    .await;
    assert!(resumed.unwrap_err().to_string().contains("being moved"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_programs_schedule_keeps_a_chat_of_its_own() {
    let mut world = World::new().await;
    let schedule = furnished(&world).await;
    // The person's chat does not ask; the program's does.
    let record = world.records(0, "orch_agent").remove(0).1;
    let scope = ark_sdk::prelude::ark_core::ProjectId(record["scope"].as_str().unwrap().into());
    let main = record["session"].as_str().unwrap().to_string();
    let program = ark_sdk::prelude::ark_core::SessionId::new().to_string();
    world.a = None;
    let store = ark_store::Store::open(world.dirs[0].path()).unwrap();
    let mut session = store.get_session(&main).unwrap().unwrap();
    session["execution_mode"] = json!("auto");
    store.put_session(&main, &scope, &session).unwrap();
    session["id"] = json!(program);
    session["execution_mode"] = json!("manual");
    store.put_session(&program, &scope, &session).unwrap();
    drop(store);
    world.open_a("vps").await;
    rewrite(&mut world, 0, "orch_schedule", "scout", |s| {
        s["task"]["outside"] = json!("Zed");
        s["task"]["report_to"] = json!(program);
    })
    .await;
    for (place, on) in [(Some("vps"), 1), (None, 0)] {
        world.to(place).await.unwrap();
        assert_eq!(world.runners(&schedule), [on]);
        let store = ark_store::Store::open(world.dirs[on].path()).unwrap();
        let mode = |chat: &str| store.get_session(chat).unwrap().unwrap()["execution_mode"].clone();
        let agent = world.has(on, "scout").unwrap();
        assert_eq!(agent.mode.as_deref(), Some("auto"), "{on}");
        let task = world
            .records(on, "orch_schedule")
            .into_iter()
            .find(|(k, _)| *k == schedule)
            .unwrap()
            .1["task"]
            .clone();
        let chat = task["report_to"].as_str().unwrap();
        let record = world.records(on, "orch_agent");
        assert!(record.iter().all(|(_, r)| r["session"] != chat), "{task}");
        assert_eq!(mode(chat), "manual", "{on}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_does_not_move_again_while_the_other_computer_has_not_heard() {
    let world = World::new().await;
    let schedule = furnished(&world).await;
    world.proxy.always(&["start"], Fate::Cut);
    world.to(Some("vps")).await.unwrap();
    world.proxy.always(&["start", "stop"], Fate::Cut);
    world.ask("scout", json!({"use_here": true})).await.unwrap();
    world.proxy.always(&["stop"], Fate::Cut);
    let said = world.to(Some("vps")).await.unwrap_err();
    assert!(said.contains("vps"), "{said}");
    assert!(world.records(0, "agent_move").is_empty());
    assert_eq!(world.runners(&schedule), [0], "as before");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_is_not_given_to_another_computer_that_took_the_name() {
    let mut world = World::new().await;
    furnished(&world).await;
    world.proxy.always(&["start"], Fate::Lose);
    world.to(Some("vps")).await.unwrap();
    world.proxy.always(&["start", "stop"], Fate::Cut);
    world.ask("scout", json!({"use_here": true})).await.unwrap();
    // Another computer is linked under the name.
    let other = tempfile::tempdir().unwrap();
    world.token = Tokens::in_store(other.path()).create("laptop").unwrap();
    let third = Up::b(other.path().into());
    world.proxy.heal();
    world.proxy.to.store(third.port, Ordering::SeqCst);
    // The chat the calls went through is deleted meanwhile.
    let (_, owed) = world.records(0, "agent_owed").remove(0);
    world.a = None;
    ark_store::Store::open(world.dirs[0].path())
        .unwrap()
        .delete_record("held_chat", owed["at"]["session"].as_str().unwrap())
        .unwrap();
    world.open_a("vps").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(world.records(0, "agent_owed").len(), 1, "still owed");
    let projects = third.host.call("projects", json!({})).await.unwrap();
    let db = rusqlite::Connection::open(other.path().join("meta.db")).unwrap();
    let arrived: u64 = db
        .query_row(
            "SELECT count(*) FROM records WHERE kind='agent_arrival'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(arrived, 0, "{projects}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_arrived_asleep_is_named_as_the_person_named_it() {
    let mut world = World::new().await;
    furnished(&world).await;
    world.proxy.always(&["start"], Fate::Cut);
    world.to(Some("vps")).await.unwrap();
    world.a = None;
    // The computer it came from, served, and linked there as "Study".
    let dir = world.dirs[0].path().to_path_buf();
    let token = Tokens::in_store(&dir).create("vps").unwrap();
    let from = Up::b(dir);
    world.b = None;
    let (dir, port) = (world.dirs[1].path().to_path_buf(), from.port);
    let b = Up::a(dir, "Study", port, token);
    link_up(&b.host, "Study").await;
    until("the row to name it", async || {
        World::rows(&b.host).await[0]["move"]["on"] == "Study"
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_is_free_again_once_the_agent_ended_over_there() {
    let world = World::new().await;
    furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    let there = world.records(1, "orch_agent")[0].1["project"].clone();
    let over_there = async |method: &str| {
        world
            .b()
            .call(method, json!({"agent":"scout","project":there}))
            .await
            .unwrap()
    };
    // Deleted in that computer's own window, which this one comes to see.
    over_there("agent_end").await;
    until("its row to go", async || {
        World::rows(world.a()).await.is_empty()
    })
    .await;
    resource_call(
        world.a(),
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    // The old one comes back over there: here there is still one.
    over_there("agent_restore").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    // What that computer lists as its own is another project's row.
    let mine = json!(project_of(world.a()).await);
    let rows = World::rows(world.a()).await;
    let here: Vec<_> = rows.iter().filter(|r| r["project"] == mine).collect();
    assert!(here.len() == 1 && here[0]["place"].is_null(), "{rows:?}");
    over_there("agent_end").await;
    world.to(Some("vps")).await.unwrap();
    let rows = World::rows(world.a()).await;
    let placed = |r: &&Value| r["project"] == mine && r["place"] == "vps";
    assert_eq!(rows.iter().filter(placed).count(), 1, "{rows:?}");
    assert!(rows.iter().all(|r| !r["place"].is_null()), "{rows:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delete_is_not_undone_while_another_of_the_name_lives_here() {
    let world = World::new().await;
    furnished(&world).await;
    world.to(Some("vps")).await.unwrap();
    let project = project_of(world.a()).await;
    let scout = json!({"agent":"scout","project":project});
    world.a().call("agent_end", scout.clone()).await.unwrap();
    resource_call(
        world.a(),
        "project",
        "spawn_agent",
        "",
        json!({"spec":{"name":"scout"}}),
    )
    .await
    .unwrap();
    let said = world.a().call("agent_restore", scout).await.unwrap_err();
    assert!(said.to_string().contains("scout"), "{said:#}");
    let rows = World::rows(world.a()).await;
    assert!(rows.len() == 1 && rows[0]["place"].is_null(), "{rows:?}");
    assert!(world.has(1, "scout").is_none());
}

// ---- "Keep agents on: <computer>" ----

async fn keep_on(world: &World, place: Value) {
    let said = world
        .a()
        .call("home_computer", json!({ "place": place }))
        .await;
    said.unwrap();
}

async fn make(world: &World, spec: Value) {
    resource_call(
        world.a(),
        "project",
        "spawn_agent",
        "",
        json!({ "spec": spec }),
    )
    .await
    .unwrap();
}

async fn lives_there(world: &World) {
    until("scout to move to the other computer", async || {
        world.quiet()
            && World::rows(world.a())
                .await
                .iter()
                .any(|r| r["place"] == "vps")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_agent_and_its_schedule_go_to_the_chosen_computer() {
    let world = World::new().await;
    keep_on(&world, json!("vps")).await;
    let said = world.a().call("computers", json!({})).await.unwrap();
    assert_eq!(said["home"], "vps");
    let schedule = furnished(&world).await;
    lives_there(&world).await;
    assert_eq!(world.runners(&schedule), [1]);

    // Brought back by the person, it is not sent away again.
    ended(&world, None).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(world.runners(&schedule), [0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_made_while_the_chosen_computer_is_away_moves_when_it_answers() {
    let mut world = World::new().await;
    keep_on(&world, json!("vps")).await;
    world.b = None;
    make(&world, json!({ "name": "scout" })).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert!(world.has(0, "scout").is_some_and(|h| !h.away));

    world.open_b();
    lives_there(&world).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_needs_this_screen_or_was_made_before_stays() {
    let world = World::new().await;
    make(&world, json!({ "name": "old" })).await;
    keep_on(&world, json!("vps")).await;
    make(
        &world,
        json!({ "name": "clicker", "tools": ["computer.click"] }),
    )
    .await;
    make(&world, json!({ "name": "scout" })).await;
    lives_there(&world).await;
    let rows = world.a().call("agents", json!({"all":true})).await.unwrap();
    for name in ["old", "clicker"] {
        assert!(row_of(&rows, name).unwrap()["place"].is_null(), "{rows}");
    }
    // Only the one tied here has a reason: "old" was made before the choice.
    let stays = stays(&world).await;
    let clicker = [(json!("clicker"), json!("Uses this computer's screen"))];
    assert_eq!(stays, clicker);
}

/// Who the choice says stays here, and why.
async fn stays(world: &World) -> Vec<(Value, Value)> {
    let said = world.a().call("computers", json!({})).await.unwrap();
    let rows = said["stays"].as_array().unwrap();
    rows.iter()
        .map(|r| (r["agent"].clone(), r["why"].clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_says_why_an_agent_stays_until_the_choice_changes() {
    let mut world = World::new().await;
    make(&world, json!({ "name": "scout" })).await;
    let lacking = |r: &mut Value| r["spec"]["model"] = json!("ollama:no-such-model:1b");
    rewrite(&mut world, 0, "orch_agent", "scout", lacking).await;
    keep_all_on(&world).await;
    until("the refusal to be said", async || {
        !stays(&world).await.is_empty()
    })
    .await;
    let said = stays(&world).await;
    let why = said[0].1.as_str().unwrap();
    assert!(why.contains("ollama no-such-model 1b"), "{said:?}");

    keep_on(&world, Value::Null).await;
    assert_eq!(stays(&world).await, []);
}

async fn keep_all_on(world: &World) -> Value {
    let all = json!({ "place": "vps", "all": true });
    world.a().call("home_computer", all).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agents_made_before_the_choice_go_when_the_person_says_all() {
    let world = World::new().await;
    make(&world, json!({ "name": "scout" })).await;
    tokio::time::sleep(Duration::from_millis(10)).await;
    keep_on(&world, json!("vps")).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert!(world.has(0, "scout").is_some_and(|h| !h.away));
    let said = world.a().call("computers", json!({})).await.unwrap();
    assert_eq!(said["here"], 1);

    assert_eq!(keep_all_on(&world).await["here"], 0);
    lives_there(&world).await;

    // Brought back by the person, it stays, and is not offered again.
    ended(&world, None).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert!(world.has(0, "scout").is_some_and(|h| !h.away));
    let said = world.a().call("computers", json!({})).await.unwrap();
    assert_eq!(said["here"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_working_agent_made_before_the_choice_goes_after_its_task_ends() {
    let world = World::new().await;
    make(&world, json!({ "name": "scout" })).await;
    resource_call(
        world.a(),
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"stall it"}}),
    )
    .await
    .unwrap();
    keep_all_on(&world).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert_eq!(stays(&world).await, [], "waiting to be idle is no reason");
    assert!(world.has(0, "scout").is_some_and(|h| !h.away));

    lives_there(&world).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_working_when_the_chosen_computer_answers_moves_after_its_task_ends() {
    let mut world = World::new().await;
    keep_on(&world, json!("vps")).await;
    world.b = None;
    make(&world, json!({ "name": "scout" })).await;
    resource_call(
        world.a(),
        "project",
        "submit_task",
        "",
        json!({"agent":"scout","task":{"objective":"stall it"}}),
    )
    .await
    .unwrap();
    world.open_b();
    // The task holds for ten seconds: the computer answers and the agent still stays.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(world.quiet(), "{:?}", world.records(0, "agent_move"));
    assert!(world.has(0, "scout").is_some_and(|h| !h.away));

    lives_there(&world).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_with_a_folder_of_its_own_stays_with_its_files() {
    let world = World::new().await;
    let folder = tempfile::tempdir().unwrap();
    make(&world, json!({ "name": "digger" })).await;
    let own =
        json!({ "agent": "digger", "project": project_of(world.a()).await, "path": folder.path() });
    world.a().call("agent_folder", own).await.unwrap();
    make(&world, json!({ "name": "scout" })).await;
    tokio::time::sleep(Duration::from_millis(10)).await;
    keep_on(&world, json!("vps")).await;
    let said = world.a().call("computers", json!({})).await.unwrap();
    assert_eq!(said["here"], 1, "only the one that can go is offered");
    let digger = [(json!("digger"), json!("Has its own folder"))];
    assert_eq!(stays(&world).await, digger);

    keep_all_on(&world).await;
    lives_there(&world).await;
    let rows = world
        .a()
        .call("agents", json!({ "all": true }))
        .await
        .unwrap();
    assert!(
        row_of(&rows, "digger").unwrap()["place"].is_null(),
        "{rows}"
    );
}
