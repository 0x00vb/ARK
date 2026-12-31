//! Second review of ADR 0190. Each test says what a person expects.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

use ark_core::ProjectId;
use ark_runtime::own_copy::{self, Attached, OwnCopy, Whose};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "protocol.file.allow=always"])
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
    put(at, "old.txt", "old\n");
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

fn commit_all(dir: &Path, message: &str) -> String {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
    git(dir, &["rev-parse", "HEAD"])
}

/// The person commits their own feature, the agent adds a line on top, the Bring is cut before
/// git writes anything, and the person uncommits their last commit to redo it.
fn cut_then_uncommit(how: &str) {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    put(home, "plan.txt", "the person's plan\n");
    put(home, "cart.txt", "one\ntwo\nthree\nPERSON\n");
    commit_all(home, "my feature");
    let copy = copy_of(store.path(), home);
    put(&copy.folder(), "agent.txt", "agent\n");
    let target = commit_all(&copy.folder(), "agent");
    git(
        home,
        &["update-ref", "refs/worktree/ark-bringing-from", "HEAD"],
    );
    git(home, &["update-ref", "refs/worktree/ark-bringing", &target]);
    git(home, &["reset", "-q", how, "HEAD~1"]);
    own_copy::mend(home).unwrap();
    let got = (read(home, "plan.txt"), read(home, "cart.txt"));
    assert_eq!(
        got,
        (
            "the person's plan\n".to_string(),
            "one\ntwo\nthree\nPERSON\n".to_string()
        ),
        "reset {how}: the person's uncommitted files (plan.txt, cart.txt)"
    );
}

#[test]
fn cut_bring_then_reset_soft() {
    cut_then_uncommit("--soft");
}

#[test]
fn cut_bring_then_reset_mixed() {
    cut_then_uncommit("--mixed");
}

/// The person deletes a file themselves after the cut; the Bring would have removed it too.
#[test]
fn cut_bring_then_person_deletes_a_file_the_bring_removes() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    let copy = copy_of(store.path(), home);
    std::fs::remove_file(copy.folder().join("old.txt")).unwrap();
    let target = commit_all(&copy.folder(), "agent");
    git(
        home,
        &["update-ref", "refs/worktree/ark-bringing-from", "HEAD"],
    );
    git(home, &["update-ref", "refs/worktree/ark-bringing", &target]);
    std::fs::remove_file(home.join("old.txt")).unwrap();
    own_copy::mend(home).unwrap();
    assert_eq!(read(home, "old.txt"), "<missing>");
}

fn no_reflog(value: &str) {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    git(home, &["config", "core.logAllRefUpdates", value]);
    let copy = copy_of(store.path(), home);
    let at = copy.folder();
    git(&at, &["switch", "-q", "--detach", "main"]);
    put(&at, "only.txt", "only here\n");
    let only = commit_all(&at, "only");
    git(&at, &["switch", "-q", "--detach", "main"]);
    let gone = copy.tidy().unwrap();
    let refs = git(home, &["for-each-ref", "--contains", &only]);
    assert!(
        !gone || !refs.is_empty(),
        "logAllRefUpdates={value}: the copy went and nothing leads to {only}"
    );
}

#[test]
fn reflog_off() {
    no_reflog("off");
}

#[test]
fn reflog_zero() {
    no_reflog("0");
}

#[test]
fn reflog_no() {
    no_reflog("no");
}

#[test]
fn a_stash_made_in_a_copy_outlives_it() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    let copy = copy_of(store.path(), home);
    put(&copy.folder(), "cart.txt", "stashed\n");
    git(&copy.folder(), &["stash", "-q"]);
    copy.tidy().unwrap();
    assert_eq!(git(home, &["show", "stash@{0}:cart.txt"]), "stashed");
}

#[test]
fn unmerged_branches_outlive_the_copy() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let home = repo.path();
    let copy = copy_of(store.path(), home);
    let at = copy.folder();
    put(&at, "a.txt", "a\n");
    let a = commit_all(&at, "on the ark branch");
    git(&at, &["switch", "-q", "-c", "side", "main"]);
    put(&at, "b.txt", "b\n");
    let b = commit_all(&at, "on side");
    git(&at, &["switch", "-q", "--detach", "main"]);
    copy.tidy().unwrap();
    for at in [a, b] {
        assert!(!git(home, &["for-each-ref", "--contains", &at]).is_empty());
    }
}

fn with_submodule() -> (tempfile::TempDir, tempfile::TempDir) {
    let (lib, repo) = (repo(), repo());
    let home = repo.path();
    git(
        home,
        &[
            "submodule",
            "add",
            "-q",
            lib.path().to_str().unwrap(),
            "lib",
        ],
    );
    commit_all(home, "add lib");
    (lib, repo)
}

/// The agent commits on a branch inside the submodule of its copy and goes back: the
/// superproject is clean, and that commit lives only under the copy's own git folder.
fn submodule_commit_survives(deinit: bool) {
    let (_lib, repo) = with_submodule();
    let store = tempfile::tempdir().unwrap();
    let copy = copy_of(store.path(), repo.path());
    let at = copy.folder();
    git(&at, &["submodule", "update", "-q", "--init"]);
    let sub = at.join("lib");
    git(&sub, &["config", "user.name", "Bot"]);
    git(&sub, &["config", "user.email", "bot@example.com"]);
    let was = git(&sub, &["rev-parse", "HEAD"]);
    git(&sub, &["switch", "-q", "-c", "fix"]);
    put(&sub, "fix.txt", "fix\n");
    let fix = commit_all(&sub, "fix in lib");
    git(&sub, &["checkout", "-q", &was]);
    if deinit {
        git(&at, &["submodule", "deinit", "-q", "-f", "lib"]);
    }
    let said = copy.tidy();
    assert!(at.exists(), "the copy went with {fix}: {said:?}");
}

#[test]
fn a_commit_inside_a_submodule_of_a_copy_stays() {
    submodule_commit_survives(false);
}

#[test]
fn a_commit_inside_a_deinit_submodule_of_a_copy_stays() {
    submodule_commit_survives(true);
}

#[test]
fn a_subfolder_copy_keeps_work_outside_the_subfolder() {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    std::fs::create_dir(repo.path().join("web")).unwrap();
    put(&repo.path().join("web"), "page.txt", "page\n");
    commit_all(repo.path(), "web");
    let copy = copy_of(store.path(), &repo.path().join("web"));
    put(&copy.folder(), "../outside.txt", "outside\n");
    assert!(!copy.tidy().unwrap());
    let seen = copy.look().unwrap().seen;
    copy.bring(&seen, "coder").unwrap();
    assert_eq!(read(repo.path(), "outside.txt"), "outside\n");
}
