//! An agent's own copy of the person's folder, while another agent works in that folder
//! (ADR 0190). It is a git worktree on a branch of its own, so it exists only for a folder git
//! tracks. That it is on the disk is the state: the branch, what changed and whether it was
//! merged are asked of git each time and kept nowhere else.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ark_os::git::{self, Failed};
use serde::Serialize;

use crate::folder::SKIPPED;

/// The largest diff of one file that is shown, and of all of them.
const DIFF_FILE: usize = 256 * 1024;
const DIFF_ALL: usize = 2 * 1024 * 1024;
/// Where the branches ARK makes are. The second for a repository with a branch named `ark`.
const BRANCHES: [&str; 2] = ["ark/", "agent/"];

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
    /// The person's folder is in the middle of a merge.
    Merging,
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

/// Why nothing was brought. The person's folder is as it was.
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
            Bring::Merging => "Your folder is in the middle of a merge. Finish it first.".into(),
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
    let top = place(copies, scope, home);
    if !top.join(".git").is_file() {
        return None;
    }
    let (home_top, inside) = repository(home)?;
    if !belongs(&home_top, &top) {
        tracing::warn!(copy = %top.display(), "a copy no longer names its repository: it is not used");
        return None;
    }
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
            Some(scope.to_string())
        })
        .collect()
}

