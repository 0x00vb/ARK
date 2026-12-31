//! The default branch of the person's repository, and the branches ARK makes there.

use std::path::Path;

use ark_os::git::{self, Failed};

use super::{commit, is_ancestor};

/// How the branches ARK makes start. The next one for a repository with a branch named `ark`.
const BRANCHES: [&str; 3] = ["ark/", "agent/", "ark-"];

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
pub(super) fn base(top: &Path) -> Option<String> {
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
pub(super) fn joined(top: &Path, tip: &str) -> Option<String> {
    let Default { local, remote } = default_branch(top)?;
    [local, remote]
        .into_iter()
        .flatten()
        .find(|(_, at)| is_ancestor(top, tip, at))
        .map(|(name, _)| name)
}

/// A branch name for `name` that is free. Git cannot have both `a` and `a/b`.
pub(super) fn free_branch(top: &Path, name: &str) -> Result<String, Failed> {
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
pub(super) fn marked(top: &Path) -> Vec<(String, String)> {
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
pub(super) fn forget_branches(top: &Path, copy: &str) {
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
