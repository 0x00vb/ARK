//! Real processes through `/bin/sh`: ready, ended, stopped with their children, the same
//! command once, the limit, a missing program, and the sweep after a crash.

#![cfg(unix)]

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use ark_proc::{Event, Processes, Refused, Shell, Start, State};

fn env_with(path: &str) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> =
        std::env::vars_os().filter(|(k, _)| k != "PATH").collect();
    env.push(("PATH".into(), path.into()));
    env
}

fn service(dir: &Path) -> Processes {
    let path = std::env::var("PATH").unwrap_or_default();
    Processes::with_shell(dir.join("store"), Shell::fixed("/bin/sh", env_with(&path))).unwrap()
}

fn start(cmd: &str) -> Start {
    Start {
        command: cmd.into(),
        ..Start::default()
    }
}

fn has_python() -> bool {
    std::process::Command::new("python3")
        .arg("-V")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn group_alive(pgid: u32) -> bool {
    std::process::Command::new("pgrep")
        .args(["-g", &pgid.to_string()])
        .output()
        .is_ok_and(|o| !o.stdout.is_empty())
}

#[tokio::test]
async fn a_server_is_ready_at_the_address_it_prints_and_its_page_opens() {
    if !has_python() {
        eprintln!("skipped: no python3");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let mut events = p.subscribe();
    let req = Start {
        command: "python3 -u -m http.server 0 --bind 127.0.0.1".into(),
        open: Some("/home".into()),
        ..Start::default()
    };
    let started = p.start(dir.path(), &req).await.unwrap();
    let now = p
        .settle(&started.id, Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(now.state, State::Ready, "{:?}", p.output(&started.id, 2000));
    let url = now.url.clone().unwrap();
    assert!(url.starts_with("http://localhost:"), "{url}");

    let mut opened = None;
    while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await {
        if let Event::Changed { open: Some(o), .. } = ev {
            opened = Some(o);
            break;
        }
    }
    assert_eq!(opened.unwrap(), format!("{}home", url));
    p.stop(&started.id).await;
}

#[tokio::test]
async fn a_port_the_agent_names_makes_it_ready_when_nothing_is_printed() {
    if !has_python() {
        eprintln!("skipped: no python3");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let port = free_port();
    let req = Start {
        command: format!(
            "python3 -c \"import socket,time;s=socket.socket();s.bind(('127.0.0.1',{port}));s.listen();time.sleep(60)\""
        ),
        port: Some(port),
        ..Start::default()
    };
    let started = p.start(dir.path(), &req).await.unwrap();
    let now = p
        .settle(&started.id, Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(now.state, State::Ready);
    assert_eq!(
        now.url.as_deref(),
        Some(format!("http://localhost:{port}/").as_str())
    );
    p.stop(&started.id).await;
}

#[tokio::test]
async fn a_process_that_ends_early_says_how_with_its_output() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let started = p
        .start(dir.path(), &start("echo boom >&2; exit 3"))
        .await
        .unwrap();
    let now = p
        .settle(&started.id, Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(now.state, State::Exited);
    assert_eq!(now.code, Some(3));
    assert!(p.output(&started.id, 100).unwrap().contains("boom"));
}

#[tokio::test]
async fn a_cut_end_says_so_to_an_agent_while_running_and_once_ended() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let running = p
        .start(dir.path(), &start("seq 1 200; sleep 30"))
        .await
        .unwrap();
    for _ in 0..200 {
        if p.output(&running.id, 2000).unwrap().ends_with("200\n") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let out = p.marked_output(&running.id, 100).unwrap();
    assert!(
        out.starts_with("[191 lines not shown (lines 1 to 191)]\n192\n"),
        "{out}"
    );
    assert!(p.output(&running.id, 100).unwrap().starts_with("176\n"));
    p.stop(&running.id).await;

    // More than is kept: the start is gone, so no number is claimed.
    let ended = p.start(dir.path(), &start("seq 1 100000")).await.unwrap();
    p.wait_end(&ended.id, Duration::from_secs(20))
        .await
        .unwrap();
    let out = p.result(&ended.id, 200).unwrap();
    assert!(out.starts_with("[earlier lines not shown]\n"), "{out}");
    assert!(out.ends_with("100000\n") && out.len() <= 200, "{out}");
}

#[tokio::test]
async fn stop_ends_the_process_and_everything_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let started = p
        .start(dir.path(), &start("sleep 300 & sleep 300"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(group_alive(started.pid));
    let stopped = p.stop(&started.id).await.unwrap();
    assert_eq!(stopped.state, State::Stopped);
    assert!(
        !group_alive(started.pid),
        "the background sleep outlived the stop"
    );
    // Stopped stays stopped once the shell's exit is seen.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(p.get(&started.id).unwrap().state, State::Stopped);
}

#[tokio::test]
async fn the_same_command_in_the_same_folder_is_one_process() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("web")).unwrap();
    let p = service(dir.path());
    let a = p.start(dir.path(), &start("sleep 300")).await.unwrap();
    let b = p.start(dir.path(), &start("  sleep 300 ")).await.unwrap();
    assert_eq!(a.id, b.id);
    let in_web = Start {
        folder: "./web/".into(),
        ..start("sleep 300")
    };
    let c = p.start(dir.path(), &in_web).await.unwrap();
    assert_ne!(a.id, c.id);
    assert_eq!(c.folder, "web");
    p.stop_all().await;
    assert!(p.list().iter().all(|i| i.state == State::Stopped));
}

#[tokio::test]
async fn one_chat_runs_eight_at_once_and_takes_no_room_from_another() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let by = |owner: &str, cmd: &str| Start {
        owner: Some(owner.into()),
        ..start(cmd)
    };
    let mut first = Vec::new();
    for i in 0..8 {
        let cmd = format!("sleep 30{i}");
        first.push(p.start(dir.path(), &by("a", &cmd)).await.unwrap().id);
    }
    // It hears its own commands, never another's.
    let other = p.start(dir.path(), &by("b", "sleep 310")).await.unwrap();
    let refused = p
        .start(dir.path(), &by("a", "sleep 309"))
        .await
        .unwrap_err();
    assert!(matches!(&refused, Refused::Limit(yours) if *yours == first));
    assert!(!refused.to_string().contains(&format!("{},", other.id)));
    p.stop_all().await;
    assert!(p.start(dir.path(), &start("sleep 309")).await.is_ok());
    p.stop_all().await;
}

#[tokio::test]
async fn the_computer_has_a_limit_for_all_chats() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    for i in 0..p.at_once() {
        let one = Start {
            owner: Some(format!("w{}", i / 8)),
            ..start(&format!("sleep 3{i:02}"))
        };
        p.start(dir.path(), &one).await.unwrap();
    }
    let one = Start {
        owner: Some("new".into()),
        ..start("sleep 399")
    };
    let refused = p.start(dir.path(), &one).await.unwrap_err();
    assert!(matches!(&refused, Refused::Full { yours, .. } if yours.is_empty()));
    assert!(
        refused.to_string().contains("none of them yours"),
        "{refused}"
    );
    p.stop_all().await;
}

#[tokio::test]
async fn the_output_of_an_ended_command_outlives_the_commands_of_others() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let run = |owner: &str, cmd: String| {
        let one = Start {
            owner: Some(owner.into()),
            ..start(&cmd)
        };
        let p = &p;
        let root = dir.path().to_path_buf();
        async move {
            let id = p.start(&root, &one).await.unwrap().id;
            p.wait_end(&id, Duration::from_secs(10)).await.unwrap();
            id
        }
    };
    let mine = run("a", "echo mine".into()).await;
    for i in 0..12 {
        run("b", format!("echo {i}")).await;
    }
    assert!(p.get(&mine).is_some());
    assert_eq!(p.list().len(), 1 + 9, "eight ended of b, and its last");
}

#[tokio::test]
async fn a_missing_program_is_not_run_and_names_its_install() {
    let dir = tempfile::tempdir().unwrap();
    let p = Processes::with_shell(
        dir.path().join("store"),
        Shell::fixed("/bin/sh", env_with("/usr/bin:/bin")),
    )
    .unwrap();
    match p.start(dir.path(), &start("npm run dev")).await {
        Err(Refused::Missing {
            program, install, ..
        }) => {
            assert_eq!(program, "npm");
            assert_eq!(install.as_deref(), Some("node"));
        }
        other => panic!("{other:?}"),
    }
    match p
        .start(dir.path(), &start("PORT=1 no-such-program-ark"))
        .await
    {
        Err(e @ Refused::Missing { install: None, .. }) => {
            assert!(e.to_string().contains("does not know how to install"))
        }
        other => panic!("{other:?}"),
    }
    match p.start(dir.path(), &start("scripts/tree.sh list")).await {
        Err(e @ Refused::Missing { .. }) => {
            assert!(
                e.to_string().contains("no program at `scripts/tree.sh`"),
                "{e}"
            )
        }
        other => panic!("{other:?}"),
    }
    assert!(p.list().is_empty());
}

#[tokio::test]
async fn a_failed_install_is_reported_instead_of_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let p = Processes::with_shell(
        dir.path().join("store"),
        Shell::fixed("/bin/sh", env_with("/usr/bin:/bin")),
    )
    .unwrap();
    p.record_install_failure(
        "node",
        "it ended with exit 7. The end of its output:\nno disk".into(),
    );
    let e = p
        .start(dir.path(), &start("npm run dev"))
        .await
        .unwrap_err();
    let text = e.to_string();
    assert!(
        text.contains("exit 7") && text.contains("no disk"),
        "{text}"
    );
    assert!(
        !text.contains("Call acquire_capability with need"),
        "{text}"
    );
}

