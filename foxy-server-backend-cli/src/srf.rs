use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::Path;

use crate::cli::GenerationMode;
use crate::hash;
use crate::types::{
    FoxyAddonFile, FoxyAddonJson, FoxyAddonPart, FoxyAddonsJson, GameBuildJson, ModEntry,
    ProcessedMod, RepoConfig, RepoGame, RepoJson, SrfFile, SrfManifest, SrfPart,
};

pub const FOXY_MODE_VERSION: &str = "FoxyModeV1";

/// Read back a generated manifest (`repo.json`, `foxy_addons.json`,
/// `foxy_addon.json`, `mod.srf`).
///
/// Published manifests are often hand-edited on the server, so a UTF-8 BOM is
/// stripped the way the client's fetch path does instead of failing with a bare
/// `expected value at line 1 column 1`.
pub fn read_manifest(path: &Path) -> Result<Value> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        bail!(
            "{} is UTF-16 encoded; save it as UTF-8 JSON",
            path.display()
        );
    }
    let json = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    serde_json::from_slice(json).with_context(|| format!("Failed to parse {}", path.display()))
}

// ---------------------------------------------------------------------------
// SwiftyMode: mod.srf
// ---------------------------------------------------------------------------

/// Write mod.srf for a single mod into its output directory (SwiftyMode/HybridMode).
pub fn write_mod_srf(processed_mod: &ProcessedMod, output_dir: &Path) -> Result<()> {
    let mod_dir = output_dir.join(&processed_mod.mod_name);
    let srf_path = mod_dir.join("mod.srf");

    let files: Vec<SrfFile> = processed_mod
        .files
        .iter()
        .map(|f| {
            let parts: Vec<SrfPart> = f
                .parts
                .iter()
                .map(|p| SrfPart {
                    path: p.path.clone(),
                    checksum: p.checksums.unwrap_md5().to_string(),
                    start: p.start,
                    length: p.length,
                })
                .collect();

            SrfFile {
                path: f.relative_path.replace('/', "\\"),
                checksum: f.checksums.unwrap_md5().to_string(),
                length: f.length,
                file_type: if is_pbo_manifest_file(Path::new(&f.relative_path)) {
                    "SwiftyPboFile".to_string()
                } else {
                    "SwiftyFile".to_string()
                },
                parts,
            }
        })
        .collect();

    let manifest = SrfManifest {
        name: processed_mod.mod_name.clone(),
        checksum: processed_mod.checksums.unwrap_md5().to_string(),
        files,
    };
    let json = serde_json::to_string(&manifest).context("Failed to serialize mod.srf")?;
    std::fs::write(&srf_path, json)
        .with_context(|| format!("Failed to write {}", srf_path.display()))?;

    Ok(())
}

// ---------------------------------------------------------------------------
// FoxyMode: foxy_addon.json (per-mod)
// ---------------------------------------------------------------------------

/// Write foxy_addon.json for a single mod into its output directory (FoxyMode/HybridMode).
pub fn write_foxy_addon_json(processed_mod: &ProcessedMod, output_dir: &Path) -> Result<()> {
    let mod_dir = output_dir.join(&processed_mod.mod_name);
    let path = mod_dir.join("foxy_addon.json");

    let files: Vec<FoxyAddonFile> = processed_mod
        .files
        .iter()
        .map(|f| {
            let parts: Vec<FoxyAddonPart> = f
                .parts
                .iter()
                .map(|p| FoxyAddonPart {
                    path: p.path.clone(),
                    checksum: p.checksums.unwrap_blake3().to_string(),
                    start: p.start,
                    length: p.length,
                })
                .collect();

            FoxyAddonFile {
                path: f.relative_path.replace('\\', "/"),
                checksum: f.checksums.unwrap_blake3().to_string(),
                length: f.length,
                file_type: if is_pbo_manifest_file(Path::new(&f.relative_path)) {
                    "FoxyPboFile".to_string()
                } else {
                    "FoxyFile".to_string()
                },
                parts,
            }
        })
        .collect();

    let manifest = FoxyAddonJson {
        name: processed_mod.mod_name.clone(),
        version: FOXY_MODE_VERSION.to_string(),
        checksum: processed_mod.checksums.unwrap_blake3().to_string(),
        hash_algorithm: "BLAKE3".to_string(),
        files,
    };

    let json = serde_json::to_string(&manifest).context("Failed to serialize foxy_addon.json")?;
    std::fs::write(&path, json).with_context(|| format!("Failed to write {}", path.display()))?;

    Ok(())
}

