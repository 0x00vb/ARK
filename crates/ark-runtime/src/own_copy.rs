//! An agent's own copy of the person's folder, while another agent works in that folder
//! (ADR 0190). It is a git worktree on a branch of its own, so it exists only for a folder git
//! tracks. That it is on the disk is the state: the branch, what changed and whether it was
//! merged are asked of git each time and kept nowhere else.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ark_os::git::{self, Failed};
use serde::Serialize;

use crate::folder::SKIPPED;

mod bring;

pub use bring::mend;

/// The largest diff of one file that is shown, and of all of them.
const DIFF_FILE: usize = 256 * 1024;
const DIFF_ALL: usize = 2 * 1024 * 1024;
/// A folder with more folders than this is shared: looking through it would hold up the others.
const FOLDERS: usize = 100_000;
/// How the branches ARK makes start. The next one for a repository with a branch named `ark`.
const BRANCHES: [&str; 3] = ["ark/", "agent/", "ark-"];
/// What git keeps while a merge, a rebase or the like waits for more.
const UNFINISHED: [&str; 7] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "rebase-merge",
    "rebase-apply",
    "sequencer",
];

/// A copy that exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnCopy {
    /// The top folder of the copy, and of the repository the person's folder is in.
    top: PathBuf,
    home_top: PathBuf,
    /// The person's folder inside its repository. Empty when it is the top.
    inside: PathBuf,
}

/// How a file differs from the person's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Added,
    Changed,
    Removed,
}

impl Kind {
    fn of(letter: &str) -> Kind {
        match letter {
            "A" => Kind::Added,
            "D" => Kind::Removed,
            _ => Kind::Changed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub path: String,
    pub kind: Kind,
    /// Its diff. `None` when it is too large to show.
    pub diff: Option<String>,
}

/// Whether the work can be brought into the person's folder now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Bring {
    /// The person's folder has all of it.
    Nothing,
    Ready,
    /// Both sides changed the same lines of these files.
    Conflict {
        #[serde(rename = "conflicts")]
        files: Vec<String>,
    },
    /// The person has not committed their own changes to these files.
    Unsaved {
        #[serde(rename = "unsaved")]
        files: Vec<String>,
    },
    /// The person's folder has no branch checked out, so there is none to bring it into.
    NoBranch,
    /// The person's folder is in the middle of a merge, a rebase or the like.
    Merging,
    /// The agent's copy is.
    Unfinished,
    /// These folders are repositories of their own: git would bring only their names.
    Repository {
        #[serde(rename = "repositories")]
        files: Vec<String>,
    },
    /// Bringing it was cut, and these files of the person's folder are not as they were.
    Halfway {
        #[serde(rename = "halfway")]
        files: Vec<String>,
    },
}

/// What a copy holds that the person's folder does not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Look {
    /// The branch the agent is on.
    pub branch: String,
    /// The branch of the person's folder.
    pub into: String,
    /// Names exactly this content of both sides ([`OwnCopy::bring`]).
    pub seen: String,
    #[serde(flatten)]
    pub bring: Bring,
    pub files: Vec<Change>,
}

/// Why it was not brought. The person's folder is as it was, but for [`Bring::Halfway`].
#[derive(Debug, PartialEq, Eq)]
pub enum NotBrought {
    /// One side changed after the person looked.
    Changed,
    Not(Bring),
    Git(Failed),
}

impl From<Failed> for NotBrought {
    fn from(failed: Failed) -> Self {
        NotBrought::Git(failed)
    }
}

impl std::fmt::Display for NotBrought {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotBrought::Changed => f.write_str("The files changed since you looked. Look again."),
            NotBrought::Not(bring) => f.write_str(&bring.words()),
            NotBrought::Git(failed) if failed.said.contains(".lock'") => write!(
                f,
                "Nothing was brought: another git is at work there, or one was stopped and left a file behind. If none is running, delete that file. Git said: {failed}"
            ),
            NotBrought::Git(failed) => write!(f, "Nothing was brought. Git said: {failed}"),
        }
    }
}

impl std::error::Error for NotBrought {}

impl Bring {
    /// Why this cannot be brought, for the person. `None` when it can, or there is nothing.
    pub fn refusal(&self) -> Option<String> {
        (!matches!(self, Bring::Nothing | Bring::Ready)).then(|| self.words())
    }

