//! Files an agent gives a page (`browser.upload`, ADR 0156): which files may go, and the copy
//! the browser reads.
//!
//! A file must be inside the project folder, of a kind a page takes (picture, video, PDF),
//! really of that kind (its first bytes say so) and not too large. The browser never reads
//! the project: it reads a private copy in `<root>/staging/<id>/`, made after the checks, so
//! the file cannot change between the check and the read. The copy goes when the action ends.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

pub const MAX_FILES: usize = 10;
const MAX_IMAGE: u64 = 30 * 1024 * 1024;
const MAX_VIDEO: u64 = 650 * 1024 * 1024;
const MAX_OTHER: u64 = 30 * 1024 * 1024;
/// A copy left by a stopped process is removed at the next start once it is this old.
pub const STALE_COPY: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Image,
    Video,
    Other,
}

/// A file that passed the checks.
#[derive(Clone, Debug)]
pub struct Checked {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub mime: &'static str,
    ext: &'static str,
    /// Which file it was when checked (device and inode), so staging reads that file only.
    identity: Option<(u64, u64)>,
}

fn identity_of(meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Open the file that was checked: never through a link, and only if it is still that file.
fn open_checked(file: &Checked) -> Result<std::fs::File, String> {
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.custom_flags(libc::O_NOFOLLOW);
    }
    let from = open.open(&file.path).map_err(|e| {
        format!(
            "cannot read {}: {e}; it may have been replaced after it was checked",
            file.name
        )
    })?;
    let meta = from
        .metadata()
        .map_err(|e| format!("cannot read {}: {e}", file.name))?;
    if !meta.is_file() || identity_of(&meta) != file.identity {
        return Err(format!(
            "{} was replaced after it was checked, so it is not uploaded",
            file.name
        ));
    }
    Ok(from)
}

fn kind_of(ext: &str) -> Option<(&'static str, &'static str, Family)> {
    Some(match ext {
        "jpg" => ("jpg", "image/jpeg", Family::Image),
        "jpeg" => ("jpeg", "image/jpeg", Family::Image),
        "png" => ("png", "image/png", Family::Image),
        "webp" => ("webp", "image/webp", Family::Image),
        "heic" => ("heic", "image/heic", Family::Image),
        "mp4" => ("mp4", "video/mp4", Family::Video),
        "mov" => ("mov", "video/quicktime", Family::Video),
        "pdf" => ("pdf", "application/pdf", Family::Other),
        _ => return None,
    })
}

fn magic_matches(ext: &str, head: &[u8]) -> bool {
    let ftyp = head.len() >= 12 && &head[4..8] == b"ftyp";
    let brand = head.get(8..12).unwrap_or(&[]);
    let heic = [
        &b"heic"[..],
        b"heix",
        b"heim",
        b"heis",
        b"hevc",
        b"hevx",
        b"mif1",
        b"msf1",
    ]
    .contains(&brand);
    match ext {
        "jpg" | "jpeg" => head.starts_with(&[0xFF, 0xD8, 0xFF]),
        "png" => head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "webp" => head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP",
        "pdf" => head.starts_with(b"%PDF-"),
        "heic" => ftyp && heic,
        "mp4" | "mov" => ftyp && !heic,
        _ => false,
    }
}

fn limit(family: Family) -> u64 {
    match family {
        Family::Image => MAX_IMAGE,
        Family::Video => MAX_VIDEO,
        Family::Other => MAX_OTHER,
    }
}

/// A size in words: `1.2 MB`.
pub fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn head(path: &Path) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity(16);
    std::fs::File::open(path)
        .and_then(|f| f.take(16).read_to_end(&mut buf))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(buf)
}

