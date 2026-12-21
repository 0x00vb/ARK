//! The files a task must leave (ADR 0159): which patterns are allowed, and which of them no
//! file written since the task started matched.

use std::path::{Component, Path};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::OrchError;

/// Patterns one task may declare.
const MAX_PATTERNS: usize = 32;
/// Bytes of one pattern.
const MAX_PATTERN: usize = 256;
/// Folder levels a walk goes down.
const MAX_DEPTH: usize = 32;
/// Entries one pattern's walk looks at.
const MAX_ENTRIES: usize = 50_000;

/// `patterns` as the task keeps them: trimmed, `./` removed, `/` separated. A pattern that is
/// empty, absolute, has `..` or leaves the project folder `root` (also through a link) is
/// refused, and so are more than [`MAX_PATTERNS`].
pub(crate) fn admit(root: &Path, patterns: &[String]) -> Result<Vec<String>, OrchError> {
    if patterns.len() > MAX_PATTERNS {
        return Err(refused(format!(
            "a task may expect at most {MAX_PATTERNS} files"
        )));
    }
    let mut kept: Vec<String> = Vec::new();
    for raw in patterns {
        let pattern = raw.trim().trim_start_matches("./");
        if pattern.is_empty() || pattern.len() > MAX_PATTERN || pattern.contains('\\') {
            return Err(refused(format!("`{raw}` is not a path inside the project")));
        }
        if Path::new(pattern)
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(refused(format!(
                "`{raw}` is outside the project; use a path relative to it, without `..`"
            )));
        }
        let literal: Vec<&str> = pattern
            .split('/')
            .take_while(|part| !is_glob(part))
            .collect();
        ark_files::inside(root, &literal.join("/")).map_err(|error| refused(error.to_string()))?;
        if !kept.iter().any(|k| k == pattern) {
            kept.push(pattern.to_string());
        }
    }
    Ok(kept)
}

fn refused(why: String) -> OrchError {
    OrchError::NotAllowed(format!("expected output refused: {why}"))
}

/// The patterns of `patterns` no file under `root` matched: a regular file, not empty, last
/// changed at or after `since_ms` (Unix ms). No link is followed.
pub(crate) fn missing(root: &Path, patterns: &[String], since_ms: u64) -> Vec<String> {
    let since = UNIX_EPOCH + Duration::from_millis(since_ms);
    patterns
        .iter()
        .filter(|pattern| {
            let parts: Vec<&str> = pattern.split('/').collect();
            // Admission refuses these; a record from elsewhere never walks out of `root`.
            if parts.iter().any(|p| matches!(*p, "" | "..")) {
                return true;
            }
            let mut looked = 0;
            !found(root, &parts, since, 0, &mut looked)
        })
        .cloned()
        .collect()
}

fn found(dir: &Path, parts: &[&str], since: SystemTime, depth: usize, looked: &mut usize) -> bool {
    let Some((part, rest)) = parts.split_first() else {
        return false;
    };
    if depth > MAX_DEPTH || *looked > MAX_ENTRIES {
        return false;
    }
    if *part == "**" {
        // Zero levels, then each folder below.
        if found(dir, rest, since, depth, looked) {
            return true;
        }
        return folders(dir, looked)
            .iter()
            .any(|(_, path)| found(path, parts, since, depth + 1, looked));
    }
    if !is_glob(part) {
        let path = dir.join(part);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return false;
        };
        return if rest.is_empty() {
            counts(&meta, since)
        } else {
            meta.is_dir() && found(&path, rest, since, depth + 1, looked)
        };
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        *looked += 1;
        if *looked > MAX_ENTRIES {
            return false;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with('.') && !part.starts_with('.')) || !glob(part, &name) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let hit = if rest.is_empty() {
            counts(&meta, since)
        } else {
            meta.is_dir() && found(&entry.path(), rest, since, depth + 1, looked)
        };
        if hit {
            return true;
        }
    }
    false
}

/// The folders directly in `dir`, not hidden, not links.
fn folders(dir: &Path, looked: &mut usize) -> Vec<(String, std::path::PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        *looked += 1;
        if *looked > MAX_ENTRIES {
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            out.push((name, entry.path()));
        }
    }
    out
}

fn counts(meta: &std::fs::Metadata, since: SystemTime) -> bool {
    meta.file_type().is_file()
        && meta.len() > 0
        && meta.modified().is_ok_and(|modified| modified >= since)
}

fn is_glob(part: &str) -> bool {
    part.contains(['*', '?'])
}

/// `name` against one path segment: `*` is any run of characters, `?` one character.
fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ni));
                pi += 1;
            }
            Some(c) if *c == '?' || *c == n[ni] => {
                pi += 1;
                ni += 1;
            }
            _ => match star {
                Some((sp, sn)) => {
                    pi = sp + 1;
                    ni = sn + 1;
                    star = Some((sp, sn + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_matches_stars_and_marks() {
        for (pattern, name, yes) in [
            ("*.md", "a.md", true),
            ("*.md", "a.txt", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("report-*-final.*", "report-2026-final.pdf", true),
            ("*", "", true),
            ("a*b*c", "aXbYbZc", true),
            ("a*b*c", "aXbYbZ", false),
        ] {
            assert_eq!(glob(pattern, name), yes, "{pattern} on {name}");
        }
    }

    #[test]
    fn the_walk_is_bounded_to_the_patterns_levels_and_follows_no_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("out/deep/er")).unwrap();
        std::fs::write(root.join("out/deep/er/x.md"), "x").unwrap();
        std::fs::write(root.join("out/empty.md"), "").unwrap();
        let strings = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let none = strings(&["out/*.md", "out/**/x.md", "out/deep/er/x.md", "nope/*"]);
        assert_eq!(missing(root, &none, 0), strings(&["out/*.md", "nope/*"]));
        assert!(
            missing(root, &strings(&["**/x.md"]), 0).is_empty(),
            "`**` is zero or more folders"
        );
        let after = (SystemTime::now() + Duration::from_secs(60))
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        assert_eq!(
            missing(root, &strings(&["out/deep/er/x.md"]), after).len(),
            1,
            "a file older than the start does not count"
        );
        #[cfg(unix)]
        {
            let elsewhere = tempfile::tempdir().unwrap();
            std::fs::write(elsewhere.path().join("y.md"), "y").unwrap();
            std::os::unix::fs::symlink(elsewhere.path(), root.join("link")).unwrap();
            std::os::unix::fs::symlink(elsewhere.path().join("y.md"), root.join("y-link.md"))
                .unwrap();
            let linked = strings(&["link/y.md", "link/*", "**/y.md", "y-link.md"]);
            assert_eq!(missing(root, &linked, 0), linked, "no link is followed");
        }
    }
}