    fn words(&self) -> String {
        match self {
            Bring::Nothing => "Your folder has all of it already.".into(),
            Bring::Ready => "It can be brought.".into(),
            Bring::Conflict { files } => format!(
                "You and the agent changed the same lines of {}.",
                files.join(", ")
            ),
            Bring::Unsaved { files } => {
                format!("Commit your own changes to {} first.", files.join(", "))
            }
            Bring::NoBranch => "Your folder has no branch checked out. Check one out first.".into(),
            Bring::Merging => "Your folder is in the middle of a merge or a rebase. Finish it first.".into(),
            Bring::Unfinished => "The agent stopped in the middle of a merge or a rebase. Ask it to finish.".into(),
            Bring::Repository { files } => format!(
                "ARK cannot bring a repository inside another one: {}.",
                files.join(", ")
            ),
            Bring::Halfway { files } => format!(
                "It stopped halfway, and these files of your folder could not be put back: {}. Free some space, close what uses git there, and look again.",
                files.join(", ")
            ),
        }
    }
}

/// What the message that starts the work brings along.
#[derive(Clone, Copy, Default)]
pub struct Attached<'a> {
    /// Files of the person's folder that are not in git and are named here go into the copy.
    pub text: &'a str,
    pub files: &'a [String],
}

/// Told to an agent that shares the folder because no copy could be made of it.
pub const SHARED: &str = "Another agent is working in this same folder now. Change only the files your task needs, and do not switch branches, commit its files or undo its changes.";

/// The copy of `scope` under `copies`, when there is one of `home`.
pub fn find(copies: &Path, scope: &str, home: &Path) -> Option<OwnCopy> {
    let named = place(scope, home);
    let mut there: Vec<PathBuf> = std::fs::read_dir(copies)
        .ok()?
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let more = name.to_str().and_then(|name| name.strip_prefix(&named));
            more.is_some_and(|more| more.is_empty() || more.starts_with('-'))
        })
        .map(|entry| entry.path())
        .filter(|top| !is_cut(top) && top.join(".git").is_file())
        .collect();
    there.sort();
    let (home_top, inside) = repository(home)?;
    // One made of a repository that was at this path before is not used: its files are old.
    let top = there.into_iter().find(|top| belongs(&home_top, top))?;
    Some(OwnCopy {
        top,
        home_top,
        inside,
    })
}

/// Every scope that has a copy under `copies`.
pub fn scopes(copies: &Path) -> BTreeSet<String> {
    let Ok(entries) = std::fs::read_dir(copies) else {
        return BTreeSet::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (scope, _) = name.split_once('.')?;
            (!scope.is_empty()).then(|| scope.to_string())
        })
        .collect()
}

/// Make the copy of `home` for `scope`, on a new branch named after `name`, cut from the
/// repository's default branch. `None` when `home` has nothing a copy could be made from: it
/// is not in git, has no commit, is not tracked, holds repositories of its own that a copy
/// would lack, or `copies` is inside its repository.
pub fn make(
    copies: &Path,
    scope: &str,
    home: &Path,
    name: &str,
    attached: Attached<'_>,
) -> Result<Option<OwnCopy>, Failed> {
    let Some((home_top, inside)) = repository(home) else {
        return Ok(None);
    };
    let Some(base) = base(&home_top) else {
        return Ok(None);
    };
    let tracked = inside.as_os_str().is_empty()
        || git::run(
            &home_top,
            &["cat-file", "-e", &format!("{base}:{}", slashed(&inside))],
        )
        .is_ok();
    if !tracked || holds_repositories(&home_top, home) {
        return Ok(None);
    }
    std::fs::create_dir_all(copies).map_err(unread)?;
    let real = |path: &Path| std::fs::canonicalize(path).map_err(unread);
    if real(copies)?.starts_with(real(&home_top)?) {
        return Ok(None);
    }
    // The store may be in another repository, which must not take the copies for its files.
    std::fs::write(copies.join(".gitignore"), "*\n").map_err(unread)?;
    let named = place(scope, home);
    sweep(copies, &home_top, &named);
    let free = |top: &PathBuf| {
        let taken = |at: &Path| at.symlink_metadata().is_ok();
        ![top, &making(top), &going(top)]
            .into_iter()
            .any(|at| taken(at))
    };
    let top = (1..)
        .map(|n| match n {
            1 => copies.join(&named),
            n => copies.join(format!("{named}-{n}")),
        })
        .find(free)
        .expect("the numbers do not end");
    // Made under another name, so a copy that is there is whole.
    let making = making(&top);
    let branch = free_branch(&home_top, name)?;
    let to = making.to_string_lossy();
    let mark = format!("branch.{branch}.arkcopy");
    // The mark comes first: a branch left by a cut start is then found and deleted.
    let made = git::run(&home_top, &["config", &mark, &copy_name(&top)])
        .and_then(|_| {
            let add = ["worktree", "add", "-q", "-f", "-f", "--detach", &to, &base];
            git::run(&home_top, &add)
        })
        .and_then(|_| git::run(&making, &["switch", "-q", "--no-track", "-c", &branch]))
        .and_then(|_| moved(&home_top, &making, &top));
    if let Err(failed) = made {
        sweep(copies, &home_top, &named);
        return Err(failed);
    }
    let copy = OwnCopy {
        top,
        home_top,
        inside,
    };
    copy.take_attached(home, attached);
    Ok(Some(copy))
}