#[tokio::test]
async fn a_crash_leaves_groups_that_the_next_start_ends() {
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    std::fs::create_dir_all(&store).unwrap();
    let mut left = std::process::Command::new("sleep")
        .arg("300")
        .process_group(0)
        .spawn()
        .unwrap();
    let mut other = std::process::Command::new("sleep")
        .arg("300")
        .process_group(0)
        .spawn()
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let records = serde_json::json!([
        { "pid": left.id(), "command": "sleep 300", "started": now, "recorded": now },
        // Recorded long ago: that id now belongs to another process, which is left alone.
        { "pid": other.id(), "command": "sleep 300", "started": now - 86_400, "recorded": now - 86_400 },
    ]);
    std::fs::write(store.join("running.json"), records.to_string()).unwrap();

    let _p =
        Processes::with_shell(&store, Shell::fixed("/bin/sh", env_with("/usr/bin:/bin"))).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if left.try_wait().unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(ended.is_ok(), "the recorded group still runs");
    assert!(
        other.try_wait().unwrap().is_none(),
        "an unknown group was ended"
    );
    assert!(!store.join("running.json").exists());
    other.kill().unwrap();
    let _ = other.wait();
}

#[tokio::test]
async fn running_processes_are_recorded_until_they_stop() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let a = p.start(dir.path(), &start("sleep 300")).await.unwrap();
    let file = dir.path().join("store").join("running.json");
    let rec: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(rec[0]["pid"], a.pid);
    p.stop(&a.id).await;
    assert!(!file.exists());
}