fn is_pbo_manifest_file(path: &Path) -> bool {
    foxy_formats::builtin_registry().format_id_for_path(path) == Some(foxy_formats::PBO_FORMAT_ID)
}

// ---------------------------------------------------------------------------
// FoxyMode: foxy_addons.json (repo-level)
// ---------------------------------------------------------------------------

fn collect_mod_entries(
    mods: &[ProcessedMod],
    checksum_fn: fn(&ProcessedMod) -> &str,
) -> (Vec<ModEntry>, Vec<ModEntry>) {
    let required = mods
        .iter()
        .filter(|m| m.is_required)
        .map(|m| ModEntry {
            mod_name: m.mod_name.clone(),
            check_sum: checksum_fn(m).to_string(),
            enabled: m.enabled,
            client_side: m.client_side,
        })
        .collect();
    let optional = mods
        .iter()
        .filter(|m| !m.is_required)
        .map(|m| ModEntry {
            mod_name: m.mod_name.clone(),
            check_sum: checksum_fn(m).to_string(),
            enabled: m.enabled,
            client_side: m.client_side,
        })
        .collect();
    (required, optional)
}

/// Write foxy_addons.json at the output root (FoxyMode/HybridMode).
pub fn write_foxy_addons_json(
    mods: &[ProcessedMod],
    foxy_repo_checksum: &str,
    output_dir: &Path,
) -> Result<()> {
    let (required_mods, optional_mods) = collect_mod_entries(mods, |m| m.checksums.unwrap_blake3());

    let foxy_addons = FoxyAddonsJson {
        generated_by: crate::types::GeneratedBy::current(),
        version: FOXY_MODE_VERSION.to_string(),
        hash_algorithm: "BLAKE3".to_string(),
        checksum: foxy_repo_checksum.to_string(),
        required_mods,
        optional_mods,
    };

    let json =
        serde_json::to_string(&foxy_addons).context("Failed to serialize foxy_addons.json")?;
    let path = output_dir.join("foxy_addons.json");
    std::fs::write(&path, json).with_context(|| format!("Failed to write {}", path.display()))?;

    Ok(())
}

// ---------------------------------------------------------------------------
// repo.json
// ---------------------------------------------------------------------------