impl OwnCopy {
    /// The folder the agent works in: the person's folder, in the copy.
    pub fn folder(&self) -> PathBuf {
        self.top.join(&self.inside)
    }

    /// What the agent is told about where it works.
    pub fn told(&self) -> String {
        let submodules = match self.top.join(".gitmodules").exists() {
            true => " Its submodules are empty until you run git submodule update --init.",
            false => "",
        };
        format!(
            "You work in a copy of the person's repository that is only yours, on branch {}, because another agent is or was working in their folder ({}). It starts from what is committed: changes the person has not committed are not here. Commit here; the person brings your work into their folder. Files git ignores (.env, node_modules) are not here.{submodules} To start from another branch the person names, switch to a new branch cut from it.",
            self.branch(),
            self.home_top.join(&self.inside).display(),
        )
    }

    /// The branch the agent is on, or the commit when it is on none.
    fn branch(&self) -> String {
        branch_of(&self.top)
            .or_else(|| git::text(&self.top, &["rev-parse", "--short", "HEAD"]).ok())
            .unwrap_or_default()
    }

    /// What the copy holds that the person's folder does not, and whether it can be brought.
    /// Changes nothing on either side.
    pub fn look(&self) -> Result<Look, Failed> {
        self.compared().map(|(look, _)| look)
    }

    fn compared(&self) -> Result<(Look, Sides), Failed> {
        let home = commit(&self.home_top, "HEAD")?;
        let head = commit(&self.top, "HEAD")?;
        let into = branch_of(&self.home_top);
        let at = format!("{home}:{}:{head}", into.as_deref().unwrap_or_default());
        if let Some(bring) = self.not_plain()? {
            let look = Look {
                branch: self.branch(),
                into: into.unwrap_or_default(),
                seen: at.clone(),
                bring,
                files: Vec::new(),
            };
            let sides = Sides {
                seen: at,
                home,
                work: head.clone(),
                head,
                merged: None,
            };
            return Ok((look, sides));
        }
        let work = self.saved(&head)?;
        let sides = Sides {
            seen: format!("{at}:{}", work.tree),
            home,
            head,
            work: work.commit,
            merged: None,
        };
        let look = |bring, files| Look {
            branch: self.branch(),
            into: into.clone().unwrap_or_default(),
            seen: sides.seen.clone(),
            bring,
            files,
        };
        if is_ancestor(&self.home_top, &sides.work, &sides.home) {
            return Ok((look(Bring::Nothing, Vec::new()), sides));
        }
        let merged = git::run(
            &self.home_top,
            &[
                "merge-tree",
                "--write-tree",
                "-z",
                "--name-only",
                "--no-messages",
                &sides.home,
                &sides.work,
            ],
        );
        let (tree, conflicts) = match merged {
            Ok(out) => (git::entries(&out).into_iter().next(), Vec::new()),
            Err(failed) if failed.code == Some(1) => {
                let mut said = git::entries(&failed.out).into_iter();
                (
                    said.next(),
                    said.collect::<BTreeSet<_>>().into_iter().collect(),
                )
            }
            Err(failed) => return Err(failed),
        };
        let Some(tree) = tree else {
            return Err(Failed {
                code: None,
                out: Vec::new(),
                said: "git did not say what the merge gives".into(),
            });
        };
        if !conflicts.is_empty() {
            let base = git::text(&self.home_top, &["merge-base", &sides.home, &sides.work])?;
            let files = changes(&self.home_top, &base, &sides.work)?;
            return Ok((look(Bring::Conflict { files: conflicts }, files), sides));
        }
        let files = changes(&self.home_top, &sides.home, &tree)?;
        let differs = differs(&self.home_top, &sides.home, &tree)?;
        let repositories: Vec<String> = differs
            .iter()
            .filter(|file| file.repository)
            .map(|file| file.path.clone())
            .collect();
        let unsaved = self.in_the_way(&differs)?;
        let bring = if unfinished(&self.home_top)? {
            Bring::Merging
        } else if into.is_none() {
            Bring::NoBranch
        } else if !repositories.is_empty() {
            Bring::Repository {
                files: repositories,
            }
        } else if !unsaved.is_empty() {
            Bring::Unsaved { files: unsaved }
        } else {
            Bring::Ready
        };
        Ok((
            look(bring, files),
            Sides {
                merged: Some(tree),
                ..sides
            },
        ))
    }