#[tokio::test]
async fn dropping_the_service_ends_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let p = service(dir.path());
    let a = p
        .start(dir.path(), &start("sleep 300 & sleep 300"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(group_alive(a.pid));
    drop(p);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!group_alive(a.pid), "a process outlived its runtime");
    assert!(!dir.path().join("store").join("running.json").exists());
}

/// An agent's browser may open only what a process of the project serves itself (ADR 0046):
/// not a port another program listens on, not another project's, not a stopped one.
#[tokio::test]
async fn only_a_port_the_process_itself_listens_on_is_served() {
    if !has_python() {
        eprintln!("skipped: no python3");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (project, other) = (dir.path().join("p"), dir.path().join("q"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let p = service(dir.path());

    // Something else listens on a port; a process names it and serves nothing.
    let theirs = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let their_port = theirs.local_addr().unwrap().port();
    let borrow = Start {
        command: format!("echo http://localhost:{their_port}/; sleep 60"),
        port: Some(their_port),
        ..Start::default()
    };
    let lender = p.start(&project, &borrow).await.unwrap();
    let now = p.settle(&lender.id, Duration::from_secs(20)).await.unwrap();
    assert_eq!(
        now.state,
        State::Ready,
        "it answers, so the person may see it"
    );
    assert!(
        p.serving(&project).is_empty(),
        "but it is not the process's own"
    );

    // A server the process runs itself.
    let port = free_port();
    let req = Start {
        command: format!("python3 -u -m http.server {port} --bind 127.0.0.1"),
        port: Some(port),
        ..Start::default()
    };
    let server = p.start(&project, &req).await.unwrap();
    let now = p.settle(&server.id, Duration::from_secs(20)).await.unwrap();
    assert_eq!(now.state, State::Ready, "{:?}", p.output(&server.id, 2000));
    assert_eq!(p.serving(&project), vec![port]);
    assert!(p.serving(&other).is_empty(), "another project's process");

    p.stop(&server.id).await;
    p.stop(&lender.id).await;
    assert!(p.serving(&project).is_empty(), "a stopped process");
    drop(theirs);
}

#[tokio::test]
async fn an_installed_program_names_the_action_that_runs_it() {
    use ark_runtime::AcquisitionProvider;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let pnpm = bin.join("pnpm");
    std::fs::write(&pnpm, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&pnpm, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = Processes::with_shell(
        dir.path().join("store"),
        Shell::fixed(
            "/bin/sh",
            env_with(&format!("{}:/usr/bin:/bin", bin.display())),
        ),
    )
    .unwrap();
    let found = ark_proc::Installs::new(p).find("pnpm").await;
    assert!(found.contains("is installed"), "{found}");
    assert!(found.contains("process.start"), "{found}");
}

#[test]
fn starting_a_command_counts_as_looking_at_what_it_did() {
    use ark_core::{Reuse, RiskTier};
    use ark_tools::Adapter;
    let dir = tempfile::tempdir().unwrap();
    let tool = ark_proc::ProcessTool(service(dir.path()));
    let start = tool
        .actions()
        .into_iter()
        .find(|d| d.name == ark_proc::START)
        .unwrap();
    // Still a change that asks where approvals ask, and its answer is the command's output:
    // the harness counts it as a look, so tests run after an edit check that edit.
    assert_eq!(start.risk, RiskTier::Mutate);
    assert_eq!(start.reuse, Reuse::Volatile);
}

/// What `process.start` hands the agent.
mod answers {
    use super::*;
    use ark_tools::{Adapter, RunCtx};

    struct NoBlobs;
    impl ark_tools::BlobResolver for NoBlobs {
        fn path(&self, _: &ark_core::ArtifactId) -> Option<std::path::PathBuf> {
            None
        }
        fn read(&self, id: &ark_core::ArtifactId) -> ark_tools::Result<Vec<u8>> {
            Err(ark_tools::AdapterError::ArtifactNotFound(id.to_string()))
        }
    }

    /// Two agents' chats through the tool: each has its own eight.
    #[tokio::test]
    async fn each_chat_has_its_own_limit() {
        let dir = tempfile::tempdir().unwrap();
        let tool = ark_proc::ProcessTool(service(dir.path()));
        let blobs = NoBlobs;
        let start = async |owner: &str, secs: usize| {
            let mut ctx = RunCtx::new(&blobs).with_owner(Some(owner.into()));
            ctx.workspace = Some(dir.path().to_path_buf());
            let input = serde_json::json!({ "command": format!("sleep {secs}"), "wait": 0 });
            tool.run(ark_proc::START, input, &ctx).await
        };
        for i in 0..8 {
            start("ceo", 300 + i).await.unwrap();
        }
        let refused = start("ceo", 308).await.err().unwrap().to_string();
        assert!(refused.contains("8 of your commands"), "{refused}");
        start("cto", 309).await.unwrap();
        tool.0.stop_all().await;
    }

    async fn answer(command: &str, wait: u64) -> String {
        let dir = tempfile::tempdir().unwrap();
        let tool = ark_proc::ProcessTool(service(dir.path()));
        let blobs = NoBlobs;
        let mut ctx = RunCtx::new(&blobs);
        ctx.workspace = Some(dir.path().to_path_buf());
        let input = serde_json::json!({ "command": command, "wait": wait });
        let out = tool.run(ark_proc::START, input, &ctx).await.unwrap().output;
        let id = serde_json::json!({ "id": out["id"] });
        tool.run(ark_proc::STOP, id, &ctx).await.unwrap();
        out["output"].as_str().unwrap().replace('\r', "")
    }

    /// 200 lines of 60 characters.
    const LONG: &str =
        "i=1; while [ $i -le 200 ]; do printf 'line %03d %050d\\n' $i 0; i=$((i+1)); done";

    #[tokio::test]
    async fn an_ended_command_shows_its_start_and_its_end() {
        let out = answer(LONG, 30).await;
        assert!(out.starts_with("line 001 "), "{out}");
        assert!(out
            .trim_end()
            .lines()
            .last()
            .unwrap()
            .starts_with("line 200 "));
        assert!(
            out.contains("[67 lines not shown (lines 51 to 117)"),
            "{out}"
        );
    }

    #[tokio::test]
    async fn a_short_result_is_whole() {
        // Over the 2,000 a running command gets, under what an ended one gets.
        let out = answer("seq 1 1000", 30).await;
        assert!(out.starts_with("1\n2\n"), "{out}");
        assert!(out.trim_end().ends_with("\n1000"));
        assert!(!out.contains("not shown"));
    }

    #[tokio::test]
    async fn a_running_command_shows_only_its_last_lines() {
        let out = answer("seq 1 3000; sleep 20", 2).await;
        assert!(out.chars().count() <= 2_000, "{}", out.len());
        assert!(out.trim_end().ends_with("3000"));
    }
}
