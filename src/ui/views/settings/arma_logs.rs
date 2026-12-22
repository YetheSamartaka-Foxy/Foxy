use crate::core::utils::format::redact_log_text;
use crate::ui::types::SettingsViewState;
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::path::PathBuf;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub(super) fn arma3_log_roots(settings: &SettingsViewState) -> Vec<(String, PathBuf)> {
    if !settings.include_arma3_logs_in_export {
        return Vec::new();
    }

    let mut roots = Vec::new();
    if let Some(local_data) = dirs::data_local_dir() {
        roots.push(("local".into(), local_data.join("Arma 3")));
    }
    let profiles = settings.arma3_profiles_directory.trim();
    if !profiles.is_empty() {
        roots.push(("profiles".into(), PathBuf::from(profiles)));
    }
    #[cfg(target_os = "linux")]
    for (index, library) in crate::core::steam::steam_library_roots(&settings.steam_directory)
        .into_iter()
        .enumerate()
    {
        roots.push((
            format!("proton_{}", index + 1),
            library.join(
                "steamapps/compatdata/107410/pfx/drive_c/users/steamuser/AppData/Local/Arma 3",
            ),
        ));
    }
    roots
}

pub(super) fn append_arma3_logs<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    options: SimpleFileOptions,
    roots: &[(String, PathBuf)],
) -> Result<Vec<String>, String> {
    let mut included = Vec::new();
    let mut seen_roots = HashSet::new();
    for (source, root) in roots {
        let Ok(root) = root.canonicalize() else {
            continue;
        };
        if !seen_roots.insert(root.clone()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let path = entry.path();
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("rpt") || ext.eq_ignore_ascii_case("log")
                })
            {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| !name.contains('\\')) else {
                continue;
            };
            let Ok(file) = fs::File::open(&path) else {
                continue;
            };
            let Ok(metadata) = file.metadata() else {
                continue;
            };
            let archive_name = format!("arma3_logs/{source}/{name}");
            zip.start_file(&archive_name, options.large_file(true))
                .map_err(|error| format!("ZIP Arma 3 log error: {error}"))?;
            let mut reader = BufReader::new(file.take(metadata.len()));
            let mut line = Vec::new();
            loop {
                line.clear();
                match reader.read_until(b'\n', &mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&line);
                        let redacted = redact_log_text(text.trim_end_matches(['\r', '\n']));
                        zip.write_all(redacted.as_bytes())
                            .and_then(|()| {
                                if line.ends_with(b"\n") {
                                    zip.write_all(b"\n")
                                } else {
                                    Ok(())
                                }
                            })
                            .map_err(|error| {
                                format!("Failed to write Arma 3 log to ZIP: {error}")
                            })?;
                    }
                    Err(_) => {
                        zip.abort_file().map_err(|error| {
                            format!("Unable to discard unreadable Arma 3 log: {error}")
                        })?;
                        break;
                    }
                }
            }
            if zip.is_writing_file() {
                included.push(archive_name);
            }
        }
    }
    included.sort();
    Ok(included)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn arma3_logs_export_reports_and_logs_only() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("client.RPT"), b"report\r\nlast line").unwrap();
        fs::write(root.path().join("client.log"), b"log\n").unwrap();
        fs::write(root.path().join("profile.vars.Arma3Profile"), b"profile").unwrap();
        fs::write(root.path().join("crash.mdmp"), b"dump").unwrap();
        fs::create_dir(root.path().join("nested.rpt")).unwrap();
        fs::write(root.path().join("nested.rpt/ignored.rpt"), b"nested").unwrap();
        let roots = vec![
            ("local".into(), root.path().to_path_buf()),
            ("profiles".into(), root.path().to_path_buf()),
            ("missing".into(), root.path().join("missing")),
        ];
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let included = append_arma3_logs(&mut zip, SimpleFileOptions::default(), &roots).unwrap();
        assert_eq!(
            included,
            ["arma3_logs/local/client.RPT", "arma3_logs/local/client.log"]
        );
        let mut archive = zip::ZipArchive::new(zip.finish().unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let mut report = String::new();
        archive
            .by_name("arma3_logs/local/client.RPT")
            .unwrap()
            .read_to_string(&mut report)
            .unwrap();
        assert_eq!(report, "report\nlast line");
    }

    #[test]
    fn arma3_logs_export_default_and_opt_out_round_trip() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        assert_eq!(saved["include_arma3_logs_in_export"], true);
        saved
            .as_object_mut()
            .unwrap()
            .remove("include_arma3_logs_in_export");
        let mut settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert!(settings.include_arma3_logs_in_export);
        settings.include_arma3_logs_in_export = false;
        settings.arma3_profiles_directory = "unused".into();
        let saved = serde_json::to_value(settings).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let app_path = directory.path().join("app_settings.json");
        let game_path = directory.path().join("game_settings.json");
        crate::core::game::spaces::write_split_settings(&saved, &app_path, &game_path).unwrap();
        let app: serde_json::Value = serde_json::from_slice(&fs::read(&app_path).unwrap()).unwrap();
        let game: serde_json::Value =
            serde_json::from_slice(&fs::read(&game_path).unwrap()).unwrap();
        assert_eq!(app["include_arma3_logs_in_export"], false);
        assert!(game.get("include_arma3_logs_in_export").is_none());
        let saved = crate::core::game::spaces::read_merged_settings_value(&app_path, &game_path)
            .unwrap()
            .unwrap();
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert!(arma3_log_roots(&settings).is_empty());
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        assert!(
            append_arma3_logs(
                &mut zip,
                SimpleFileOptions::default(),
                &arma3_log_roots(&settings)
            )
            .unwrap()
            .is_empty()
        );
        assert!(
            zip::ZipArchive::new(zip.finish().unwrap())
                .unwrap()
                .is_empty()
        );
    }
}
