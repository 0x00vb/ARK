//! Bringing an own copy's work into the person's folder: all of it, or the folder as it was.
//! Git moves a branch forward file by file, so a full disk or a filter that fails can stop it
//! halfway. A ref of the person's checkout says one is under way ([`BRINGING`]). What a stopped
//! one left is put back at once; after a crash it is only named, never written.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::Path;

use ark_os::git::{self, Failed};

use super::{
    branch_of, commit, common_folder, differs, hidden, is_ancestor, same_place, there, unread,
    version, Bring, Differs, Kind, NotBrought, OwnCopy,
};

/// The commit a Bring moves the person's checkout to, from before it starts until it is over.
/// Git keeps `refs/worktree` for each checkout apart.
const BRINGING: &str = "refs/worktree/ark-bringing";
/// The commit the person was on when it started.
const FROM: &str = "refs/worktree/ark-bringing-from";

#[derive(PartialEq, Eq)]
enum Has {
    /// The version the person had.
    Before,
    /// The new one or the start of it, or the file is gone.
    Brought,
    /// Something the person wrote meanwhile.
    Theirs,
}

impl OwnCopy {
    /// Put the agent's work into the person's folder: all of it, or nothing. `seen` is what the
    /// person looked at ([`super::Look::seen`]). `who` names the agent in the commit of files it
    /// left uncommitted. Answers how many files changed.
    pub fn bring(&self, seen: &str, who: &str) -> Result<usize, NotBrought> {
        let alone = alone(&self.home_top)?;
        put_back(&self.home_top, false)?;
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
        }
        let target = match is_ancestor(&self.home_top, &sides.home, &work) {
            true => work.clone(),
            false => self.record(
                &tree,
                &[&sides.home, &work],
                &format!("Merge branch '{}'", look.branch),
            )?,
        };
        if branch_of(&self.home_top).as_deref() != Some(&look.into)
            || commit(&self.home_top, "HEAD")? != sides.home
        {
            return Err(NotBrought::Changed);
        }
        move_forward(&self.home_top, &look.into, &sides.home, &target, &alone)?;
        // Only now: a Bring that is refused moves no branch, and the agent's may be the
        // person's own. Cut here, its files stay unsaved in the copy, the same as brought.
        if work != sides.head {
            if let Err(error) = holding(
                &alone,
                git::command(&self.top, &["reset", "-q", "--mixed", &work]),
            ) {
                tracing::warn!(%error, "the work was brought but the copy still shows it unsaved");
            }
        }
        Ok(look.files.len())
    }

    /// The files a Bring that was cut left in the person's folder.
    pub(super) fn halfway(&self) -> Result<Vec<String>, Failed> {
        let home = commit(&self.home_top, "HEAD")?;
        match commit(&self.home_top, BRINGING) {
            Ok(target) if commit(&self.home_top, FROM).is_ok_and(|from| from == home) => {
                left(&self.home_top, &home, &target)
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The files of the person that `changes` would write over and no commit has.
    pub(super) fn in_the_way(&self, changes: &[Differs]) -> Result<Vec<String>, Failed> {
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
        let mut unsaved: BTreeSet<String> = git::entries(&status)
            .into_iter()
            .filter_map(|entry| entry.get(3..).map(str::to_string))
            .collect();
        unsaved.extend(hidden(&self.home_top)?);
        let removed: BTreeSet<&str> = changes
            .iter()
            .filter(|change| change.kind == Kind::Removed)
            .map(|change| change.path.as_str())
            .collect();
        let named: BTreeSet<String> = changes
            .iter()
            .filter_map(|change| match change.kind {
                _ if unsaved.contains(&change.path) => Some(change.path.clone()),
                Kind::Added => self.over(&change.path, &removed),
                Kind::Changed | Kind::Removed => None,
            })
            .collect();
        Ok(named.into_iter().collect())
    }

    /// The person's file that a new file at `path` would write over. Git does that to a file it
    /// ignores without a word, also to make a folder of it.
    fn over(&self, path: &str, removed: &BTreeSet<&str>) -> Option<String> {
        let at = self.home_top.join(path);
        if let Ok(there) = at.symlink_metadata() {
            if there.is_dir() {
                return self.not_in(&at, removed);
            }
            // The same file under a name that differs only in capitals.
            let renamed = removed
                .iter()
                .any(|old| same_place(&at, &self.home_top.join(old)));
            return (!renamed).then(|| path.to_string());
        }
        path.match_indices('/')
            .map(|(end, _)| &path[..end])
            .find(|folder| {
                let there = self.home_top.join(folder).symlink_metadata();
                there.is_ok_and(|there| !there.is_dir()) && !removed.contains(folder)
            })
            .map(str::to_string)
    }

    /// A file in the folder `at` that is not one of `removed`.
    fn not_in(&self, at: &Path, removed: &BTreeSet<&str>) -> Option<String> {
        let mut folders = vec![at.to_path_buf()];
        while let Some(folder) = folders.pop() {
            let name = |at: &Path| {
                let inside = at.strip_prefix(&self.home_top).unwrap_or(at);
                super::slashed(inside)
            };
            let Ok(entries) = std::fs::read_dir(&folder) else {
                return Some(name(&folder));
            };
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    folders.push(entry.path());
                } else if !removed.contains(name(&entry.path()).as_str()) {
                    return Some(name(&entry.path()));
                }
            }
        }
        None
    }
}