/// Make the copy of `home` for `scope`, on a new branch named after `name`, cut from the
/// repository's default branch. `None` when `home` has nothing a copy could be made from: it
/// is not in git, has no commit, is not tracked, or holds repositories of its own that a copy
/// would lack.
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
    if !tracked || holds_repositories(home) {
        return Ok(None);
    }
    std::fs::create_dir_all(copies).map_err(unread)?;
    let top = place(copies, scope, home);
    // Made under another name, so a copy that is there is whole.
    let making = top.with_extension("making");
    forget(&home_top, &making)?;
    let branch = free_branch(&home_top, name);
    let to = making.to_string_lossy();
    let added = git::run(
        &home_top,
        &[
            "worktree",
            "add",
            "-q",
            "-f",
            "--no-track",
            "-b",
            &branch,
            &to,
            &base,
        ],
    )
    .and_then(|_| {
        git::run(
            &home_top,
            &["worktree", "move", &to, &top.to_string_lossy()],
        )
    });
    if let Err(failed) = added {
        forget(&home_top, &making)?;
        delete_branch(&home_top, &branch, &base);
        return Err(failed);
    }
    if let Err(error) = git::run(
        &home_top,
        &[
            "config",
            &format!("branch.{branch}.arkcopy"),
            &copy_name(&top),
        ],
    ) {
        tracing::warn!(%branch, %error, "a branch was not marked as made by ARK: it will stay");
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
        let work = self.saved(&head)?;
        let into = branch_of(&self.home_top);
        let sides = Sides {
            seen: format!("{home}:{head}:{}", work.tree),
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
        let unsaved = self.in_the_way(&files)?;
        let bring = if into.is_none() {
            Bring::NoBranch
        } else if commit(&self.home_top, "MERGE_HEAD").is_ok() {
            Bring::Merging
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

    /// Put the agent's work into the person's folder: all of it, or nothing. `seen` is what the
    /// person looked at ([`Look::seen`]). `who` names the agent in the commit of files it left
    /// uncommitted. Answers how many files changed.
    pub fn bring(&self, seen: &str, who: &str) -> Result<usize, NotBrought> {
        let (look, sides) = self.compared()?;
        if look.seen != seen {
            return Err(NotBrought::Changed);
        }
        let Some(tree) = sides.merged.filter(|_| look.bring == Bring::Ready) else {
            return Err(NotBrought::Not(look.bring));
        };
        let mut work = sides.head.clone();
        if sides.work != sides.head {
            work = self.record(
                &format!("{}^{{tree}}", sides.work),
                &[&sides.head],
                &format!("Save {who}'s work"),
            )?;
            git::run(&self.top, &["update-ref", "HEAD", &work, &sides.head])?;
            git::run(&self.top, &["reset", "-q", "--mixed"])?;
        }
        let target = match is_ancestor(&self.home_top, &sides.home, &work) {
            true => work,
            false => self.record(
                &tree,
                &[&sides.home, &work],
                &format!("Merge branch '{}'", look.branch),
            )?,
        };
        // Moving a branch forward is one step for git: it checks every file first, and leaves
        // all of them when one would be lost.
        git::run(
            &self.home_top,
            &["merge", "-q", "--ff-only", "--no-stat", &target],
        )?;
        Ok(look.files.len())
    }

    /// Remove the copy when nothing in it would be lost: no unsaved file, and every commit is
    /// in the default branch or the person's. Its branch goes too when ARK made it. Whether it
    /// is gone.
    pub fn tidy(&self) -> Result<bool, Failed> {
        let head = commit(&self.top, "HEAD")?;
        let kept = commit(&self.home_top, "HEAD")
            .ok()
            .into_iter()
            .chain(base(&self.home_top))
            .any(|branch| is_ancestor(&self.home_top, &head, &branch));
        if !kept || !self.unsaved()?.is_empty() {
            return Ok(false);
        }
        // The files left are the person's own, or ones a tool makes again. Git keeps the copy
        // itself when it finds any other.
        for file in self.untracked()? {
            std::fs::remove_file(self.top.join(file)).map_err(unread)?;
        }
        git::run(
            &self.home_top,
            &["worktree", "remove", &self.top.to_string_lossy()],
        )?;
        self.forget_branches(&head);
        Ok(true)
    }

    /// Delete the branches ARK made for this copy that hold nothing `head` lacks. The person's
    /// own stay, whatever their names.
    fn forget_branches(&self, head: &str) {
        let marked = git::run(
            &self.home_top,
            &["config", "-z", "--get-regexp", r"^branch\..*\.arkcopy$"],
        );
        for entry in git::entries(&marked.unwrap_or_default()) {
            let Some((key, of)) = entry.split_once('\n') else {
                continue;
            };
            let name = key.strip_prefix("branch.");
            let Some(branch) = name.and_then(|name| name.strip_suffix(".arkcopy")) else {
                continue;
            };
            let tip = commit(&self.home_top, &format!("refs/heads/{branch}")).ok();
            let Some(tip) = tip.filter(|tip| is_ancestor(&self.home_top, tip, head)) else {
                continue;
            };
            if of != copy_name(&self.top) {
                continue;
            }
            delete_branch(&self.home_top, branch, &tip);
            let section = format!("branch.{branch}");
            let gone = git::run(&self.home_top, &["config", "--remove-section", &section]);
            if let Err(error) = gone {
                tracing::warn!(%branch, %error, "the mark of a removed branch stayed");
            }
        }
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

    /// Files that are only here: not committed, or ignored by git and not made again by a tool.
    fn unsaved(&self) -> Result<Vec<String>, Failed> {
        let status = git::run(
            &self.top,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignored=matching",
                "--no-renames",
            ],
        )?;
        let made_again = |path: &str| {
            let name = path.trim_end_matches('/').rsplit('/').next();
            name.is_some_and(|name| SKIPPED.contains(&name) || name == ".DS_Store")
        };
        Ok(git::entries(&status)
            .into_iter()
            .filter(|entry| entry.len() > 3)
            .filter(|entry| match (&entry[..2], &entry[3..]) {
                ("??", path) => !self.given(path),
                ("!!", path) => !made_again(path) && !self.given(path),
                _ => true,
            })
            .map(|entry| entry[3..].to_string())
            .collect())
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

    /// The files of `changes` whose version in the person's folder is in no commit.
    fn in_the_way(&self, changes: &[Change]) -> Result<Vec<String>, Failed> {
        let status = git::run(
            &self.home_top,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--no-renames",
            ],
        )?;
        let unsaved: BTreeSet<String> = git::entries(&status)
            .into_iter()
            .filter_map(|entry| entry.get(3..).map(str::to_string))
            .collect();
        let removed: BTreeSet<&str> = changes
            .iter()
            .filter(|change| change.kind == Kind::Removed)
            .map(|change| change.path.as_str())
            .collect();
        // Git writes over a file it ignores without a word, also to make a folder of it.
        let over = |path: &str| {
            let at = self.home_top.join(path);
            if at.symlink_metadata().is_ok() {
                return Some(path.to_string());
            }
            path.match_indices('/')
                .map(|(end, _)| &path[..end])
                .find(|folder| {
                    let there = self.home_top.join(folder).symlink_metadata();
                    there.is_ok_and(|there| !there.is_dir()) && !removed.contains(folder)
                })
                .map(str::to_string)
        };
        let named: BTreeSet<String> = changes
            .iter()
            .filter_map(|change| match change.kind {
                _ if unsaved.contains(&change.path) => Some(change.path.clone()),
                Kind::Added => over(&change.path),
                Kind::Changed | Kind::Removed => None,
            })
            .collect();
        Ok(named.into_iter().collect())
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
            if !from.is_file() || to.exists() {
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

/// Where the copy of `home` for `scope` is. Another folder is another copy, so choosing one
/// for the agent and going back finds the first again.
fn place(copies: &Path, scope: &str, home: &Path) -> PathBuf {
    let of = blake3::hash(home.to_string_lossy().as_bytes()).to_hex();
    copies.join(format!("{scope}.{}", &of[..8]))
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

/// Whether `top` is a worktree of the repository of `home_top`, and the one that repository
/// knows there. An agent can write the `.git` file of its copy: git must not follow it to
/// another repository, whose settings can start programs.
fn belongs(home_top: &Path, top: &Path) -> bool {
    let (Some(home), Some(own)) = (git_folder(home_top), git_folder(top)) else {
        return false;
    };
    let common = match std::fs::read_to_string(home.join("commondir")) {
        Ok(said) => std::fs::canonicalize(home.join(said.trim())).ok(),
        Err(_) => Some(home),
    };
    let known = std::fs::read_to_string(own.join("gitdir")).unwrap_or_default();
    common.is_some_and(|common| own.parent() == Some(common.join("worktrees").as_path()))
        && std::fs::canonicalize(own.join(known.trim())).ok()
            == std::fs::canonicalize(top.join(".git")).ok()
}

/// [`checkout`], and `folder` inside it.
fn repository(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let top = checkout(folder)?;
    let inside = folder.strip_prefix(top).ok()?;
    Some((top.to_path_buf(), inside.to_path_buf()))
}

/// Whether a folder right inside `home` is a repository that `home`'s does not know.
fn holds_repositories(home: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(home) else {
        return false;
    };
    entries
        .flatten()
        .filter(|entry| entry.path().join(".git").exists())
        .any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            !git::text(home, &["ls-files", "-s", "--", &name])
                .is_ok_and(|known| known.starts_with("160000 "))
        })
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

/// The commit new work starts from: the default branch as the remote names it, else `main` or
/// `master`, else what is checked out. The remote's when the local one is behind it. `None`
/// when there is no commit.
fn base(top: &Path) -> Option<String> {
    let of_remote = git::text(
        top,
        &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
    );
    let named = of_remote
        .ok()
        .and_then(|name| name.strip_prefix("origin/").map(str::to_string));
    for name in named.iter().map(String::as_str).chain(["main", "master"]) {
        let local = commit(top, &format!("refs/heads/{name}")).ok();
        let remote = commit(top, &format!("refs/remotes/origin/{name}")).ok();
        match (local, remote) {
            (Some(local), Some(remote)) if is_ancestor(top, &local, &remote) => {
                return Some(remote)
            }
            (Some(found), _) | (None, Some(found)) => return Some(found),
            (None, None) => {}
        }
    }
    commit(top, "HEAD").ok()
}

/// A branch name for `name` that is free.
fn free_branch(top: &Path, name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let slug = match words.is_empty() {
        true => "agent".to_string(),
        false => words.join("-"),
    };
    let taken = |branch: &str| commit(top, &format!("refs/heads/{branch}")).is_ok();
    let ours = BRANCHES[usize::from(taken("ark"))];
    (1..)
        .map(|n| match n {
            1 => format!("{ours}{slug}"),
            n => format!("{ours}{slug}-{n}"),
        })
        .find(|branch| !taken(branch))
        .expect("the numbers do not end")
}

/// Delete `branch` while it is still at `at`.
fn delete_branch(top: &Path, branch: &str, at: &str) {
    let name = format!("refs/heads/{branch}");
    if commit(top, &name).is_ok_and(|now| now == at) {
        if let Err(error) = git::run(top, &["update-ref", "-d", &name, at]) {
            tracing::warn!(%branch, %error, "a branch with nothing on it stayed");
        }
    }
}

/// Remove a copy that was never finished: no agent worked in it.
fn forget(top: &Path, making: &Path) -> Result<(), Failed> {
    if !making.exists() {
        return Ok(());
    }
    let to = making.to_string_lossy();
    if git::run(top, &["worktree", "remove", "--force", &to]).is_err() {
        std::fs::remove_dir_all(making).map_err(unread)?;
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
                kind: match entry[0].as_str() {
                    "A" => Kind::Added,
                    "D" => Kind::Removed,
                    _ => Kind::Changed,
                },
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
