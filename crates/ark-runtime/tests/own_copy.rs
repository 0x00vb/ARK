//! An agent's own copy never costs anyone a file or a commit (ADR 0190). Real repositories, and
//! git stopped halfway for real.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use ark_core::ProjectId;
use ark_runtime::own_copy::{self, Attached, OwnCopy, Ran, Whose};

fn chat(chat: &str) -> Whose {
    Whose {
        scope: ProjectId("p1".into()),
        chat: chat.into(),
    }
}

fn scout() -> Whose {
    chat("first")
}

fn git_may_fail(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Ana", "-c", "user.email=ana@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_EDITOR", "true")
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&said).trim().to_string(),
    )
}

fn git(dir: &Path, args: &[&str]) -> String {
    let (done, said) = git_may_fail(dir, args);
    assert!(done, "git {args:?}: {said}");
    said
}

fn write(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

fn read(at: &Path) -> String {
    std::fs::read_to_string(at).unwrap_or_else(|error| panic!("{}: {error}", at.display()))
}

struct World {
    dir: tempfile::TempDir,
}

impl World {
    /// `main` with `a`, `b` and `d/x`.
    fn new() -> World {
        let world = World {
            dir: tempfile::tempdir().unwrap(),
        };
        start(&world.home(), "main");
        world
    }

    fn at(&self, name: &str) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).unwrap().join(name)
    }

    fn home(&self) -> PathBuf {
        self.at("shop")
    }

    fn copies(&self) -> PathBuf {
        self.at("copies")
    }

    fn try_copy(&self) -> Option<OwnCopy> {
        let attached = Attached::default();
        own_copy::make(&self.copies(), &scout(), &self.home(), "Cris", attached).unwrap()
    }

    fn copy(&self) -> OwnCopy {
        self.try_copy().expect("a copy")
    }

    /// Everything of the person: the commit, the branch, what is not committed, each file.
    fn persons(&self) -> String {
        let home = self.home();
        let mut files = Vec::new();
        let mut folders = vec![home.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let at = entry.path();
                if entry.file_name() == ".git" {
                    continue;
                }
                if at.is_dir() {
                    folders.push(at.clone());
                }
                let mode = at.symlink_metadata().unwrap().permissions().mode();
                files.push(format!(
                    "{} {mode:o} {:?}",
                    at.display(),
                    std::fs::read(&at).ok()
                ));
            }
        }
        files.sort();
        let head = git(&home, &["rev-parse", "HEAD"]);
        let on = git_may_fail(&home, &["symbolic-ref", "-q", "HEAD"]).1;
        let status = git(&home, &["status", "--porcelain", "--ignored"]);
        format!("{head}\n{on}\n{status}\n{}", files.join("\n"))
    }
}

fn start(home: &Path, branch: &str) {
    std::fs::create_dir_all(home).unwrap();
    git(home, &["init", "-q", "-b", branch]);
    write(&home.join("a"), "one\n");
    write(&home.join("b"), "two\n");
    write(&home.join("d/x"), "three\n");
    save(home, "start");
}

