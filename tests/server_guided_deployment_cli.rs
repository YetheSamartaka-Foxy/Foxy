#![cfg(any(windows, target_os = "linux"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn invoke(root: &Path, game: &str, args: &[&str], code: i32) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_Foxy"));
    command
        .arg("--config-dir")
        .arg(root)
        .arg("--json")
        .args(args)
        .args(["--game-space", game])
        .env("FOXY_CONFIG_DIR", root);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = command.output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{args:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["ok"], code == 0);
    value
}

fn files(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let bytes = fs::read(&path).unwrap();
                out.push((path, bytes));
            }
        }
    }
    out.sort();
    out
}

fn codes(plan: &Value) -> Vec<&str> {
    plan["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|issue| issue["code"].as_str().unwrap())
        .collect()
}

#[test]
fn a_new_server_is_reviewed_and_refused_without_writing_anything() {
    for (game, missing) in [
        ("arma3", "mission_missing"),
        ("reforger", "scenario_missing"),
    ] {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("games.json"),
            include_str!("../examples/json/appdata/games.json"),
        )
        .unwrap();
        let root = root.path();
        let created = invoke(
            root,
            game,
            &["server", "instance", "add", "--name", "Fixture"],
            0,
        );
        let id = created["data"]["instance"]["id"].as_str().unwrap();
        let before = files(root);

        let status = invoke(root, game, &["server", "deploy", "run", "status", id], 0);
        assert_eq!(status["data"]["status"]["state"], "not_deployed");
        assert_eq!(status["data"]["status"]["recovery_required"], false);
        assert_eq!(status["data"]["database_opened"], false);

        let review = invoke(root, game, &["server", "deploy", "run", "plan", id], 0);
        let plan = &review["data"]["plan"];
        assert_eq!(plan["ready"], false);
        assert_eq!(review["data"]["writes_performed"], false);
        let blockers = codes(plan);
        assert!(blockers.contains(&"installation_missing"), "{blockers:?}");
        assert!(blockers.contains(&missing), "{blockers:?}");

        let apply = |fingerprint: &str, extra: &[&str], code: i32| {
            let mut args = vec![
                "server",
                "deploy",
                "run",
                "apply",
                id,
                "--expected-plan-fingerprint",
                fingerprint,
            ];
            args.extend(extra);
            invoke(root, game, &args, code)
        };
        apply(&"0".repeat(64), &["--yes"], 2);
        let fingerprint = plan["fingerprint"].as_str().unwrap();
        let refused = apply(fingerprint, &["--yes"], 2);
        assert!(
            refused["errors"]
                .to_string()
                .contains("[installation_missing]"),
            "{refused}"
        );
        apply(fingerprint, &["--dry-run"], 2);
        assert_eq!(files(root), before);

        let unknown = format!("server_{}", "0".repeat(32));
        for (id, code) in [(unknown.as_str(), 3), ("../other", 2)] {
            invoke(root, game, &["server", "deploy", "run", "status", id], code);
        }
    }
}