    /// Why git's answers about the two sides would not be what they seem.
    fn not_plain(&self) -> Result<Option<Bring>, Failed> {
        let files = self.halfway()?;
        if !files.is_empty() {
            return Ok(Some(Bring::Halfway { files }));
        }
        if unfinished(&self.top)? {
            return Ok(Some(Bring::Unfinished));
        }
        let mut files = self.untracked()?;
        files.retain(|file| file.ends_with('/'));
        Ok((!files.is_empty()).then_some(Bring::Repository { files }))
    }

    /// Remove the copy when nothing in it would be lost: it is in the middle of nothing, no file
    /// is unsaved, and every commit is in the default branch. The branches ARK made for it go
    /// too when they hold nothing else. Whether it is gone.
    pub fn tidy(&self) -> Result<bool, Failed> {
        let head = commit(&self.top, "HEAD")?;
        if unfinished(&self.top)?
            || joined(&self.home_top, &head).is_none()
            || !hidden(&self.top)?.is_empty()
            || self.left_behind()?
        {
            return Ok(false);
        }
        let Some(given) = self.only_given()? else {
            return Ok(false);
        };
        // Under another name first: a copy that is there is whole, also when this is cut.
        let going = OwnCopy {
            top: going(&self.top),
            ..self.clone()
        };
        moved(&self.home_top, &self.top, &going.top)?;
        if let Err(failed) = going.remove(&given) {
            moved(&self.home_top, &going.top, &self.top)?;
            return Err(failed);
        }
        forget_branches(&self.home_top, &copy_name(&self.top));
        Ok(true)
    }

    /// Whether the agent committed on no branch and then left: only the copy knows those.
    fn left_behind(&self) -> Result<bool, Failed> {
        let moves = git::text(&self.top, &["reflog", "--format=%gs", "HEAD"])?;
        let left: BTreeSet<&str> = moves
            .lines()
            .filter_map(|line| {
                line.strip_prefix("checkout: moving from ")?
                    .split(' ')
                    .next()
            })
            .filter(|from| from.len() >= 40 && from.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .collect();
        let lost = left.into_iter().any(|at| {
            let kept = ["for-each-ref", "--count=1", "--contains", at];
            git::run(&self.top, &kept).is_ok_and(|refs| refs.is_empty())
        });
        Ok(lost)
    }

    /// Git keeps the copy itself when it finds a file that is not one of `given`.
    fn remove(&self, given: &[String]) -> Result<(), Failed> {
        for file in given.iter().filter(|file| self.given(file)) {
            std::fs::remove_file(self.top.join(file)).map_err(unread)?;
        }
        let top = self.top.to_string_lossy();
        git::run(&self.home_top, &["worktree", "remove", &top]).map(drop)
    }

    fn untracked(&self) -> Result<Vec<String>, Failed> {
        git::run(
            &self.top,
            &["ls-files", "-z", "--others", "--exclude-standard"],
        )
        .map(|out| git::entries(&out))
    }

    /// Whether `file` of the copy is the person's own, given with a message.
    fn given(&self, file: &str) -> bool {
        same_file(&self.top.join(file), &self.home_top.join(file))
    }

    /// The untracked files here when all of them are the person's own. `None` when a file is only
    /// here: not committed, or ignored by git and not made again by a tool.
    fn only_given(&self) -> Result<Option<Vec<String>>, Failed> {
        let status = git::run(
            &self.top,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignored=matching",
                "--ignore-submodules=none",
                "--no-renames",
            ],
        )?;
        let made_again = |path: &str| {
            let name = path.trim_end_matches('/').rsplit('/').next();
            name.is_some_and(|name| SKIPPED.contains(&name) || name == ".DS_Store")
        };
        let mut given = Vec::new();
        for entry in git::entries(&status) {
            let (state, path) = entry.split_at_checked(3).unwrap_or((&entry, ""));
            match state {
                "?? " | "!! " if self.given(path) => given.push(path.to_string()),
                "!! " if made_again(path) => {}
                _ => return Ok(None),
            }
        }
        Ok(Some(given))
    }

    /// The files of the copy as a commit of their own when they differ from `head`, without
    /// touching what the agent staged.
    fn saved(&self, head: &str) -> Result<Saved, Failed> {
        let index = self
            .top
            .join(git::text(&self.top, &["rev-parse", "--git-path", "index"])?);
        let mine = index.with_extension(format!("ark-{}", uuid::Uuid::new_v4().simple()));
        let with = |args: &[&str]| {
            let mut asked = git::command(&self.top, args);
            asked
                .env("GIT_INDEX_FILE", &mine)
                .env("GIT_LITERAL_PATHSPECS", "1");
            git::output(asked)
        };
        let tree = std::fs::copy(&index, &mine)
            .map_err(unread)
            .and_then(|_| {
                let given: Vec<String> = self
                    .untracked()?
                    .into_iter()
                    .filter(|file| self.given(file))
                    .collect();
                with(&["add", "-A"])?;
                for file in &given {
                    with(&["rm", "-q", "--cached", "--", file])?;
                }
                with(&["write-tree"])
            })
            .map(|out| String::from_utf8_lossy(&out).trim().to_string());
        let _ = std::fs::remove_file(&mine);
        let tree = tree?;
        let same = git::text(&self.top, &["rev-parse", &format!("{head}^{{tree}}")])? == tree;
        let commit = match same {
            true => head.to_string(),
            // One date, so looking twice makes the same commit and not another one.
            false => self.record_at(Some("@0 +0000"), &tree, &[head], "Files not committed")?,
        };
        Ok(Saved { tree, commit })
    }

