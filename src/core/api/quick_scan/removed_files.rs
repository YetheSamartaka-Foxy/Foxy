use super::super::*;
use super::removal_rules::record_cleanup_evidence_gap;
use super::unexpected_files::load_managed_local_paths_scoped;
use crate::core::db::params;

pub(crate) fn preserve_removed_file_diffs(
    previous: &[ModDiffSummary],
    current: &mut Vec<ModDiffSummary>,
) {
    for addon in previous {
        let removed: Vec<_> = addon
            .files
            .iter()
            .filter(|file| file.needs_update && file.change_kind == FileDiffKind::Deleted)
            .cloned()
            .collect();
        if removed.is_empty() {
            continue;
        }
        if let Some(target) = current.iter_mut().find(|target| target.name == addon.name) {
            for file in removed {
                if !target
                    .files
                    .iter()
                    .any(|existing| existing.name == file.name)
                {
                    target.files.push(file);
                }
            }
            target.needs_update = true;
        } else {
            current.push(ModDiffSummary {
                name: addon.name.clone(),
                needs_update: true,
                total_bytes: 0,
                files: removed,
            });
        }
    }
}

/// A file its addon used to publish; the last manifest update dropped the link and kept the row.
struct UnlinkedFile {
    addon_id: i64,
    addon_name: String,
    local_path: String,
    normalized: String,
}

async fn unlinked_files(
    context: &FoxyContext,
    repo_url: &str,
    mods: &[FoxyMod],
    enabled_overrides: Option<&HashMap<String, bool>>,
) -> Option<Vec<UnlinkedFile>> {
    let prefix = format!("{}/", repo_url.trim_end_matches('/'));
    // The next byte after '/' bounds an indexed URL-prefix lookup.
    let upper_bound = format!("{}0", repo_url.trim_end_matches('/'));
    let rows = context
        .db()
        .query_all(
            "SELECT f.remote_path, f.local_path FROM files f \
             WHERE f.remote_path >= ? AND f.remote_path < ? \
             AND NOT EXISTS (SELECT 1 FROM addon_files af WHERE af.file_id = f.id)",
            params![prefix, upper_bound],
        )
        .await
        .ok()?;

    let mut unlinked = Vec::new();
    for row in rows {
        let remote_path = row.get_string("remote_path").ok()?;
        let local_path = row.get_string("local_path").ok()?;
        let normalized = crate::core::utils::content_hash::normalize_path(&local_path);
        let Some(addon) = mods.iter().find(|addon| {
            enabled_overrides
                .and_then(|overrides| overrides.get(&addon.name.to_lowercase()).copied())
                .unwrap_or(addon.enabled)
                && !addon.local_path.trim().is_empty()
                && remote_path.starts_with(&format!("{}/", addon.remote_path.trim_end_matches('/')))
                && normalized.starts_with(&format!(
                    "{}/",
                    crate::core::utils::content_hash::normalize_path(&addon.local_path)
                ))
        }) else {
            continue;
        };
        unlinked.push(UnlinkedFile {
            addon_id: addon.id as i64,
            addon_name: addon.name.to_lowercase(),
            local_path,
            normalized,
        });
    }
    Some(unlinked)
}

/// Normalized paths of formerly published files by addon id, whether or not they are still on disk.
pub(super) async fn unlinked_file_paths(
    context: &FoxyContext,
    repo_url: &str,
    mods: &[FoxyMod],
    enabled_overrides: Option<&HashMap<String, bool>>,
) -> Option<HashMap<i64, HashSet<String>>> {
    let mut paths: HashMap<i64, HashSet<String>> = HashMap::new();
    let Some(files) = unlinked_files(context, repo_url, mods, enabled_overrides).await else {
        record_cleanup_evidence_gap(
            context,
            "Could not verify files removed from the published addon",
        );
        return None;
    };
    for file in files {
        paths
            .entry(file.addon_id)
            .or_default()
            .insert(file.normalized);
    }
    Some(paths)
}

