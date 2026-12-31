//! Whether work that was done in the person's folder is still there and nowhere else.

use std::collections::BTreeSet;
use std::path::Path;

use ark_os::git::{self, Failed};

use super::{base, repository, slashed};

/// When a run started and ended, in milliseconds since the Unix epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ran {
    pub from: u64,
    pub to: u64,
}

/// Whether `home` holds work of these runs that the default branch lacks: a commit made during
/// one, or a file that is not committed and that one wrote. `wrote` are the files the runs are
/// known to have written, relative to `home`; it is asked only when their times do not answer.
/// When in doubt it does: staying with one's work costs less than not finding it.
pub fn holds_work(
    home: &Path,
    runs: &[Ran],
    wrote: impl FnOnce() -> BTreeSet<String>,
) -> Result<bool, Failed> {
    let Some((top, inside)) = repository(home).filter(|_| !runs.is_empty()) else {
        return Ok(false);
    };
    let Some(base) = base(&top) else {
        return Ok(false);
    };
    // Git keeps whole seconds.
    let committed = |at: u64| {
        runs.iter()
            .any(|ran| ran.from / 1000 <= at && at <= ran.to / 1000)
    };
    // Also on a branch the run left again. `ark/` ones are the work of copies.
    let others = format!("^{base}");
    let log = [
        "log",
        "--format=%ct",
        "HEAD",
        "--exclude=ark/*",
        "--branches",
        &others,
    ];
    let commits = git::text(&top, &log)?;
    if commits
        .lines()
        .filter_map(|at| at.parse().ok())
        .any(committed)
    {
        return Ok(true);
    }
    let status = [
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--no-renames",
    ];
    let loose: Vec<String> = git::entries(&git::run(&top, &status)?)
        .into_iter()
        .filter_map(|entry| entry.get(3..).map(str::to_string))
        .collect();
    let during = |at: u64| runs.iter().any(|ran| ran.from <= at && at <= ran.to);
    // A file that is gone has no time of its own, only that of the folder it was in, which every
    // later change there moves on. So any time after a run began may be that run's.
    let since = |at: u64| runs.iter().any(|ran| ran.from <= at);
    if loose.iter().any(|file| {
        let path = top.join(file);
        match path.symlink_metadata() {
            Ok(there) => changed(&there).any(during),
            Err(_) => left_of(&top, &path).is_some_and(|folder| changed(&folder).any(since)),
        }
    }) {
        return Ok(true);
    }
    if loose.is_empty() {
        return Ok(false);
    }
    let inside = slashed(&inside);
    let wrote = wrote();
    Ok(loose.iter().any(|file| {
        let file = match inside.is_empty() {
            true => Some(file.as_str()),
            false => file
                .strip_prefix(&inside)
                .and_then(|file| file.strip_prefix('/')),
        };
        file.is_some_and(|file| wrote.contains(file))
    }))
}

/// The nearest folder that is left of the ones `path` was in.
fn left_of(top: &Path, path: &Path) -> Option<std::fs::Metadata> {
    path.ancestors()
        .take_while(|at| at.starts_with(top))
        .find_map(|at| at.symlink_metadata().ok())
}

/// When `there` was made (a later edit does not move that), and when it changed: its content,
/// and its name or mode.
fn changed(there: &std::fs::Metadata) -> impl Iterator<Item = u64> {
    let millis = |at: std::io::Result<std::time::SystemTime>| {
        let since = at.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        u64::try_from(since.as_millis()).ok()
    };
    [
        millis(there.created()),
        millis(there.modified()),
        touched(there),
    ]
    .into_iter()
    .flatten()
}

#[cfg(unix)]
fn touched(there: &std::fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    u64::try_from(there.ctime() * 1000 + there.ctime_nsec() / 1_000_000).ok()
}

#[cfg(not(unix))]
fn touched(_: &std::fs::Metadata) -> Option<u64> {
    None
}