fn check_file(path: &Path, shown: &str) -> Result<Checked, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| format!("`{shown}` has no file name"))?;
    let ext_l = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let (ext, mime, family) = kind_of(&ext_l).ok_or_else(|| {
        format!("`{shown}`: a {ext_l:?} file cannot be uploaded; the browser takes jpg, jpeg, png, webp, heic, mp4, mov and pdf")
    })?;
    let meta = std::fs::metadata(path).map_err(|e| format!("`{shown}`: {e}"))?;
    if !meta.is_file() {
        return Err(format!("`{shown}` is not a file"));
    }
    if meta.len() == 0 {
        return Err(format!("`{shown}` is empty"));
    }
    if meta.len() > limit(family) {
        return Err(format!(
            "`{shown}` is {}, over the {} limit for this kind of file",
            megabytes(meta.len()),
            megabytes(limit(family))
        ));
    }
    if !magic_matches(ext, &head(path)?) {
        return Err(format!(
            "`{shown}` is not really a .{ext} file: its content says otherwise"
        ));
    }
    Ok(Checked {
        path: path.to_path_buf(),
        name,
        bytes: meta.len(),
        mime,
        ext,
        identity: identity_of(&meta),
    })
}

/// Check every file before anything touches the page. `workspace` is the project folder;
/// without one, nothing is uploaded.
pub fn validate(workspace: Option<&Path>, files: &[String]) -> Result<Vec<Checked>, String> {
    let Some(workspace) = workspace else {
        return Err("this chat has no project folder, so there is nothing to upload from".into());
    };
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(format!("`files` takes 1 to {MAX_FILES} paths"));
    }
    files
        .iter()
        .map(|rel| {
            let path = ark_files::inside(workspace, rel).map_err(|e| e.to_string())?;
            check_file(&path, rel)
        })
        .collect()
}

/// Whether an input's `accept` value takes `file`. An empty value takes anything.
pub fn accepted(accept: &str, file: &Checked) -> bool {
    let tokens: Vec<String> = accept
        .split(',')
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    tokens.iter().any(|t| {
        if let Some(ext) = t.strip_prefix('.') {
            ext == file.ext
                || (ext == "jpg" && file.ext == "jpeg")
                || (ext == "jpeg" && file.ext == "jpg")
        } else if let Some(group) = t.strip_suffix("/*") {
            file.mime.split('/').next() == Some(group)
        } else {
            t == file.mime
        }
    })
}

/// A file as the browser will read it.
#[derive(Clone, Debug)]
pub struct StagedFile {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
}

