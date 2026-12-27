mod repository;

use std::fs;
use std::path::Path;

use offleash_core::rendering::web::find_web_app;
use offleash_core::settings::{Settings, SettingsFile};
use serde_json::{Value, json};
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

#[test]
fn an_app_belongs_to_its_repository() {
    let (worktree, other) = (worktree_with_an_app(), worktree_with_one_commit());
    let settings = settings_with(&app_in(worktree.path()));
    let find = |root| find_web_app(root, &settings.rendering).unwrap();

    assert_eq!(find(worktree.path()).unwrap().pages, ["/", "/settings"]);
    assert!(find(other.path()).is_none());
}

fn worktree_with_an_app() -> TempDir {
    let worktree = worktree_with_one_commit();
    let root = worktree.path();
    fs::create_dir(root.join("web")).unwrap();
    fs::write(root.join("web/page.txt"), "old").unwrap();
    fs::write(root.join("web/package.json"), "packages").unwrap();
    commit(root);
    run_git(root, &["switch", "--quiet", "--create", "work"]);
    fs::write(root.join("web/page.txt"), "new").unwrap();
    worktree
}

fn app_in(root: &Path) -> Value {
    let install = "alias.install=!mkdir -p node_modules && echo installed >> node_modules/log.txt";
    json!({
        "repository": root,
        "folder": "web",
        "install": ["git", "-c", install, "install"],
        "installWhenChanged": ["package.json"],
        "start": ["git", "daemon", "--listen=127.0.0.1", "--port={port}"],
        "environment": {},
        "address": "http://localhost:5173",
        "pages": ["/", "/settings"],
    })
}

fn settings_with(app: &Value) -> Settings {
    let data = TempDir::new().unwrap();
    let own = json!({ "rendering": { "web": {
        "apps": [app],
    } } });
    fs::write(data.path().join("settings.json"), own.to_string()).unwrap();
    SettingsFile::in_folder(data.path()).read().unwrap()
}
