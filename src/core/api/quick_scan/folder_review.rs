use super::super::fs_watcher::normalize_path_for_match;
use super::super::*;
use super::content_hash::{persist_mod_content_hashes, record_content_save_failure};
use super::diff_addon_hash::AddonHashResult;
use super::removal_rules::{RemovalRules, is_os_metadata_file, record_cleanup_evidence_gap};
use super::removed_files::unlinked_file_paths;
use super::unexpected_files::{load_managed_local_paths, log_cleanup_candidates, unowned_entries};
use crate::core::db::DbValue;
use crate::core::tasks::calculate_hashes::finalize_repository_content_hashes_from_mods;
use crate::core::utils::content_hash::{AddonFileEntry, AddonFolderScan};

/// The addon baseline (`addons.local_content_hash`). An unowned file never enters it, so every
/// check until the file is gone still sees it.
pub(super) fn managed_files_hash(
    root: &str,
    scan: &AddonFolderScan,
    unowned: &[&AddonFileEntry],
) -> String {
    let unowned: HashSet<&str> = unowned.iter().map(|entry| entry.path.as_str()).collect();
    scan.files_hash(Path::new(root), |entry| {
        !unowned.contains(entry.path.as_str())
    })
}

/// Earlier baselines covered more: files dropped from the manifest since then, or the whole folder
/// with its extras. They still prove the managed part.
fn proves_managed_files(
    stored: &str,
    managed_hash: &str,
    root: &str,
    scan: &AddonFolderScan,
    never_published: &[&AddonFileEntry],
) -> bool {
    !stored.is_empty()
        && (stored == managed_hash
            || stored == managed_files_hash(root, scan, never_published)
            || stored == scan.files_hash(Path::new(root), |_| true)
            || stored == scan.content_hash(Path::new(root)))
}

async fn load_linked_file_paths(
    context: &FoxyContext,
    addon_ids: &[i64],
) -> Option<HashMap<i64, HashSet<String>>> {
    let db = context.db();
    let mut paths: HashMap<i64, HashSet<String>> = HashMap::new();
    for chunk in addon_ids.chunks(read_chunk_ids()) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let values: Vec<DbValue> = chunk.iter().copied().map(DbValue::from).collect();
        let rows = db
            .query_all(
                &format!(
                    "SELECT af.addon_id, f.local_path FROM addon_files af \
                     JOIN files f ON f.id = af.file_id WHERE af.addon_id IN ({placeholders})"
                ),
                values,
            )
            .await
            .ok()?;
        for row in rows {
            paths
                .entry(row.get_i64("addon_id").ok()?)
                .or_default()
                .insert(normalize_path_for_match(
                    &row.get_string("local_path").ok()?,
                ));
        }
    }
    Some(paths)
}

