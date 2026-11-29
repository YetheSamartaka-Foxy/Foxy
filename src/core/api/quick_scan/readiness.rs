use super::super::*;
#[cfg(test)]
use super::db_helpers::{content_hash_baseline_ready_joined, remote_checksum_state_ready_joined};
use crate::core::db::DbValue;
use crate::core::db::{FoxyDb, params};
use crate::core::models::repository::{REPOSITORY_COLUMNS, repository_from_row};

pub(super) async fn repo_has_cached_pending_update(
    db: &FoxyDb,
    repo_url: &str,
    local_path: &str,
) -> bool {
    match db
        .query_one(
            "SELECT 1 FROM pending_updates WHERE repository_url = ? AND local_path = ? LIMIT 1",
            params![repo_url, local_path],
        )
        .await
    {
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(err) => {
            warn!("Failed to check pending updates for {}: {}", repo_url, err);
            false
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuickScanBootstrapPlan {
    None,
    RefreshContentBaseline,
    InitializeTreeAndRefreshContent,
    LoadTreeAndRepairMissingChecksums,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct QuickScanPreflightResult {
    pub remote_ready: bool,
    pub bootstrap_plan: QuickScanBootstrapPlan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartupQuickScanEligibility {
    Ineligible,
    NeedsBootstrap,
    Prevalidated,
}

pub(super) async fn quick_scan_preflight_combined(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> Option<QuickScanPreflightResult> {
    quick_scan_preflight_combined_inner(context, repo_url).await
}

pub(crate) async fn quick_scan_preflight_for_local_check(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> Option<QuickScanPreflightResult> {
    quick_scan_preflight_combined_inner(context, repo_url).await
}

async fn quick_scan_preflight_combined_inner(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> Option<QuickScanPreflightResult> {
    let preflight_started = Instant::now();
    let db = context.db();

    // Prefer the caller's repository instance when one URL has multiple rows.
    let repository_query_started = Instant::now();
    let repository = {
        let rows: Vec<_> = match db
            .query_all(
                &format!(
                    "SELECT {REPOSITORY_COLUMNS} FROM repositories \
                     WHERE remote_url = ? ORDER BY id ASC"
                ),
                params![repo_url],
            )
            .await
        {
            Ok(rows) => rows
                .iter()
                .filter_map(|row| repository_from_row(row).ok())
                .collect(),
            Err(err) => {
                warn!(
                    "Failed to load repository for preflight {}: {}",
                    repo_url, err
                );
                return None;
            }
        };

        let chosen = match context.target_local_path.as_deref() {
            Some(target) => {
                let target_key =
                    crate::core::models::repository::normalize_repository_local_path_identity(
                        target,
                    );
                rows.into_iter().find(|repo| {
                    crate::core::models::repository::normalize_repository_local_path_identity(
                        &repo.local_path,
                    ) == target_key
                })
            }
            None => rows.into_iter().next(),
        };

        match chosen {
            Some(repo) => repo,
            None => {
                info!(
                    "Quick scan preflight timings: repo={} outcome=no_repository repository_query={:.2?} total={:.2?}",
                    repo_url,
                    repository_query_started.elapsed(),
                    preflight_started.elapsed()
                );
                return Some(QuickScanPreflightResult {
                    remote_ready: false,
                    bootstrap_plan: QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums,
                });
            }
        }
    };
    let repository_query_elapsed = repository_query_started.elapsed();
    let (repository_empty, empty_addons) = crate::core::api::check_contracts::accepted_empty_scope(
        &context,
        repo_url,
        &repository.local_path,
    )
    .ok()?;
    if repository_empty {
        return Some(QuickScanPreflightResult {
            remote_ready: true,
            bootstrap_plan: QuickScanBootstrapPlan::None,
        });
    }
    let mut empty_addon_ids = Vec::new();
    if !empty_addons.is_empty() {
        let enabled_addons = db
            .query_all(
                "SELECT a.id, a.name FROM repository_addons ra JOIN addons a ON a.id = ra.addon_id
                 WHERE ra.repository_id = ? AND a.enabled = 1",
                params![repository.id as i64],
            )
            .await
            .ok()?;
        for row in &enabled_addons {
            if empty_addons.contains(&row.get_string("name").ok()?.to_lowercase()) {
                empty_addon_ids.push(row.get_i64("id").ok()?);
            }
        }
        if !enabled_addons.is_empty() && empty_addon_ids.len() == enabled_addons.len() {
            return Some(QuickScanPreflightResult {
                remote_ready: true,
                bootstrap_plan: QuickScanBootstrapPlan::None,
            });
        }
    }

    if repository.remote_checksum.trim().is_empty() {
        info!(
            "Quick scan preflight timings: repo={} outcome=missing_repository_remote_checksum repository_query={:.2?} total={:.2?}",
            repo_url,
            repository_query_elapsed,
            preflight_started.elapsed()
        );
        return Some(QuickScanPreflightResult {
            remote_ready: false,
            bootstrap_plan: QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums,
        });
    }

    // Query 1: mod stats via subquery (avoids JOIN row inflation).
    // Scoped to enabled addons, like the diff itself: a deselected optional
    // addon is never downloaded, so its files can never earn local tree
    // checksums, part checksums or content hashes, and counting it here would
    // hold the repository out of the fast path on every launch.
    let mod_stats_started = Instant::now();
    let mod_row = match db
        .query_one(
            r#"SELECT
                COUNT(*) AS total,
                SUM(CASE WHEN remote_checksum = '' THEN 1 ELSE 0 END) AS missing_remote,
                SUM(CASE WHEN local_checksum = '' THEN 1 ELSE 0 END) AS missing_local,
                SUM(CASE WHEN local_content_hash = '' THEN 1 ELSE 0 END) AS missing_content
            FROM addons
            WHERE id IN (SELECT addon_id FROM repository_addons WHERE repository_id = ?)
            AND enabled = 1"#,
            params![repository.id as i64],
        )
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => {
            return Some(QuickScanPreflightResult {
                remote_ready: false,
                bootstrap_plan: QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums,
            });
        }
        Err(err) => {
            warn!(
                "Failed to query mod stats for preflight {}: {}",
                repo_url, err
            );
            return None;
        }
    };
    let mod_stats_elapsed = mod_stats_started.elapsed();

    let mod_count: i64 = mod_row.get_i64("total").unwrap_or(0);
    let missing_mod_remote: i64 = mod_row.get_i64("missing_remote").unwrap_or(0);
    let missing_mod_local: i64 = mod_row.get_i64("missing_local").unwrap_or(0);
    let missing_mod_content: i64 = mod_row.get_i64("missing_content").unwrap_or(0);

    if mod_count == 0 {
        info!(
            "Quick scan preflight timings: repo={} outcome=no_addons repository_query={:.2?} mod_stats={:.2?} total={:.2?}",
            repo_url,
            repository_query_elapsed,
            mod_stats_elapsed,
            preflight_started.elapsed()
        );
        return Some(QuickScanPreflightResult {
            remote_ready: false,
            bootstrap_plan: QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums,
        });
    }

    let repo_missing_tree = repository.local_checksum.trim().is_empty();
    let repo_missing_content = repository.local_content_hash.trim().is_empty();

    let deferred_parts = context.deferred_part_count() > 0;
    if !repository_file_metadata_ready(&db, repository.id as i64, &empty_addon_ids, deferred_parts)
        .await?
    {
        return Some(QuickScanPreflightResult {
            remote_ready: false,
            bootstrap_plan: QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums,
        });
    }

    // Populated repo/addon rollups are enough for the local folder fingerprint check.
    let addon_levels_complete = missing_mod_remote == 0
        && missing_mod_local == 0
        && missing_mod_content == 0
        && !repo_missing_tree
        && !repo_missing_content;
    if addon_levels_complete {
        info!(
            "Quick scan preflight timings: repo={} outcome=addon_fast_path bootstrap_plan=None repository_query={:.2?} mod_stats={:.2?} file_stats=skipped part_stats=skipped total={:.2?} addons={}",
            repo_url,
            repository_query_elapsed,
            mod_stats_elapsed,
            preflight_started.elapsed(),
            mod_count
        );
        return Some(QuickScanPreflightResult {
            remote_ready: true,
            bootstrap_plan: QuickScanBootstrapPlan::None,
        });
    }

    // Keep this repository-driven query shape; correlated EXISTS is much slower in Turso.
    let file_stats_started = Instant::now();
    let file_row = match db
        .query_one(
            r#"SELECT
                COUNT(*) AS total,
                SUM(CASE WHEN remote_checksum = '' THEN 1 ELSE 0 END) AS missing_remote,
                SUM(CASE WHEN local_checksum = '' THEN 1 ELSE 0 END) AS missing_local,
                SUM(CASE WHEN local_content_hash = '' THEN 1 ELSE 0 END) AS missing_content
            FROM files
            WHERE id IN (
                SELECT af.file_id
                FROM addon_files af
                JOIN repository_addons ra ON ra.addon_id = af.addon_id
                JOIN addons a ON a.id = ra.addon_id
                WHERE ra.repository_id = ? AND a.enabled = 1
            )"#,
            params![repository.id as i64],
        )
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => {
            return Some(QuickScanPreflightResult {
                remote_ready: false,
                bootstrap_plan: QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums,
            });
        }
        Err(err) => {
            warn!(
                "Failed to query file stats for preflight {}: {}",
                repo_url, err
            );
            return None;
        }
    };
    let file_stats_elapsed = file_stats_started.elapsed();

    let file_count: i64 = file_row.get_i64("total").unwrap_or(0);
    let missing_file_remote: i64 = file_row.get_i64("missing_remote").unwrap_or(0);
    let missing_file_local: i64 = file_row.get_i64("missing_local").unwrap_or(0);
    let missing_file_content: i64 = file_row.get_i64("missing_content").unwrap_or(0);

    if file_count == 0 {
        info!(
            "Quick scan preflight timings: repo={} outcome=no_files repository_query={:.2?} mod_stats={:.2?} file_stats={:.2?} total={:.2?}",
            repo_url,
            repository_query_elapsed,
            mod_stats_elapsed,
            file_stats_elapsed,
            preflight_started.elapsed()
        );
        return Some(QuickScanPreflightResult {
            remote_ready: false,
            bootstrap_plan: QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums,
        });
    }

    // Populated higher-level checksums imply part checksums were persisted first.
    let higher_levels_complete = missing_mod_remote == 0
        && missing_file_remote == 0
        && missing_mod_local == 0
        && missing_file_local == 0
        && missing_mod_content == 0
        && missing_file_content == 0
        && !repo_missing_tree
        && !repo_missing_content;
    if higher_levels_complete {
        info!(
            "Quick scan preflight timings: repo={} outcome=fast_path bootstrap_plan=None repository_query={:.2?} mod_stats={:.2?} file_stats={:.2?} part_stats=skipped total={:.2?} addons={} files={}",
            repo_url,
            repository_query_elapsed,
            mod_stats_elapsed,
            file_stats_elapsed,
            preflight_started.elapsed(),
            mod_count,
            file_count
        );
        return Some(QuickScanPreflightResult {
            remote_ready: true,
            bootstrap_plan: QuickScanBootstrapPlan::None,
        });
    }

    // Part rows only ever contribute two booleans here, and both are already
    // decided whenever a higher level is missing. Probing with `LIMIT 1` stops
    // at the first row that settles the question; the aggregate this replaced
    // had to read every part row in the repository to reach the same answer,
    // which cost over a second on a repository with 141k parts and gated the
    // whole startup verdict (`conventions/SPEED_OF_LIGHT.md` O8).
    let part_stats_started = Instant::now();
    let part_rows_exist = if deferred_parts {
        true
    } else {
        scoped_part_exists(&db, repository.id as i64, repo_url, None).await?
    };
    // `None` means "not probed because a higher level already decided", which
    // the log must not render as a proven absence.
    let missing_part_remote = if missing_mod_remote > 0 || missing_file_remote > 0 {
        None
    } else {
        Some(
            scoped_part_exists(
                &db,
                repository.id as i64,
                repo_url,
                Some(PART_MISSING_REMOTE_CHECKSUM),
            )
            .await?,
        )
    };
    let missing_part_local = if repo_missing_tree || missing_mod_local > 0 || missing_file_local > 0
    {
        None
    } else {
        Some(
            scoped_part_exists(
                &db,
                repository.id as i64,
                repo_url,
                Some(PART_MISSING_LOCAL_CHECKSUM),
            )
            .await?,
        )
    };
    let part_stats_elapsed = part_stats_started.elapsed();

    let parts_metadata_available = part_rows_exist;
    if !parts_metadata_available {
        info!(
            "Quick scan preflight for repo {}: part metadata is missing (files={} parts=0, no deferred rows); remote metadata refresh required before local hashing",
            repo_url, file_count
        );
    }
    let remote_ready = missing_mod_remote == 0
        && missing_file_remote == 0
        && !missing_part_remote.unwrap_or(false)
        && parts_metadata_available;

    let tree_missing = repo_missing_tree
        || missing_mod_local > 0
        || missing_file_local > 0
        || missing_part_local.unwrap_or(false);
    let content_ready =
        !repo_missing_content && missing_mod_content == 0 && missing_file_content == 0;
    let content_missing_all = repo_missing_content
        && missing_mod_content == mod_count
        && missing_file_content == file_count;

    // Blank content hashes with a complete tree only need baseline refresh.
    let bootstrap_plan = if content_missing_all && tree_missing {
        QuickScanBootstrapPlan::InitializeTreeAndRefreshContent
    } else if tree_missing {
        QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums
    } else if !content_ready {
        QuickScanBootstrapPlan::RefreshContentBaseline
    } else {
        QuickScanBootstrapPlan::None
    };

    info!(
        "Quick scan preflight timings: repo={} outcome=full bootstrap_plan={:?} repository_query={:.2?} mod_stats={:.2?} file_stats={:.2?} part_stats={:.2?} total={:.2?} addons={} files={} parts_present={} missing_remote={}/{}/{} missing_local={}/{}/{} missing_content={}/{}",
        repo_url,
        bootstrap_plan,
        repository_query_elapsed,
        mod_stats_elapsed,
        file_stats_elapsed,
        part_stats_elapsed,
        preflight_started.elapsed(),
        mod_count,
        file_count,
        part_rows_exist,
        missing_mod_remote,
        missing_file_remote,
        probe_log_value(missing_part_remote),
        missing_mod_local,
        missing_file_local,
        probe_log_value(missing_part_local),
        missing_mod_content,
        missing_file_content
    );

    Some(QuickScanPreflightResult {
        remote_ready,
        bootstrap_plan,
    })
}

/// A part row the server never published a checksum for.
const PART_MISSING_REMOTE_CHECKSUM: &str = "sf.remote_checksum = ''";

/// A part row that has never been hashed locally, unless its file is already
/// proven clean at the file level, in which case its parts do not need one.
const PART_MISSING_LOCAL_CHECKSUM: &str = "(sf.local_checksum IS NULL OR sf.local_checksum = '') \
     AND NOT (f.local_checksum IS NOT NULL AND f.local_checksum != '' \
     AND f.local_checksum = f.remote_checksum AND f.remote_checksum != '')";

/// Existence probe over one repository's enabled-addon part rows.
///
/// `predicate` is a constant SQL fragment chosen by the caller, never user
/// input. `LIMIT 1` is the point: the preflight needs booleans, and a scan that
/// stops at the first qualifying row is what keeps a large repository from
/// paying a full part-table read on every launch.
///
/// `None` on a query error, never `false`: a failed probe must not be read as
/// "nothing is missing", which would let the preflight report remote metadata
/// ready or the local tree complete on no evidence at all. Every caller
/// propagates it into the conservative preflight fallback.
async fn scoped_part_exists(
    db: &FoxyDb,
    repository_id: i64,
    repo_url: &str,
    predicate: Option<&str>,
) -> Option<bool> {
    let filter = predicate
        .map(|predicate| format!("AND {predicate}"))
        .unwrap_or_default();
    let sql = format!(
        r#"SELECT 1 FROM subfiles sf
            JOIN files f ON f.id = sf.file_id
            WHERE sf.file_id IN (
                SELECT af.file_id
                FROM addon_files af
                JOIN repository_addons ra ON ra.addon_id = af.addon_id
                JOIN addons a ON a.id = ra.addon_id
                WHERE ra.repository_id = ? AND a.enabled = 1
            )
            {filter}
            LIMIT 1"#
    );
    match db.query_one(&sql, params![repository_id]).await {
        Ok(row) => Some(row.is_some()),
        Err(err) => {
            warn!(
                "Failed to probe part rows for preflight {}: {}",
                repo_url, err
            );
            None
        }
    }
}

/// How a part probe reads in the preflight log: its answer, or that a higher
/// level already decided and it never ran.
fn probe_log_value(probed: Option<bool>) -> &'static str {
    match probed {
        Some(true) => "true",
        Some(false) => "false",
        None => "skipped",
    }
}

async fn repository_file_metadata_ready(
    db: &FoxyDb,
    repository_id: i64,
    empty_addon_ids: &[i64],
    deferred_parts: bool,
) -> Option<bool> {
    let mut values: Vec<DbValue> = vec![repository_id.into()];
    let empty_filter = if empty_addon_ids.is_empty() {
        String::new()
    } else {
        values.extend(empty_addon_ids.iter().copied().map(DbValue::from));
        format!(
            " AND a.id NOT IN ({})",
            vec!["?"; empty_addon_ids.len()].join(",")
        )
    };
    // A previously disabled addon can have a published checksum before its file list is loaded.
    let part_filter = if deferred_parts {
        ""
    } else {
        "OR NOT EXISTS (SELECT 1 FROM subfiles sf WHERE sf.file_id = af.file_id)"
    };
    let sql = format!(
        "SELECT 1 FROM repository_addons ra
         JOIN addons a ON a.id = ra.addon_id
         LEFT JOIN addon_files af ON af.addon_id = a.id
         WHERE ra.repository_id = ? AND a.enabled = 1{empty_filter}
         AND (af.file_id IS NULL {part_filter})
         LIMIT 1"
    );
    match db.query_one(&sql, values).await {
        Ok(row) => Some(row.is_none()),
        Err(error) => {
            warn!("Could not validate local metadata coverage: {error}");
            None
        }
    }
}

pub(crate) fn tree_local_checksums_missing(tree: &Tree) -> bool {
    if tree.repositories.is_empty() || tree.mods.is_empty() || tree.files.is_empty() {
        return true;
    }
    let parent_missing = tree
        .repositories
        .iter()
        .any(|repo| repo.local_checksum.trim().is_empty())
        || tree
            .mods
            .iter()
            .any(|addon| addon.local_checksum.trim().is_empty())
        || tree
            .files
            .iter()
            .any(|file| file.local_checksum.trim().is_empty());
    parent_missing || tree_has_missing_effective_part_checksums(tree)
}

pub(crate) fn tree_local_checksums_baseline_missing(tree: &Tree) -> bool {
    if tree.repositories.is_empty() || tree.mods.is_empty() || tree.files.is_empty() {
        return true;
    }
    let parent_baseline_missing = tree
        .repositories
        .iter()
        .all(|repo| repo.local_checksum.trim().is_empty())
        && tree
            .mods
            .iter()
            .all(|addon| addon.local_checksum.trim().is_empty())
        && tree
            .files
            .iter()
            .all(|file| file.local_checksum.trim().is_empty());
    parent_baseline_missing && tree_has_no_effective_part_checksums(tree)
}

fn tree_has_missing_effective_part_checksums(tree: &Tree) -> bool {
    if tree.file_nodes.is_empty() {
        return tree
            .parts
            .iter()
            .any(|part| part.local_checksum.trim().is_empty());
    }

    for (file_idx, file) in tree.files.iter().enumerate() {
        let Some(file_node) = tree.file_nodes.get(file_idx) else {
            return true;
        };
        if file_node.parts.is_empty() {
            continue;
        }
        if file_node.parts.iter().any(|part_idx| {
            tree.parts
                .get(*part_idx)
                .map(|part| {
                    !part.has_effective_local_checksum_for_file(
                        &file.local_checksum,
                        &file.remote_checksum,
                    )
                })
                .unwrap_or(true)
        }) {
            return true;
        }
    }
    false
}

fn tree_has_no_effective_part_checksums(tree: &Tree) -> bool {
    if tree.file_nodes.is_empty() {
        return tree
            .parts
            .iter()
            .all(|part| part.local_checksum.trim().is_empty());
    }

    for (file_idx, file) in tree.files.iter().enumerate() {
        let Some(file_node) = tree.file_nodes.get(file_idx) else {
            continue;
        };
        for part_idx in &file_node.parts {
            if tree.parts.get(*part_idx).is_some_and(|part| {
                part.has_effective_local_checksum_for_file(
                    &file.local_checksum,
                    &file.remote_checksum,
                )
            }) {
                return false;
            }
        }
    }
    true
}

pub(crate) fn collect_files_with_missing_local_tree_hashes(tree: &Tree) -> HashSet<u64> {
    let mut file_ids = HashSet::new();

    for (file_idx, file) in tree.files.iter().enumerate() {
        let file_missing = file.local_checksum.trim().is_empty();
        let part_missing = tree
            .file_nodes
            .get(file_idx)
            .map(|file_node| {
                !file_node.parts.is_empty()
                    && file_node.parts.iter().any(|part_idx| {
                        tree.parts
                            .get(*part_idx)
                            .map(|part| {
                                !part.has_effective_local_checksum_for_file(
                                    &file.local_checksum,
                                    &file.remote_checksum,
                                )
                            })
                            .unwrap_or(true)
                    })
            })
            .unwrap_or(false);

        if file_missing || part_missing {
            file_ids.insert(file.id);
        }
    }

    for (mod_idx, addon) in tree.mods.iter().enumerate() {
        if !addon.local_checksum.trim().is_empty() {
            continue;
        }
        if let Some(mod_node) = tree.mod_nodes.get(mod_idx) {
            for file_idx in &mod_node.files {
                if let Some(file) = tree.files.get(*file_idx) {
                    file_ids.insert(file.id);
                }
            }
        }
    }

    for (repo_idx, repo) in tree.repositories.iter().enumerate() {
        if !repo.local_checksum.trim().is_empty() {
            continue;
        }
        if let Some(repo_node) = tree.repo_nodes.get(repo_idx) {
            for mod_idx in &repo_node.mods {
                if let Some(mod_node) = tree.mod_nodes.get(*mod_idx) {
                    for file_idx in &mod_node.files {
                        if let Some(file) = tree.files.get(*file_idx) {
                            file_ids.insert(file.id);
                        }
                    }
                }
            }
        }
    }

    file_ids
}

/// The subset of [`collect_files_with_missing_local_tree_hashes`] a targeted
/// init can actually make progress on. A file that is absent on disk can never
/// earn a local tree hash, so re-running the init over it on every sync only
/// re-reads part rows and flips the "targeted init ran" state for nothing;
/// such a file is reported through the quick scan's `!exists` path instead.
/// A missing file that still carries stale local state is kept so the hash
/// pass can clear it.
pub(crate) fn collect_hashable_files_with_missing_local_tree_hashes(tree: &Tree) -> HashSet<u64> {
    collect_files_with_missing_local_tree_hashes(tree)
        .into_iter()
        .filter(|file_id| {
            tree.file_id_to_index
                .get(file_id)
                .and_then(|&file_idx| tree.files.get(file_idx).map(|file| (file_idx, file)))
                .is_none_or(|(file_idx, file)| {
                    local_file_present(&file.local_path)
                        || file_has_local_tree_state(tree, file_idx, file)
                })
        })
        .collect()
}

fn local_file_present(local_path: &str) -> bool {
    let local_path = local_path.trim();
    !local_path.is_empty()
        && std::fs::metadata(local_path)
            .map(|metadata| metadata.is_file())
            .unwrap_or(false)
}

/// Files a targeted tree-hash init must still baseline: the ones it hashed
/// plus any requested file it skipped (already tree-synced through sibling
/// propagation) that carries no content hash. Without a baseline the quick
/// scan reports such a file as a content mismatch while the tree checksums
/// keep it out of the download queue.
pub(crate) fn collect_targeted_init_content_baseline_files(
    tree: &Tree,
    requested_file_ids: &HashSet<u64>,
    processed_file_ids: &HashSet<u64>,
) -> HashSet<u64> {
    let mut file_ids = processed_file_ids.clone();
    for file in &tree.files {
        if !requested_file_ids.contains(&file.id) || processed_file_ids.contains(&file.id) {
            continue;
        }
        let tree_synced =
            !file.local_checksum.trim().is_empty() && file.local_checksum == file.remote_checksum;
        if tree_synced && file.local_content_hash.trim().is_empty() {
            file_ids.insert(file.id);
        }
    }
    file_ids
}

fn file_has_local_tree_state(tree: &Tree, file_idx: usize, file: &FoxyModFile) -> bool {
    if !file.local_checksum.trim().is_empty() {
        return true;
    }
    tree.file_nodes.get(file_idx).is_some_and(|file_node| {
        file_node.parts.iter().any(|&part_idx| {
            tree.parts.get(part_idx).is_some_and(|part| {
                !part.local_checksum.trim().is_empty()
                    || part.local_length != 0
                    || part.local_start != 0
            })
        })
    })
}

pub(crate) struct TreeHashReadiness {
    pub(crate) ready_file_ids: HashSet<u64>,
    pub(crate) incomplete_files: Vec<String>,
}

pub(crate) fn partition_tree_hash_ready_files(
    tree: &Tree,
    file_ids: &HashSet<u64>,
) -> TreeHashReadiness {
    let mut ready_file_ids = HashSet::new();
    let mut incomplete_files = Vec::new();

    for file_id in file_ids {
        let Some(&file_idx) = tree.file_id_to_index.get(file_id) else {
            continue;
        };
        let Some(file) = tree.files.get(file_idx) else {
            continue;
        };

        if local_tree_hash_file_is_incomplete(tree, file_idx, file) {
            incomplete_files.push(file.name.clone());
        } else {
            ready_file_ids.insert(*file_id);
        }
    }

    incomplete_files.sort_unstable();
    incomplete_files.dedup();

    TreeHashReadiness {
        ready_file_ids,
        incomplete_files,
    }
}

fn local_tree_hash_file_is_incomplete(tree: &Tree, file_idx: usize, file: &FoxyModFile) -> bool {
    let local_path = file.local_path.trim();
    if local_path.is_empty() {
        return false;
    }

    let Ok(metadata) = std::fs::metadata(local_path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }

    let expected_size = expected_tree_hash_file_size(tree, file_idx, file);
    expected_size > 0 && metadata.len() < expected_size
}

fn expected_tree_hash_file_size(tree: &Tree, file_idx: usize, file: &FoxyModFile) -> u64 {
    let part_extent = tree
        .file_nodes
        .get(file_idx)
        .map(|file_node| {
            file_node
                .parts
                .iter()
                .filter_map(|part_idx| tree.parts.get(*part_idx))
                .map(|part| part.remote_start.saturating_add(part.remote_length))
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);

    file.length.max(part_extent)
}

pub(super) fn content_hash_baseline_missing(tree: &Tree) -> bool {
    if tree.repositories.is_empty() || tree.mods.is_empty() || tree.files.is_empty() {
        return true;
    }
    let repositories_missing = tree
        .repositories
        .iter()
        .all(|repo| repo.local_content_hash.trim().is_empty());
    let addons_missing = tree
        .mods
        .iter()
        .all(|addon| addon.local_content_hash.trim().is_empty());
    let files_missing = tree
        .files
        .iter()
        .all(|file| file.local_content_hash.trim().is_empty());
    repositories_missing && addons_missing && files_missing
}

pub(super) fn content_hash_baseline_ready(tree: &Tree) -> bool {
    if tree.repositories.is_empty() || tree.mods.is_empty() || tree.files.is_empty() {
        return false;
    }

    let enabled_file_indices = enabled_addon_file_indices(tree);
    tree.repositories
        .iter()
        .all(|repo| !repo.local_content_hash.trim().is_empty())
        && tree
            .mods
            .iter()
            .filter(|addon| addon.enabled)
            .all(|addon| !addon.local_content_hash.trim().is_empty())
        && enabled_file_indices.iter().all(|&file_idx| {
            tree.files
                .get(file_idx)
                .map(|file| !file.local_content_hash.trim().is_empty())
                .unwrap_or(true)
        })
}

/// File indices reachable from the tree's enabled addons. Disabled addons are
/// out of scope for every readiness gate, so their files must not decide
/// whether a baseline is complete.
fn enabled_addon_file_indices(tree: &Tree) -> HashSet<usize> {
    tree.mod_nodes
        .iter()
        .filter(|addon_node| {
            tree.mods
                .get(addon_node.mod_idx)
                .map(|addon| addon.enabled)
                .unwrap_or(false)
        })
        .flat_map(|addon_node| addon_node.files.iter().copied())
        .collect()
}

#[cfg(test)]
pub(crate) struct EligibilityBatchResult {
    pub(crate) candidates: Vec<(i64, String)>,
    pub(crate) fast_rejected: usize,
}

#[cfg(test)]
pub(crate) async fn batch_eligible_repos(
    db: &FoxyDb,
    normalized_urls: &[String],
) -> EligibilityBatchResult {
    if normalized_urls.is_empty() {
        return EligibilityBatchResult {
            candidates: Vec::new(),
            fast_rejected: 0,
        };
    }

    let placeholders = vec!["?"; normalized_urls.len()].join(", ");
    let sql = format!(
        "SELECT id, remote_url, remote_checksum FROM repositories \
         WHERE remote_url IN ({placeholders})"
    );
    let values: Vec<DbValue> = normalized_urls.iter().map(DbValue::from).collect();
    let rows: Vec<(i64, String, String)> = match db.query_all(&sql, values).await {
        Ok(rows) => rows
            .iter()
            .filter_map(|row| {
                Some((
                    row.get_i64("id").ok()?,
                    row.get_string("remote_url").ok()?,
                    row.get_string("remote_checksum").ok()?,
                ))
            })
            .collect(),
        Err(err) => {
            warn!("Failed to batch-load repositories for eligibility: {}", err);
            return EligibilityBatchResult {
                candidates: Vec::new(),
                fast_rejected: 0,
            };
        }
    };

    let mut candidates = Vec::new();
    let mut fast_rejected = 0;
    for (id, url, remote_checksum) in rows {
        if remote_checksum.trim().is_empty() {
            fast_rejected += 1;
        } else {
            candidates.push((id, url));
        }
    }

    EligibilityBatchResult {
        candidates,
        fast_rejected,
    }
}

pub(crate) async fn launch_quick_scan_repo_startup_eligibility(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> StartupQuickScanEligibility {
    launch_quick_scan_repo_startup_eligibility_with_preflight(context, repo_url)
        .await
        .0
}

/// Eligibility plus the preflight it was derived from.
pub(super) async fn launch_quick_scan_repo_startup_eligibility_with_preflight(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> (
    StartupQuickScanEligibility,
    Option<QuickScanPreflightResult>,
) {
    let Some(preflight) = quick_scan_preflight_combined(context, repo_url).await else {
        return (StartupQuickScanEligibility::Ineligible, None);
    };

    if !preflight.remote_ready {
        debug!(
            "Startup quick scan skipped for {}: remote checksum metadata not ready",
            repo_url
        );
        return (StartupQuickScanEligibility::Ineligible, Some(preflight));
    }

    let eligibility = match preflight.bootstrap_plan {
        QuickScanBootstrapPlan::None => StartupQuickScanEligibility::Prevalidated,
        QuickScanBootstrapPlan::RefreshContentBaseline => {
            debug!(
                "Startup quick scan queued for {}: local content-hash baseline needs refresh",
                repo_url
            );
            StartupQuickScanEligibility::NeedsBootstrap
        }
        QuickScanBootstrapPlan::InitializeTreeAndRefreshContent => {
            debug!(
                "Startup quick scan skipped for {}: tree/content baseline is not initialized",
                repo_url
            );
            StartupQuickScanEligibility::Ineligible
        }
        QuickScanBootstrapPlan::LoadTreeAndRepairMissingChecksums => {
            debug!(
                "Startup quick scan skipped for {}: local tree checksums need repair",
                repo_url
            );
            StartupQuickScanEligibility::Ineligible
        }
    };
    (eligibility, Some(preflight))
}

/// Deep eligibility check using consolidated JOIN queries.
/// Takes repo_id directly (already known from [batch_eligible_repos]), skipping per-repo URL lookup.
#[cfg(test)]
pub(crate) async fn launch_quick_scan_repo_eligible_joined(
    db: &FoxyDb,
    repo_id: i64,
    repo_url: &str,
) -> bool {
    let purpose = format!("eligibility check {}", repo_url);

    match remote_checksum_state_ready_joined(db, repo_id, &purpose).await {
        Some(true) => {}
        Some(false) => {
            debug!(
                "Startup quick scan skipped for {}: remote checksum metadata not ready (joined)",
                repo_url
            );
            return false;
        }
        None => return false,
    }

    match content_hash_baseline_ready_joined(db, repo_id, &purpose).await {
        Some(true) => true,
        Some(false) => {
            debug!(
                "Startup quick scan skipped for {}: local content-hash baseline not initialized (joined)",
                repo_url
            );
            false
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::model_tree::{FileNode, ModNode, RepositoryNode};
    use crate::core::models::modification_file_part::FoxyModFilePart;
    use crate::core::models::repository::{FoxyMode, FoxyRepository};

    #[tokio::test]
    async fn local_check_requires_file_metadata_for_newly_enabled_addon() {
        let context = Arc::new(
            FoxyContext::new(
                crate::core::tasks::db_turso::build_test_database().await,
                reqwest::Client::new(),
            )
            .with_target_local_path("R:/Mods/RepoAlpha"),
        );
        let db = context.db();
        for sql in [
            "INSERT INTO repositories (id, name, remote_url, local_path, remote_checksum, local_checksum, local_content_hash) VALUES (1, 'RepoAlpha', 'https://repo.example.invalid/', 'R:/Mods/RepoAlpha', 'R', 'R', 'BASE')",
            "INSERT INTO addons (id, name, remote_path, local_path, remote_checksum, local_checksum, local_content_hash, enabled, required) VALUES (1, '@mod_01', 'https://repo.example.invalid/@mod_01', 'R:/Mods/RepoAlpha/@mod_01', 'A', 'A', 'BASE', 1, 1), (2, '@mod_02', 'https://repo.example.invalid/@mod_02', 'R:/Mods/RepoAlpha/@mod_02', 'B', '', 'BASE', 0, 0)",
            "INSERT INTO repository_addons (repository_id, addon_id) VALUES (1, 1), (1, 2)",
            "INSERT INTO files (id, name, remote_path, local_path, remote_checksum, local_checksum, local_content_hash, length) VALUES (1, 'a.bin', 'ra', 'R:/Mods/RepoAlpha/@mod_01/a.bin', 'F', 'F', 'BASE', 4)",
            "INSERT INTO addon_files (addon_id, file_id) VALUES (1, 1)",
            "INSERT INTO subfiles (file_id, path, remote_checksum, remote_length) VALUES (1, 'a.bin', 'P', 4)",
        ] {
            db.execute(sql, params![]).await.unwrap();
        }
        let preflight = || async {
            quick_scan_preflight_for_local_check(context.clone(), "https://repo.example.invalid/")
                .await
                .unwrap()
                .remote_ready
        };
        assert!(preflight().await);
        db.execute(
            "UPDATE addons SET enabled = 1, name = ? WHERE id = 2",
            params!["@M\u{00d6}d_02"],
        )
        .await
        .unwrap();
        assert!(!preflight().await);

        context.record_remote_addon_empty("@M\u{00d6}d_02", true);
        assert!(preflight().await);
        context.record_remote_addon_empty("@M\u{00d6}d_02", false);

        for sql in [
            "INSERT INTO files (id, name, remote_path, local_path, remote_checksum, length) VALUES (2, 'b.bin', 'rb', 'R:/Mods/RepoAlpha/@mod_02/b.bin', 'F', 4)",
            "INSERT INTO addon_files (addon_id, file_id) VALUES (2, 2)",
            "INSERT INTO subfiles (file_id, path, remote_checksum, remote_length) VALUES (2, 'b.bin', 'P', 4)",
        ] {
            db.execute(sql, params![]).await.unwrap();
        }
        assert!(preflight().await);
    }

    #[tokio::test]
    async fn local_check_rejects_partial_metadata_despite_complete_parent_checksums() {
        let context = Arc::new(
            FoxyContext::new(
                crate::core::tasks::db_turso::build_test_database().await,
                reqwest::Client::new(),
            )
            .with_target_local_path("R:/Mods/RepoAlpha"),
        );
        let db = context.db();
        for sql in [
            "INSERT INTO repositories (id, name, remote_url, local_path, remote_checksum, local_checksum, local_content_hash) VALUES (1, 'RepoAlpha', 'https://repo.example.invalid/', 'R:/Mods/RepoAlpha', 'R', 'R', 'BASE')",
            "INSERT INTO addons (id, name, remote_path, local_path, remote_checksum, local_checksum, local_content_hash, enabled, required) VALUES (1, '@mod_01', 'https://repo.example.invalid/@mod_01', 'R:/Mods/RepoAlpha/@mod_01', 'A', 'A', 'BASE', 1, 1)",
            "INSERT INTO repository_addons (repository_id, addon_id) VALUES (1, 1)",
            "INSERT INTO files (id, name, remote_path, local_path, remote_checksum, local_checksum, local_content_hash, length) VALUES (1, 'a.bin', 'ra', 'R:/Mods/RepoAlpha/@mod_01/a.bin', 'F', 'F', 'BASE', 4), (2, 'b.bin', 'rb', 'R:/Mods/RepoAlpha/@mod_01/b.bin', 'F', 'F', 'BASE', 4)",
            "INSERT INTO addon_files (addon_id, file_id) VALUES (1, 1), (1, 2)",
            "INSERT INTO subfiles (file_id, path, remote_checksum, remote_length) VALUES (1, 'a.bin', 'P', 4)",
        ] {
            db.execute(sql, params![]).await.unwrap();
        }
        assert!(
            !quick_scan_preflight_for_local_check(context.clone(), "https://repo.example.invalid/")
                .await
                .unwrap()
                .remote_ready
        );
        db.execute("INSERT INTO subfiles (file_id, path, remote_checksum, remote_length) VALUES (2, 'b.bin', 'P', 4)", params![]).await.unwrap();
        assert!(
            quick_scan_preflight_for_local_check(context, "https://repo.example.invalid/")
                .await
                .unwrap()
                .remote_ready
        );
    }

    fn tree_with_one_file(local_path: String, file_length: u64, part_extent: u64) -> Tree {
        let mut file_id_to_index = HashMap::new();
        file_id_to_index.insert(1, 0);

        Tree {
            files: vec![FoxyModFile {
                id: 1,
                name: "test.pbo".to_string(),
                local_path,
                length: file_length,
                ..Default::default()
            }],
            parts: vec![FoxyModFilePart {
                id: 1,
                file_id: 1,
                remote_start: 0,
                remote_length: part_extent,
                ..Default::default()
            }],
            file_nodes: vec![FileNode {
                file_idx: 0,
                parts: vec![0],
            }],
            file_id_to_index,
            ..Default::default()
        }
    }

    #[test]
    fn tree_hash_readiness_defers_existing_short_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("test.pbo");
        std::fs::write(&path, b"short").expect("write partial file");
        let tree = tree_with_one_file(path.to_string_lossy().to_string(), 10, 10);
        let file_ids = HashSet::from([1]);

        let readiness = partition_tree_hash_ready_files(&tree, &file_ids);

        assert!(readiness.ready_file_ids.is_empty());
        assert_eq!(readiness.incomplete_files, vec!["test.pbo"]);
    }

    #[test]
    fn tree_hash_readiness_allows_missing_file_to_report_update() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("missing.pbo");
        let tree = tree_with_one_file(path.to_string_lossy().to_string(), 10, 10);
        let file_ids = HashSet::from([1]);

        let readiness = partition_tree_hash_ready_files(&tree, &file_ids);

        assert_eq!(readiness.ready_file_ids, file_ids);
        assert!(readiness.incomplete_files.is_empty());
    }

    #[test]
    fn tree_hash_readiness_allows_file_with_expected_size() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("test.pbo");
        std::fs::write(&path, vec![0u8; 12]).expect("write complete file");
        let tree = tree_with_one_file(path.to_string_lossy().to_string(), 10, 12);
        let file_ids = HashSet::from([1]);

        let readiness = partition_tree_hash_ready_files(&tree, &file_ids);

        assert_eq!(readiness.ready_file_ids, file_ids);
        assert!(readiness.incomplete_files.is_empty());
    }

    // ── checksum/content helpers ────────────────────────────────────────

    fn repo(local_checksum: &str, local_content_hash: &str) -> FoxyRepository {
        FoxyRepository {
            id: 1,
            name: "Repo".to_string(),
            remote_url: "https://example.invalid/repo/".to_string(),
            local_path: String::new(),
            image: String::new(),
            local_checksum: local_checksum.to_string(),
            local_content_hash: local_content_hash.to_string(),
            remote_checksum: String::new(),
            foxy_mode: FoxyMode::default(),
        }
    }

    /// Single repo/addon/file/part tree with explicit checksum + content-hash
    /// values for each level, linked through the node graph so the enabled-addon
    /// scoping in the content-hash helpers can walk it.
    #[allow(clippy::too_many_arguments)]
    fn checksum_tree(
        repo_tree: &str,
        repo_content: &str,
        mod_tree: &str,
        mod_content: &str,
        file_tree: &str,
        file_content: &str,
        part_tree: &str,
    ) -> Tree {
        checksum_tree_with_enabled(
            repo_tree,
            repo_content,
            mod_tree,
            mod_content,
            file_tree,
            file_content,
            part_tree,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn checksum_tree_with_enabled(
        repo_tree: &str,
        repo_content: &str,
        mod_tree: &str,
        mod_content: &str,
        file_tree: &str,
        file_content: &str,
        part_tree: &str,
        enabled: bool,
    ) -> Tree {
        Tree {
            repositories: vec![repo(repo_tree, repo_content)],
            mods: vec![FoxyMod {
                id: 1,
                name: "@a".to_string(),
                enabled,
                local_checksum: mod_tree.to_string(),
                local_content_hash: mod_content.to_string(),
                ..Default::default()
            }],
            files: vec![FoxyModFile {
                id: 10,
                name: "a.pbo".to_string(),
                local_checksum: file_tree.to_string(),
                local_content_hash: file_content.to_string(),
                ..Default::default()
            }],
            parts: vec![FoxyModFilePart {
                id: 100,
                file_id: 10,
                local_checksum: part_tree.to_string(),
                ..Default::default()
            }],
            repo_nodes: vec![RepositoryNode {
                repo_idx: 0,
                mods: vec![0],
            }],
            mod_nodes: vec![ModNode {
                mod_idx: 0,
                files: vec![0],
            }],
            file_nodes: vec![FileNode {
                file_idx: 0,
                parts: vec![0],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn tree_local_checksums_missing_on_empty_tree() {
        assert!(tree_local_checksums_missing(&Tree::default()));
    }

    #[test]
    fn tree_local_checksums_missing_false_when_all_present() {
        let tree = checksum_tree("R", "RC", "M", "MC", "F", "FC", "P");
        assert!(!tree_local_checksums_missing(&tree));
    }

    #[test]
    fn tree_local_checksums_missing_detects_each_level() {
        assert!(tree_local_checksums_missing(&checksum_tree(
            "", "RC", "M", "MC", "F", "FC", "P"
        )));
        assert!(tree_local_checksums_missing(&checksum_tree(
            "R", "RC", "", "MC", "F", "FC", "P"
        )));
        assert!(tree_local_checksums_missing(&checksum_tree(
            "R", "RC", "M", "MC", "", "FC", "P"
        )));
        assert!(tree_local_checksums_missing(&checksum_tree(
            "R", "RC", "M", "MC", "F", "FC", ""
        )));
    }

    #[test]
    fn tree_local_checksums_missing_treats_whitespace_as_empty() {
        let tree = checksum_tree("   ", "RC", "M", "MC", "F", "FC", "P");
        assert!(tree_local_checksums_missing(&tree));
    }

    #[test]
    fn tree_local_checksums_baseline_missing_when_all_empty() {
        let tree = checksum_tree("", "", "", "", "", "", "");
        assert!(tree_local_checksums_baseline_missing(&tree));
    }

    #[test]
    fn tree_local_checksums_baseline_missing_false_when_any_present() {
        // A single populated file checksum means the baseline is not fully empty.
        let tree = checksum_tree("", "", "", "", "F", "", "");
        assert!(!tree_local_checksums_baseline_missing(&tree));
    }

    #[test]
    fn tree_local_checksums_baseline_missing_on_empty_tree() {
        assert!(tree_local_checksums_baseline_missing(&Tree::default()));
    }

    #[test]
    fn content_hash_baseline_missing_on_empty_tree() {
        assert!(content_hash_baseline_missing(&Tree::default()));
    }

    #[test]
    fn content_hash_baseline_missing_when_all_content_hashes_empty() {
        // Tree checksums present but content hashes entirely absent.
        let tree = checksum_tree("R", "", "M", "", "F", "", "P");
        assert!(content_hash_baseline_missing(&tree));
    }

    #[test]
    fn content_hash_baseline_missing_false_when_any_content_present() {
        let tree = checksum_tree("R", "", "M", "", "F", "FC", "P");
        assert!(!content_hash_baseline_missing(&tree));
    }

    #[test]
    fn content_hash_baseline_ready_when_all_content_present() {
        let tree = checksum_tree("R", "RC", "M", "MC", "F", "FC", "P");
        assert!(content_hash_baseline_ready(&tree));
    }

    #[test]
    fn content_hash_baseline_ready_false_when_any_missing() {
        let tree = checksum_tree("R", "RC", "M", "", "F", "FC", "P");
        assert!(!content_hash_baseline_ready(&tree));
    }

    #[test]
    fn content_hash_baseline_ready_false_on_empty_tree() {
        assert!(!content_hash_baseline_ready(&Tree::default()));
    }

    /// A deselected optional addon is never downloaded, so it can never earn a
    /// content hash; it must not hold the repository baseline back forever.
    #[test]
    fn content_hash_baseline_ready_ignores_disabled_addon() {
        let tree = checksum_tree_with_enabled("R", "RC", "M", "", "F", "", "P", false);
        assert!(content_hash_baseline_ready(&tree));
    }

    #[test]
    fn enabled_addon_file_indices_skips_disabled_addons() {
        let enabled = checksum_tree("R", "RC", "M", "MC", "F", "FC", "P");
        assert_eq!(enabled_addon_file_indices(&enabled), HashSet::from([0]));

        let disabled = checksum_tree_with_enabled("R", "RC", "M", "MC", "F", "FC", "P", false);
        assert!(enabled_addon_file_indices(&disabled).is_empty());
    }

    // ── collect_files_with_missing_local_tree_hashes ────────────────────

    /// `(file_id, file_checksum, [part_checksums])`.
    type FileSpec<'a> = (u64, &'a str, Vec<&'a str>);
    /// `(mod_checksum, [FileSpec])`.
    type ModSpec<'a> = (&'a str, Vec<FileSpec<'a>>);

    /// Builds a repo→addon→file→part tree from per-addon specs with a fully
    /// wired node graph.
    fn node_tree(repo_checksum: &str, mods: Vec<ModSpec<'_>>) -> Tree {
        let mut tree = Tree {
            repositories: vec![repo(repo_checksum, "")],
            ..Default::default()
        };
        let mut repo_mod_indices = Vec::new();
        for (mod_idx, (mod_checksum, files)) in mods.into_iter().enumerate() {
            repo_mod_indices.push(mod_idx);
            tree.mods.push(FoxyMod {
                id: mod_idx as u64 + 1,
                name: format!("@m{mod_idx}"),
                local_checksum: mod_checksum.to_string(),
                ..Default::default()
            });
            let mut file_indices = Vec::new();
            for (file_id, file_checksum, part_checksums) in files {
                let file_idx = tree.files.len();
                file_indices.push(file_idx);
                tree.files.push(FoxyModFile {
                    id: file_id,
                    name: format!("f{file_id}"),
                    local_checksum: file_checksum.to_string(),
                    ..Default::default()
                });
                let mut part_indices = Vec::new();
                for part_checksum in part_checksums {
                    let part_idx = tree.parts.len();
                    part_indices.push(part_idx);
                    tree.parts.push(FoxyModFilePart {
                        id: part_idx as u64 + 1,
                        file_id,
                        local_checksum: part_checksum.to_string(),
                        ..Default::default()
                    });
                }
                tree.file_nodes.push(FileNode {
                    file_idx,
                    parts: part_indices,
                });
            }
            tree.mod_nodes.push(ModNode {
                mod_idx,
                files: file_indices,
            });
        }
        tree.repo_nodes.push(RepositoryNode {
            repo_idx: 0,
            mods: repo_mod_indices,
        });
        tree
    }

    #[test]
    fn hashable_missing_tree_hashes_skip_files_absent_on_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let present = dir.path().join("present.pbo");
        std::fs::write(&present, b"data").expect("write file");
        let mut tree = node_tree(
            "R",
            vec![("M", vec![(10, "", vec![""]), (11, "", vec![""])])],
        );
        tree.files[0].local_path = present.to_string_lossy().to_string();
        tree.files[1].local_path = dir.path().join("missing.pbo").to_string_lossy().to_string();
        tree.file_id_to_index = HashMap::from([(10, 0), (11, 1)]);

        assert_eq!(
            collect_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10, 11])
        );
        assert_eq!(
            collect_hashable_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10])
        );
    }

    #[test]
    fn hashable_missing_tree_hashes_keep_absent_file_with_stale_part_state() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut tree = node_tree("R", vec![("M", vec![(10, "", vec!["STALE", ""])])]);
        tree.files[0].local_path = dir.path().join("missing.pbo").to_string_lossy().to_string();
        tree.file_id_to_index = HashMap::from([(10, 0)]);

        assert_eq!(
            collect_hashable_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10])
        );
    }

    #[test]
    fn targeted_init_baseline_keeps_processed_files() {
        let tree = node_tree("R", vec![("M", vec![(10, "F", vec!["P"])])]);
        let requested = HashSet::from([10]);
        let processed = HashSet::from([10]);
        assert_eq!(
            collect_targeted_init_content_baseline_files(&tree, &requested, &processed),
            HashSet::from([10])
        );
    }

    #[test]
    fn targeted_init_baseline_adds_skipped_synced_file_without_content_hash() {
        let mut tree = node_tree(
            "R",
            vec![("M", vec![(10, "F", vec!["P"]), (11, "F", vec!["P"])])],
        );
        for file in &mut tree.files {
            file.remote_checksum = "F".to_string();
        }
        tree.files[0].local_content_hash = "baseline".to_string();
        let requested = HashSet::from([10, 11]);
        let processed = HashSet::new();
        assert_eq!(
            collect_targeted_init_content_baseline_files(&tree, &requested, &processed),
            HashSet::from([11])
        );
    }

    #[test]
    fn targeted_init_baseline_ignores_unsynced_and_unrequested_files() {
        let mut tree = node_tree(
            "R",
            vec![(
                "M",
                vec![
                    (10, "F", vec!["P"]),
                    (11, "", vec![""]),
                    (12, "F", vec!["P"]),
                ],
            )],
        );
        for file in &mut tree.files {
            file.remote_checksum = "F".to_string();
        }
        let requested = HashSet::from([10, 11]);
        let processed = HashSet::new();
        assert_eq!(
            collect_targeted_init_content_baseline_files(&tree, &requested, &processed),
            HashSet::from([10])
        );
    }

    #[test]
    fn collect_missing_tree_hashes_empty_when_complete() {
        let tree = node_tree("R", vec![("M", vec![(10, "F", vec!["P"])])]);
        assert!(collect_files_with_missing_local_tree_hashes(&tree).is_empty());
    }

    #[test]
    fn collect_missing_tree_hashes_includes_file_with_empty_checksum() {
        let tree = node_tree("R", vec![("M", vec![(10, "", vec!["P"])])]);
        assert_eq!(
            collect_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10])
        );
    }

    #[test]
    fn collect_missing_tree_hashes_includes_file_with_empty_part_checksum() {
        let tree = node_tree("R", vec![("M", vec![(10, "F", vec![""])])]);
        assert_eq!(
            collect_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10])
        );
    }

    #[test]
    fn collect_missing_tree_hashes_accepts_derived_clean_part_checksum() {
        let mut tree = node_tree("R", vec![("M", vec![(10, "F", vec![""])])]);
        tree.files[0].remote_checksum = "F".to_string();
        tree.parts[0].remote_checksum = "P".to_string();

        assert!(collect_files_with_missing_local_tree_hashes(&tree).is_empty());
        assert!(!tree_local_checksums_missing(&tree));
        assert!(!tree_local_checksums_baseline_missing(&tree));
    }

    #[test]
    fn collect_missing_tree_hashes_rejects_dirty_file_with_missing_part_checksum() {
        let mut tree = node_tree("R", vec![("M", vec![(10, "OLD", vec![""])])]);
        tree.files[0].remote_checksum = "NEW".to_string();
        tree.parts[0].remote_checksum = "P".to_string();

        assert_eq!(
            collect_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10])
        );
        assert!(tree_local_checksums_missing(&tree));
    }

    #[test]
    fn collect_missing_tree_hashes_skips_partless_file_with_checksum() {
        let tree = node_tree("R", vec![("M", vec![(10, "F", vec![])])]);
        assert!(collect_files_with_missing_local_tree_hashes(&tree).is_empty());
        assert!(!tree_local_checksums_missing(&tree));
    }

    #[test]
    fn collect_missing_tree_hashes_includes_partless_file_without_checksum() {
        let tree = node_tree("R", vec![("M", vec![(10, "", vec![])])]);
        assert_eq!(
            collect_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10])
        );
        assert!(tree_local_checksums_missing(&tree));
    }

    #[test]
    fn collect_missing_tree_hashes_rolls_up_missing_addon_checksum() {
        // The addon checksum is empty, so every file under it is flagged even
        // though the files themselves look complete.
        let tree = node_tree(
            "R",
            vec![("", vec![(10, "F", vec!["P"]), (11, "F2", vec!["P2"])])],
        );
        assert_eq!(
            collect_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10, 11])
        );
    }

    #[test]
    fn collect_missing_tree_hashes_rolls_up_missing_repo_checksum() {
        // Empty repository checksum flags all files across all addons.
        let tree = node_tree(
            "",
            vec![
                ("M", vec![(10, "F", vec!["P"])]),
                ("M2", vec![(20, "F2", vec!["P2"])]),
            ],
        );
        assert_eq!(
            collect_files_with_missing_local_tree_hashes(&tree),
            HashSet::from([10, 20])
        );
    }
}