pub(crate) async fn removed_managed_file_mod_names(
    context: &FoxyContext,
    repo_url: &str,
    enabled_overrides: Option<&HashMap<String, bool>>,
) -> HashSet<String> {
    let Ok(repo) = crate::core::models::repository::load_repository_by_remote_url(
        Arc::new(context.clone()),
        repo_url,
    )
    .await
    else {
        return HashSet::new();
    };
    let rows = match context
        .db()
        .query_all(
            &format!(
                "SELECT {} FROM addons a \
                 JOIN repository_addons ra ON ra.addon_id = a.id \
                 WHERE ra.repository_id = ?",
                crate::core::models::modification::ADDON_COLUMNS
            ),
            params![repo.id as i64],
        )
        .await
    {
        Ok(rows) => rows,
        Err(_) => return HashSet::new(),
    };
    let mods: Vec<FoxyMod> = rows
        .iter()
        .filter_map(|row| FoxyMod::from_row(row).ok())
        .collect();
    let Some(mut candidates) = unlinked_files(context, repo_url, &mods, enabled_overrides).await
    else {
        return HashSet::new();
    };
    if candidates.is_empty() {
        return HashSet::new();
    }
    let Some(managed_paths) = load_managed_local_paths_scoped(context, Some(repo.id as i64)).await
    else {
        return HashSet::new();
    };
    candidates.retain(|file| !managed_paths.contains(&file.normalized));
    tokio::task::spawn_blocking(move || {
        candidates
            .into_iter()
            .filter(|file| {
                matches!(std::fs::symlink_metadata(&file.local_path), Ok(meta) if meta.is_file())
            })
            .map(|file| file.addon_name)
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(addon: &str, file: &str, change_kind: FileDiffKind, bytes: u64) -> ModDiffSummary {
        ModDiffSummary {
            name: addon.into(),
            needs_update: true,
            total_bytes: bytes,
            files: vec![FileDiffSummary {
                name: file.into(),
                needs_update: true,
                total_bytes: bytes,
                changed_parts: 0,
                change_kind,
            }],
        }
    }

    #[test]
    fn download_estimates_retain_removals_without_adding_transfer_bytes() {
        let previous = vec![
            summary("@mod_01", "old.pbo", FileDiffKind::Deleted, 0),
            summary("@mod_02", "old.pbo", FileDiffKind::Deleted, 0),
            summary("@mod_03", "stale.bin", FileDiffKind::Modified, 8),
        ];
        let mut current = vec![summary("@mod_01", "new.pbo", FileDiffKind::Modified, 12)];
        preserve_removed_file_diffs(&previous, &mut current);
        assert_eq!(current.len(), 2);
        assert_eq!(current[0].total_bytes, 12);
        assert_eq!(current[0].files.len(), 2);
        assert_eq!(current[1], previous[1]);
        let once = current.clone();
        preserve_removed_file_diffs(&previous, &mut current);
        assert_eq!(current, once);
    }

    #[test]
    fn newly_published_file_supersedes_a_previous_removal() {
        let previous = vec![summary("@mod_01", "file.pbo", FileDiffKind::Deleted, 0)];
        let mut current = vec![summary("@mod_01", "file.pbo", FileDiffKind::Added, 12)];
        let published = current.clone();
        preserve_removed_file_diffs(&previous, &mut current);
        assert_eq!(current, published);
    }

    #[tokio::test]
    async fn removed_managed_file_mod_names_skips_self_owned_paths_but_keeps_sibling_owned_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Shared");
        let self_dir = root.join("@mod_01");
        let sibling_dir = root.join("@mod_02");
        std::fs::create_dir_all(&self_dir).unwrap();
        std::fs::create_dir_all(&sibling_dir).unwrap();
        let self_kept = self_dir.join("kept.pbo");
        let sibling_owned = sibling_dir.join("shared.pbo");
        std::fs::write(&self_kept, b"self").unwrap();
        std::fs::write(&sibling_owned, b"shared").unwrap();

        let db = crate::core::tasks::db_turso::build_test_database().await;
        let fdb = crate::core::db::FoxyDb::from_turso(db.clone());
        let main_url = "http://repo.example.invalid:8080/";
        let sibling_url = "http://sibling.example.invalid:8080/";
        let root_str = root.to_string_lossy().replace('\\', "/");
        let self_dir_str = self_dir.to_string_lossy().replace('\\', "/");
        let sibling_dir_str = sibling_dir.to_string_lossy().replace('\\', "/");

        fdb.execute(
            "INSERT INTO repositories (id, name, remote_url, local_path) VALUES (1, 'MainRepo', ?, ?), (2, 'RepoAlpha', ?, ?)",
            params![main_url, root_str.clone(), sibling_url, root_str],
        )
        .await
        .unwrap();
        fdb.execute(
            "INSERT INTO addons (id, name, remote_path, local_path, enabled, required, data_order) VALUES \
             (1, '@mod_01', ?, ?, 1, 1, 0), \
             (2, '@mod_02', ?, ?, 1, 1, 1), \
             (3, '@mod_02', ?, ?, 1, 1, 0)",
            params![
                format!("{main_url}@mod_01"),
                self_dir_str,
                format!("{main_url}@mod_02"),
                sibling_dir_str.clone(),
                format!("{sibling_url}@mod_02"),
                sibling_dir_str,
            ],
        )
        .await
        .unwrap();
        fdb.execute(
            "INSERT INTO repository_addons (repository_id, addon_id) VALUES (1, 1), (1, 2), (2, 3)",
            params![],
        )
        .await
        .unwrap();
        fdb.execute(
            "INSERT INTO files (id, name, remote_path, local_path, length) VALUES \
             (10, 'kept.pbo', ?, ?, 4), \
             (11, 'old-alias.pbo', ?, ?, 4), \
             (20, 'shared.pbo', ?, ?, 6), \
             (21, 'shared.pbo', ?, ?, 6)",
            params![
                format!("{main_url}@mod_01/kept.pbo"),
                self_kept.to_string_lossy().to_string(),
                format!("{main_url}@mod_01/old-alias.pbo"),
                self_kept.to_string_lossy().to_string(),
                format!("{main_url}@mod_02/shared.pbo"),
                sibling_owned.to_string_lossy().to_string(),
                format!("{sibling_url}@mod_02/shared.pbo"),
                sibling_owned.to_string_lossy().to_string(),
            ],
        )
        .await
        .unwrap();
        fdb.execute(
            "INSERT INTO addon_files (addon_id, file_id) VALUES (1, 10), (3, 21)",
            params![],
        )
        .await
        .unwrap();

        let context = FoxyContext::new(db, reqwest::Client::new())
            .with_target_local_path(root.to_string_lossy().to_string());
        let names = removed_managed_file_mod_names(&context, main_url, None).await;
        assert!(!names.contains("@mod_01"));
        assert!(names.contains("@mod_02"));
    }
}
