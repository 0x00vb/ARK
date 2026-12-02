//! A work root keeps every project folder inside one folder (ADR 0148).
use std::path::{Path, PathBuf};

use ark_core::Project;
use ark_runtime::Engine;
use ark_store::Store;
use ark_tools::Registry;

struct Rooted {
    _store: tempfile::TempDir,
    _base: tempfile::TempDir,
    root: PathBuf,
    outside: PathBuf,
    engine: Engine,
}

fn rooted() -> Rooted {
    let store = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("projects");
    let outside = base.path().join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    let engine = Engine::new(Store::open(store.path()).unwrap(), Registry::new());
    engine.set_work_root(&root).unwrap();
    Rooted {
        root: root.canonicalize().unwrap(),
        outside: outside.canonicalize().unwrap(),
        engine,
        _store: store,
        _base: base,
    }
}

fn top(r: &Rooted, name: &str) -> Project {
    let p = Project::new(name, "");
    r.engine.store.put_project(&p).unwrap();
    p
}

fn stored(r: &Rooted, p: &Project) -> Option<String> {
    r.engine
        .store
        .get_project(&p.id)
        .unwrap()
        .unwrap()
        .workspace
}

#[test]
fn a_project_without_a_folder_gets_one_named_after_it() {
    let r = rooted();
    let p = top(&r, "Sales Q4");
    let dir = r.engine.ensure_workspace(&p.id).unwrap();
    assert_eq!(dir, r.root.join("Sales Q4"));
    assert!(dir.is_dir());
    assert_eq!(stored(&r, &p).as_deref(), dir.to_str());
    assert_eq!(r.engine.workspace_dir(&p.id).unwrap(), dir);
}

#[test]
fn a_project_made_through_the_engine_has_its_folder_at_once() {
    let r = rooted();
    let p = r.engine.create_project("Notes", "").unwrap();
    assert_eq!(p.workspace.as_deref(), r.root.join("Notes").to_str());
}

#[test]
fn a_name_with_separators_or_dots_stays_inside_the_root() {
    let r = rooted();
    for name in ["../escape", "a/b", "..", "", "   ", "/etc"] {
        let p = top(&r, name);
        let dir = r.engine.ensure_workspace(&p.id).unwrap();
        assert!(dir.starts_with(&r.root), "{name:?} gave {dir:?}");
        assert_ne!(dir, r.root, "{name:?}");
        assert_eq!(dir.parent(), Some(r.root.as_path()), "{name:?}");
    }
    assert!(!r.root.parent().unwrap().join("escape").exists());
}

#[test]
fn two_projects_with_one_name_get_two_folders() {
    let r = rooted();
    // Different names, one folder name: `/` and `:` both become `-`.
    let (a, b) = (top(&r, "Plan/Q4"), top(&r, "Plan:Q4"));
    let (first, second) = (
        r.engine.ensure_workspace(&a.id).unwrap(),
        r.engine.ensure_workspace(&b.id).unwrap(),
    );
    assert_ne!(first, second);
    assert_eq!(first, r.root.join("Plan-Q4"));
    let id8: String = b.id.as_str().chars().take(8).collect();
    assert_eq!(second, r.root.join(format!("Plan-Q4-{id8}")));
    assert_eq!(r.engine.ensure_workspace(&a.id).unwrap(), first);
}

#[test]
fn a_folder_outside_the_root_is_refused_in_plain_words() {
    let r = rooted();
    let p = top(&r, "Work");
    let error = r.engine.set_workspace(&p.id, &r.outside).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Choose a folder inside {}.", r.root.display())
    );
    assert_eq!(stored(&r, &p), None);
    let inside = r.root.join("mine");
    std::fs::create_dir_all(&inside).unwrap();
    r.engine.set_workspace(&p.id, &inside).unwrap();
    assert_eq!(r.engine.workspace_dir(&p.id).unwrap(), inside);
}

#[test]
fn a_path_that_climbs_out_with_dots_is_refused() {
    let r = rooted();
    let p = top(&r, "Work");
    let climbing = r.root.join("..").join("elsewhere");
    assert!(r.engine.set_workspace(&p.id, &climbing).is_err());
}