/// Write repo.json at the output root.
pub fn write_repo_json(
    config: &RepoConfig,
    mods: &[ProcessedMod],
    repo_checksum: &str,
    output_dir: &Path,
    mode: GenerationMode,
    app_update_url: Option<&str>,
) -> Result<()> {
    // In FoxyMode, repo.json mod lists are empty (data lives in foxy_addons.json).
    // In SwiftyMode/HybridMode, they contain MD5 checksums as before.
    let (required_mods, optional_mods) = match mode {
        GenerationMode::Foxy => (Vec::new(), Vec::new()),
        GenerationMode::Swifty | GenerationMode::Hybrid => {
            collect_mod_entries(mods, |m| m.checksums.unwrap_md5())
        }
    };

    let foxy_mode = match mode {
        GenerationMode::Foxy | GenerationMode::Hybrid => Some(FOXY_MODE_VERSION.to_string()),
        GenerationMode::Swifty => None,
    };
    let app_update_url = app_update_url
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string);

    // Hash and copy image files if they exist
    let base = Path::new(&config.base_path);
    let (repo_image_checksum, icon_image_checksum) = process_images(config, base, output_dir)?;

    let repo = RepoJson {
        generated_by: crate::types::GeneratedBy::current(),
        repo_name: config.repo_name.clone(),
        game: (config.game != RepoGame::Arma3).then_some(config.game),
        chunking: config.chunking,
        checksum: repo_checksum.to_string(),
        foxy_mode,
        required_mods,
        optional_mods,
        icon_image_path: config.icon_image_path.clone(),
        icon_image_checksum,
        repo_image_path: config.repo_image_path.clone(),
        repo_image_checksum,
        app_update_url,
        client_parameters: config.client_parameters.clone(),
        repo_basic_authentication: config.repo_basic_authentication.clone(),
        version: config.version.clone(),
        servers: config.servers.clone(),
        dlc_content: config.dlc_content,
        dlc_compat_content: config.dlc_compat_content,
        game_build: config.game_build.as_ref().map(|build| GameBuildJson {
            mod_name: build.mod_name.clone(),
            executable: build.executable.clone(),
        }),
    };

    let json = serde_json::to_string(&repo).context("Failed to serialize repo.json")?;
    let repo_path = output_dir.join("repo.json");
    std::fs::write(&repo_path, json)
        .with_context(|| format!("Failed to write {}", repo_path.display()))?;

    Ok(())
}

fn process_images(config: &RepoConfig, base: &Path, output_dir: &Path) -> Result<(String, String)> {
    let repo_image_checksum = copy_and_hash_image(&config.repo_image_path, base, output_dir)?;
    let icon_image_checksum = copy_and_hash_image(&config.icon_image_path, base, output_dir)?;
    Ok((repo_image_checksum, icon_image_checksum))
}