    /// A commit of `tree`, on no branch.
    fn record(&self, tree: &str, parents: &[&str], message: &str) -> Result<String, Failed> {
        self.record_at(None, tree, parents, message)
    }

    fn record_at(
        &self,
        date: Option<&str>,
        tree: &str,
        parents: &[&str],
        message: &str,
    ) -> Result<String, Failed> {
        let mut args = vec!["commit-tree", "-m", message];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        args.push(tree);
        let mut asked = git::command(&self.home_top, &args);
        if git::run(&self.home_top, &["var", "GIT_COMMITTER_IDENT"]).is_err() {
            for role in ["AUTHOR", "COMMITTER"] {
                asked
                    .env(format!("GIT_{role}_NAME"), "ARK")
                    .env(format!("GIT_{role}_EMAIL"), "ark@localhost");
            }
        }
        if let Some(date) = date {
            asked
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date);
        }
        git::output(asked).map(|out| String::from_utf8_lossy(&out).trim().to_string())
    }

    fn take_attached(&self, home: &Path, attached: Attached<'_>) {
        let mut files: BTreeSet<String> = attached.files.iter().cloned().collect();
        if !attached.text.is_empty() {
            let loose = git::run(home, &["ls-files", "-z", "--others", "--exclude-standard"]);
            let loose = git::entries(&loose.unwrap_or_default());
            files.extend(
                loose
                    .into_iter()
                    .filter(|file| attached.text.contains(file.as_str())),
            );
        }
        for file in files {
            let (from, to) = (home.join(&file), self.folder().join(&file));
            let inside = Path::new(&file)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)));
            if !inside || !from.is_file() || to.exists() {
                continue;
            }
            let copied = to
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::copy(&from, &to));
            if let Err(error) = copied {
                tracing::warn!(%file, %error, "an attached file did not go into the agent's copy");
            }
        }
    }
}

struct Saved {
    tree: String,
    commit: String,
}

struct Sides {
    seen: String,
    /// The commit the person's folder is on.
    home: String,
    /// The commit the agent is on, and the one with its uncommitted files.
    head: String,
    work: String,
    /// The files of both together, when they do not conflict.
    merged: Option<String>,
}

fn unread(error: std::io::Error) -> Failed {
    Failed {
        code: None,
        out: Vec::new(),
        said: error.to_string(),
    }
}

/// What the folder of the copy of `home` for `scope` is called. Another folder is another copy,
/// so choosing one for the agent and going back finds the first again.
fn place(scope: &str, home: &Path) -> String {
    let of = blake3::hash(home.to_string_lossy().as_bytes()).to_hex();
    format!("{scope}.{}", &of[..8])
}

/// Where the copy at `top` is while it is made: no agent works in it yet.
fn making(top: &Path) -> PathBuf {
    top.with_file_name(format!("{}.making", copy_name(top)))
}

/// Where the copy at `top` is while it is removed.
fn going(top: &Path) -> PathBuf {
    top.with_file_name(format!("{}.going", copy_name(top)))
}

fn is_cut(top: &Path) -> bool {
    top.extension()
        .is_some_and(|end| end == "making" || end == "going")
}

fn moved(home_top: &Path, from: &Path, to: &Path) -> Result<(), Failed> {
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    git::run(home_top, &["worktree", "move", "-f", "-f", &from, &to]).map(drop)
}

/// Remove what a start or a removal that was cut left of the copies of `home` for `scope`.
pub fn clear(copies: &Path, scope: &str, home: &Path) {
    if let Some((home_top, _)) = repository(home) {
        sweep(copies, &home_top, &place(scope, home));
    }
}

fn sweep(copies: &Path, home_top: &Path, named: &str) {
    for entry in std::fs::read_dir(copies).into_iter().flatten().flatten() {
        let at = entry.path();
        let ours = is_cut(&at) && copy_name(&at).starts_with(named);
        if ours && holds_nothing(home_top, &at) {
            if let Err(error) = forget(home_top, &at) {
                tracing::warn!(at = %at.display(), %error, "what was left of a copy stayed");
            }
        }
    }
    for of in marked(home_top).into_iter().map(|(_, of)| of) {
        let mine = of.starts_with(named) && !copies.join(&of).exists();
        if mine {
            forget_branches(home_top, &of);
        }
    }
}

