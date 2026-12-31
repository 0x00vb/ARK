//! Ways a review lost or misplaced work (ADR 0190). Each test says what a person expects.
#![cfg(unix)]

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ark_core::ProjectId;
use ark_runtime::own_copy::{self, Attached, OwnCopy, Ran, Whose};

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
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn put(dir: &Path, file: &str, text: &str) {
    std::fs::write(dir.join(file), text).unwrap();
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap_or_else(|_| "<missing>".into())
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path();
    git(at, &["init", "-q", "-b", "main"]);
    git(at, &["config", "user.name", "Ana"]);
    git(at, &["config", "user.email", "ana@example.com"]);
    put(at, "cart.txt", "one\ntwo\nthree\n");
    put(at, "notes.txt", "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n");
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "start"]);
    dir
}

fn copy_of(store: &Path, home: &Path) -> OwnCopy {
    let whose = Whose {
        scope: ProjectId("p1".to_string()),
        chat: "c1".to_string(),
    };
    own_copy::make(store, &whose, home, "coder", Attached::default())
        .unwrap()
        .unwrap()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn pause() {
    std::thread::sleep(Duration::from_millis(1100));
}

/// merge.autostash (a common setting): the person stages one hunk and leaves another unstaged.
#[test]
fn bring_leaves_the_persons_staging_as_it_was() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    git(home, &["config", "merge.autostash", "true"]);
    let copy = copy_of(store.path(), home);
    put(&copy.folder(), "cart.txt", "one\ntwo\nthree\nfour\n");
    put(
        home,
        "notes.txt",
        "STAGED\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n",
    );
    git(home, &["add", "notes.txt"]);
    put(
        home,
        "notes.txt",
        "STAGED\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nUNSTAGED\n",
    );
    let before = git(home, &["status", "--porcelain"]);
    let seen = copy.look().unwrap().seen;
    copy.bring(&seen, "coder").unwrap();
    assert_eq!(
        git(home, &["status", "--porcelain"]),
        before,
        "the staged part was lost"
    );
}

fn filtered(how: &str) -> (tempfile::TempDir, tempfile::TempDir, OwnCopy) {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    git(home, &["config", "merge.autostash", "true"]);
    put(home, ".gitattributes", "cart.txt filter=x\n");
    git(home, &["add", "-A"]);
    git(home, &["commit", "-q", "-m", "filter"]);
    let copy = copy_of(store.path(), home);
    put(&copy.folder(), "cart.txt", "four\n");
    put(home, "notes.txt", "an afternoon of the person's writing\n");
    git(home, &["config", "filter.x.clean", "cat"]);
    git(home, &["config", "filter.x.required", "true"]);
    git(home, &["config", "filter.x.smudge", how]);
    (store, repo, copy)
}

/// Git is killed while it writes (memory pressure, a force quit, power).
#[test]
fn a_git_killed_during_bring_keeps_the_persons_uncommitted_file() {
    let (_store, repo, copy) = filtered("kill -9 $PPID; cat");
    let seen = copy.look().unwrap().seen;
    let said = copy.bring(&seen, "coder");
    let notes = read(repo.path(), "notes.txt");
    println!(
        "bring: {said:?}\nstatus: {}\nstash: {}",
        git(repo.path(), &["status", "--porcelain"]),
        git(repo.path(), &["stash", "list"])
    );
    println!(
        "MERGE_AUTOSTASH there: {}",
        repo.path().join(".git/MERGE_AUTOSTASH").exists()
    );
    assert_eq!(notes, "an afternoon of the person's writing\n");
}

#[test]
fn a_failing_filter_during_bring_keeps_the_persons_uncommitted_file() {
    let (_store, repo, copy) = filtered("false");
    let seen = copy.look().unwrap().seen;
    let _ = copy.bring(&seen, "coder");
    assert_eq!(
        read(repo.path(), "notes.txt"),
        "an afternoon of the person's writing\n"
    );
}

/// A Bring was cut before git wrote anything; the person then edits the file and ARK starts again.
fn after_a_cut(edit: Option<&str>) -> String {
    let repo = repo();
    let home = repo.path();
    git(home, &["switch", "-q", "-c", "work"]);
    put(home, "cart.txt", "one\ntwo\nthree\nfour\n");
    git(home, &["commit", "-q", "-am", "four"]);
    let target = git(home, &["rev-parse", "HEAD"]);
    git(home, &["switch", "-q", "main"]);
    git(
        home,
        &["update-ref", "refs/worktree/ark-bringing-from", "HEAD"],
    );
    git(home, &["update-ref", "refs/worktree/ark-bringing", &target]);
    match edit {
        Some(text) => put(home, "cart.txt", text),
        None => std::fs::remove_file(home.join("cart.txt")).unwrap(),
    }
    own_copy::mend(home).unwrap();
    read(home, "cart.txt")
}

#[test]
fn mend_keeps_the_lines_the_person_removed() {
    assert_eq!(after_a_cut(Some("one\n")), "one\n");
}

#[test]
fn mend_keeps_a_file_the_person_emptied() {
    assert_eq!(after_a_cut(Some("")), "");
}

#[test]
fn mend_keeps_a_file_the_person_deleted() {
    assert_eq!(after_a_cut(None), "<missing>");
}

#[test]
fn a_shell_written_file_the_person_then_edits_is_still_the_chats_work() {
    let repo = repo();
    let home = repo.path();
    let from = now();
    put(home, "made-by-shell.txt", "agent\n");
    let ran = [Ran { from, to: now() }];
    pause();
    put(home, "made-by-shell.txt", "agent\nperson adds a line\n");
    assert!(own_copy::holds_work(home, &ran, BTreeSet::new).unwrap());
}

#[test]
fn a_commit_on_a_branch_the_run_left_is_still_the_chats_work() {
    let repo = repo();
    let home = repo.path();
    let from = now();
    git(home, &["switch", "-q", "-c", "qty"]);
    put(home, "cart.txt", "four\n");
    git(home, &["commit", "-q", "-am", "qty"]);
    git(home, &["switch", "-q", "main"]);
    let ran = [Ran { from, to: now() }];
    assert!(own_copy::holds_work(home, &ran, BTreeSet::new).unwrap());
}

/// Commits on no branch are kept by tidy only through the reflog, which a repository can turn off.
#[test]
fn tidy_keeps_a_detached_commit_without_a_reflog() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    git(home, &["config", "core.logAllRefUpdates", "false"]);
    let copy = copy_of(store.path(), home);
    let at = copy.folder();
    git(&at, &["switch", "-q", "--detach"]);
    put(&at, "cart.txt", "detached\n");
    git(&at, &["commit", "-q", "-am", "detached"]);
    git(&at, &["switch", "-q", "--detach", "main"]);
    assert!(
        !copy.tidy().unwrap(),
        "the copy with the only trace of a commit went"
    );
}

/// Unsaved files and a copy the agent left on the person's own branch: a refused Bring moves it.
#[test]
fn a_refused_bring_moves_no_branch() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    git(home, &["switch", "-q", "-c", "mine"]);
    let copy = copy_of(store.path(), home);
    let at = copy.folder();
    git(&at, &["switch", "-q", "main"]);
    put(&at, "new.txt", "unsaved\n");
    let main = git(home, &["rev-parse", "main"]);
    std::fs::write(home.join(".git/index.lock"), "").unwrap();
    let seen = copy.look().unwrap().seen;
    let said = copy.bring(&seen, "coder");
    assert!(said.is_err());
    assert_eq!(
        git(home, &["rev-parse", "main"]),
        main,
        "main moved although nothing was brought"
    );
}