/// The private copies of one action. Dropping it removes them.
pub struct Staged {
    dir: PathBuf,
    pub files: Vec<StagedFile>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Staged {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn paths(&self) -> Vec<String> {
        self.files
            .iter()
            .map(|f| f.path.to_string_lossy().into_owned())
            .collect()
    }
}

fn private_file(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Copy the checked files into a new folder under `<root>/staging`, hash the copies and check
/// them again (size and first bytes), so what the browser reads is what was checked. Blocking.
pub fn stage(root: &Path, files: &[Checked]) -> Result<Staged, String> {
    let base = root.join("staging");
    crate::accounts::private_dir(&base)?;
    let dir = base.join(uuid::Uuid::new_v4().simple().to_string());
    crate::accounts::private_dir(&dir)?;
    let mut staged = Staged {
        dir: dir.clone(),
        files: Vec::new(),
    };
    for (i, file) in files.iter().enumerate() {
        let sub = dir.join(i.to_string());
        crate::accounts::private_dir(&sub)?;
        let copy = sub.join(&file.name);
        let mut from = open_checked(file)?;
        let mut to = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&copy)
            .map_err(|e| format!("cannot copy {}: {e}", file.name))?;
        std::io::copy(&mut from, &mut to).map_err(|e| format!("cannot copy {}: {e}", file.name))?;
        drop(to);
        private_file(&copy)
            .map_err(|e| format!("cannot protect the copy of {}: {e}", file.name))?;
        let checked = check_file(&copy, &file.name)?;
        if checked.bytes != file.bytes {
            return Err(format!("{} changed while it was copied", file.name));
        }
        let mut hash = Sha256::new();
        let mut reader = std::fs::File::open(&copy).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        staged.files.push(StagedFile {
            name: file.name.clone(),
            path: copy,
            bytes: checked.bytes,
            sha256: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        });
    }
    Ok(staged)
}

/// Remove copies a stopped process left, those older than `older_than`.
pub fn sweep(root: &Path, older_than: Duration) {
    let Ok(entries) = std::fs::read_dir(root.join("staging")) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= older_than);
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    const JPG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0, 0, 0, 0, 0];

    fn project(files: &[(&str, &[u8])]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        dir
    }

    fn check(dir: &tempfile::TempDir, files: &[&str]) -> Result<Vec<Checked>, String> {
        let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        validate(Some(dir.path()), &files)
    }

    #[test]
    fn a_picture_inside_the_project_passes_and_names_its_size_and_kind() {
        let dir = project(&[("media/a.png", PNG), ("b.JPG", JPG)]);
        let got = check(&dir, &["media/a.png", "b.JPG"]).unwrap();
        assert_eq!((got[0].name.as_str(), got[0].mime), ("a.png", "image/png"));
        assert_eq!(got[1].mime, "image/jpeg");
    }

    #[test]
    fn a_path_that_leaves_the_project_is_refused() {
        let dir = project(&[("a.png", PNG)]);
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("x.png"), PNG).unwrap();
        for bad in ["../x.png", "/etc/passwd", "sub/../../x.png"] {
            let e = check(&dir, &[bad]).unwrap_err();
            assert!(e.contains("outside the project folder"), "{bad}: {e}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
            let e = check(&dir, &["link/x.png"]).unwrap_err();
            assert!(e.contains("outside the project folder"), "{e}");
        }
    }

    #[test]
    fn no_project_folder_means_no_upload() {
        let e = validate(None, &["a.png".into()]).unwrap_err();
        assert!(e.contains("no project folder"), "{e}");
    }

    #[test]
    fn the_count_the_kind_and_the_content_are_checked() {
        let dir = project(&[
            ("a.png", PNG),
            ("fake.png", JPG),
            ("notes.txt", b"hello"),
            ("empty.png", b""),
            ("doc.pdf", b"%PDF-1.7 x"),
            ("clip.mp4", b"\0\0\0\x18ftypisom\0\0\0\0"),
            ("photo.heic", b"\0\0\0\x18ftypheic\0\0\0\0"),
            ("fakevideo.mov", b"\0\0\0\x18ftypheic\0\0\0\0"),
        ]);
        assert!(check(&dir, &[]).unwrap_err().contains("1 to 10"));
        let many: Vec<&str> = (0..11).map(|_| "a.png").collect();
        assert!(check(&dir, &many).unwrap_err().contains("1 to 10"));
        assert!(check(&dir, &["fake.png"])
            .unwrap_err()
            .contains("not really"));
        assert!(check(&dir, &["notes.txt"])
            .unwrap_err()
            .contains("cannot be uploaded"));
        assert!(check(&dir, &["empty.png"]).unwrap_err().contains("empty"));
        assert!(check(&dir, &["missing.png"]).is_err());
        assert!(check(&dir, &["fakevideo.mov"])
            .unwrap_err()
            .contains("not really"));
        for ok in ["doc.pdf", "clip.mp4", "photo.heic"] {
            check(&dir, &[ok]).unwrap();
        }
    }

    #[test]
    fn size_limits_follow_the_kind() {
        assert_eq!(limit(Family::Image), 30 * 1024 * 1024);
        assert_eq!(limit(Family::Video), 650 * 1024 * 1024);
        assert_eq!(limit(Family::Other), 30 * 1024 * 1024);
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.png");
        let mut bytes = PNG.to_vec();
        bytes.resize(31 * 1024 * 1024, 0);
        std::fs::write(&big, bytes).unwrap();
        let e = check_file(&big, "big.png").unwrap_err();
        assert!(e.contains("over the 30.0 MB limit"), "{e}");
    }

    #[test]
    fn an_input_accept_list_filters_by_extension_type_and_group() {
        let dir = project(&[("a.png", PNG), ("c.mp4", b"\0\0\0\x18ftypisom\0\0\0\0")]);
        let got = check(&dir, &["a.png", "c.mp4"]).unwrap();
        let (png, mp4) = (&got[0], &got[1]);
        assert!(accepted("", png));
        assert!(accepted("image/*", png) && !accepted("image/*", mp4));
        assert!(accepted("image/png, video/mp4", mp4));
        assert!(accepted(".png", png) && !accepted(".png", mp4));
        assert!(accepted("image/jpeg,.mp4", mp4) && !accepted("image/jpeg", png));
    }

    #[test]
    fn the_copy_is_private_hashed_and_removed() {
        let dir = project(&[("a.png", PNG)]);
        let root = tempfile::tempdir().unwrap();
        let checked = check(&dir, &["a.png"]).unwrap();
        let staged = stage(root.path(), &checked).unwrap();
        let copy = staged.files[0].path.clone();
        assert_eq!(std::fs::read(&copy).unwrap(), PNG);
        assert_eq!(staged.files[0].sha256.len(), 64);
        let mut want = Sha256::new();
        want.update(PNG);
        let want: String = want.finalize().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(staged.files[0].sha256, want);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&copy), 0o600);
            assert_eq!(mode(staged.dir()), 0o700);
        }
        assert_ne!(copy, dir.path().join("a.png"), "the browser reads a copy");
        let held = staged.dir().to_path_buf();
        drop(staged);
        assert!(!held.exists(), "the copy goes with the action");
    }

    #[test]
    fn two_files_with_one_name_keep_their_names() {
        let dir = project(&[("x/a.png", PNG), ("y/a.png", PNG)]);
        let root = tempfile::tempdir().unwrap();
        let staged = stage(root.path(), &check(&dir, &["x/a.png", "y/a.png"]).unwrap()).unwrap();
        assert_eq!(staged.files[0].name, "a.png");
        assert_eq!(staged.files[1].name, "a.png");
        assert_ne!(staged.files[0].path, staged.files[1].path);
    }

    #[test]
    fn a_file_swapped_for_another_kind_after_the_check_is_not_copied() {
        let dir = project(&[("a.png", PNG)]);
        let root = tempfile::tempdir().unwrap();
        let checked = check(&dir, &["a.png"]).unwrap();
        std::fs::write(dir.path().join("a.png"), b"#!/bin/sh secret").unwrap();
        assert!(stage(root.path(), &checked).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_replaced_by_a_link_or_another_file_after_the_check_is_not_copied() {
        let dir = project(&[("a.png", PNG), ("b.png", PNG)]);
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.png"), PNG).unwrap();
        let root = tempfile::tempdir().unwrap();
        let checked = check(&dir, &["a.png", "b.png"]).unwrap();
        std::fs::remove_file(dir.path().join("a.png")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret.png"), dir.path().join("a.png"))
            .unwrap();
        let Err(e) = stage(root.path(), &checked[..1]) else {
            panic!("a link was copied");
        };
        assert!(e.contains("replaced after it was checked"), "{e}");
        std::fs::remove_file(dir.path().join("b.png")).unwrap();
        std::fs::write(dir.path().join("b.png"), PNG).unwrap();
        let Err(e) = stage(root.path(), &checked[1..]) else {
            panic!("another file was copied");
        };
        assert!(e.contains("replaced after it was checked"), "{e}");
        assert!(std::fs::read_dir(root.path().join("staging"))
            .map(|mut d| d.next().is_none())
            .unwrap_or(true));
    }

    #[test]
    fn the_sweep_removes_old_copies_and_keeps_new_ones() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("staging/old")).unwrap();
        sweep(root.path(), STALE_COPY);
        assert!(
            root.path().join("staging/old").exists(),
            "too new to be stale"
        );
        sweep(root.path(), Duration::ZERO);
        assert!(!root.path().join("staging/old").exists());
    }
}
