//! Third review of ADR 0190. Each test says what a person or an agent expects.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use ark_core::ProjectId;
use ark_runtime::own_copy::{self, Attached, OwnCopy, Whose};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_EDITOR", "true")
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
fn copy_of(store: &Path, home: &Path, chat: &str) -> OwnCopy {
    let whose = Whose {
        scope: ProjectId("p1".to_string()),
        chat: chat.to_string(),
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
/// A Bring cut after its refs are written and before git writes anything.
fn cut(home: &Path, target: &str) {
    git(
        home,
        &["update-ref", "refs/worktree/ark-bringing-from", "HEAD"],
    );
    git(home, &["update-ref", "refs/worktree/ark-bringing", target]);
}
fn cut_world() -> (tempfile::TempDir, tempfile::TempDir, OwnCopy) {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let copy = copy_of(store.path(), repo.path(), "c1");
    put(&copy.folder(), "cart.txt", "one\ntwo\nthree\nAGENT\n");
    put(&copy.folder(), "agent.txt", "agent\n");
    let target = commit_all(&copy.folder(), "agent");
    cut(repo.path(), &target);
    (store, repo, copy)
}

#[test]
fn after_a_cut_the_persons_squash_merge_stays() {
    let (_s, repo, copy) = cut_world();
    let home = repo.path();
    let branch = git(&copy.folder(), &["branch", "--show-current"]);
    git(home, &["merge", "-q", "--squash", &branch]);
    let before = git(home, &["status", "--porcelain"]);
    own_copy::mend(home).unwrap();
    assert_eq!(
        git(home, &["status", "--porcelain"]),
        before,
        "their staged squash merge"
    );
}

#[test]
fn after_a_cut_the_file_the_person_took_from_the_branch_stays() {
    let (_s, repo, copy) = cut_world();
    let home = repo.path();
    let branch = git(&copy.folder(), &["branch", "--show-current"]);
    git(home, &["checkout", &branch, "--", "agent.txt"]);
    own_copy::mend(home).unwrap();
    assert_eq!(read(home, "agent.txt"), "agent\n");
}

#[test]
fn after_a_cut_the_persons_chmod_stays() {
    let (_s, repo, _copy) = cut_world();
    let home = repo.path();
    let at = home.join("cart.txt");
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(git(home, &["status", "--porcelain"]), " M cart.txt");
    own_copy::mend(home).unwrap();
    assert_eq!(
        git(home, &["status", "--porcelain"]),
        " M cart.txt",
        "their mode change"
    );
}

#[test]
fn after_a_cut_the_persons_untracking_stays() {
    let (_s, repo, copy) = cut_world();
    let home = repo.path();
    git(&copy.folder(), &["rm", "-q", "old.txt"]);
    let target = commit_all(&copy.folder(), "remove");
    cut(home, &target);
    git(home, &["rm", "-q", "--cached", "old.txt"]);
    let before = git(home, &["status", "--porcelain"]);
    own_copy::mend(home).unwrap();
    assert_eq!(
        git(home, &["status", "--porcelain"]),
        before,
        "their staging"
    );
}

fn case_rename() -> (tempfile::TempDir, tempfile::TempDir, OwnCopy, String) {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let copy = copy_of(store.path(), repo.path(), "c1");
    git(&copy.folder(), &["mv", "-f", "cart.txt", "Cart.txt"]);
    git(&copy.folder(), &["commit", "-q", "-m", "capital"]);
    let target = git(&copy.folder(), &["rev-parse", "HEAD"]);
    (store, repo, copy, target)
}

#[test]
fn a_cut_capital_rename_keeps_the_persons_file() {
    let (_s, repo, _copy, target) = case_rename();
    cut(repo.path(), &target);
    own_copy::mend(repo.path()).unwrap();
    assert_eq!(
        read(repo.path(), "cart.txt"),
        "one\ntwo\nthree\n",
        "git wrote nothing"
    );
}

#[test]
fn a_capital_rename_refused_by_a_git_lock_keeps_the_persons_file() {
    let (_s, repo, copy, _) = case_rename();
    let home = repo.path();
    put(home, ".git/index.lock", "");
    let seen = copy.look().unwrap().seen;
    let said = copy.bring(&seen, "coder");
    assert!(said.is_err(), "{said:?}");
    assert_eq!(read(home, "cart.txt"), "one\ntwo\nthree\n", "{said:?}");
}

/// The agent commits on no branch, then leaves with `how`; tidy must not lose the commit.
fn detached_then(how: &[&str]) {
    let (store, repo) = (tempfile::tempdir().unwrap(), repo());
    let copy = copy_of(store.path(), repo.path(), "c1");
    let at = copy.folder();
    git(&at, &["branch", "side", "main"]);
    git(&at, &["checkout", "-q", "--detach"]);
    put(&at, "found.txt", "only here\n");
    let only = commit_all(&at, "detached work");
    git(&at, how);
    let gone = copy.tidy().unwrap();
    let refs = git(repo.path(), &["for-each-ref", "--contains", &only]);
    assert!(
        !gone || !refs.is_empty(),
        "{how:?}: the copy went and nothing leads to {only}"
    );
}

#[test]
fn tidy_keeps_a_commit_left_by_a_switch() {
    detached_then(&["switch", "-q", "side"]);
}
#[test]
fn tidy_keeps_a_commit_left_by_rebase_of_another_branch() {
    detached_then(&["rebase", "-q", "main", "side"]);
}

#[test]
fn a_second_bring_after_a_cut_one_keeps_the_persons_files() {
    let (store, repo, _first) = cut_world();
    let home = repo.path();
    let second = copy_of(store.path(), home, "c2");
    put(&second.folder(), "second.txt", "2\n");
    put(home, "agent.txt", "mine\n");
    put(home, "cart.txt", "one\n");
    let seen = second.look().unwrap().seen;
    let said = second.bring(&seen, "coder");
    assert_eq!(
        (read(home, "agent.txt"), read(home, "cart.txt")),
        ("mine\n".into(), "one\n".into()),
        "{said:?}"
    );
}
