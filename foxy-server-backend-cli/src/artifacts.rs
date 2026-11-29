//! Manifest writers shared by `create` (one repository) and `create-space`
//! (every repository of a space in one pass).

use anyhow::Result;
use serde::Serialize;
use std::path::Path;

use crate::cli::GenerationMode;
use crate::hash;
use crate::srf;
use crate::types::{ProcessedMod, RepoConfig};

pub fn mode_label(mode: GenerationMode) -> &'static str {
    match mode {
        GenerationMode::Foxy => "FoxyMode (BLAKE3)",
        GenerationMode::Swifty => "SwiftyMode (MD5, legacy)",
        GenerationMode::Hybrid => "HybridMode (BLAKE3 + MD5)",
    }
}

pub fn uses_swifty(mode: GenerationMode) -> bool {
    matches!(mode, GenerationMode::Swifty | GenerationMode::Hybrid)
}

pub fn uses_foxy(mode: GenerationMode) -> bool {
    matches!(mode, GenerationMode::Foxy | GenerationMode::Hybrid)
}

#[derive(Debug, Clone, Serialize)]
pub struct PublishedChecksums {
    pub checksum: String,
    #[serde(
        rename = "compatibilityChecksum",
        skip_serializing_if = "Option::is_none"
    )]
    pub compatibility_checksum: Option<String>,
}

/// Write the per-mod manifests (`mod.srf` and/or `foxy_addon.json`) into
/// `<dir>/<mod>/` for every mod.
pub fn write_mod_manifests(mods: &[ProcessedMod], dir: &Path, mode: GenerationMode) -> Result<()> {
    if uses_swifty(mode) {
        for m in mods {
            srf::write_mod_srf(m, dir)?;
        }
    }
    if uses_foxy(mode) {
        for m in mods {
            srf::write_foxy_addon_json(m, dir)?;
        }
    }
    Ok(())
}

/// Write the repository-level manifests (`foxy_addons.json` and `repo.json`)
/// into `dir` and return its client and compatibility checksums.
pub fn write_repo_manifests(
    config: &RepoConfig,
    mods: &[ProcessedMod],
    dir: &Path,
    mode: GenerationMode,
    app_update_url: Option<&str>,
) -> Result<PublishedChecksums> {
    let foxy_repo_checksum = uses_foxy(mode).then(|| hash::compute_foxy_repo_checksum(mods));
    if let Some(checksum) = &foxy_repo_checksum {
        srf::write_foxy_addons_json(mods, checksum, dir)?;
    }

    let compatibility_checksum = uses_swifty(mode).then(|| hash::compute_repo_checksum(mods));
    let checksum = foxy_repo_checksum
        .clone()
        .or_else(|| compatibility_checksum.clone())
        .expect("every generation mode computes a repository checksum");
    let repo_checksum = compatibility_checksum.as_deref().unwrap_or(&checksum);
    let effective_app_update_url = app_update_url.or(config.app_update_url.as_deref());

    srf::write_repo_json(
        config,
        mods,
        repo_checksum,
        dir,
        mode,
        effective_app_update_url,
    )?;

    Ok(PublishedChecksums {
        checksum,
        compatibility_checksum: foxy_repo_checksum.and(compatibility_checksum),
    })
}

/// Human-readable list of the artifact sets a mode produces, for summaries.
pub fn artifact_lines(mode: GenerationMode) -> Vec<&'static str> {
    let mut lines = Vec::new();
    if uses_foxy(mode) {
        lines.push("foxy_addon.json (per mod), foxy_addons.json, repo.json");
    }
    if uses_swifty(mode) {
        lines.push("mod.srf (per mod), repo.json");
    }
    lines
}