/// Whether nothing in what is left of a copy is only there. No agent worked in one that was
/// being made, and one that was being removed can only lack files.
fn holds_nothing(home_top: &Path, at: &Path) -> bool {
    at.extension().is_some_and(|end| end == "making")
        || belongs(home_top, at)
            && git::run(at, &["status", "--porcelain=v1", "-z", "--no-renames"]).is_ok_and(|said| {
                git::entries(&said)
                    .iter()
                    .all(|entry| entry.starts_with(" D"))
            })
}

/// The top folder of the checkout `folder` is in.
pub fn checkout(folder: &Path) -> Option<&Path> {
    folder.ancestors().find(|at| at.join(".git").exists())
}

/// What marks a branch as made for the copy at `top`.
fn copy_name(top: &Path) -> String {
    let name = top.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Where the `.git` of a checkout leads: itself, or the folder its file names.
fn git_folder(top: &Path) -> Option<PathBuf> {
    let at = top.join(".git");
    if at.is_dir() {
        return std::fs::canonicalize(at).ok();
    }
    let said = std::fs::read_to_string(at).ok()?;
    std::fs::canonicalize(top.join(said.strip_prefix("gitdir:")?.trim())).ok()
}

/// The folder the worktrees of the repository at `top` share.
fn common_folder(top: &Path) -> Option<PathBuf> {
    let own = git_folder(top)?;
    match std::fs::read_to_string(own.join("commondir")) {
        Ok(said) => std::fs::canonicalize(own.join(said.trim())).ok(),
        Err(_) => Some(own),
    }
}

/// Whether `top` is a worktree of the repository of `home_top`, and the one that repository
/// knows there. An agent can write the `.git` file of its copy: git must not follow it to
/// another repository, whose settings can start programs.
fn belongs(home_top: &Path, top: &Path) -> bool {
    let (Some(common), Some(own)) = (common_folder(home_top), git_folder(top)) else {
        return false;
    };
    let known = std::fs::read_to_string(own.join("gitdir")).unwrap_or_default();
    let real = |path: PathBuf| std::fs::canonicalize(path).ok();
    own.parent() == Some(common.join("worktrees").as_path())
        && real(own.join(known.trim())).is_some_and(|known| Some(known) == real(top.join(".git")))
}

/// Whether `top` is in the middle of a merge, a rebase or the like, or has files with both
/// sides of a conflict in them.
fn unfinished(top: &Path) -> Result<bool, Failed> {
    let waits =
        git_folder(top).is_some_and(|own| UNFINISHED.iter().any(|name| own.join(name).exists()));
    Ok(waits || !git::run(top, &["ls-files", "-u", "-z"])?.is_empty())
}

/// The files of `top` that were changed after git was told not to look at them.
fn hidden(top: &Path) -> Result<Vec<String>, Failed> {
    let known = git::run(top, &["ls-files", "-v", "-z"])?;
    Ok(git::entries(&known)
        .into_iter()
        .filter(|entry| entry.starts_with(|tag: char| tag == 'S' || tag.is_ascii_lowercase()))
        .filter_map(|entry| entry.get(2..).map(str::to_string))
        .filter(|path| {
            let now = there(&top.join(path));
            now.is_some_and(|now| !version(top, "", path).is_ok_and(|known| known == now))
        })
        .collect())
}

/// What is in the file at `path`, or where the link there leads. `None` when it is neither.
fn there(path: &Path) -> Option<Vec<u8>> {
    match std::fs::read_link(path) {
        Ok(to) => Some(to.into_os_string().into_encoded_bytes()),
        Err(_) => std::fs::read(path).ok(),
    }
}

/// `path` as git writes it from `commit`, or from what is staged when that is empty.
fn version(top: &Path, commit: &str, path: &str) -> Result<Vec<u8>, Failed> {
    git::run(top, &["cat-file", "--filters", &format!("{commit}:{path}")])
}

/// Whether two names lead to one file, on a disk where capitals do not matter.
fn same_place(a: &Path, b: &Path) -> bool {
    let real = |path: &Path| {
        let folder = std::fs::canonicalize(path.parent()?).ok()?;
        let name = path.file_name()?.to_str()?.to_lowercase();
        Some((folder, name))
    };
    let one_name = real(a).is_some_and(|a| real(b) == Some(a));
    one_name && one_entry(a, b)
}

#[cfg(unix)]
fn one_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let of = |path: &Path| path.symlink_metadata().ok().map(|m| (m.dev(), m.ino()));
    of(a).is_some_and(|a| of(b) == Some(a))
}

#[cfg(not(unix))]
fn one_entry(a: &Path, b: &Path) -> bool {
    let of = |path: &Path| std::fs::canonicalize(path).ok();
    of(a).is_some_and(|a| of(b) == Some(a))
}