/// The files staged in `top` that differ from `commit`.
fn staged(top: &Path, commit: &str) -> Result<BTreeSet<String>, Failed> {
    let names = ["diff-index", "--cached", "--name-only", "-z", commit];
    git::run(top, &names).map(|out| git::entries(&out).into_iter().collect())
}

/// Forget a Bring that was cut in the checkout `folder` is in, once nothing of it is left.
pub fn mend(folder: &Path) -> Result<(), Failed> {
    let Some(top) = super::checkout(folder).filter(|top| commit(top, BRINGING).is_ok()) else {
        return Ok(());
    };
    let _alone = alone(top)?;
    put_back(top, false).map(drop)
}

/// One Bring at a time in a repository, whichever program asks. It ends with the process.
fn alone(top: &Path) -> Result<File, Failed> {
    let common = common_folder(top).ok_or_else(|| Failed {
        code: None,
        out: Vec::new(),
        said: "the folder is no longer a git repository".into(),
    })?;
    let lock = File::create(common.join("ark-bring.lock")).map_err(unread)?;
    lock.lock().map_err(unread)?;
    Ok(lock)
}

/// Git holds the lock of [`alone`] too: when only this process is killed, no other Bring starts
/// and nothing is put back while git still writes.
fn holding(alone: &File, mut asked: std::process::Command) -> Result<Vec<u8>, Failed> {
    asked.stdin(alone.try_clone().map_err(unread)?);
    git::output(asked)
}

fn move_forward(
    top: &Path,
    into: &str,
    from: &str,
    target: &str,
    alone: &File,
) -> Result<(), NotBrought> {
    git::run(top, &["update-ref", FROM, from])?;
    git::run(top, &["update-ref", BRINGING, target])?;
    let quiet = ["-c", "maintenance.auto=false", "-c", "gc.auto=0"];
    let merge = ["merge", "-q", "--ff-only", "--no-autostash", "--no-stat", target];
    let mut merge = git::command(top, &[&quiet[..], &merge].concat());
    // The person's merge options must not stash, squash or keep only their own files, and
    // `-s ours` overrides `--ff-only`. Passed this way a branch name may hold `=`.
    merge
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", format!("branch.{into}.mergeoptions"))
        .env("GIT_CONFIG_VALUE_0", "")
        .env("GIT_CONFIG_KEY_1", "pull.twohead")
        .env("GIT_CONFIG_VALUE_1", "ort");
    let moved = holding(alone, merge);
    // Git stopped a moment ago and this process saw it: what is half written is git's.
    let left = put_back(top, true)?;
    match moved {
        _ if !left.is_empty() => Err(NotBrought::Not(Bring::Halfway { files: left })),
        Err(failed) if commit(top, "HEAD")? != target => Err(failed.into()),
        _ => Ok(()),
    }
}

