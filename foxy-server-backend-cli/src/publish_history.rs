use serde::Serialize;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
struct Entry<'a> {
    #[serde(rename = "publishedAtUnixMs")]
    published_at_unix_ms: u64,
    #[serde(rename = "generatedBy")]
    generated_by: crate::types::GeneratedBy,
    kind: &'a str,
    checksum: String,
    #[serde(
        rename = "compatibilityChecksum",
        skip_serializing_if = "Option::is_none"
    )]
    compatibility_checksum: Option<String>,
    #[serde(
        rename = "repositoryChecksums",
        skip_serializing_if = "Option::is_none"
    )]
    repository_checksums: Option<&'a [crate::artifacts::PublishedChecksums]>,
}

pub fn append_create(
    output: &Path,
    checksums: &crate::artifacts::PublishedChecksums,
) -> anyhow::Result<()> {
    append(
        output,
        Entry {
            published_at_unix_ms: unix_ms(),
            generated_by: crate::types::GeneratedBy::current(),
            kind: "create",
            checksum: checksums.checksum.clone(),
            compatibility_checksum: checksums.compatibility_checksum.clone(),
            repository_checksums: None,
        },
    )
}

pub fn append_create_space(
    output: &Path,
    space_checksum: &str,
    repository_checksums: &[crate::artifacts::PublishedChecksums],
) -> anyhow::Result<()> {
    append(
        output,
        Entry {
            published_at_unix_ms: unix_ms(),
            generated_by: crate::types::GeneratedBy::current(),
            kind: "create-space",
            checksum: space_checksum.to_string(),
            compatibility_checksum: None,
            repository_checksums: Some(repository_checksums),
        },
    )
}

fn append(output: &Path, entry: Entry<'_>) -> anyhow::Result<()> {
    let mut line = serde_json::to_vec(&entry)?;
    line.push(b'\n');
    anyhow::ensure!(
        line.len() <= 1024 * 1024,
        "publish history record exceeds 1 MiB"
    );
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(history_path(output)?)?;
    file.lock()?;
    file.seek(SeekFrom::End(0))?;
    file.write_all(&line)?;
    file.flush()?;
    Ok(())
}

fn history_path(output: &Path) -> anyhow::Result<PathBuf> {
    let absolute = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()?.join(output)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                normalized.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
        }
    }
    let name = normalized
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("output"));
    let mut history_name = OsString::from(".");
    history_name.push(name);
    history_name.push(".foxy-publish-history.jsonl");
    let parent = normalized.parent().unwrap_or_else(|| Path::new("."));
    Ok(parent.join(history_name))
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_is_a_valid_unix_millisecond_value() {
        let stamp = unix_ms();
        assert!(stamp > 1_700_000_000_000);
        assert!(stamp < 10_000_000_000_000);
    }

    #[test]
    fn create_uses_in_memory_client_and_sha1_compatibility_checksums() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("published");
        std::fs::create_dir_all(&output).unwrap();
        let checksums = crate::artifacts::PublishedChecksums {
            checksum: "blake3".into(),
            compatibility_checksum: Some("sha1".into()),
        };
        append_create(&output, &checksums).unwrap();
        let history = std::fs::read_to_string(history_path(&output).unwrap()).unwrap();
        let record: serde_json::Value = serde_json::from_str(history.trim()).unwrap();
        assert_eq!(record["checksum"], "blake3");
        assert_eq!(record["compatibilityChecksum"], "sha1");
        assert!(record.get("publishedAtUnixMs").is_some());
    }

    #[test]
    fn space_records_only_supplied_repository_checksums_and_appends() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("published");
        std::fs::create_dir_all(&output).unwrap();
        let repo_checksums = vec![crate::artifacts::PublishedChecksums {
            checksum: "blake3-selected".into(),
            compatibility_checksum: Some("sha1-selected".into()),
        }];
        append_create_space(&output, "space", &repo_checksums).unwrap();
        append_create_space(
            &output,
            "space",
            &[crate::artifacts::PublishedChecksums {
                checksum: "next".into(),
                compatibility_checksum: None,
            }],
        )
        .unwrap();
        let history = std::fs::read_to_string(history_path(&output).unwrap()).unwrap();
        let records: Vec<serde_json::Value> = history
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(records.len(), 2);
        let record = &records[0];
        assert_eq!(record["checksum"], "space");
        assert_eq!(
            record["repositoryChecksums"][0]["checksum"],
            "blake3-selected"
        );
        assert_eq!(
            record["repositoryChecksums"][0]["compatibilityChecksum"],
            "sha1-selected"
        );
        assert_eq!(record["repositoryChecksums"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn history_filename_normalizes_dot_path_and_keeps_unicode_basename() {
        let output = Path::new(".").join("publish-é");
        let path = history_path(&output).unwrap();
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("publish-é")
        );
        assert!(path.is_absolute());
    }
}
