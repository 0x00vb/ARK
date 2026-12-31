//! Asking git about a folder, the same way everywhere.
//!
//! The folder decides which repository answers, never the runtime's own environment. Nothing of
//! the repository's settings starts a program here: no hook, no file monitor, no external diff.
//! Git never asks for a password.

use std::path::Path;
use std::process::Stdio;

/// Settings of a repository or the person that would start a program or change files that were
/// not asked about.
const PLAIN: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.quotePath=false",
    "-c",
    "diff.external=",
    "-c",
    "merge.autoStash=false",
    "-c",
    "submodule.recurse=false",
];

/// Why git did not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// Its exit code. `None` when it did not run, or was stopped.
    pub code: Option<i32>,
    /// What it wrote before it stopped.
    pub out: Vec<u8>,
    /// The line it said about it.
    pub said: String,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

impl std::error::Error for Failed {}

/// `git <args>` in `dir`, ready to run. For a caller that sets more of its environment.
pub fn command(dir: &Path, args: &[&str]) -> std::process::Command {
    let mut git = crate::process::std_command(Path::new("git"));
    git.arg("-C").arg(dir).args(PLAIN).args(args);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        git.env_remove(name);
    }
    git.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    git
}

/// What `git <args>` in `dir` writes.
pub fn run(dir: &Path, args: &[&str]) -> Result<Vec<u8>, Failed> {
    output(command(dir, args))
}

/// [`run`], as text without the line end.
pub fn text(dir: &Path, args: &[&str]) -> Result<String, Failed> {
    run(dir, args).map(|out| String::from_utf8_lossy(&out).trim_end().to_string())
}

/// What a [`command`] writes.
pub fn output(mut git: std::process::Command) -> Result<Vec<u8>, Failed> {
    let out = git.output().map_err(|error| Failed {
        code: None,
        out: Vec::new(),
        said: error.to_string(),
    })?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let mut lines = said.lines().map(str::trim);
    // After this one come lines of advice that do not name the file.
    let locked = lines
        .clone()
        .find(|line| line.contains(".lock': File exists"));
    let said = locked.or_else(|| lines.rfind(|line| !line.is_empty()));
    Err(Failed {
        code: out.status.code(),
        said: said
            .unwrap_or("git stopped without saying why")
            .trim_start_matches("fatal: ")
            .trim_start_matches("error: ")
            .to_string(),
        out: out.stdout,
    })
}

/// The entries of an answer asked for with `-z`.
pub fn entries(out: &[u8]) -> Vec<String> {
    out.split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .collect()
}