fn save(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

fn bring(copy: &OwnCopy) -> Result<usize, String> {
    let seen = copy.look().map_err(|error| error.to_string())?.seen;
    copy.bring(&seen, "Cris").map_err(|error| error.to_string())
}

fn is_branch(home: &Path, name: &str) -> bool {
    git_may_fail(
        home,
        &["rev-parse", "--verify", &format!("refs/heads/{name}")],
    )
    .0
}

/// Files that match `pattern` go through `script` when git writes them.
fn filtered(world: &World, copy: &OwnCopy, pattern: &str, script: &str) {
    let at = world.at("filter.sh");
    write(&at, &format!("#!/bin/sh\n{script}\n"));
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = world.home();
    git(&home, &["config", "filter.z.clean", "cat"]);
    git(&home, &["config", "filter.z.smudge", &at.to_string_lossy()]);
    git(&home, &["config", "filter.z.required", "true"]);
    write(
        &home.join(".git/info/attributes"),
        &format!("{pattern} filter=z\n"),
    );
    assert!(copy.folder().exists());
}

/// Work that adds, changes and removes files, with one git writes last.
fn work(copy: &OwnCopy) {
    let folder = copy.folder();
    write(&folder.join("a"), "one, by the agent\n");
    std::fs::remove_file(folder.join("b")).unwrap();
    write(&folder.join("d/new"), "new\n");
    write(&folder.join("new/deep/file"), "deep\n");
    write(&folder.join("z.last"), "last\n");
    save(&folder, "work");
}

#[test]
fn a_copy_in_the_middle_of_something_is_not_brought_and_stays() {
    type Stop = fn(&Path);
    let ways: [(&str, Stop); 6] = [
        ("merge", |at| drop(git_may_fail(at, &["merge", "main"]))),
        ("rebase", |at| drop(git_may_fail(at, &["rebase", "main"]))),
        ("cherry-pick", |at| {
            drop(git_may_fail(at, &["cherry-pick", "main"]))
        }),
        ("revert", |at| {
            write(&at.join("a"), "agent again\n");
            save(at, "again");
            drop(git_may_fail(at, &["revert", "HEAD~1"]));
        }),
        ("stash pop", |at| {
            write(&at.join("a"), "not saved\n");
            git(at, &["stash"]);
            write(&at.join("a"), "saved\n");
            save(at, "saved");
            drop(git_may_fail(at, &["stash", "pop"]));
        }),
        ("bisect", |at| {
            git(at, &["bisect", "start"]);
        }),
    ];
    for (way, stop) in ways {
        let world = World::new();
        let copy = world.copy();
        write(&copy.folder().join("a"), "agent\n");
        save(&copy.folder(), "agent");
        write(&world.home().join("a"), "person\n");
        save(&world.home(), "person");
        stop(&copy.folder());
        let before = world.persons();
        assert_eq!(
            bring(&copy).unwrap_err(),
            "The agent stopped in the middle of a merge or a rebase. Ask it to finish.",
            "{way}"
        );
        assert_eq!(world.persons(), before, "{way}");
        assert_eq!(copy.tidy(), Ok(false), "{way}");
        assert!(copy.folder().exists(), "{way}");
    }
}

#[test]
fn a_commit_counts_as_joined_only_in_the_default_branch() {
    let world = World::new();
    let copy = world.copy();
    work(&copy);
    let made = git(&copy.folder(), &["rev-parse", "HEAD"]);
    git(&world.home(), &["checkout", "-q", "--detach", &made]);
    assert_eq!(
        copy.tidy(),
        Ok(false),
        "the person only looks at the commit"
    );
    git(&world.home(), &["checkout", "-q", "-b", "try", &made]);
    assert_eq!(copy.tidy(), Ok(false), "a branch that may go");
    git(&world.home(), &["checkout", "-q", "main"]);
    git(&world.home(), &["merge", "-q", "try"]);
    assert_eq!(copy.tidy(), Ok(true));
    assert!(!copy.folder().exists());
    assert!(!is_branch(&world.home(), "ark/cris"));
}

#[test]
fn a_repository_with_no_default_branch_keeps_the_copy() {
    let world = World {
        dir: tempfile::tempdir().unwrap(),
    };
    start(&world.home(), "trunk");
    let copy = world.copy();
    work(&copy);
    let made = git(&copy.folder(), &["rev-parse", "HEAD"]);
    git(&world.home(), &["checkout", "-q", "--detach", &made]);
    assert_eq!(copy.tidy(), Ok(false));
    assert!(copy.folder().exists());
}

#[test]
fn commits_made_on_no_branch_and_left_keep_the_copy() {
    let world = World::new();
    let copy = world.copy();
    git(&copy.folder(), &["checkout", "-q", "--detach"]);
    work(&copy);
    let made = git(&copy.folder(), &["rev-parse", "HEAD"]);
    git(&copy.folder(), &["checkout", "-q", "ark/cris"]);
    assert_eq!(copy.tidy(), Ok(false));
    git(&world.home(), &["branch", "kept", &made]);
    assert_eq!(copy.tidy(), Ok(true));
}

#[test]
fn the_branch_the_person_is_on_is_never_deleted() {
    let world = World::new();
    let copy = world.copy();
    git(&copy.folder(), &["checkout", "-q", "--detach"]);
    git(&world.home(), &["checkout", "-q", "ark/cris"]);
    let _ = copy.tidy();
    assert!(is_branch(&world.home(), "ark/cris"));
    git(&world.home(), &["rev-parse", "HEAD"]);
}

#[test]
fn a_bring_that_fails_halfway_leaves_the_folder_as_it_was() {
    for (way, script) in [
        ("a filter that fails", "exit 1"),
        ("git killed", "kill -9 $PPID"),
    ] {
        let world = World::new();
        let copy = world.copy();
        work(&copy);
        write(&world.home().join("mine"), "not in git\n");
        write(&world.home().join("d/x"), "three, not saved\n");
        filtered(&world, &copy, "z.last", script);
        let before = world.persons();
        let said = bring(&copy).unwrap_err();
        assert!(said.starts_with("Nothing was brought."), "{way}: {said}");
        assert_eq!(world.persons(), before, "{way}");
        let lock = world.home().join(".git/index.lock");
        if lock.exists() {
            let said = bring(&copy).unwrap_err();
            assert!(said.contains(&*lock.to_string_lossy()), "{said}");
            std::fs::remove_file(lock).unwrap();
        }
        std::fs::remove_file(world.home().join(".git/info/attributes")).unwrap();
        assert_eq!(bring(&copy), Ok(5), "{way}");
        assert_eq!(read(&world.home().join("d/x")), "three, not saved\n");
        assert_eq!(read(&world.home().join("z.last")), "last\n");
    }
}

#[test]
fn what_cannot_be_put_back_is_named_until_the_person_puts_it_back() {
    let world = World::new();
    let copy = world.copy();
    work(&copy);
    let folder = world.home().join("d");
    let before = world.persons();
    let script = format!("chmod 555 '{}'\nkill -9 $PPID", folder.display());
    filtered(&world, &copy, "z.last", &script);
    let said = bring(&copy).unwrap_err();
    assert!(said.contains("could not be put back: d/new."), "{said}");
    let look = copy.look().unwrap();
    assert!(look.bring.refusal().unwrap().contains("d/new"), "{look:?}");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Later ARK writes nothing: the person removes what is named.
    own_copy::mend(&world.home()).unwrap();
    assert!(world.home().join("d/new").exists());
    std::fs::remove_file(world.home().join("d/new")).unwrap();
    own_copy::mend(&world.home()).unwrap();
    assert_eq!(world.persons(), before);
    assert_eq!(copy.look().unwrap().bring.refusal(), None);
}

#[test]
fn after_a_restart_a_cut_bring_is_named_and_nothing_is_written() {
    let world = World::new();
    let copy = world.copy();
    work(&copy);
    let home = world.home();
    let target = git(&copy.folder(), &["rev-parse", "HEAD"]);
    git(
        &home,
        &["update-ref", "refs/worktree/ark-bringing-from", "HEAD"],
    );
    git(
        &home,
        &["update-ref", "refs/worktree/ark-bringing", &target],
    );
    write(&home.join("a"), "one, by");
    std::fs::remove_file(home.join("b")).unwrap();
    write(&home.join("new/deep/file"), "deep\n");
    write(&home.join("d/new"), "the person's\n");
    own_copy::mend(&home.join("d")).unwrap();
    // Any of it may be the person's doing since: it all stays and is named.
    assert_eq!(read(&home.join("a")), "one, by");
    assert!(!home.join("b").exists());
    assert!(home.join("new/deep/file").exists());
    assert_eq!(read(&home.join("d/new")), "the person's\n");
    let said = copy.look().unwrap().bring.refusal().unwrap();
    assert!(said.contains("could not be put back: a"), "{said}");
    git(&home, &["checkout", "-q", "HEAD", "--", "a", "b"]);
    std::fs::remove_dir_all(home.join("new")).unwrap();
    own_copy::mend(&home.join("d")).unwrap();
    assert_eq!(git(&home, &["status", "--porcelain"]), "?? d/new");
    assert_eq!(git(&home, &["for-each-ref", "refs/worktree"]), "");
}

#[test]
fn a_folder_cloned_again_gets_a_copy_of_its_own() {
    let world = World::new();
    let old = world.copy();
    write(&old.folder().join("a"), "stale\n");
    std::fs::remove_dir_all(world.home()).unwrap();
    start(&world.home(), "main");
    write(&world.home().join("a"), "today\n");
    save(&world.home(), "today");
    assert!(own_copy::find(&world.copies(), &scout(), &world.home()).is_none());
    let copy = world.copy();
    assert_ne!(copy.folder(), old.folder());
    assert_eq!(read(&copy.folder().join("a")), "today\n");
    assert_eq!(read(&old.folder().join("a")), "stale\n");
    let found = own_copy::find(&world.copies(), &scout(), &world.home());
    assert_eq!(found, Some(copy));
}

#[test]
fn no_copy_is_made_inside_the_repository_it_is_of() {
    let world = World::new();
    let inside = world.home().join("store/copies");
    let made = own_copy::make(
        &inside,
        &scout(),
        &world.home(),
        "Cris",
        Attached::default(),
    );
    assert_eq!(made, Ok(None));
    assert_eq!(git(&world.home(), &["status", "--porcelain"]), "");
}

#[test]
fn copies_inside_another_repository_are_not_files_of_it() {
    let world = World::new();
    start(&world.at("other"), "main");
    let copies = world.at("other/copies");
    let made = own_copy::make(
        &copies,
        &scout(),
        &world.home(),
        "Cris",
        Attached::default(),
    );
    assert!(made.unwrap().is_some());
    assert_eq!(git(&world.at("other"), &["status", "--porcelain"]), "");
}

#[test]
fn a_person_who_switched_branch_looks_again() {
    let world = World::new();
    let copy = world.copy();
    work(&copy);
    let seen = copy.look().unwrap().seen;
    git(&world.home(), &["checkout", "-q", "-b", "other"]);
    let before = world.persons();
    let said = copy.bring(&seen, "Cris").unwrap_err().to_string();
    assert_eq!(said, "The files changed since you looked. Look again.");
    assert_eq!(world.persons(), before);
}

#[test]
fn a_name_in_other_capitals_and_a_folder_that_became_a_file_are_brought() {
    let world = World::new();
    let copy = world.copy();
    git(&copy.folder(), &["mv", "a", "A"]);
    git(&copy.folder(), &["rm", "-q", "-r", "d"]);
    write(&copy.folder().join("d"), "a file now\n");
    save(&copy.folder(), "names");
    assert_eq!(bring(&copy), Ok(4));
    assert_eq!(read(&world.home().join("d")), "a file now\n");
    assert_eq!(read(&world.home().join("A")), "one\n");
    assert_eq!(git(&world.home(), &["status", "--porcelain"]), "");
}

#[test]
fn a_file_of_the_person_in_a_folder_that_became_a_file_is_named() {
    let world = World::new();
    write(&world.home().join(".git/info/exclude"), "*.key\n");
    let copy = world.copy();
    git(&copy.folder(), &["rm", "-q", "-r", "d"]);
    write(&copy.folder().join("d"), "a file now\n");
    save(&copy.folder(), "names");
    write(&world.home().join("d/my.key"), "mine\n");
    let before = world.persons();
    assert_eq!(
        bring(&copy).unwrap_err(),
        "Commit your own changes to d/my.key first."
    );
    assert_eq!(world.persons(), before);
}

#[test]
fn a_repository_the_agent_made_is_said_and_kept() {
    type Made = fn(&Path);
    let ways: [(&str, Made); 3] = [
        ("with a commit", |at| start(&at.join("tool"), "main")),
        ("without one", |at| {
            write(&at.join("tool/code"), "code\n");
            git(&at.join("tool"), &["init", "-q"]);
        }),
        ("committed", |at| {
            start(&at.join("tool"), "main");
            save(at, "tool");
        }),
    ];
    for (way, made) in ways {
        let world = World::new();
        let copy = world.copy();
        made(&copy.folder());
        let before = world.persons();
        let said = bring(&copy).unwrap_err();
        assert!(
            said.starts_with("ARK cannot bring a repository inside another one: tool"),
            "{way}: {said}"
        );
        assert_eq!(world.persons(), before, "{way}");
        assert_eq!(copy.tidy(), Ok(false), "{way}");
        assert!(copy.folder().join("tool").exists(), "{way}");
    }
}

#[test]
fn edits_git_was_told_not_to_look_at_are_kept_on_both_sides() {
    for flag in ["--skip-worktree", "--assume-unchanged"] {
        let world = World::new();
        let copy = world.copy();
        git(&copy.folder(), &["update-index", flag, "b"]);
        write(&copy.folder().join("b"), "only here\n");
        assert_eq!(copy.tidy(), Ok(false), "{flag}");
        assert_eq!(read(&copy.folder().join("b")), "only here\n", "{flag}");

        git(&world.home(), &["update-index", flag, "a"]);
        write(&world.home().join("a"), "my settings\n");
        write(&copy.folder().join("a"), "agent\n");
        save(&copy.folder(), "agent");
        let said = bring(&copy).unwrap_err();
        assert_eq!(said, "Commit your own changes to a first.", "{flag}");
        assert_eq!(read(&world.home().join("a")), "my settings\n", "{flag}");
    }
}

#[test]
fn a_repository_deep_in_the_folder_means_no_copy() {
    let world = World::new();
    write(&world.home().join(".git/info/exclude"), "/parts/\n");
    start(&world.home().join("parts/one/two/tool"), "main");
    assert_eq!(world.try_copy(), None);
}

#[test]
fn a_branch_under_the_name_gives_the_next_free_one() {
    let world = World::new();
    git(&world.home(), &["branch", "ark/cris/deep"]);
    let copy = world.copy();
    assert_eq!(copy.look().unwrap().branch, "ark/cris-2");
    let world = World::new();
    git(&world.home(), &["branch", "ark"]);
    git(&world.home(), &["branch", "agent"]);
    assert_eq!(world.copy().look().unwrap().branch, "ark-cris");
}

#[test]
fn of_two_brings_at_once_one_wins_and_the_other_reads_a_sentence() {
    for _ in 0..5 {
        let world = World::new();
        let copy = world.copy();
        work(&copy);
        let seen = copy.look().unwrap().seen;
        let both = std::thread::scope(|scope| {
            let one = || copy.bring(&seen, "Cris").map_err(|error| error.to_string());
            let (a, b) = (scope.spawn(one), scope.spawn(one));
            [a.join().unwrap(), b.join().unwrap()]
        });
        let changed = "The files changed since you looked. Look again.".to_string();
        assert!(both.contains(&Ok(5)), "{both:?}");
        assert!(both.contains(&Err(changed)), "{both:?}");
        assert_eq!(git(&world.home(), &["status", "--porcelain"]), "");
    }
}

#[test]
fn a_default_branch_behind_its_remote_starts_from_the_remote() {
    let world = World::new();
    let far = world.at("far");
    std::fs::rename(world.home(), &far).unwrap();
    let to = world.home();
    git(
        &world.at(""),
        &["clone", "-q", &far.to_string_lossy(), &to.to_string_lossy()],
    );
    write(&far.join("a"), "from the remote\n");
    save(&far, "remote");
    git(&world.home(), &["fetch", "-q"]);
    let copy = world.copy();
    assert_eq!(read(&copy.folder().join("a")), "from the remote\n");
    assert_eq!(copy.tidy(), Ok(true), "all of it is in the remote's branch");
    assert!(!is_branch(&world.home(), "ark/cris"));
}

#[test]
fn a_start_or_a_removal_that_was_cut_is_cleared_and_never_used() {
    let world = World::new();
    let copy = world.copy();
    let top = copy.folder();
    let name = top.file_name().unwrap().to_string_lossy().into_owned();
    let making = world.copies().join(format!("{name}.making"));
    let going = world.copies().join(format!("{name}.going"));
    let home = world.home();
    let find = || own_copy::find(&world.copies(), &scout(), &home);
    let clear = || own_copy::clear(&world.copies(), &scout().scope, &home);
    let moved = |from: &Path, to: &Path| {
        let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
        git(&home, &["worktree", "move", &from, &to]);
    };

    moved(&top, &making);
    std::fs::remove_file(making.join("a")).unwrap();
    assert_eq!(find(), None);
    clear();
    assert!(!making.exists());
    assert!(!is_branch(&home, "ark/cris"));

    let copy = world.copy();
    assert_eq!(copy.folder(), top);
    moved(&top, &going);
    std::fs::remove_file(going.join("a")).unwrap();
    assert_eq!(find(), None);
    clear();
    assert!(!going.exists());

    world.copy();
    moved(&top, &going);
    write(&going.join("late"), "written at the last moment\n");
    clear();
    assert!(going.join("late").exists());
    assert_ne!(world.copy().folder(), top);
}

#[test]
fn each_chat_has_a_copy_and_a_branch_of_its_own() {
    let world = World::new();
    let make = |of: &str| {
        let none = Attached::default();
        own_copy::make(&world.copies(), &chat(of), &world.home(), "Cris", none)
            .unwrap()
            .unwrap()
    };
    let (one, two) = (make("first"), make("second"));
    assert_ne!(one.folder(), two.folder());
    write(&one.folder().join("a"), "one\n");
    let find = |of: &str| own_copy::find(&world.copies(), &chat(of), &world.home());
    assert_eq!(find("first"), Some(one.clone()));
    assert_eq!(find("second"), Some(two.clone()));
    assert_eq!(find("third"), None);
    let scope = scout().scope;
    let all = own_copy::of_scope(&world.copies(), &scope, &world.home());
    assert_eq!(all.len(), 2);
    assert!(two.tidy().unwrap());
    assert_eq!(read(&one.folder().join("a")), "one\n");
    let branches = git(&world.home(), &["branch", "--format=%(refname:short)"]);
    assert_eq!(branches, "ark/cris\nmain");
}

#[test]
fn work_left_in_the_persons_folder_is_the_chats_that_did_it() {
    let world = World::new();
    let home = world.home();
    let now = || {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        at.unwrap().as_millis() as u64
    };
    let pause = || std::thread::sleep(std::time::Duration::from_millis(1100));
    let ran = |work: &dyn Fn()| {
        pause();
        let from = now();
        work();
        let to = now();
        pause();
        [Ran { from, to }]
    };
    let left = |runs: &[Ran]| own_copy::holds_work(&home, runs, Default::default).unwrap();

    write(&home.join("persons"), "not of an agent\n");
    let nothing = ran(&|| {});
    assert!(!left(&nothing), "the person's own file is not the chat's");
    assert!(!left(&[]));

    let wrote = ran(&|| write(&home.join("d/new"), "x\n"));
    assert!(left(&wrote));
    assert!(!left(&nothing), "another chat's file is not this one's");
    std::fs::remove_file(home.join("d/new")).unwrap();
    assert!(!left(&nothing));

    let removed = ran(&|| std::fs::remove_file(home.join("b")).unwrap());
    assert!(left(&removed), "a file that is gone is work too");
    pause();
    write(&home.join("later"), "x\n");
    assert!(left(&removed), "also after the folder changed again");
    std::fs::remove_file(home.join("later")).unwrap();
    git(&home, &["checkout", "-q", "b"]);

    let committed = ran(&|| {
        git(&home, &["switch", "-q", "-c", "work"]);
        write(&home.join("a"), "two\n");
        git(&home, &["commit", "-q", "-m", "work", "a"]);
    });
    assert!(
        left(&committed),
        "on a branch that is not in the default one"
    );
    assert!(!left(&nothing));
    git(&home, &["branch", "-f", "main", "work"]);
    assert!(!left(&committed), "merged, it is finished");

    let wrote = ran(&|| write(&home.join("a"), "three\n"));
    write(&home.join("a"), "the person went on\n");
    assert!(!left(&wrote));
    let known = || ["a".to_string()].into();
    assert!(own_copy::holds_work(&home, &wrote, known).unwrap());
}

#[test]
fn the_persons_merge_options_change_nothing_of_a_bring() {
    let options = [
        ("branch.main.mergeoptions", "--autostash", true),
        ("merge.autostash", "true", true),
        ("branch.main.mergeoptions", "--squash", true),
        // These lose the agent's files only while nothing is staged.
        ("branch.main.mergeoptions", "-s ours", false),
        ("pull.twohead", "ours", false),
    ];
    for (key, option, stage) in options {
        let world = World::new();
        let home = world.home();
        write(&home.join("notes"), "a\n");
        git(&home, &["add", "notes"]);
        git(&home, &["commit", "-q", "-m", "notes"]);
        git(&home, &["config", key, option]);
        let copy = world.copy();
        write(&copy.folder().join("a"), "agent\n");
        if stage {
            write(&home.join("notes"), "staged\n");
            git(&home, &["add", "notes"]);
        }
        bring(&copy).unwrap();
        assert_eq!(read(&home.join("a")), "agent\n", "{option}");
        let status = git(&home, &["status", "--porcelain"]);
        assert_eq!(status, if stage { "M  notes" } else { "" }, "{option}");
    }
}