/// [`checkout`], and `folder` inside it.
fn repository(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let top = checkout(folder)?;
    let inside = folder.strip_prefix(top).ok()?;
    Some((top.to_path_buf(), inside.to_path_buf()))
}

/// Whether a folder inside `home` is a repository that the one of `home` does not know.
fn holds_repositories(home_top: &Path, home: &Path) -> bool {
    let known = |folder: &Path| {
        let inside = folder.strip_prefix(home).unwrap_or(folder);
        belongs(home_top, folder)
            || git::text(home, &["ls-files", "-s", "--", &slashed(inside)])
                .is_ok_and(|known| known.starts_with("160000 "))
    };
    let mut folders = vec![home.to_path_buf()];
    let mut seen = 0;
    while let Some(folder) = folders.pop() {
        seen += 1;
        if seen > FOLDERS {
            return true;
        }
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (at, name) = (entry.path(), entry.file_name());
            let looked_into = entry.file_type().is_ok_and(|kind| kind.is_dir())
                && name != ".git"
                && !SKIPPED.iter().any(|skipped| name == *skipped);
            if !looked_into {
                continue;
            }
            if !at.join(".git").exists() {
                folders.push(at);
            } else if !known(&at) {
                return true;
            }
        }
    }
    false
}

fn slashed(path: &Path) -> String {
    let parts: Vec<_> = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    parts.join("/")
}

fn commit(dir: &Path, name: &str) -> Result<String, Failed> {
    git::text(
        dir,
        &["rev-parse", "-q", "--verify", &format!("{name}^{{commit}}")],
    )
}

fn branch_of(dir: &Path) -> Option<String> {
    git::text(dir, &["symbolic-ref", "-q", "--short", "HEAD"]).ok()
}

fn is_ancestor(dir: &Path, older: &str, newer: &str) -> bool {
    git::run(dir, &["merge-base", "--is-ancestor", older, newer]).is_ok()
}

/// The default branch, on this computer and as last seen at the remote.
struct Default {
    local: Option<(String, String)>,
    remote: Option<(String, String)>,
}

/// The branch the remote names as its default, else `main` or `master`.
fn default_branch(top: &Path) -> Option<Default> {
    let of_remote = git::text(
        top,
        &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
    );
    let named = of_remote
        .ok()
        .and_then(|name| name.strip_prefix("origin/").map(str::to_string));
    let at = |name: String| commit(top, &name).ok().map(|at| (name, at));
    let found = named
        .iter()
        .map(String::as_str)
        .chain(["main", "master"])
        .map(|name| Default {
            local: at(format!("refs/heads/{name}")),
            remote: at(format!("refs/remotes/origin/{name}")),
        })
        .find(|found| found.local.is_some() || found.remote.is_some());
    found
}

/// The commit new work starts from: the default branch, the remote's when the local one is
/// behind it, else what is checked out. `None` when there is no commit.
fn base(top: &Path) -> Option<String> {
    match default_branch(top) {
        Some(Default {
            local: Some((_, local)),
            remote: Some((_, remote)),
        }) if is_ancestor(top, &local, &remote) => Some(remote),
        Some(Default { local, remote }) => local.or(remote).map(|(_, at)| at),
        None => commit(top, "HEAD").ok(),
    }
}

/// The side of the default branch that has `tip`. Only that counts as joined: what is checked
/// out can be the agent's own commit.
fn joined(top: &Path, tip: &str) -> Option<String> {
    let Default { local, remote } = default_branch(top)?;
    [local, remote]
        .into_iter()
        .flatten()
        .find(|(_, at)| is_ancestor(top, tip, at))
        .map(|(name, _)| name)
}

/// A branch name for `name` that is free. Git cannot have both `a` and `a/b`.
fn free_branch(top: &Path, name: &str) -> Result<String, Failed> {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let slug = match words.is_empty() {
        true => "agent".to_string(),
        false => words.join("-"),
    };
    let known = ["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"];
    let known = git::text(top, &known)?.to_lowercase();
    let is_branch = |name: &str| known.lines().any(|branch| branch == name);
    let taken = |name: &str| {
        let holds = format!("{name}/");
        known
            .lines()
            .any(|branch| branch == name || branch.starts_with(&holds))
    };
    let ours = BRANCHES
        .iter()
        .find(|start| !is_branch(start.trim_end_matches('/')))
        .expect("the last one is not in a folder");
    Ok((1..)
        .map(|n| match n {
            1 => format!("{ours}{slug}"),
            n => format!("{ours}{slug}-{n}"),
        })
        .find(|branch| !taken(branch))
        .expect("the numbers do not end"))
}