#[cfg(unix)]
#[test]
fn a_symlink_inside_the_root_that_points_outside_is_refused() {
    let r = rooted();
    let p = top(&r, "Work");
    let link = r.root.join("link");
    std::os::unix::fs::symlink(&r.outside, &link).unwrap();
    assert!(r.engine.set_workspace(&p.id, &link).is_err());
    assert_eq!(stored(&r, &p), None);
}

#[test]
fn a_stored_folder_outside_the_root_is_replaced_at_use() {
    let r = rooted();
    let mut p = top(&r, "Old");
    p.workspace = Some(r.outside.to_string_lossy().into_owned());
    r.engine.store.put_project(&p).unwrap();
    let dir = r.engine.workspace_dir(&p.id).unwrap();
    assert_eq!(dir, r.root.join("Old"));
    assert_eq!(stored(&r, &p).as_deref(), dir.to_str());
}

#[cfg(unix)]
#[test]
fn a_stored_folder_that_became_a_symlink_out_is_replaced_at_use() {
    let r = rooted();
    let mut p = top(&r, "Moved");
    let link = r.root.join("Moved");
    std::os::unix::fs::symlink(&r.outside, &link).unwrap();
    p.workspace = Some(link.to_string_lossy().into_owned());
    r.engine.store.put_project(&p).unwrap();
    // The link is the project's default name too: the replacement is a real folder beside it.
    let dir = r.engine.workspace_dir(&p.id).unwrap();
    let id8: String = p.id.as_str().chars().take(8).collect();
    assert_eq!(dir, r.root.join(format!("Moved-{id8}")));
    assert!(dir.is_dir() && !dir.is_symlink());
}

#[test]
fn an_agent_keeps_inheriting_its_projects_folder() {
    let r = rooted();
    let p = top(&r, "Team");
    let scout = Project::new("scout", "").with_parent(p.id.clone());
    r.engine.store.put_project(&scout).unwrap();
    let folder = r.engine.workspace_dir(&scout.id).unwrap();
    assert_eq!(folder, r.root.join("Team"));
    assert_eq!(r.engine.workspace_dir(&p.id).unwrap(), folder);
    assert_eq!(
        stored(&r, &scout),
        None,
        "an agent stores no folder of its own"
    );
}

#[test]
fn an_agents_own_folder_is_confined_too() {
    let r = rooted();
    let p = top(&r, "Team");
    let scout = Project::new("scout", "").with_parent(p.id.clone());
    r.engine.store.put_project(&scout).unwrap();
    assert!(r.engine.set_workspace(&scout.id, &r.outside).is_err());
    let own = r.root.join("scout-files");
    std::fs::create_dir_all(&own).unwrap();
    r.engine.set_workspace(&scout.id, &own).unwrap();
    assert_eq!(r.engine.workspace_dir(&scout.id).unwrap(), own);
    // A folder stored before the root existed is refused at use, not followed.
    let mut stale = r.engine.store.get_project(&scout.id).unwrap().unwrap();
    stale.workspace = Some(r.outside.to_string_lossy().into_owned());
    r.engine.store.put_project(&stale).unwrap();
    assert!(r.engine.workspace_dir(&scout.id).is_err());
}

#[test]
fn scoped_engines_share_the_root() {
    let r = rooted();
    let p = top(&r, "Shared");
    let turn = r.engine.for_turn();
    assert_eq!(turn.workspace_dir(&p.id).unwrap(), r.root.join("Shared"));
    assert!(turn.set_workspace(&p.id, &r.outside).is_err());
}

#[test]
fn without_a_root_nothing_changes() {
    let store = tempfile::tempdir().unwrap();
    let anywhere = tempfile::tempdir().unwrap();
    let engine = Engine::new(Store::open(store.path()).unwrap(), Registry::new());
    assert!(engine.work_root().is_none());
    let p = engine.create_project("Free", "").unwrap();
    assert_eq!(p.workspace, None);
    assert_eq!(
        engine.workspace_dir(&p.id).unwrap(),
        store.path().join("workspaces").join(p.id.as_str())
    );
    engine.set_workspace(&p.id, anywhere.path()).unwrap();
    assert_eq!(
        engine.workspace_dir(&p.id).unwrap().canonicalize().unwrap(),
        Path::new(anywhere.path()).canonicalize().unwrap()
    );
}

