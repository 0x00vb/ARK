//! A host started with a work root keeps every project and agent folder inside it (ADR 0148):
//! projects get their folder at start and when made, the Terminal opens in it, and a folder set
//! by hand outside it is refused.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ark_interact::ark_orchestrate::Orchestrator;
use ark_interact::App;
use ark_sdk::prelude::ark_model::MockProvider;
use ark_sdk::prelude::*;
use ark_ui::{ArkUi, Host};
use serde_json::{json, Value};

fn ark(store: &Path) -> Ark {
    let provider: Arc<dyn ark_model::Provider> = Arc::new(MockProvider::new("m", vec![]));
    Ark::builder()
        .store_root(store)
        .provider(provider)
        .planner(false)
        .critic(false)
        .build()
        .unwrap()
}

async fn open(store: &Path, root: Option<&Path>) -> Arc<Host> {
    let app = App::new("Test")
        .ark(ark(store))
        .orchestrate(|ark, project, gate| {
            Ok(Orchestrator::builder(ark, project)
                .approvals(gate)
                .build()?)
        });
    let ui = ArkUi::new(app);
    let ui = match root {
        Some(root) => ui.work_root(root),
        None => ui,
    };
    ui.open().await.unwrap().0
}

fn folder(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::canonicalize(path).unwrap()
}

async fn project_call(host: &Arc<Host>, operation: &str, input: Value) -> anyhow::Result<Value> {
    let location = host.call("summary", json!({})).await.unwrap()["location"].clone();
    host.call(
        "resource",
        json!({
            "ref": { "location": location, "kind": "project", "id": "" },
            "operation": { "kind": operation, "input": input },
        }),
    )
    .await
}

