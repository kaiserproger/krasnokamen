//! Exercise the operator binary, including its exit code and stdout protocol.
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

fn check(root: &Path, code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_krasnokamen"))
        .current_dir(root)
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_HOME", root.join("xdg"))
        .args(["--config", "config/server.toml", "plugin", "check"])
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(code), "{stdout}\n{stderr}");
    let report: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["ok"], code == 0, "{stdout}");
    if code != 0 {
        assert!(report["error"].as_str().is_some_and(|e| !e.is_empty()));
        assert!(stderr.contains("plugin check failed"), "{stderr}");
    }
    for name in ["world", "cache", "xdg", "config/plugins"] {
        assert!(!root.join(name).exists(), "created {name}");
    }
    report
}

#[test]
fn plugin_check_requires_existing_config_and_cwd_relative_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("config")).unwrap();
    assert_eq!(check(root, 1)["phase"], "config");
    let config = root.join("config/server.toml");
    fs::write(&config, "[data]\nworld_dir = 'world'\n").unwrap();
    assert_eq!(check(root, 1)["phase"], "config");
    fs::write(
        &config,
        "[data]\nworld_dir = 'world'\n[plugins]\ndirectory = 'plugins'\n",
    )
    .unwrap();
    assert_eq!(check(root, 1)["phase"], "discover");
    assert!(!root.join("plugins").exists());
    fs::create_dir(root.join("plugins")).unwrap();
    let report = check(root, 0);
    assert_eq!(report["checked"], serde_json::json!([]));
    assert_eq!(report["commands_applied"], false);
    assert_eq!(report["runtime_callbacks_checked"], false);
    fs::write(
        config,
        "[plugins]\ndirectory = 'plugins'\n[auth]\nrequire_plugin_login = true\n",
    )
    .unwrap();
    let failure = check(root, 1);
    assert_eq!(failure["phase"], "ownership");
    assert!(failure["error"].as_str().unwrap().contains("auth-capable"));
}

#[test]
fn plugin_check_uses_native_hook_and_owner_policy_before_component_compilation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("config")).unwrap();
    fs::write(
        root.join("config/server.toml"),
        "[plugins]\ndirectory = 'plugins'\n",
    )
    .unwrap();
    let package = |id: &str, hook: &str| {
        let path = root.join("plugins").join(id);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("plugin.toml"),
            format!(
                "id='{id}'\nname='{id}'\nversion='0.1.0'\napi='0.9.0'\n\
                 hooks=['{hook}']\ncapabilities=['death_graves']\n"
            ),
        )
        .unwrap();
        fs::write(path.join("plugin.wasm"), b"not a component").unwrap();
    };
    package("alpha", "before-damage");
    let failure = check(root, 1);
    assert_eq!(failure["phase"], "discover");
    assert!(failure["error"].as_str().unwrap().contains("before-damage"));
    package("alpha", "before-build");
    let failure = check(root, 1);
    assert_eq!(failure["phase"], "compile");
    assert_eq!(failure["plugin"], "alpha");
    package("beta", "before-build");
    let failure = check(root, 1);
    assert_eq!(failure["phase"], "ownership");
    assert!(failure["error"].as_str().unwrap().contains("death_graves"));
}