/// Copy an image referenced by a config next to the generated manifest and
/// return its SHA-1, or an empty string when the path is unset or missing.
pub fn copy_and_hash_image(image_path: &str, base: &Path, output_dir: &Path) -> Result<String> {
    if image_path.is_empty() {
        return Ok(String::new());
    }

    let source = base.join(image_path);
    if !source.is_file() {
        log::warn!("Image file not found: {}", source.display());
        return Ok(String::new());
    }

    let dest = output_dir.join(image_path);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create dir for image: {}", parent.display()))?;
    }
    std::fs::copy(&source, &dest)
        .with_context(|| format!("Failed to copy image: {}", source.display()))?;

    hash::hash_file_sha1(&dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Checksums, FilePart, ModFile};

    #[test]
    fn read_manifest_accepts_a_utf8_bom_and_names_bad_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("repo.json");
        std::fs::write(&path, b"\xEF\xBB\xBF{\"repoName\":\"Test\"}").unwrap();
        assert_eq!(read_manifest(&path).unwrap()["repoName"], "Test");

        std::fs::write(&path, b"\xFF\xFE{\0").unwrap();
        let err = format!("{:#}", read_manifest(&path).unwrap_err());
        assert!(err.contains("UTF-16"), "{err}");

        std::fs::write(&path, b"not json").unwrap();
        let err = format!("{:#}", read_manifest(&path).unwrap_err());
        assert!(err.contains("repo.json"), "{err}");
    }

    #[test]
    fn mod_srf_serializes_swifty_compatibility_fields() {
        let processed = ProcessedMod {
            mod_name: "@demo".to_string(),
            checksums: Checksums::Md5("ABC123".to_string()),
            is_required: true,
            enabled: true,
            files: vec![
                ModFile {
                    relative_path: "addons/demo.pbo".to_string(),
                    checksums: Checksums::Md5("FILESUM".to_string()),
                    length: 123,
                    data_order: 0,
                    parts: vec![
                        FilePart {
                            path: "$$HEADER$$".to_string(),
                            checksums: Checksums::Md5("PART1".to_string()),
                            start: 0,
                            length: 10,
                        },
                        FilePart {
                            path: "Data/Thing.bin".to_string(),
                            checksums: Checksums::Md5("PART2".to_string()),
                            start: 10,
                            length: 113,
                        },
                    ],
                },
                ModFile {
                    relative_path: "keys/demo.bikey".to_string(),
                    checksums: Checksums::Md5("FILESUM2".to_string()),
                    length: 55,
                    data_order: 1,
                    parts: vec![FilePart {
                        path: "demo.bikey_55".to_string(),
                        checksums: Checksums::Md5("PART3".to_string()),
                        start: 0,
                        length: 55,
                    }],
                },
            ],
            client_side: false,
        };

        let manifest = SrfManifest {
            name: processed.mod_name,
            checksum: processed.checksums.unwrap_md5().to_string(),
            files: processed
                .files
                .iter()
                .map(|f| SrfFile {
                    path: f.relative_path.replace('/', "\\"),
                    checksum: f.checksums.unwrap_md5().to_string(),
                    length: f.length,
                    file_type: if is_pbo_manifest_file(Path::new(&f.relative_path)) {
                        "SwiftyPboFile".to_string()
                    } else {
                        "SwiftyFile".to_string()
                    },
                    parts: f
                        .parts
                        .iter()
                        .map(|p| SrfPart {
                            path: p.path.replace('/', "\\"),
                            checksum: p.checksums.unwrap_md5().to_string(),
                            start: p.start,
                            length: p.length,
                        })
                        .collect(),
                })
                .collect(),
        };

        let json = serde_json::to_string(&manifest).expect("manifest serialization should work");

        assert!(!json.contains('\n'));
        assert!(json.contains("\"Name\":\"@demo\""));
        assert!(json.contains("\"Checksum\":\"ABC123\""));
        assert!(json.contains("\"Type\":\"SwiftyPboFile\""));
        assert!(json.contains("\"Type\":\"SwiftyFile\""));
        assert!(json.contains("\"Path\":\"addons\\\\demo.pbo\""));
        assert!(json.contains("\"Path\":\"Data\\\\Thing.bin\""));
        assert!(json.contains("\"Path\":\"demo.bikey_55\""));
    }

    #[test]
    fn repo_json_serializes_swifty_compatibility_fields() {
        let repo = RepoJson {
            generated_by: crate::types::GeneratedBy::current(),
            game: None,
            chunking: crate::types::Chunking::Fixed,
            repo_name: "Repo".to_string(),
            checksum: "REPOCHECKSUM".to_string(),
            foxy_mode: None,
            required_mods: vec![ModEntry {
                mod_name: "@required".to_string(),
                check_sum: "REQ".to_string(),
                enabled: true,
                client_side: false,
            }],
            optional_mods: vec![ModEntry {
                mod_name: "@optional".to_string(),
                check_sum: "OPT".to_string(),
                enabled: true,
                client_side: true,
            }],
            icon_image_path: "icon.png".to_string(),
            icon_image_checksum: "ICON".to_string(),
            repo_image_path: "repo.png".to_string(),
            repo_image_checksum: "REPOIMG".to_string(),
            app_update_url: None,
            client_parameters: "-skipIntro".to_string(),
            repo_basic_authentication: crate::types::RepoBasicAuthentication {
                username: "user".to_string(),
                password: "pass".to_string(),
            },
            version: "3.2.0.0".to_string(),
            servers: vec![crate::types::ServerEntry {
                name: "Server".to_string(),
                address: "127.0.0.1".to_string(),
                port: "2302".to_string(),
                password: "pw".to_string(),
                battle_eye: false,
            }],
            dlc_content: None,
            dlc_compat_content: None,
            game_build: None,
        };

        let json = serde_json::to_string(&repo).expect("repo serialization should work");

        assert!(!json.contains('\n'));
        // foxyMode should NOT be present when None
        assert!(!json.contains("foxyMode"));
        assert!(json.contains(
            "\"requiredMods\":[{\"modName\":\"@required\",\"checkSum\":\"REQ\",\"enabled\":true}]"
        ));
        assert!(json.contains(
            "\"optionalMods\":[{\"modName\":\"@optional\",\"checkSum\":\"OPT\",\"enabled\":true,\"clientSide\":true}]"
        ));
        assert!(
            json.contains(
                "\"repoBasicAuthentication\":{\"username\":\"user\",\"password\":\"pass\"}"
            )
        );
        assert!(json.contains("\"version\":\"3.2.0.0\""));
        assert!(json.contains("\"generatedBy\":{\"version\":"));
    }

    #[test]
    fn repo_json_includes_foxy_mode_when_set() {
        let repo = RepoJson {
            generated_by: crate::types::GeneratedBy::current(),
            game: None,
            chunking: crate::types::Chunking::Fixed,
            repo_name: "FoxyRepo".to_string(),
            checksum: "CHECK".to_string(),
            foxy_mode: Some("FoxyModeV1".to_string()),
            required_mods: vec![],
            optional_mods: vec![],
            icon_image_path: String::new(),
            icon_image_checksum: String::new(),
            repo_image_path: String::new(),
            repo_image_checksum: String::new(),
            app_update_url: Some("https://updates.example.com/foxy/".to_string()),
            client_parameters: String::new(),
            repo_basic_authentication: crate::types::RepoBasicAuthentication::default(),
            version: "3.2.0.0".to_string(),
            servers: vec![],
            dlc_content: None,
            dlc_compat_content: None,
            game_build: None,
        };

        let json = serde_json::to_string(&repo).expect("repo serialization should work");
        assert!(json.contains("\"foxyMode\":\"FoxyModeV1\""));
        assert!(json.contains("\"appUpdateUrl\":\"https://updates.example.com/foxy/\""));
        // In FoxyMode, mod lists are empty
        assert!(json.contains("\"requiredMods\":[]"));
        assert!(json.contains("\"optionalMods\":[]"));
    }

    #[test]
    fn foxy_addon_json_uses_camel_case_and_blake3() {
        let processed = ProcessedMod {
            mod_name: "@test".to_string(),
            checksums: Checksums::Blake3("B3MODSUM".to_string()),
            is_required: true,
            enabled: true,
            files: vec![ModFile {
                relative_path: "addons/test.pbo".to_string(),
                checksums: Checksums::Blake3("B3FILESUM".to_string()),
                length: 999,
                data_order: 0,
                parts: vec![FilePart {
                    path: "$$HEADER$$".to_string(),
                    checksums: Checksums::Blake3("B3PARTSUM".to_string()),
                    start: 0,
                    length: 100,
                }],
            }],
            client_side: false,
        };

        let files: Vec<crate::types::FoxyAddonFile> = processed
            .files
            .iter()
            .map(|f| crate::types::FoxyAddonFile {
                path: f.relative_path.replace('\\', "/"),
                checksum: f.checksums.unwrap_blake3().to_string(),
                length: f.length,
                file_type: "FoxyPboFile".to_string(),
                parts: f
                    .parts
                    .iter()
                    .map(|p| crate::types::FoxyAddonPart {
                        path: p.path.clone(),
                        checksum: p.checksums.unwrap_blake3().to_string(),
                        start: p.start,
                        length: p.length,
                    })
                    .collect(),
            })
            .collect();

        let manifest = crate::types::FoxyAddonJson {
            name: processed.mod_name,
            version: "FoxyModeV1".to_string(),
            checksum: processed.checksums.unwrap_blake3().to_string(),
            hash_algorithm: "BLAKE3".to_string(),
            files,
        };

        let json =
            serde_json::to_string(&manifest).expect("foxy_addon.json serialization should work");

        assert!(json.contains("\"hashAlgorithm\":\"BLAKE3\""));
        assert!(json.contains("\"version\":\"FoxyModeV1\""));
        assert!(json.contains("\"fileType\":\"FoxyPboFile\""));
        assert!(json.contains("\"checksum\":\"B3PARTSUM\""));
        // Should use forward slashes
        assert!(json.contains("\"path\":\"addons/test.pbo\""));
    }
}