#[test]
fn the_root_is_set_once() {
    let r = rooted();
    r.engine.set_work_root(&r.root).unwrap();
    assert!(r.engine.set_work_root(&r.outside).is_err());
}

#[test]
fn a_folder_choice_waits_while_a_default_is_being_given() {
    let r = rooted();
    let (made, chosen) = (top(&r, "Made"), top(&r, "Chosen"));
    let held = r.engine.reserve_folder(&made).unwrap().unwrap();
    let mine = r.root.join("mine");
    std::fs::create_dir_all(&mine).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let engine = r.engine.clone();
    let id = chosen.id.clone();
    let path = mine.clone();
    let worker = std::thread::spawn(move || {
        engine.set_workspace(&id, &path).unwrap();
        tx.send(()).unwrap();
    });
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(300))
            .is_err(),
        "the choice was written while a default was being given"
    );
    drop(held);
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    worker.join().unwrap();
    assert_eq!(stored(&r, &chosen).as_deref(), mine.to_str());
}

#[test]
fn a_new_project_never_adopts_a_folder_with_files() {
    let r = rooted();
    let old = top(&r, "Report");
    let dir = r.engine.ensure_workspace(&old.id).unwrap();
    std::fs::write(dir.join("draft.md"), "old work").unwrap();
    // The project is gone; its files stay.
    let mut gone = r.engine.store.get_project(&old.id).unwrap().unwrap();
    gone.workspace = None;
    r.engine.store.put_project(&gone).unwrap();
    let fresh = top(&r, "Report ");
    let new_dir = r.engine.ensure_workspace(&fresh.id).unwrap();
    assert_ne!(new_dir, dir);
    assert_eq!(std::fs::read_dir(&new_dir).unwrap().count(), 0);
    assert!(dir.join("draft.md").is_file());
}

#[test]
fn a_project_that_belongs_to_nothing_works_inside_the_root() {
    let r = rooted();
    let orphan = Project::new("orphan", "").with_parent(ark_core::ProjectId("gone".into()));
    r.engine.store.put_project(&orphan).unwrap();
    let dir = r.engine.workspace_dir(&orphan.id).unwrap();
    assert!(dir.starts_with(&r.root), "{dir:?}");
    let unknown = r
        .engine
        .workspace_dir(&ark_core::ProjectId("never-stored".into()))
        .unwrap();
    assert!(unknown.starts_with(&r.root), "{unknown:?}");
}

#[test]
fn the_root_itself_is_not_a_project_folder() {
    let r = rooted();
    let p = top(&r, "Work");
    assert!(r.engine.set_workspace(&p.id, &r.root).is_err());
    assert_eq!(stored(&r, &p), None);
    let mut stale = r.engine.store.get_project(&p.id).unwrap().unwrap();
    stale.workspace = Some(r.root.to_string_lossy().into_owned());
    r.engine.store.put_project(&stale).unwrap();
    assert_eq!(r.engine.workspace_dir(&p.id).unwrap(), r.root.join("Work"));
}

#[cfg(unix)]
#[test]
fn names_that_differ_only_by_case_get_two_folders() {
    use std::os::unix::fs::MetadataExt;
    let r = rooted();
    // `/` and `:` both become `-`, so these two clean names differ only by case.
    let (a, b) = (top(&r, "Q/Plan"), top(&r, "q:plan"));
    let (first, second) = (
        r.engine.ensure_workspace(&a.id).unwrap(),
        r.engine.ensure_workspace(&b.id).unwrap(),
    );
    let ino = |p: &Path| std::fs::metadata(p).unwrap().ino();
    assert_ne!(ino(&first), ino(&second), "{first:?} and {second:?}");
}