/// Compares every addon folder that differs from its baseline with the published file lists.
/// Works from the finished walk and the database, never from file contents: proven-unchanged
/// addons leave the deep scan, and unowned files come back as removals for the user to approve.
/// `None` leaves the check incomplete.
pub(super) async fn review_addon_folders(
    context: &Arc<FoxyContext>,
    repo_url: &str,
    mods: &mut [FoxyMod],
    mod_enabled_overrides: Option<&HashMap<String, bool>>,
    addon_hash: &mut AddonHashResult,
) -> Option<Vec<ModDiffSummary>> {
    let started = Instant::now();
    let unlinked = unlinked_file_paths(context, repo_url, mods, mod_enabled_overrides).await?;

    let mut to_review: Vec<(bool, usize)> = Vec::new();
    for (index, addon) in mods.iter().enumerate() {
        let addon_id = addon.id as i64;
        let Some(state) = addon_hash.addon_state_by_mod_id.get(&addon_id) else {
            continue;
        };
        let Some(scan) = state.scan.as_ref() else {
            continue;
        };
        let prefix = format!("{}/", normalize_path_for_match(addon.local_path.trim()));
        let holds_dropped_file = unlinked.get(&addon_id).is_some_and(|paths| {
            paths.iter().any(|path| {
                path.strip_prefix(&prefix)
                    .is_some_and(|relative| scan.lists_file(relative))
            })
        });
        if holds_dropped_file || addon.local_content_hash != state.content_hash {
            to_review.push((!holds_dropped_file, index));
        }
    }
    if to_review.is_empty() {
        return Some(Vec::new());
    }
    // The addon that published a file reports it when several addons share the folder.
    to_review.sort_unstable();

    let addon_roots = to_review
        .iter()
        .map(|(_, index)| mods[*index].local_path.clone())
        .collect();
    let rules = RemovalRules::load(context, repo_url, addon_roots).await?;
    let addon_ids: Vec<i64> = to_review
        .iter()
        .map(|(_, index)| mods[*index].id as i64)
        .collect();
    let Some(linked) = load_linked_file_paths(context, &addon_ids).await else {
        record_cleanup_evidence_gap(
            context,
            "Could not verify managed-file ownership before cleanup",
        );
        return None;
    };

    let reviewed = to_review.len();
    let mut proven_unchanged = 0usize;
    let mut upgraded: Vec<FoxyMod> = Vec::new();
    let mut offered: Vec<(usize, ModDiffSummary)> = Vec::new();
    let mut offered_paths: HashSet<String> = HashSet::new();
    let mut owned_paths: Option<HashSet<String>> = None;
    for (_, index) in to_review {
        let addon = &mut mods[index];
        let addon_id = addon.id as i64;
        // Without its file list nothing in the folder can be told apart.
        let Some(own_paths) = linked.get(&addon_id) else {
            continue;
        };
        let Some(state) = addon_hash.addon_state_by_mod_id.get_mut(&addon_id) else {
            continue;
        };
        let Some(scan) = state.scan.clone() else {
            continue;
        };
        let name = addon.name.clone();
        let root = addon.local_path.trim().to_string();
        let root_key = normalize_path_for_match(&root);
        let folder = rules.for_folder(&root, unlinked.get(&addon_id));
        let full_path = |entry: &AddonFileEntry| format!("{root_key}/{}", entry.path);
        let removable = |entry: &AddonFileEntry| folder.may_remove(&full_path(entry));
        // Operating system files go with other leftovers but are no reason to update.
        let prompts = |entry: &AddonFileEntry| {
            removable(entry)
                && (!is_os_metadata_file(&entry.path) || folder.was_published(&full_path(entry)))
        };

        let mut unowned = unowned_entries(&scan, &root, own_paths);
        let own_hash = managed_files_hash(&root, &scan, &unowned);
        let mut managed_hash = own_hash.clone();
        let settled =
            managed_hash == addon.local_content_hash && !unowned.iter().any(|entry| prompts(entry));
        if !unowned.is_empty() && !settled {
            if owned_paths.is_none() {
                owned_paths = Some(load_managed_local_paths(context).await?);
            }
            unowned = unowned_entries(&scan, &root, owned_paths.as_ref()?);
            managed_hash = managed_files_hash(&root, &scan, &unowned);
        }

        state.content_hash = managed_hash.clone();
        let never_published: Vec<&AddonFileEntry> = unowned
            .iter()
            .copied()
            .filter(|entry| !folder.was_published(&full_path(entry)))
            .collect();
        if addon.local_content_hash == own_hash
            || proves_managed_files(
                &addon.local_content_hash,
                &managed_hash,
                &root,
                &scan,
                &never_published,
            )
        {
            proven_unchanged += 1;
            addon_hash.deep_scan_mod_ids.remove(&addon_id);
            if addon.local_content_hash != managed_hash {
                addon.local_content_hash = managed_hash;
                upgraded.push(addon.clone());
            }
        }

        if addon.remote_checksum.trim().is_empty() || !unowned.iter().any(|entry| prompts(entry)) {
            continue;
        }
        unowned.retain(|entry| removable(entry) && offered_paths.insert(full_path(entry)));
        if unowned.is_empty() {
            continue;
        }
        let local_paths: Vec<String> = unowned
            .iter()
            .map(|entry| entry.local_path(Path::new(&root)))
            .collect();
        log_cleanup_candidates(
            context,
            &root,
            &local_paths,
            owned_paths.as_ref().map_or(0, HashSet::len),
        );
        offered.push((
            index,
            ModDiffSummary {
                name,
                needs_update: true,
                total_bytes: 0,
                files: unowned
                    .iter()
                    .map(|entry| FileDiffSummary {
                        name: entry.disk_path().to_string(),
                        needs_update: true,
                        total_bytes: 0,
                        changed_parts: 0,
                        change_kind: FileDiffKind::Deleted,
                    })
                    .collect(),
            },
        ));
    }

    if !upgraded.is_empty() {
        if persist_mod_content_hashes(&context.db(), repo_url, &upgraded).await {
            finalize_repository_content_hashes_from_mods(context.clone(), repo_url).await;
        } else {
            record_content_save_failure(context);
        }
    }
    info!(
        "Quick scan folder review: repo={} reviewed={} proven_unchanged={} baselines_updated={} addons_with_removals={} elapsed={:.2?}",
        repo_url,
        reviewed,
        proven_unchanged,
        upgraded.len(),
        offered.len(),
        started.elapsed()
    );
    offered.sort_unstable_by_key(|(index, _)| *index);
    Some(offered.into_iter().map(|(_, summary)| summary).collect())
}