async fn summary(host: &Arc<Host>) -> Value {
    host.call("summary", json!({})).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn projects_get_their_folder_at_start_and_when_made() {
    let dir = tempfile::tempdir().unwrap();
    let (store, root) = (dir.path().join("store"), dir.path().join("projects"));
    // A project from before the root, with no folder and one outside it.
    let before = ark(&store);
    before.create_project("Legacy", "").unwrap();
    let elsewhere = folder(dir.path(), "elsewhere");
    let moved = before.create_project("Moved", "").unwrap();
    before
        .engine()
        .set_workspace(&moved.id, &elsewhere)
        .unwrap();
    drop(before);

    let host = open(&store, Some(&root)).await;
    let root = root.canonicalize().unwrap();
    let projects = host.call("projects", json!({})).await.unwrap();
    let folder_of = |name: &str| {
        projects
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("no project {name}: {projects}"))["workspace"]
            .as_str()
            .map(PathBuf::from)
    };
    assert_eq!(folder_of("Legacy"), Some(root.join("Legacy")));
    assert_eq!(folder_of("Moved"), Some(root.join("Moved")));
    assert!(root.join("Legacy").is_dir());

    let made = host
        .call("add_project", json!({ "name": "Fresh" }))
        .await
        .unwrap();
    assert_eq!(
        made["project"]["workspace"].as_str().map(PathBuf::from),
        Some(root.join("Fresh"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_set_by_hand_outside_the_root_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = folder(dir.path(), "projects");
    let (outside, inside) = (folder(dir.path(), "elsewhere"), folder(&root, "mine"));
    let host = open(&dir.path().join("store"), Some(&root)).await;
    let refused = format!("Choose a folder inside {}.", root.display());

    let error = project_call(&host, "workspace", json!({ "path": outside }))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), refused);
    let set = project_call(&host, "workspace", json!({ "path": inside }))
        .await
        .unwrap();
    assert_eq!(set["path"], json!(inside));

    project_call(&host, "spawn_agent", json!({ "spec": { "name": "scout" } }))
        .await
        .unwrap();
    let project = summary(&host).await["project"]["id"].clone();
    let agent_folder = |path: &Path| {
        host.call(
            "agent_folder",
            json!({ "agent": "scout", "project": project, "path": path }),
        )
    };
    assert_eq!(
        agent_folder(&outside).await.unwrap_err().to_string(),
        refused
    );
    let own = folder(&root, "scout-files");
    assert_eq!(agent_folder(&own).await.unwrap()["folder"], json!(own));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_without_a_folder_inherits_its_projects() {
    let dir = tempfile::tempdir().unwrap();
    let root = folder(dir.path(), "projects");
    let host = open(&dir.path().join("store"), Some(&root)).await;
    let top = summary(&host).await["project"]["workspace"]
        .as_str()
        .map(PathBuf::from)
        .expect("the start project has a folder");
    assert!(top.starts_with(&root));
    project_call(&host, "spawn_agent", json!({ "spec": { "name": "scout" } }))
        .await
        .unwrap();
    let project = summary(&host).await["project"]["id"].clone();
    let own = host
        .call(
            "agent_folder",
            json!({ "agent": "scout", "project": project }),
        )
        .await
        .unwrap();
    assert_eq!(own["folder"], json!(top));
    assert_eq!(own["own_folder"], false);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_terminal_opens_in_the_default_folder_instead_of_refusing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, root) = (dir.path().join("store"), folder(dir.path(), "projects"));
    let host = open(&store, Some(&root)).await;
    // A project stored after the host started, with no folder yet.
    let late = Project::new("Late", "");
    Engine::open(&store)
        .unwrap()
        .store
        .put_project(&late)
        .unwrap();

    let opened = host
        .call(
            "project_terminal_open",
            json!({ "project": late.id.as_str(), "place": "", "here": "This computer", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap();
    assert_eq!(opened["cwd"], json!(root.join("Late")));
    assert!(root.join("Late").is_dir());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn without_a_root_the_terminal_still_asks_for_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let host = open(&store, None).await;
    let late = Project::new("Late", "");
    Engine::open(&store)
        .unwrap()
        .store
        .put_project(&late)
        .unwrap();
    let error = host
        .call(
            "project_terminal_open",
            json!({ "project": late.id.as_str(), "place": "", "cols": 80, "rows": 24 }),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("choose a folder"), "{error}");
    let started = summary(&host).await["project"]["workspace"].clone();
    assert!(started.is_null(), "no folder was given: {started}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_uploaded_folder_becomes_a_project_in_the_root() {
    use base64::Engine as _;
    let dir = tempfile::tempdir().unwrap();
    let root = folder(dir.path(), "projects");
    let host = open(&dir.path().join("store"), Some(&root)).await;
    let data = base64::engine::general_purpose::STANDARD.encode("a,b\n1,2\n");
    host.call(
        "upload_project_parts",
        json!({ "upload": "up-root-1", "parts": [] }),
    )
    .await
    .unwrap();
    host.call(
        "upload_project_parts",
        json!({ "upload": "up-root-1", "parts": [{ "path": "orders.csv", "offset": 0, "data": data }] }),
    )
    .await
    .unwrap();
    let made = host
        .call(
            "upload_project_finish",
            json!({ "upload": "up-root-1", "name": "Orders" }),
        )
        .await
        .unwrap();
    assert_eq!(made["name"], "Orders");
    assert!(root.join("Orders").join("orders.csv").is_file());
    let projects = host.call("projects", json!({})).await.unwrap();
    let orders = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Orders")
        .unwrap();
    assert_eq!(orders["workspace"], json!(root.join("Orders")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_never_lands_in_a_folder_that_has_files() {
    use base64::Engine as _;
    let dir = tempfile::tempdir().unwrap();
    let root = folder(dir.path(), "projects");
    // What a deleted project of that name left behind.
    let left = folder(&root, "Orders");
    std::fs::write(left.join("old.csv"), "old\n").unwrap();
    let host = open(&dir.path().join("store"), Some(&root)).await;
    let data = base64::engine::general_purpose::STANDARD.encode("a,b\n1,2\n");
    host.call(
        "upload_project_parts",
        json!({ "upload": "up-root-2", "parts": [] }),
    )
    .await
    .unwrap();
    host.call(
        "upload_project_parts",
        json!({ "upload": "up-root-2", "parts": [{ "path": "new.csv", "offset": 0, "data": data }] }),
    )
    .await
    .unwrap();
    host.call(
        "upload_project_finish",
        json!({ "upload": "up-root-2", "name": "Orders" }),
    )
    .await
    .unwrap();
    assert!(left.join("old.csv").is_file());
    assert!(!left.join("new.csv").exists());
    let projects = host.call("projects", json!({})).await.unwrap();
    let kept = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Orders")
        .unwrap()["workspace"]
        .as_str()
        .map(PathBuf::from)
        .unwrap();
    assert!(kept.join("new.csv").is_file(), "{kept:?}");
}
