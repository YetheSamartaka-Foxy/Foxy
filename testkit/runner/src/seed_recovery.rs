//! `seed-interrupted-update`: writes an update recovery record the way Foxy
//! leaves one when its process is lost mid-update, so a recovery case starts
//! from an exact state instead of racing a kill.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// Fixed so a case can name the archive files recovery writes for it.
pub const SESSION_NAME: &str = "1-seededrecovery";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeedFileState {
    /// Renamed aside to its backup before the new file arrived.
    RenamedAside,
    /// The new bytes are in place and the backup holds the original.
    Promoted,
    /// Renamed aside, then both the original and its backup were lost.
    BackupLost,
}

impl SeedFileState {
    pub fn parse(raw: &str) -> Result<Self> {
        Ok(match raw {
            "renamed-aside" => Self::RenamedAside,
            "promoted" => Self::Promoted,
            "backup-lost" => Self::BackupLost,
            other => bail!(
                "seed-interrupted-update state must be renamed-aside, promoted or backup-lost, not {other:?}"
            ),
        })
    }
}

pub struct SeedRequest<'a> {
    pub config: &'a Path,
    pub repository_url: &'a str,
    pub repository_path: &'a Path,
    pub files: &'a [(PathBuf, SeedFileState)],
    pub restore_requested: bool,
    pub torn_header: bool,
}

fn active_space_dir(config: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(config.join("games.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let id = value["active_game_space_id"].as_str()?;
    Some(config.join("games").join(id))
}

fn sidecar(target: &Path) -> PathBuf {
    let mut raw = target.as_os_str().to_os_string();
    raw.push(".foxy.bak");
    PathBuf::from(raw)
}

pub fn apply(request: &SeedRequest<'_>) -> Result<PathBuf> {
    ensure!(
        !request.files.is_empty(),
        "seed-interrupted-update needs files"
    );
    let repository = fs::canonicalize(request.repository_path)
        .context("seed-interrupted-update needs the case repository folder")?;
    let session = request.config.join("update-rollback").join(SESSION_NAME);
    ensure!(
        !session.exists(),
        "seed-interrupted-update already wrote this run's recovery record"
    );
    let mut journal = String::new();
    for (index, (path, state)) in request.files.iter().enumerate() {
        let target = fs::canonicalize(path)
            .with_context(|| format!("seed-interrupted-update target {}", path.display()))?;
        ensure!(
            target.starts_with(&repository) && fs::symlink_metadata(&target)?.is_file(),
            "seed-interrupted-update targets must be regular files in the case repository"
        );
        let size = fs::metadata(&target)?.len();
        let backup = sidecar(&target);
        match state {
            SeedFileState::RenamedAside => fs::rename(&target, &backup)?,
            SeedFileState::Promoted => {
                fs::copy(&target, &backup)?;
                let mut bytes = fs::read(&target)?;
                bytes.extend_from_slice(b"seeded-new-bytes");
                fs::write(&target, bytes)?;
            }
            SeedFileState::BackupLost => fs::remove_file(&target)?,
        }
        let register = json!({
            "kind": "register",
            "entry": {
                "file_id": index as u64 + 1,
                "target_path": target,
                "backup_path": backup,
                "original_existed": true,
                "original_size": size,
                "promoted": false,
                "restored": false,
            }
        });
        journal.push_str(&register.to_string());
        journal.push('\n');
        if *state == SeedFileState::Promoted {
            journal.push_str(&json!({"kind": "promoted", "target_path": target}).to_string());
            journal.push('\n');
        }
    }
    fs::create_dir_all(&session)?;
    let header = if request.torn_header {
        "{\"repository_url\":".to_string()
    } else {
        json!({
            "repository_url": request.repository_url,
            "owner_pid": 0,
            "local_path": request.repository_path,
            "owner_space_dir": active_space_dir(request.config),
            "committed": false,
            "entries": [],
        })
        .to_string()
    };
    fs::write(session.join("manifest.json"), header)?;
    fs::write(session.join("journal.jsonl"), journal)?;
    if request.restore_requested {
        fs::write(session.join("restore-requested"), b"")?;
    }
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_record_with_journaled_entries_in_foxys_layout() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let repository = dir.path().join("repo-alpha");
        let addon = repository.join("@mod_01");
        fs::create_dir_all(&addon).unwrap();
        fs::create_dir_all(config.join("games").join("arma3")).unwrap();
        fs::write(
            config.join("games.json"),
            br#"{"active_game_space_id":"arma3"}"#,
        )
        .unwrap();
        for name in ["a.bin", "b.bin", "c.bin"] {
            fs::write(addon.join(name), b"original").unwrap();
        }
        let files = [
            (addon.join("a.bin"), SeedFileState::RenamedAside),
            (addon.join("b.bin"), SeedFileState::Promoted),
            (addon.join("c.bin"), SeedFileState::BackupLost),
        ];

        let session = apply(&SeedRequest {
            config: &config,
            repository_url: "http://127.0.0.1:9/",
            repository_path: &repository,
            files: &files,
            restore_requested: true,
            torn_header: false,
        })
        .unwrap();

        assert!(!addon.join("a.bin").exists());
        assert_eq!(fs::read(addon.join("a.bin.foxy.bak")).unwrap(), b"original");
        assert_eq!(fs::read(addon.join("b.bin.foxy.bak")).unwrap(), b"original");
        assert_ne!(fs::read(addon.join("b.bin")).unwrap(), b"original");
        assert!(!addon.join("c.bin").exists() && !addon.join("c.bin.foxy.bak").exists());
        assert!(session.join("restore-requested").is_file());
        let header: Value =
            serde_json::from_slice(&fs::read(session.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(header["committed"], false);
        assert!(
            header["owner_space_dir"]
                .as_str()
                .unwrap()
                .ends_with("arma3")
        );
        let lines: Vec<Value> = fs::read_to_string(session.join("journal.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0]["kind"], "register");
        assert_eq!(lines[0]["entry"]["original_size"], 8);
        assert_eq!(lines[2]["kind"], "promoted");
    }

    #[test]
    fn rejects_targets_outside_the_repository_and_unknown_states() {
        let dir = tempfile::tempdir().unwrap();
        let repository = dir.path().join("repo-alpha");
        fs::create_dir_all(&repository).unwrap();
        let outside = dir.path().join("outside.bin");
        fs::write(&outside, b"x").unwrap();
        let files = [(outside, SeedFileState::Promoted)];
        assert!(
            apply(&SeedRequest {
                config: &dir.path().join("config"),
                repository_url: "http://127.0.0.1:9/",
                repository_path: &repository,
                files: &files,
                restore_requested: false,
                torn_header: false,
            })
            .is_err()
        );
        assert!(SeedFileState::parse("deleted").is_err());
    }
}