/// End the Bring that is under way: nothing to do when the branch moved, else its files go back
/// to the commit the person is on, when git stopped `just_now`. Answers the files that are
/// still as the Bring left them.
fn put_back(top: &Path, just_now: bool) -> Result<Vec<String>, Failed> {
    let Ok(target) = commit(top, BRINGING) else {
        return Ok(Vec::new());
    };
    let home = commit(top, "HEAD")?;
    // Only where the Bring started: once the person moved, what is in the folder is theirs.
    if home != target && commit(top, FROM).is_ok_and(|from| from == home) {
        // Later, who changed a file since cannot be told: nothing is written, only named.
        if just_now {
            undo(top, &home, &target)?;
        }
        let left = left(top, &home, &target)?;
        if !left.is_empty() {
            return Ok(left);
        }
    }
    git::run(top, &["update-ref", "-d", BRINGING])?;
    git::run(top, &["update-ref", "-d", FROM])?;
    Ok(Vec::new())
}

fn undo(top: &Path, home: &str, target: &str) -> Result<(), Failed> {
    let files = differs(top, home, target)?;
    let staged = brought_in_index(top, home, target)?;
    let (added, others): (Vec<_>, Vec<_>) = files.iter().partition(|file| file.kind == Kind::Added);
    // What fails here is found again by `left`, which names it. The new files go first: they
    // may hold the space the others need.
    let tried = |said: Result<(), Failed>, path: &str| {
        if let Err(error) = said {
            tracing::warn!(%path, %error, "a file was not put back");
        }
    };
    for file in added {
        if staged.contains(&file.path) {
            let out = ["update-index", "--force-remove", "--", &file.path];
            tried(git::run(top, &out).map(drop), &file.path);
        }
        if has(top, file, home, target) == Has::Brought {
            let at = top.join(&file.path);
            tried(std::fs::remove_file(&at).map_err(unread), &file.path);
            for folder in at.ancestors().skip(1).take_while(|at| *at != top) {
                if std::fs::remove_dir(folder).is_err() {
                    break;
                }
            }
        }
    }
    for file in others {
        if staged.contains(&file.path) {
            let entry = format!("{},{},{}", file.mode, file.object, file.path);
            let back = ["update-index", "--add", "--replace", "--cacheinfo", &entry];
            tried(git::run(top, &back).map(drop), &file.path);
        }
        let back = match has(top, file, home, target) {
            Has::Before => !file.has_mode_of(&top.join(&file.path)),
            Has::Brought => true,
            Has::Theirs => false,
        };
        if back {
            let back = ["checkout-index", "-q", "-f", "--", &file.path];
            tried(git::run(top, &back).map(drop), &file.path);
        }
    }
    Ok(())
}

/// The files staged as `target` has them, where `home` has something else: what git staged, and
/// not what the person staged since.
fn brought_in_index(top: &Path, home: &str, target: &str) -> Result<BTreeSet<String>, Failed> {
    let other = staged(top, target)?;
    let mut ours = staged(top, home)?;
    ours.retain(|path| !other.contains(path));
    Ok(ours)
}

fn left(top: &Path, home: &str, target: &str) -> Result<Vec<String>, Failed> {
    let staged = brought_in_index(top, home, target)?;
    Ok(differs(top, home, target)?
        .into_iter()
        .filter(|file| staged.contains(&file.path) || has(top, file, home, target) == Has::Brought)
        .map(|file| file.path)
        .collect())
}

/// What is at `file` in the person's folder while a Bring is under way.
fn has(top: &Path, file: &Differs, home: &str, target: &str) -> Has {
    let Some(now) = there(&top.join(&file.path)) else {
        // A folder in its place is of the new files, which are looked at on their own.
        return match file.kind {
            Kind::Added => Has::Theirs,
            Kind::Changed | Kind::Removed => Has::Brought,
        };
    };
    let is = |commit: &str, same: fn(&[u8], &[u8]) -> bool| {
        version(top, commit, &file.path).is_ok_and(|known| same(&known, &now))
    };
    if file.kind != Kind::Added && is(home, |known, now| known == now) {
        return Has::Before;
    }
    // A full disk leaves the start of a file.
    if file.kind != Kind::Removed && is(target, |known, now| known.starts_with(now)) {
        return Has::Brought;
    }
    Has::Theirs
}
