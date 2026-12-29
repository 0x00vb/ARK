//! The documents under a folder: what a person reads and edits, not the source of a program.
//! Or its designs: the HTML files kept in a folder named `designs`.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::model::Kind;

const ENTRIES: usize = 20_000;
const DEPTH: usize = 12;
const TIME: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paper {
    /// Relative to the folder it was looked for in, with `/`.
    pub path: String,
    pub kind: Kind,
    /// Milliseconds since 1970.
    pub modified: u64,
}

/// One look over several folders. A folder inside one already looked at is not walked again,
/// and the limits are for all of them together.
pub struct Look {
    words: Vec<String>,
    designs: bool,
    seen: HashSet<PathBuf>,
    left: usize,
    until: Instant,
    /// False once a limit was met: there may be documents it did not see.
    pub whole: bool,
}

impl Look {
    /// `words`: each has to be in a document's path, whatever its case and accents. None finds them all.
    pub fn new(words: &str) -> Self {
        Self {
            words: words.split_whitespace().map(ark_os::text::plain).collect(),
            designs: false,
            seen: HashSet::new(),
            left: ENTRIES,
            until: Instant::now() + TIME,
            whole: true,
        }
    }

    /// Looks for designs, not documents. In the source of a program they count too: the folder
    /// says what they are.
    pub fn designs(words: &str) -> Self {
        Self {
            designs: true,
            ..Self::new(words)
        }
    }

    /// The documents under `root`, the nearest folders first, so a limit leaves out the deepest.
    /// Links are not followed. Of the person's home folder only its own files are looked at.
    pub fn under(&mut self, root: &Path) -> Vec<Paper> {
        let mut found = Vec::new();
        let Ok(root) = ark_os::dirs::canonicalize(root) else {
            return found;
        };
        let home = ark_os::dirs::home().and_then(|home| ark_os::dirs::canonicalize(&home).ok());
        let deepest = match home.is_some_and(|home| home.starts_with(&root)) {
            true => 0,
            false => DEPTH,
        };
        let source = root.ancestors().any(|dir| dir.join(".git").exists());
        let mut folders = VecDeque::from([(root.clone(), 0, source)]);
        while let Some((folder, depth, source)) = folders.pop_front() {
            if !self.seen.insert(folder.clone()) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            let source = source || folder.join(".git").exists();
            for entry in entries.flatten() {
                if self.left == 0 || Instant::now() > self.until {
                    self.whole = false;
                    return found;
                }
                self.left -= 1;
                let name = entry.file_name().to_string_lossy().into_owned();
                // The entry's own type: a link is neither a folder nor a file.
                let Ok(is) = entry.file_type() else { continue };
                if crate::tool::skipped(&name) {
                    continue;
                }
                if is.is_dir() {
                    match depth < deepest {
                        true => folders.push_back((entry.path(), depth + 1, source)),
                        false => self.whole = false,
                    }
                } else if is.is_file() {
                    let path = crate::relative(&root, &entry.path());
                    if let Some(document) = self.document(&entry, path, source) {
                        found.push(document);
                    }
                }
            }
        }
        found
    }

    fn document(&self, entry: &std::fs::DirEntry, path: String, source: bool) -> Option<Paper> {
        let kind = crate::kind_of(&path);
        let wanted = match kind {
            _ if self.designs => is_design(&path),
            Kind::Document | Kind::Sheet | Kind::Pdf => true,
            Kind::Markdown => !source,
            _ => false,
        };
        let plain = ark_os::text::plain(&path);
        if !wanted || !self.words.iter().all(|word| plain.contains(word)) {
            return None;
        }
        let modified = entry.metadata().ok()?.modified().ok()?;
        let since = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
        Some(Paper {
            path,
            kind,
            modified: since.as_millis() as u64,
        })
    }
}

fn is_design(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default().to_ascii_lowercase();
    (name.ends_with(".html") || name.ends_with(".htm")) && parts.any(|folder| folder == "designs")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        dir
    }

    fn paths(look: &mut Look, root: &Path) -> Vec<String> {
        let mut paths: Vec<_> = look.under(root).into_iter().map(|d| d.path).collect();
        paths.sort();
        paths
    }

    #[test]
    fn documents_are_found_and_the_source_of_a_program_is_not() {
        let dir = made(&[
            "plan.md",
            "notes.txt",
            "a/Budget.XLSX",
            "a/b/lease.docx",
            "node_modules/x/readme.pdf",
            ".hidden/secret.pdf",
            "app/.git/HEAD",
            "app/README.md",
            "app/docs/guide.md",
            "app/docs/manual.pdf",
        ]);
        let mut look = Look::new("");
        assert_eq!(
            paths(&mut look, dir.path()),
            [
                "a/Budget.XLSX",
                "a/b/lease.docx",
                "app/docs/manual.pdf",
                "plan.md"
            ]
        );
        assert!(look.whole);
        assert_eq!(
            paths(&mut Look::new(""), &dir.path().join("app/docs")),
            ["manual.pdf"],
            "a folder inside a repository is source too"
        );
        assert_eq!(
            paths(&mut Look::new("LEASE b"), dir.path()),
            ["a/b/lease.docx"]
        );
        // The disk may keep an accent as a mark of its own.
        std::fs::write(dir.path().join("Ampliacio\u{301}n.pdf"), "x").unwrap();
        assert_eq!(
            paths(&mut Look::new("AMPLIACI\u{d3}N"), dir.path()).len(),
            1
        );
    }

    #[test]
    fn designs_are_the_html_files_of_a_designs_folder() {
        let dir = made(&[
            "designs/checkout.html",
            "app/.git/HEAD",
            "app/designs/v2/Home.HTM",
            "app/designs/notes.md",
            "app/index.html",
            "designs.html",
        ]);
        assert_eq!(
            paths(&mut Look::designs(""), dir.path()),
            ["app/designs/v2/Home.HTM", "designs/checkout.html"]
        );
        assert_eq!(
            paths(&mut Look::designs("HOME"), dir.path()),
            ["app/designs/v2/Home.HTM"]
        );
        assert!(paths(&mut Look::new(""), dir.path()).is_empty());
    }

    #[test]
    fn a_folder_inside_another_is_walked_once() {
        let dir = made(&["one.pdf", "agent/two.pdf"]);
        let mut look = Look::new("");
        assert_eq!(paths(&mut look, dir.path()), ["agent/two.pdf", "one.pdf"]);
        assert!(look.under(&dir.path().join("agent")).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_adds_nothing_from_outside_and_does_not_loop() {
        let outside = made(&["private.pdf"]);
        let dir = made(&["mine.pdf"]);
        std::os::unix::fs::symlink(outside.path(), dir.path().join("out")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("private.pdf"), dir.path().join("p.pdf"))
            .unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("again")).unwrap();
        assert_eq!(paths(&mut Look::new(""), dir.path()), ["mine.pdf"]);
    }

    #[test]
    fn a_look_stops_at_its_limit_and_says_so() {
        let dir = made(&["a.pdf", "b.pdf", "c.pdf"]);
        let mut look = Look::new("");
        look.left = 2;
        assert_eq!(look.under(dir.path()).len(), 2);
        assert!(!look.whole);
    }
}