/// The branches ARK made, each with the copy it was made for.
fn marked(top: &Path) -> Vec<(String, String)> {
    let marked = ["config", "-z", "--get-regexp", r"^branch\..*\.arkcopy$"];
    git::entries(&git::run(top, &marked).unwrap_or_default())
        .into_iter()
        .filter_map(|entry| {
            let (key, of) = entry.split_once('\n')?;
            let branch = key.strip_prefix("branch.")?.strip_suffix(".arkcopy")?;
            Some((branch.to_string(), of.to_string()))
        })
        .collect()
}

/// Delete the branches ARK made for `copy` whose commits are all in the default branch. The
/// person's own stay, whatever their names. Git itself refuses one that is checked out anywhere
/// or has a commit the default branch lacks.
fn forget_branches(top: &Path, copy: &str) {
    for (branch, _) in marked(top).into_iter().filter(|(_, of)| of == copy) {
        let gone = match commit(top, &format!("refs/heads/{branch}")) {
            Ok(tip) => {
                let Some(into) = joined(top, &tip) else {
                    continue;
                };
                let remote = format!("branch.{branch}.remote=.");
                let merge = format!("branch.{branch}.merge={into}");
                git::run(
                    top,
                    &[
                        "-c", &remote, "-c", &merge, "branch", "-q", "-d", "--", &branch,
                    ],
                )
            }
            Err(_) => git::run(
                top,
                &["config", "--remove-section", &format!("branch.{branch}")],
            ),
        };
        if let Err(error) = gone {
            tracing::warn!(%branch, %error, "a branch with nothing of its own stayed");
        }
    }
}

fn forget(top: &Path, at: &Path) -> Result<(), Failed> {
    let to = at.to_string_lossy();
    if git::run(top, &["worktree", "remove", "-f", "-f", &to]).is_err() {
        std::fs::remove_dir_all(at).map_err(unread)?;
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    let size = |path: &Path| {
        let meta = path.symlink_metadata().ok()?;
        meta.is_file().then_some(meta.len())
    };
    size(a).is_some_and(|len| size(b) == Some(len))
        && matches!((std::fs::read(a), std::fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// A file that differs between two commits, as the first one has it.
struct Differs {
    path: String,
    kind: Kind,
    mode: String,
    object: String,
    /// One side is a repository of its own, not a file.
    repository: bool,
}

impl Differs {
    #[cfg(unix)]
    fn has_mode_of(&self, at: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        let runs = |mode: u32| mode & 0o111 != 0;
        at.symlink_metadata().is_ok_and(|there| {
            there.is_symlink() == (self.mode == "120000")
                && (there.is_symlink()
                    || runs(there.permissions().mode()) == (self.mode == "100755"))
        })
    }

    #[cfg(not(unix))]
    fn has_mode_of(&self, _: &Path) -> bool {
        true
    }
}

fn differs(top: &Path, from: &str, to: &str) -> Result<Vec<Differs>, Failed> {
    let ask = [
        "diff-tree",
        "-r",
        "-z",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        from,
        to,
    ];
    let out = git::entries(&git::run(top, &ask)?);
    Ok(out
        .chunks_exact(2)
        .filter_map(|entry| {
            let mut said = entry[0].trim_start_matches(':').split(' ');
            let (mode, new, object) = (said.next()?, said.next()?, said.next()?);
            Some(Differs {
                path: entry[1].clone(),
                kind: Kind::of(said.nth(1)?),
                mode: mode.into(),
                object: object.into(),
                repository: [mode, new].contains(&"160000"),
            })
        })
        .collect())
}

/// What differs from `from` to `to`, two commits or trees.
fn changes(top: &Path, from: &str, to: &str) -> Result<Vec<Change>, Failed> {
    let plain = [
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
    ];
    let ask = |more: &[&str]| git::run(top, &[&plain[..], more, &[from, to]].concat());
    let names = git::entries(&ask(&["--name-status", "-z"])?);
    let text = String::from_utf8_lossy(&ask(&[])?).into_owned();
    let mut diffs = split_diff(&text).into_iter();
    let mut shown = 0;
    Ok(names
        .chunks_exact(2)
        .map(|entry| {
            let diff = diffs.next().unwrap_or_default();
            shown += diff.len();
            Change {
                path: entry[1].clone(),
                kind: Kind::of(&entry[0]),
                diff: (diff.len() <= DIFF_FILE && shown <= DIFF_ALL).then(|| diff.to_string()),
            }
        })
        .collect())
}

/// One part per file. A line of a file's content never starts with `diff --git`: it has a mark
/// before it.
fn split_diff(text: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = text
        .match_indices("diff --git ")
        .map(|(at, _)| at)
        .filter(|at| *at == 0 || text.as_bytes()[at - 1] == b'\n')
        .collect();
    starts.push(text.len());
    starts
        .windows(2)
        .map(|pair| &text[pair[0]..pair[1]])
        .collect()
}
