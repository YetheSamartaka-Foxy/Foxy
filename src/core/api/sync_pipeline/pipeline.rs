use super::super::quick_scan::{
    PreHashedFiles, apply_download_target_estimates_to_pending_updates,
    apply_patch_plan_estimates_to_pending_updates,
    collect_cleanup_conflict_candidate_paths_for_repo_mods,
    collect_hashable_files_with_missing_local_tree_hashes, collect_repo_download_targets,
    collect_targeted_init_content_baseline_files, collect_unexpected_files_for_repo_mods,
    format_local_path_mismatch_message, log_addon_path_disk_state, log_local_path_availability,
    pending_update_mod_scope, persist_pending_updates, quick_local_change_diff,
    quick_local_change_diff_with_prehashed, quick_scan_preflight_for_local_check,
    refresh_content_hashes_for_file_ids, refresh_content_hashes_for_repository,
    refresh_content_hashes_for_tree_files, refresh_patch_plan_metadata_for_pending_updates,
    removed_managed_file_mod_names, summarize_local_path_availability, suspect_local_path_mismatch,
    tree_local_checksums_baseline_missing, tree_local_checksums_missing,
};
use super::super::*;
use super::backup::backup_pending_addons_for_download;
use super::hashing::{
    HashTotalSummary, SqlitePerfRunGuard, render_aggregated_addon_hash_metrics,
    render_hash_total_summary, run_incremental_hash_batch,
};
use super::remote_recovery::invalidate_remote_graph;
use super::shared_conflicts;
use super::summary::{PipelineSummary, StageEntry};
use super::verification::{check_downloaded_files, verify_downloaded_files};
use crate::core::api::FileDiffKind;
use crate::core::db::{DbValue, FoxyDb, params};
use crate::core::models::download_target_file::{
    attach_part_change_details, fetch_all_download_targets_with_mod_and_name,
};
use crate::core::models::modification::ADDON_COLUMNS;
use crate::core::models::pending_update::fetch_pending_update_for_context;
use crate::core::models::repository::load_repository_by_remote_url_and_local_path;
use crate::core::tasks::calculate_hashes::{
    AddonHashMetrics, HashCalculationResult, HashPhaseTimings, PatchedFileSegments,
    RepositoryHashContext, VerifiedHashRecordUse, calculate_hash_from_items,
    calculate_hashes_for_files_in_tree_with_profile, calculate_hashes_for_files_with_profile,
    calculate_hashes_with_tree_and_profile_cancellable, finalize_repository_hashes_from_mods,
    finalize_repository_hashes_from_tree, pre_propagate_sibling_checksums,
    propagate_checksums_to_siblings,
};
use crate::core::tasks::download_files::{
    DownloadRunReport, MissingRemoteFiles, UpdateRollbackSession, apply_download_plan_bytes,
    build_download_estimate_diffs, download_files,
};
use crate::core::tasks::purge_repository::purge_repository_instance;
use crate::core::tasks::remote_file_parts::flush_deferred_part_inserts;
use crate::core::tasks::remote_reachability::ensure_remote_repository_reachable;
use crate::core::tasks::remote_repository::{
    probe_prepared_repository_checksum, remote_repository,
};
use crate::core::tasks::truncate_download_targets::{
    prune_verified_download_targets, truncate_all_download_tables,
};
use crate::core::utils::app_paths;
use crate::core::utils::format::{sanitize_log_path_str, sanitize_log_url};
use crate::core::utils::manifest_cache::ManifestCache;
use crate::ui::types::HashIoProfilePreference;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};

// Byte size is the main signal for useful overlapped hashing. The threshold is
// kept large enough to avoid paying a DB persist cycle for every small
// completion burst, but small enough that hashing starts overlapping the
// download soon after the first mods finish rather than idling until a quarter
// gigabyte has piled up.
const INCREMENTAL_HASH_MIN_FILES: usize = 32;
const INCREMENTAL_HASH_MIN_BYTES: u64 = 128 * 1024 * 1024;
/// A file at least this large is hashed as soon as its last range lands, while
/// its bytes are still in the page cache. Waiting for a full batch on a
/// rotational destination with a dozen large files in flight means the batch
/// has been evicted by the time it is hashed and is read back from the platter.
const INCREMENTAL_HASH_IMMEDIATE_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// Whether the pending incremental hash set should be flushed now.
fn should_flush_incremental_hash_batch(
    pending_files: usize,
    pending_bytes: u64,
    completed_file_bytes: u64,
    completed_from_segments: bool,
) -> bool {
    pending_files >= INCREMENTAL_HASH_MIN_FILES
        || pending_bytes >= INCREMENTAL_HASH_MIN_BYTES
        || (!completed_from_segments
            && completed_file_bytes >= INCREMENTAL_HASH_IMMEDIATE_FILE_BYTES)
}
const AUTO_REBENCHMARK_DOWNLOAD_PERCENT_STEP: u64 = 10;
const AUTO_REBENCHMARK_DOWNLOAD_PERCENT_DENOMINATOR: u64 = 100;
const PATCH_PLAN_TINY_FILE_THRESHOLD_BYTES: i64 = 64 * 1024;
const SUSPECT_MISSING_ADDON_RATIO_NUMERATOR: usize = 9;
const SUSPECT_MISSING_ADDON_RATIO_DENOMINATOR: usize = 10;
const SUSPECT_MISSING_ADDON_MIN_ENABLED: usize = 5;
const SUSPECT_PARTIAL_MISSING_ADDON_RATIO_NUMERATOR: usize = 1;
const SUSPECT_PARTIAL_MISSING_ADDON_RATIO_DENOMINATOR: usize = 2;
const SUSPECT_PARTIAL_MISSING_ADDON_MIN_MISSING: usize = 20;
const SUSPECT_MISSING_ADDON_SAMPLE_LIMIT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AutoRebenchmarkMilestone {
    percent: u64,
    threshold_bytes: u64,
}

#[derive(Debug, Clone, Copy)]
struct AutoRebenchmarkSchedule {
    estimated_total_bytes: u64,
    next_percent: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MissingAddonPathSummary {
    enabled_addons: usize,
    missing_addons: usize,
    empty_repo_root: bool,
    sample_paths: Vec<String>,
}

impl AutoRebenchmarkSchedule {
    fn new(estimated_total_bytes: u64) -> Option<Self> {
        (estimated_total_bytes > 0).then_some(Self {
            estimated_total_bytes,
            next_percent: AUTO_REBENCHMARK_DOWNLOAD_PERCENT_STEP,
        })
    }

    fn next_milestone(&self) -> Option<AutoRebenchmarkMilestone> {
        (self.next_percent < AUTO_REBENCHMARK_DOWNLOAD_PERCENT_DENOMINATOR).then(|| {
            AutoRebenchmarkMilestone {
                percent: self.next_percent,
                threshold_bytes: self.threshold_for_percent(self.next_percent),
            }
        })
    }

    fn take_crossed_milestone(
        &mut self,
        completed_download_bytes: u64,
    ) -> Option<AutoRebenchmarkMilestone> {
        let milestone = self.next_milestone()?;
        if completed_download_bytes < milestone.threshold_bytes {
            return None;
        }

        self.advance_past(completed_download_bytes);
        Some(milestone)
    }

    fn advance_past(&mut self, completed_download_bytes: u64) {
        while let Some(milestone) = self.next_milestone() {
            if milestone.threshold_bytes > completed_download_bytes {
                break;
            }
            self.next_percent = self
                .next_percent
                .saturating_add(AUTO_REBENCHMARK_DOWNLOAD_PERCENT_STEP);
        }
    }

    fn threshold_for_percent(&self, percent: u64) -> u64 {
        self.estimated_total_bytes
            .saturating_mul(percent)
            .div_ceil(AUTO_REBENCHMARK_DOWNLOAD_PERCENT_DENOMINATOR)
            .max(1)
    }
}

fn missing_addon_ratio_is_suspect(summary: &MissingAddonPathSummary) -> bool {
    summary.enabled_addons >= SUSPECT_MISSING_ADDON_MIN_ENABLED
        && summary
            .missing_addons
            .saturating_mul(SUSPECT_MISSING_ADDON_RATIO_DENOMINATOR)
            >= summary
                .enabled_addons
                .saturating_mul(SUSPECT_MISSING_ADDON_RATIO_NUMERATOR)
}

fn partial_missing_addon_ratio_is_suspect(summary: &MissingAddonPathSummary) -> bool {
    summary.missing_addons >= SUSPECT_PARTIAL_MISSING_ADDON_MIN_MISSING
        && summary
            .missing_addons
            .saturating_mul(SUSPECT_PARTIAL_MISSING_ADDON_RATIO_DENOMINATOR)
            >= summary
                .enabled_addons
                .saturating_mul(SUSPECT_PARTIAL_MISSING_ADDON_RATIO_NUMERATOR)
}

fn suspect_full_redownload_guard_applies(
    summary: &MissingAddonPathSummary,
    recent_local_path_reset: bool,
    repo_already_complete: bool,
    allow_suspect_full_redownload: bool,
) -> bool {
    !allow_suspect_full_redownload
        && !summary.empty_repo_root
        && (recent_local_path_reset || repo_already_complete)
        && (missing_addon_ratio_is_suspect(summary)
            || partial_missing_addon_ratio_is_suspect(summary))
}

fn local_path_mismatch_guard_applies(mode: SyncMode) -> bool {
    matches!(mode, SyncMode::RecheckOnly | SyncMode::RemoteRefreshOnly)
}

fn should_build_download_plan(mode: SyncMode, prepare_download_plan: bool) -> bool {
    mode == SyncMode::Download || prepare_download_plan
}

fn should_refresh_delta_plan_after_quick_verify(
    builds_download_plan: bool,
    has_pending_updates: bool,
    delta_plan_estimate_refreshed: bool,
) -> bool {
    !builds_download_plan && has_pending_updates && !delta_plan_estimate_refreshed
}

fn quick_verify_already_eligible(cached_pending_scope: Option<&HashSet<String>>) -> bool {
    cached_pending_scope.is_some_and(|scope| !scope.is_empty())
}

fn should_defer_remote_metadata_part_inserts(mode: SyncMode, force_redownload: bool) -> bool {
    !force_redownload
        && matches!(
            mode,
            SyncMode::Download
                | SyncMode::RecheckIntegrity
                | SyncMode::RecheckOnly
                | SyncMode::RemoteRefreshOnly
        )
}

fn should_queue_download_targets_during_remote_metadata(
    mode: SyncMode,
    force_redownload: bool,
) -> bool {
    mode == SyncMode::Download && force_redownload
}

fn should_load_bootstrap_tree(
    repo_already_complete: bool,
    force_redownload: bool,
    mode: SyncMode,
) -> bool {
    !repo_already_complete && (!force_redownload || local_path_mismatch_guard_applies(mode))
}

/// A repository whose part rows were just staged as a fresh load has no hash
/// state for the pending scope to narrow (every addon is pending), so its
/// bootstrap takes the whole-tree pass, which inserts the parts during hashing.
fn scopes_tree_bootstrap(
    builds_download_plan: bool,
    has_pending_scope: bool,
    fresh_part_load: bool,
) -> bool {
    builds_download_plan && has_pending_scope && !fresh_part_load
}

/// Addons a recheck without a download plan applies again from their
/// manifests: those of the saved pending update, so stored metadata that
/// disagrees with the server cannot keep the update pending through every
/// recheck. A download plan forces its own quick-verify scope instead.
pub(crate) fn recheck_reapplied_addons(saved_pending_mods: &[ModDiffSummary]) -> HashSet<String> {
    saved_pending_mods
        .iter()
        .filter(|m| m.needs_update)
        .map(|m| m.name.to_lowercase())
        .collect()
}

/// True when this repository instance has file rows whose tree hash is missing
/// (`local_checksum` NULL/empty) AND ZERO part rows (`subfiles`). This is a
/// structurally broken state: the tree-hash rollup derives every file's
/// `local_checksum` from its parts, so with no parts the checksums can never be
/// filled and every quick scan falsely reports all addons as needing
/// re-download - a loop a local-only `QuickCheckOnly` can never break (it has no
/// parts to roll up and never fetches remote metadata to rebuild them). It
/// arises when a metadata rebuild deferred the manifest parts but the flush
/// never completed (an interrupted force-redownload, or the earlier
/// deferral-flush gap).
///
/// The missing-tree-hash condition is what distinguishes this corruption from a
/// legitimate whole-file manifest (which also has zero parts but whose files DO
/// carry tree hashes - see `remote_state_complete_accepts_whole_file_manifest_without_parts`):
/// without it we would needlessly re-escalate every healthy part-free repo on
/// every quick check. Scoped to the (url, local_path) instance, so a healthy
/// sibling sharing the same URL in a repository space is unaffected. On query
/// error we return false (never escalate on a transient failure).
async fn repository_has_files_but_no_parts(db: &FoxyDb, repository_id: i64) -> bool {
    let has_unhashed_files = match db
        .query_all(
            "SELECT 1 FROM repository_addons ra \
             JOIN addon_files af ON af.addon_id = ra.addon_id \
             JOIN files f ON f.id = af.file_id \
             WHERE ra.repository_id = ? \
               AND (f.local_checksum IS NULL OR f.local_checksum = '') LIMIT 1",
            params![repository_id],
        )
        .await
    {
        Ok(rows) => !rows.is_empty(),
        Err(e) => {
            warn!("Could not check repository file presence for part-rebuild escalation: {e}");
            return false;
        }
    };
    if !has_unhashed_files {
        return false;
    }
    let has_parts = match db
        .query_all(
            "SELECT 1 FROM subfiles sf \
             JOIN addon_files af ON af.file_id = sf.file_id \
             JOIN repository_addons ra ON ra.addon_id = af.addon_id \
             WHERE ra.repository_id = ? LIMIT 1",
            params![repository_id],
        )
        .await
    {
        Ok(rows) => !rows.is_empty(),
        Err(e) => {
            warn!("Could not check repository part presence for part-rebuild escalation: {e}");
            return false;
        }
    };
    !has_parts
}

fn format_compact_elapsed_duration(duration: std::time::Duration) -> String {
    if duration.as_millis() < 1_000 {
        format!("{} ms", duration.as_millis())
    } else if duration.as_secs() < 10 {
        format!("{:.2} s", duration.as_secs_f64())
    } else {
        format!("{:.1} s", duration.as_secs_f64())
    }
}

async fn collect_missing_addon_path_summary(
    context: Arc<FoxyContext>,
    repo_url: &str,
    mod_enabled_overrides: &HashMap<String, bool>,
) -> Option<MissingAddonPathSummary> {
    let repo = match load_repository_by_remote_url(context.clone(), repo_url).await {
        Ok(repo) => repo,
        Err(err) => {
            warn!(
                "Skipping suspect full-redownload guard for repo={}: failed to load repository: {}",
                repo_url, err
            );
            return None;
        }
    };

    let db = context.db();
    let mut mod_ids: Vec<i64> = match db
        .query_all(
            "SELECT addon_id FROM repository_addons WHERE repository_id = ?",
            params![repo.id as i64],
        )
        .await
    {
        Ok(rows) => rows
            .iter()
            .filter_map(|row| row.get_i64("addon_id").ok())
            .collect(),
        Err(err) => {
            warn!(
                "Skipping suspect full-redownload guard for repo={}: failed to load repository addons: {}",
                repo_url, err
            );
            return None;
        }
    };
    mod_ids.sort_unstable();
    mod_ids.dedup();
    if mod_ids.is_empty() {
        return Some(MissingAddonPathSummary {
            enabled_addons: 0,
            missing_addons: 0,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        });
    }

    let chunk_size = read_chunk_ids();
    let mut mods = Vec::new();
    for chunk in mod_ids.chunks(chunk_size) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT {ADDON_COLUMNS} FROM addons WHERE id IN ({placeholders}) \
             ORDER BY data_order ASC, id ASC"
        );
        let values: Vec<DbValue> = chunk.iter().copied().map(DbValue::from).collect();
        match db.query_all(&sql, values).await {
            Ok(rows) => {
                for row in rows {
                    if let Ok(m) = FoxyMod::from_row(&row) {
                        mods.push(m);
                    }
                }
            }
            Err(err) => {
                warn!(
                    "Skipping suspect full-redownload guard for repo={}: failed to load addons: {}",
                    repo_url, err
                );
                return None;
            }
        }
    }

    let mut enabled_addons = 0usize;
    let mut missing_addons = 0usize;
    let mut sample_paths = Vec::new();
    let empty_repo_root = {
        let root = Path::new(repo.local_path.trim());
        crate::core::utils::profiling::fs::is_dir(root)
            && crate::core::utils::profiling::fs::read_dir(root)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false)
    };
    for addon in mods {
        let is_enabled = mod_enabled_overrides
            .get(&addon.name.to_lowercase())
            .copied()
            .unwrap_or(addon.enabled);
        if !is_enabled {
            continue;
        }

        enabled_addons += 1;
        let local_path = addon.local_path.trim();
        if local_path.is_empty() || !crate::core::utils::profiling::fs::is_dir(local_path) {
            missing_addons += 1;
            if sample_paths.len() < SUSPECT_MISSING_ADDON_SAMPLE_LIMIT {
                sample_paths.push(local_path.to_string());
            }
        }
    }

    Some(MissingAddonPathSummary {
        enabled_addons,
        missing_addons,
        empty_repo_root,
        sample_paths,
    })
}

fn format_suspect_full_redownload_message(
    local_path: &str,
    summary: &MissingAddonPathSummary,
) -> String {
    let sample = summary
        .sample_paths
        .iter()
        .filter(|path| !path.is_empty())
        .take(3)
        .map(|path| sanitize_log_path_str(path))
        .collect::<Vec<_>>()
        .join("; ");
    let sample_suffix = if sample.is_empty() {
        String::new()
    } else {
        format!(" Sample missing addon paths: {sample}.")
    };

    format!(
        "Update paused: {}/{} enabled addon folders are missing under the configured repository path ({}). Verify that the local path points to the folder that directly contains the @addon folders, or use Force redownload if this full download is intentional.{}",
        summary.missing_addons,
        summary.enabled_addons,
        sanitize_log_path_str(local_path),
        sample_suffix
    )
}

fn render_final_update_report(
    operation_id: &str,
    repository_url: &str,
    elapsed: Duration,
    download_report: &DownloadRunReport,
    hash_total_summary: &HashTotalSummary<'_>,
    addon_hash_metrics: &[AddonHashMetrics],
    sqlite_perf_guard: &SqlitePerfRunGuard,
) -> String {
    let mut lines = Vec::new();
    lines.push("============================================================".to_owned());
    lines.push("FOXY UPDATE FINAL REPORT".to_owned());
    lines.push(format!(
        "operation={} repo={} elapsed={:.2}s",
        operation_id,
        sanitize_log_url(repository_url),
        elapsed.as_secs_f64()
    ));
    lines.push("============================================================".to_owned());
    lines.push(download_report.render());
    lines.push(render_hash_total_summary(
        hash_total_summary,
        addon_hash_metrics,
    ));
    let addon_hash_summary = render_aggregated_addon_hash_metrics(addon_hash_metrics);
    if !addon_hash_summary.is_empty() {
        lines.push(addon_hash_summary);
    }
    lines.push(sqlite_perf_guard.render_summary());
    lines.push("============================================================".to_owned());
    lines.push("END FOXY UPDATE FINAL REPORT".to_owned());
    lines.push("============================================================".to_owned());
    lines.join("\n")
}

/// Resolves once the user cancels the sync or the sender is dropped.
async fn sync_cancel_requested(cancel_rx: &mut watch::Receiver<bool>) {
    loop {
        if *cancel_rx.borrow() {
            return;
        }
        if cancel_rx.changed().await.is_err() {
            return;
        }
    }
}

async fn wait_for_download_resume(
    download_pause_rx: &mut watch::Receiver<bool>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    while *download_pause_rx.borrow() {
        if *cancel_rx.borrow() {
            return false;
        }
        tokio::select! {
            changed = download_pause_rx.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    return false;
                }
            }
        }
    }
    !*cancel_rx.borrow()
}

async fn estimate_download_queue_bytes(context: Arc<FoxyContext>, file_ids: &HashSet<u64>) -> u64 {
    let db = context.db();
    let chunk_size = read_chunk_ids();
    let mut total = 0u64;
    let mut ids: Vec<i64> = file_ids.iter().map(|file_id| *file_id as i64).collect();
    ids.sort_unstable();
    for chunk in ids.chunks(chunk_size) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql =
            format!("SELECT size FROM download_target_file WHERE file_id IN ({placeholders})");
        let values: Vec<DbValue> = chunk.iter().copied().map(DbValue::from).collect();
        match db.query_all(&sql, values).await {
            Ok(rows) => {
                total = total.saturating_add(
                    rows.iter()
                        .map(|row| row.get_i64("size").unwrap_or(0).max(0) as u64)
                        .sum::<u64>(),
                );
            }
            Err(err) => {
                warn!("Failed to estimate download queue bytes: {}", err);
                return 0;
            }
        }
    }
    total
}

async fn existing_download_targets_are_tiny(
    context: Arc<FoxyContext>,
    file_ids: &HashSet<u64>,
) -> bool {
    if file_ids.is_empty() {
        return false;
    }

    let db = context.db();
    let chunk_size = read_chunk_ids();
    let mut checked = 0usize;
    let mut ids: Vec<i64> = file_ids.iter().map(|file_id| *file_id as i64).collect();
    ids.sort_unstable();

    for chunk in ids.chunks(chunk_size) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql =
            format!("SELECT size FROM download_target_file WHERE file_id IN ({placeholders})");
        let values: Vec<DbValue> = chunk.iter().copied().map(DbValue::from).collect();
        match db.query_all(&sql, values).await {
            Ok(rows) => {
                for row in rows {
                    checked += 1;
                    if row.get_i64("size").unwrap_or(0) > PATCH_PLAN_TINY_FILE_THRESHOLD_BYTES {
                        return false;
                    }
                }
            }
            Err(err) => {
                warn!(
                    "Failed to inspect existing download target sizes for patch refresh guard: {}",
                    err
                );
                return false;
            }
        }
    }

    checked == file_ids.len()
}

/// Wait for the incremental hash worker to finish whatever batch it is in
/// before a rollback: an abort would leave its persistence running detached.
async fn settle_incremental_hash_worker<T>(worker: tokio::task::JoinHandle<T>, reason: &str) {
    let started = std::time::Instant::now();
    match worker.await {
        Ok(_) => info!(
            "Incremental hash worker settled after {} in {:.2?}",
            reason,
            started.elapsed()
        ),
        Err(err) => warn!(
            "Incremental hash worker did not settle cleanly after {}: {}",
            reason, err
        ),
    }
}

/// A reverted file is back in its pre-download state, but the incremental
/// hash may already have recorded the promoted bytes; drop that baseline so
/// nothing later trusts a checksum the disk no longer carries.
/// Roll the downloaded files' checksums up and prove each one holds the
/// server's bytes.
async fn finalize_and_verify_downloads(
    context: &Arc<FoxyContext>,
    repository_url: &str,
    hash_context: &mut Option<RepositoryHashContext>,
    hash_work_performed: bool,
    download_file_ids: &HashSet<u64>,
) -> anyhow::Result<()> {
    let finalized = if context.hash_evidence.is_incomplete() {
        false
    } else if !hash_work_performed {
        info!(
            "Skipping repository hash finalization for repo={} because all requested files were already verified",
            repository_url
        );
        true
    } else if let Some(hash_context) = hash_context.as_mut() {
        let db = context.db();
        finalize_repository_hashes_from_tree(&db, &mut hash_context.tree, repository_url).await
    } else {
        finalize_repository_hashes_from_mods(context.clone(), repository_url).await
    };
    if !finalized {
        warn!(
            "Failed to finalize repository hash rollup for repo={}",
            repository_url
        );
    }
    if finalized && !context.hash_evidence.is_incomplete() {
        verify_downloaded_files(context.clone(), repository_url, download_file_ids).await
    } else {
        Err(anyhow::anyhow!(
            "Failed to finalize downloaded-file checksums"
        ))
    }
}

async fn forget_reverted_hashes(context: Arc<FoxyContext>, file_ids: &HashSet<u64>, reason: &str) {
    match invalidate_local_hash_baseline(context, file_ids).await {
        Ok(rows) => info!(
            "Reverted {} files after {}; local hash baseline rows cleared={}",
            file_ids.len(),
            reason,
            rows
        ),
        Err(err) => warn!(
            "Could not clear the local hash baseline of {} reverted files after {}: {}",
            file_ids.len(),
            reason,
            err
        ),
    }
}

async fn invalidate_local_hash_baseline(
    context: Arc<FoxyContext>,
    file_ids: &HashSet<u64>,
) -> Result<u64, crate::core::db::DbErr> {
    if file_ids.is_empty() {
        return Ok(0);
    }

    let db = context.db();
    let chunk_size = read_chunk_ids();
    let ids: HashSet<i64> = file_ids.iter().map(|file_id| *file_id as i64).collect();
    let affected = Arc::new(AtomicU64::new(0));
    let result_count = affected.clone();
    // Siblings must lose their state together, or propagation can restore a stale checksum.
    db.transaction("invalidate shared local hash baseline", move |txn| {
        let ids = ids.clone();
        let result_count = result_count.clone();
        Box::pin(async move {
            let mut paths = HashSet::new();
            let mut sorted_ids: Vec<i64> = ids.iter().copied().collect();
            sorted_ids.sort_unstable();
            for chunk in sorted_ids.chunks(chunk_size) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                txn.query_each(
                    &format!("SELECT local_path FROM files WHERE id IN ({placeholders})"),
                    chunk.iter().copied().map(DbValue::from).collect(),
                    |row| {
                        let stored_path = row.get_opt_string("local_path")?.unwrap_or_default();
                        let path = crate::core::utils::content_hash::normalize_path(&stored_path);
                        if !path.is_empty() {
                            paths.insert(path);
                        }
                        Ok(())
                    },
                ).await?;
            }
            let mut shared_ids = ids;
            if !paths.is_empty() {
                txn.query_each("SELECT id, local_path FROM files", params![], |row| {
                    let stored_path = row.get_opt_string("local_path")?.unwrap_or_default();
                    let path = crate::core::utils::content_hash::normalize_path(&stored_path);
                    if paths.contains(&path) {
                        shared_ids.insert(row.get_i64("id")?);
                    }
                    Ok(())
                }).await?;
            }
            let mut shared_ids: Vec<i64> = shared_ids.into_iter().collect();
            shared_ids.sort_unstable();
            let mut rows = 0u64;
            let mut affected_addons = HashMap::new();
            for chunk in shared_ids.chunks(chunk_size) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                let addon_ids = format!("SELECT addon_id FROM addon_files WHERE file_id IN ({placeholders})");
                txn.query_each(
                    &format!("SELECT id, remote_checksum FROM addons WHERE id IN ({addon_ids})"),
                    chunk.iter().copied().map(DbValue::from).collect(),
                    |row| {
                        affected_addons.insert(row.get_i64("id")?, row.get_string("remote_checksum")?);
                        Ok(())
                    },
                ).await?;
                let statements = [
                    format!(
                        "UPDATE files SET local_checksum = '', local_content_hash = '' \
                         WHERE id IN ({placeholders}) AND (local_checksum != '' OR local_content_hash != '')"
                    ),
                    format!(
                        "UPDATE subfiles SET local_checksum = '', local_length = 0, local_start = 0 \
                         WHERE file_id IN ({placeholders}) \
                         AND (local_checksum != '' OR local_length != 0 OR local_start != 0)"
                    ),
                ];
                let values: Vec<DbValue> = chunk.iter().copied().map(DbValue::from).collect();
                for sql in statements {
                    rows = rows.saturating_add(txn.execute(&sql, values.clone()).await?);
                }
            }
            let mut affected_repositories = HashMap::new();
            for (addon_id, remote_checksum) in affected_addons {
                let mut files = Vec::new();
                txn.query_each(
                    "SELECT id, data_order, local_checksum, remote_checksum FROM files \
                     WHERE id IN (SELECT file_id FROM addon_files WHERE addon_id = ?) ORDER BY data_order, id",
                    params![addon_id],
                    |row| {
                        files.push(FoxyModFile {
                            id: row.get_i64("id")? as u64,
                            data_order: row.get_i64("data_order").unwrap_or_default(),
                            local_checksum: row.get_string("local_checksum")?,
                            remote_checksum: row.get_string("remote_checksum")?,
                            ..Default::default()
                        });
                        Ok(())
                    },
                ).await?;
                let local_checksum = if !files.is_empty() && files.iter().all(|file| !file.local_checksum.is_empty() && file.local_checksum == file.remote_checksum) {
                    remote_checksum
                } else {
                    calculate_hash_from_items(&mut files).to_uppercase()
                };
                rows = rows.saturating_add(txn.execute(
                    "UPDATE addons SET local_checksum = ?, local_content_hash = '' WHERE id = ? \
                     AND (local_checksum != ? OR local_content_hash != '')",
                    params![local_checksum.clone(), addon_id, local_checksum],
                ).await?);
                txn.query_each(
                    "SELECT id, remote_checksum FROM repositories WHERE id IN \
                     (SELECT repository_id FROM repository_addons WHERE addon_id = ?)",
                    params![addon_id],
                    |row| {
                        affected_repositories.insert(row.get_i64("id")?, row.get_string("remote_checksum")?);
                        Ok(())
                    },
                ).await?;
            }
            for (repository_id, remote_checksum) in affected_repositories {
                let mut addons = Vec::new();
                txn.query_each(
                    "SELECT id, data_order, local_checksum, remote_checksum FROM addons WHERE id IN \
                     (SELECT addon_id FROM repository_addons WHERE repository_id = ?) ORDER BY data_order, id",
                    params![repository_id],
                    |row| {
                        addons.push(crate::core::models::modification::FoxyMod {
                            id: row.get_i64("id")? as u64,
                            data_order: row.get_i64("data_order").unwrap_or_default(),
                            local_checksum: row.get_string("local_checksum")?,
                            remote_checksum: row.get_string("remote_checksum")?,
                            ..Default::default()
                        });
                        Ok(())
                    },
                ).await?;
                let local_checksum = if addons.iter().all(|addon| addon.local_checksum == addon.remote_checksum) {
                    remote_checksum
                } else {
                    calculate_hash_from_items(&mut addons).to_uppercase()
                };
                rows = rows.saturating_add(txn.execute(
                    "UPDATE repositories SET local_checksum = ?, local_content_hash = '' WHERE id = ? \
                     AND (local_checksum != ? OR local_content_hash != '')",
                    params![local_checksum.clone(), repository_id, local_checksum],
                ).await?);
            }
            result_count.store(rows, Ordering::Relaxed);
            Ok(())
        })
    }).await?;
    Ok(affected.load(Ordering::Relaxed))
}

fn should_rebenchmark_auto_profile(
    requested_profile: HashIoProfilePreference,
    rebenchmark_pending: bool,
    completed_download_bytes: u64,
    threshold_bytes: u64,
) -> bool {
    requested_profile == HashIoProfilePreference::Auto
        && !rebenchmark_pending
        && threshold_bytes > 0
        && completed_download_bytes >= threshold_bytes
}

async fn reconcile_target_repository_local_checksum(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> Result<u64, crate::core::db::DbErr> {
    let repository = load_repository_by_remote_url(context.clone(), repo_url).await?;
    context
        .db()
        .execute(
            r#"UPDATE repositories
               SET local_checksum = remote_checksum
               WHERE id = ?
                 AND remote_checksum != ''
                 AND local_checksum != remote_checksum"#,
            params![repository.id as i64],
        )
        .await
}

/// Decide whether the confirmation-prepared download queue can be reused for a
/// `Download` run instead of re-running the full prepare pipeline (remote
/// refresh, hash bootstrap, quick verify and queue rebuild).
///
/// Reuse is safe only when all of the following hold:
/// - a genuine pending update is recorded for this instance (`remote_checksum`
///   is non-empty and differs from `local_checksum`),
/// - a confirmation preflight left a pending-update payload behind,
/// - a prepared download queue already exists for this repository instance, and
/// - fresh repository indexes match the prepared repository and addon versions.
///
/// Files invalidated by shared rollback must be covered by the queue.
async fn can_reuse_prepared_download_queue(
    context: Arc<FoxyContext>,
    repo_url: &str,
    hash_algorithm_preference: crate::ui::types::HashAlgorithmPreference,
) -> bool {
    let repo = match load_repository_by_remote_url(context.clone(), repo_url).await {
        Ok(repo) => repo,
        Err(_) => return false,
    };
    // Cheap gate first so we only pay for the network probe when reuse is otherwise
    // plausible: a genuine pending update must be recorded for this instance.
    if !pending_update_recorded(&repo.remote_checksum, &repo.local_checksum) {
        return false;
    }
    // A confirmation preflight must have left a pending payload behind.
    if !matches!(
        fetch_pending_update_for_context(context.clone(), repo_url).await,
        Ok(Some(_))
    ) {
        return false;
    }
    // ...and a prepared download queue for this repository instance.
    let (file_ids, _) = collect_repo_download_targets(context.clone(), repo_url, None).await;
    if file_ids.is_empty() {
        return false;
    }
    if !prepared_queue_covers_unverified_files(context.clone(), repo.id).await {
        return false;
    }
    if !prepared_remote_graph_is_complete(context.clone(), repo.id).await {
        return false;
    }
    let probed =
        probe_prepared_repository_checksum(context, &repo, hash_algorithm_preference).await;
    prepared_queue_reuse_is_safe(
        &repo.remote_checksum,
        &repo.local_checksum,
        probed.as_deref(),
    )
}

async fn prepared_queue_covers_unverified_files(
    context: Arc<FoxyContext>,
    repository_id: u64,
) -> bool {
    matches!(
        context
            .db()
            .query_one(
                "SELECT 1 FROM repository_addons ra JOIN addons a ON a.id = ra.addon_id \
         JOIN addon_files af ON af.addon_id = a.id JOIN files f ON f.id = af.file_id \
         WHERE ra.repository_id = ? AND a.enabled = 1 \
         AND f.local_checksum = '' AND f.local_content_hash = '' \
         AND NOT EXISTS (SELECT 1 FROM download_target_file dt WHERE dt.file_id = f.id) LIMIT 1",
                params![repository_id as i64],
            )
            .await,
        Ok(None)
    )
}

/// Enabled addons whose verified files outside the download queue are missing
/// or changed size on disk. The watcher marks a changed folder, but a change it
/// missed (the watcher off or idle, a file deleted just before Update) would
/// otherwise be skipped by a reused queue and by the verify scoped to pending
/// addons, ending as an up-to-date repository with files missing. `None` when
/// the check itself failed.
async fn addons_with_changed_kept_files(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> Option<HashSet<String>> {
    let repository = load_repository_by_remote_url(context.clone(), repo_url)
        .await
        .ok()?;
    let rows = match context
        .db()
        .query_all(
            "SELECT DISTINCT a.name, f.local_path, f.length, f.local_content_hash FROM repository_addons ra \
         JOIN addons a ON a.id = ra.addon_id JOIN addon_files af ON af.addon_id = a.id \
         JOIN files f ON f.id = af.file_id \
         WHERE ra.repository_id = ? AND a.enabled = 1 AND f.local_checksum != '' \
         AND NOT EXISTS (SELECT 1 FROM download_target_file dt WHERE dt.file_id = f.id)",
            params![repository.id as i64],
        )
        .await
    {
        Ok(rows) => rows,
        Err(err) => {
            warn!("Could not list files kept by the download queue: {}", err);
            return None;
        }
    };
    let expected: Vec<KeptFile> = rows
        .iter()
        .filter_map(|row| {
            Some(KeptFile {
                addon: row.get_opt_string("name").ok().flatten()?.to_lowercase(),
                path: row.get_opt_string("local_path").ok().flatten()?,
                content_hash: row
                    .get_opt_string("local_content_hash")
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                length: row
                    .get_opt_i64("length")
                    .ok()
                    .flatten()
                    .and_then(|length| u64::try_from(length).ok()),
            })
        })
        .collect();
    match tokio::task::spawn_blocking(move || addons_with_changed_files(&expected)).await {
        Ok(changed) => Some(changed),
        Err(err) => {
            warn!("Could not check files kept by the download queue: {}", err);
            None
        }
    }
}

struct KeptFile {
    addon: String,
    path: String,
    length: Option<u64>,
    content_hash: String,
}

fn addons_with_changed_files(expected: &[KeptFile]) -> HashSet<String> {
    expected
        .iter()
        .filter(|file| match std::fs::metadata(&file.path) {
            Ok(metadata) => {
                !metadata.is_file()
                    || file.length.is_some_and(|length| metadata.len() != length)
                    || (!file.content_hash.is_empty()
                        && crate::core::utils::content_hash::fast_file_content_hash(&file.path)
                            .ok()
                            .is_none_or(|current| current != file.content_hash))
            }
            Err(_) => true,
        })
        .map(|file| file.addon.clone())
        .collect()
}

async fn prepared_remote_graph_is_complete(context: Arc<FoxyContext>, repository_id: u64) -> bool {
    matches!(
        context
            .db()
            .query_one(
                "SELECT 1 FROM repository_addons ra JOIN addons a ON a.id = ra.addon_id \
         WHERE ra.repository_id = ? AND a.enabled = 1 AND (a.remote_checksum = '' \
         OR NOT EXISTS (SELECT 1 FROM addon_files af WHERE af.addon_id = a.id) \
         OR EXISTS (SELECT 1 FROM addon_files af JOIN files f ON f.id = af.file_id \
         WHERE af.addon_id = a.id AND (f.remote_checksum = '' OR (f.length > 0 \
         AND NOT EXISTS (SELECT 1 FROM subfiles sf WHERE sf.file_id = f.id)) \
         OR EXISTS (SELECT 1 FROM subfiles sf WHERE sf.file_id = f.id \
         AND (sf.remote_checksum IS NULL OR sf.remote_checksum = ''))))) LIMIT 1",
                params![repository_id as i64],
            )
            .await,
        Ok(None)
    )
}

async fn pending_remote_addon_scope(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> Result<HashSet<String>, crate::core::db::DbErr> {
    let repository = load_repository_by_remote_url(context.clone(), repo_url).await?;
    context
        .db()
        .query_all(
            "SELECT a.name FROM repository_addons ra JOIN addons a ON a.id = ra.addon_id \
         WHERE ra.repository_id = ? AND a.enabled = 1 AND a.local_checksum != a.remote_checksum",
            params![repository.id as i64],
        )
        .await?
        .into_iter()
        .map(|row| row.get_string("name").map(|name| name.to_lowercase()))
        .collect()
}

/// Whether a genuine pending update is recorded for an instance: the remote
/// checksum is known and differs from the verified local checksum.
fn pending_update_recorded(remote_checksum: &str, local_checksum: &str) -> bool {
    let remote = remote_checksum.trim();
    !remote.is_empty() && !remote.eq_ignore_ascii_case(local_checksum.trim())
}

/// Pure reuse decision: the prepared queue is safe to reuse only when a genuine
/// pending update is recorded AND a fresh `repo.json` probe shows the remote
/// repository checksum is unchanged since the queue was built.
fn prepared_queue_reuse_is_safe(
    stored_remote_checksum: &str,
    stored_local_checksum: &str,
    probed_remote_checksum: Option<&str>,
) -> bool {
    if !pending_update_recorded(stored_remote_checksum, stored_local_checksum) {
        return false;
    }
    matches!(
        probed_remote_checksum,
        Some(probed) if probed.trim().eq_ignore_ascii_case(stored_remote_checksum.trim())
    )
}

/// Load the confirmation-prepared pending-update diff (the exact queue the
/// preflight emitted) so a reused download run can show and back up the same
/// addons without recomputing them.
async fn load_pending_update_mods(
    context: Arc<FoxyContext>,
    repo_url: &str,
) -> Vec<ModDiffSummary> {
    match fetch_pending_update_for_context(context, repo_url).await {
        Ok(Some(payload)) => serde_json::from_str(&payload).unwrap_or_else(|err| {
            warn!(
                "Failed to parse prepared pending updates for reuse repo={}: {}",
                repo_url, err
            );
            Vec::new()
        }),
        _ => Vec::new(),
    }
}

async fn load_enabled_addon_names_for_repo(
    context: &FoxyContext,
    repo_url: &str,
    mod_enabled_overrides: &HashMap<String, bool>,
) -> HashSet<String> {
    let Ok(repo) = load_repository_by_remote_url_and_local_path(
        Arc::new(context.clone()),
        repo_url,
        context.target_local_path.as_deref().unwrap_or_default(),
    )
    .await
    else {
        return HashSet::new();
    };
    let rows = match context
        .db()
        .query_all(
            "SELECT a.name, a.enabled FROM addons a \
             JOIN repository_addons ra ON ra.addon_id = a.id \
             WHERE ra.repository_id = ?",
            params![repo.id as i64],
        )
        .await
    {
        Ok(rows) => rows,
        Err(_) => return HashSet::new(),
    };
    rows.iter()
        .filter_map(|row| {
            let name = row.get_string("name").ok()?.to_lowercase();
            let enabled = mod_enabled_overrides
                .get(&name)
                .copied()
                .unwrap_or_else(|| row.get_bool("enabled").unwrap_or(true));
            enabled.then_some(name)
        })
        .collect()
}

async fn load_addon_names_for_file_ids(db: &FoxyDb, file_ids: &HashSet<u64>) -> HashSet<String> {
    if file_ids.is_empty() {
        return HashSet::new();
    }
    let chunk_size = read_chunk_ids();
    let mut ids: Vec<i64> = file_ids.iter().map(|id| *id as i64).collect();
    ids.sort_unstable();
    let mut names = HashSet::new();
    for chunk in ids.chunks(chunk_size) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT DISTINCT a.name FROM addons a \
             JOIN addon_files af ON af.addon_id = a.id \
             WHERE af.file_id IN ({placeholders})"
        );
        let values: Vec<DbValue> = chunk.iter().copied().map(DbValue::from).collect();
        if let Ok(rows) = db.query_all(&sql, values).await {
            names.extend(
                rows.iter()
                    .filter_map(|row| row.get_string("name").ok())
                    .map(|name| name.to_lowercase()),
            );
        }
    }
    names
}

async fn collect_cleanup_scope_mods(
    context: &FoxyContext,
    repo_url: &str,
    pending_mod_names: &HashSet<String>,
    force_redownload: bool,
    mod_enabled_overrides: &HashMap<String, bool>,
) -> HashSet<String> {
    let mut scope = pending_mod_names.clone();
    scope.extend(
        removed_managed_file_mod_names(context, repo_url, Some(mod_enabled_overrides)).await,
    );
    if force_redownload {
        scope.extend(
            load_enabled_addon_names_for_repo(context, repo_url, mod_enabled_overrides).await,
        );
    }
    scope
}

struct CleanupSharedResolution {
    unexpected_by_mod: HashMap<String, Vec<String>>,
    conflicts: shared_conflicts::SharedVersionConflicts,
}

async fn resolve_cleanup_and_shared_conflicts(
    context: Arc<FoxyContext>,
    repo_url: &str,
    repository_space_members: &[(String, String)],
    cleanup_mod_names: &HashSet<String>,
    mod_enabled_overrides: &HashMap<String, bool>,
) -> Result<CleanupSharedResolution, (String, &'static str)> {
    resolve_cleanup_and_shared_conflicts_inner(
        context,
        repo_url,
        repository_space_members,
        cleanup_mod_names,
        mod_enabled_overrides,
        true,
    )
    .await
}

async fn resolve_cleanup_and_shared_conflicts_inner(
    context: Arc<FoxyContext>,
    repo_url: &str,
    repository_space_members: &[(String, String)],
    cleanup_mod_names: &HashSet<String>,
    mod_enabled_overrides: &HashMap<String, bool>,
    check_download_targets: bool,
) -> Result<CleanupSharedResolution, (String, &'static str)> {
    // Refresh conflicting and candidate-shielding siblings before deciding final
    // cleanup paths so obsolete files dropped from sibling manifests are not
    // kept on disk by stale sibling metadata.
    let cleanup_candidate_paths = collect_cleanup_conflict_candidate_paths_for_repo_mods(
        context.clone(),
        repo_url,
        cleanup_mod_names,
        Some(mod_enabled_overrides),
    )
    .await;
    if context.hash_evidence.is_incomplete() {
        return Err((
            "Verification is incomplete. Resolve the reported files or retry saving the result."
                .to_string(),
            "failed-cleanup-preflight",
        ));
    }
    let conflicts = if check_download_targets {
        shared_conflicts::check_shared_version_conflicts_with_cleanup_paths(
            context.clone(),
            repo_url,
            repository_space_members,
            &cleanup_candidate_paths,
        )
        .await
    } else {
        shared_conflicts::refresh_cleanup_shielding_siblings(
            context.clone(),
            repo_url,
            repository_space_members,
            &cleanup_candidate_paths,
        )
        .await
    }
    .map_err(|err| {
        (
            format!("Could not check shared addon versions: {err}"),
            "failed-shared-version-check",
        )
    })?;
    if !conflicts.blocking.is_empty() {
        return Err((
            format!(
                "Shared addon versions conflict within this repository space: {}. Publish matching shared files before updating.",
                conflicts.blocking.join(", ")
            ),
            "failed-shared-version-conflict",
        ));
    }
    let mut unexpected_by_mod = collect_unexpected_files_for_repo_mods(
        context.clone(),
        repo_url,
        cleanup_mod_names,
        Some(mod_enabled_overrides),
    )
    .await;
    if !conflicts.protected_cleanup_paths.is_empty() {
        unexpected_by_mod.retain(|_, paths| {
            paths.retain(|path| {
                !conflicts
                    .protected_cleanup_paths
                    .contains(&crate::core::utils::content_hash::normalize_path(path))
            });
            !paths.is_empty()
        });
    }
    if context.hash_evidence.is_incomplete() {
        return Err((
            "Verification is incomplete. Resolve the reported files or retry saving the result."
                .to_string(),
            "failed-cleanup-verification",
        ));
    }
    Ok(CleanupSharedResolution {
        unexpected_by_mod,
        conflicts,
    })
}

fn merge_cleanup_diffs(mods: &mut Vec<ModDiffSummary>, cleanup_diffs: Vec<ModDiffSummary>) -> bool {
    let mut changed = false;
    for diff in cleanup_diffs.into_iter().filter(|diff| diff.needs_update) {
        if let Some(existing) = mods
            .iter_mut()
            .find(|existing| existing.name.eq_ignore_ascii_case(&diff.name))
        {
            *existing = diff;
        } else {
            mods.push(diff);
        }
        changed = true;
    }
    changed
}

fn should_early_exit_clean_before_queue(
    force_redownload: bool,
    prepare_download_plan: bool,
    mods: &[ModDiffSummary],
    cleanup_mod_names: &HashSet<String>,
    unexpected_by_mod: &HashMap<String, Vec<String>>,
) -> bool {
    if force_redownload || mods.iter().any(|m| m.needs_update) {
        return false;
    }
    if prepare_download_plan {
        unexpected_by_mod.values().all(Vec::is_empty)
    } else {
        cleanup_mod_names.is_empty()
    }
}

#[allow(clippy::too_many_arguments)]
async fn prepare_plan_cleanup_and_diff(
    context: &Arc<FoxyContext>,
    normalized_repo_url: &str,
    repository_space_members: &[(String, String)],
    cleanup_mod_names: &HashSet<String>,
    mod_enabled_overrides: &HashMap<String, bool>,
    progress_tx: &Sender<ProgressEvent>,
    operation_id: &str,
    mods: &mut Vec<ModDiffSummary>,
) -> Result<HashMap<String, Vec<String>>, (String, &'static str)> {
    let resolved = resolve_cleanup_and_shared_conflicts_inner(
        context.clone(),
        normalized_repo_url,
        repository_space_members,
        cleanup_mod_names,
        mod_enabled_overrides,
        false,
    )
    .await?;
    let unexpected_by_mod = resolved.unexpected_by_mod;
    let unexpected_total: usize = unexpected_by_mod.values().map(Vec::len).sum();
    if unexpected_total > 0 {
        info!(
            "Detected {} unexpected local files across {} addons for repo={}",
            unexpected_total,
            unexpected_by_mod.len(),
            normalized_repo_url
        );
        send_progress_event(
            progress_tx,
            ProgressEvent::CleanupPlan {
                files: unexpected_by_mod.values().flatten().cloned().collect(),
            },
            operation_id,
        );
        let unflagged_cleanup_mods: HashSet<String> = unexpected_by_mod
            .iter()
            .filter(|(_, paths)| !paths.is_empty())
            .map(|(name, _)| name.to_lowercase())
            .filter(|name| {
                !mods
                    .iter()
                    .any(|m| m.needs_update && m.name.eq_ignore_ascii_case(name))
            })
            .collect();
        if !unflagged_cleanup_mods.is_empty() {
            let cleanup_diffs = quick_local_change_diff(
                context.clone(),
                normalized_repo_url,
                Some(&unflagged_cleanup_mods),
                Some(mod_enabled_overrides),
                Some(progress_tx),
                false,
                true,
                false,
                None,
            )
            .await;
            if merge_cleanup_diffs(mods, cleanup_diffs) {
                send_progress_event(
                    progress_tx,
                    ProgressEvent::Diff { mods: mods.clone() },
                    operation_id,
                );
                persist_pending_updates(context.clone(), normalized_repo_url, mods).await;
            }
        }
    }
    Ok(unexpected_by_mod)
}

#[allow(clippy::too_many_arguments)]
async fn try_settle_empty_queue_clean(
    context: &Arc<FoxyContext>,
    normalized_repo_url: &str,
    mod_enabled_overrides: &HashMap<String, bool>,
    progress_tx: &Sender<ProgressEvent>,
    operation_id: &str,
    force_redownload: bool,
    overall_start: std::time::Instant,
    summary: &mut PipelineSummary,
) -> bool {
    let settled = quick_local_change_diff(
        context.clone(),
        normalized_repo_url,
        None,
        Some(mod_enabled_overrides),
        Some(progress_tx),
        false,
        true,
        true,
        None,
    )
    .await;
    if context.hash_evidence.is_incomplete() {
        summary.log_table("failed-incomplete-verification");
        send_progress_event(
            progress_tx,
            ProgressEvent::Failed(
                "Verification is incomplete. Resolve the reported files or retry saving the result."
                    .into(),
            ),
            operation_id,
        );
        return true;
    }
    if force_redownload || settled.iter().any(|m| m.needs_update) {
        return false;
    }
    persist_pending_updates(context.clone(), normalized_repo_url, &settled).await;
    send_progress_event(
        progress_tx,
        ProgressEvent::Diff { mods: settled },
        operation_id,
    );
    if let Err(err) = truncate_all_download_tables(context.clone()).await {
        warn!(
            "Failed to clear download queue after settled quick verify: {}",
            err
        );
    }
    summary.push(StageEntry::new(
        "download_skip_after_quick_verify",
        overall_start.elapsed(),
    ));
    summary.log_table("early-exit-clean");
    send_progress_event(progress_tx, ProgressEvent::Finished, operation_id);
    true
}

#[derive(Clone, Copy)]
enum PipelineRetry {
    EmptyQueue,
    Verification,
}

#[derive(Default)]
struct PipelineRetries {
    rebuilt_queue: bool,
    retried_verification: bool,
    next: Option<PipelineRetry>,
}

impl PipelineRetries {
    fn request(&mut self, reason: PipelineRetry) -> bool {
        let used = match reason {
            PipelineRetry::EmptyQueue => &mut self.rebuilt_queue,
            PipelineRetry::Verification => &mut self.retried_verification,
        };
        if *used {
            return false;
        }
        *used = true;
        self.next = Some(reason);
        true
    }
}

/// The planner produced no queue although addons still report updates. Queue
/// the pending addons' files for a whole-file download instead of failing.
/// Returns `true` when the update continues with the fallback queue.
#[allow(clippy::too_many_arguments)]
async fn fall_back_from_empty_queue(
    context: &Arc<FoxyContext>,
    normalized_repo_url: &str,
    mods: &[ModDiffSummary],
    write_roots: Option<&[PathBuf]>,
    download_file_ids: &mut HashSet<u64>,
    download_mod_ids: &mut HashSet<u64>,
    progress_tx: &Sender<ProgressEvent>,
    operation_id: &str,
    overall_start: std::time::Instant,
    summary: &mut PipelineSummary,
    retries: &mut PipelineRetries,
) -> bool {
    let pending_mods = mods.iter().filter(|m| m.needs_update).count();
    match super::queue_fallback::queue_pending_addons(
        context,
        normalized_repo_url,
        mods,
        write_roots,
    )
    .await
    {
        super::queue_fallback::PendingFallback::Queued(queue) => {
            warn!(
                "Download queue was empty for repo={} despite {} pending addon updates; queued {} files of those addons for a whole-file download",
                normalized_repo_url,
                pending_mods,
                queue.file_ids.len()
            );
            summary.push(
                StageEntry::new("empty_queue_fallback", overall_start.elapsed())
                    .with("files", queue.file_ids.len()),
            );
            download_file_ids.extend(queue.file_ids);
            download_mod_ids.extend(queue.mod_ids);
            true
        }
        super::queue_fallback::PendingFallback::DeletionOnly(addons) => {
            warn!(
                "Pending removals for repo={} were not approved for cleanup in this update and stay pending: addons={:?}",
                normalized_repo_url, addons
            );
            summary.push(StageEntry::new(
                "download_skip_unapproved_cleanup",
                overall_start.elapsed(),
            ));
            summary.log_table("completed-cleanup-skipped");
            send_progress_event(progress_tx, ProgressEvent::Finished, operation_id);
            false
        }
        super::queue_fallback::PendingFallback::Nothing => {
            match invalidate_remote_graph(context.clone(), normalized_repo_url).await {
                Ok(()) if retries.request(PipelineRetry::EmptyQueue) => {
                    warn!(
                        "Download queue was empty for {pending_mods} pending addon updates; rebuilding repository metadata during this update"
                    );
                    summary.log_table("retrying-empty-queue");
                    send_progress_event(
                        progress_tx,
                        ProgressEvent::Stage {
                            label: "Rebuilding repository metadata for the download".into(),
                            percent: 0.0,
                        },
                        operation_id,
                    );
                    return false;
                }
                Ok(()) => {}
                Err(err) => {
                    warn!("Could not invalidate metadata after an empty download queue: {err}");
                }
            }
            let message = format!(
                "Could not build a download queue for {pending_mods} pending addon updates. Check the repository connection and refresh its metadata before retrying."
            );
            error!("{}", message);
            summary.log_table("failed-empty-queue");
            send_progress_event(progress_tx, ProgressEvent::Failed(message), operation_id);
            false
        }
    }
}

async fn clear_local_state_for_removed_paths(
    db: &crate::core::db::FoxyDb,
    repo_url: &str,
    unexpected_by_mod: &HashMap<String, Vec<String>>,
) {
    let mut normalized_targets: HashSet<String> = HashSet::new();
    let mut lookup_paths: Vec<String> = Vec::new();
    for path in unexpected_by_mod.values().flatten() {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            continue;
        }
        normalized_targets.insert(crate::core::utils::content_hash::normalize_path(trimmed));
        lookup_paths.push(trimmed.to_string());
        let slash_variant = trimmed.replace('\\', "/");
        if slash_variant != trimmed {
            lookup_paths.push(slash_variant);
        }
    }
    if normalized_targets.is_empty() {
        return;
    }
    lookup_paths.sort();
    lookup_paths.dedup();

    let chunk_size = crate::core::tasks::init_database::read_chunk_ids();
    let mut file_ids: Vec<i64> = Vec::new();
    for chunk in lookup_paths.chunks(chunk_size) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT id FROM files \
             WHERE local_path IN ({placeholders}) \
             AND (local_checksum != '' OR local_content_hash != '') \
             AND NOT EXISTS (SELECT 1 FROM addon_files af WHERE af.file_id = files.id)"
        );
        let values: Vec<DbValue> = chunk.iter().cloned().map(DbValue::from).collect();
        if let Ok(rows) = db.query_all(&sql, values).await {
            file_ids.extend(rows.iter().filter_map(|row| row.get_i64("id").ok()));
        }
    }

    let prefix = format!("{}/", repo_url.trim_end_matches('/'));
    let upper_bound = format!("{}0", repo_url.trim_end_matches('/'));
    if let Ok(rows) = db
        .query_all(
            "SELECT id, local_path FROM files \
             WHERE remote_path >= ? AND remote_path < ? \
             AND (local_checksum != '' OR local_content_hash != '') \
             AND NOT EXISTS (SELECT 1 FROM addon_files af WHERE af.file_id = files.id)",
            params![prefix, upper_bound],
        )
        .await
    {
        for row in rows {
            if let (Ok(id), Ok(local_path)) = (row.get_i64("id"), row.get_string("local_path"))
                && normalized_targets.contains(&crate::core::utils::content_hash::normalize_path(
                    &local_path,
                ))
            {
                file_ids.push(id);
            }
        }
    }

    file_ids.sort_unstable();
    file_ids.dedup();
    if file_ids.is_empty() {
        return;
    }

    for chunk in file_ids.chunks(chunk_size) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let values: Vec<DbValue> = chunk.iter().copied().map(DbValue::from).collect();
        if let Err(err) = db
            .execute_retry(
                "clear removed file local state",
                &format!(
                    "UPDATE files SET local_checksum = '', local_content_hash = '' \
                     WHERE id IN ({placeholders})"
                ),
                values.clone(),
            )
            .await
        {
            warn!("Failed to clear local state for removed files: {err}");
            continue;
        }
        if let Err(err) = db
            .execute_retry(
                "clear removed subfile local state",
                &format!(
                    "UPDATE subfiles SET local_checksum = '', local_length = 0, local_start = 0 \
                     WHERE file_id IN ({placeholders})"
                ),
                values,
            )
            .await
        {
            warn!("Failed to clear local part state for removed files: {err}");
        }
    }
}

async fn settle_cleanup_only_addons_after_removal(
    context: Arc<FoxyContext>,
    repo_url: &str,
    download_file_ids: &HashSet<u64>,
    unexpected_by_mod: &HashMap<String, Vec<String>>,
    mod_enabled_overrides: &HashMap<String, bool>,
    progress_tx: Option<&Sender<ProgressEvent>>,
) -> Option<Vec<ModDiffSummary>> {
    if unexpected_by_mod.is_empty() && !download_file_ids.is_empty() {
        return None;
    }
    let db = context.db();
    let downloaded_mod_names = load_addon_names_for_file_ids(&db, download_file_ids).await;
    let cleanup_only_mod_names: HashSet<String> = unexpected_by_mod
        .keys()
        .map(|name| name.to_lowercase())
        .filter(|name| !downloaded_mod_names.contains(name))
        .collect();
    if download_file_ids.is_empty() {
        return Some(
            quick_local_change_diff(
                context,
                repo_url,
                None,
                Some(mod_enabled_overrides),
                progress_tx,
                false,
                true,
                true,
                None,
            )
            .await,
        );
    }
    if cleanup_only_mod_names.is_empty() {
        return None;
    }
    Some(
        quick_local_change_diff(
            context,
            repo_url,
            Some(&cleanup_only_mod_names),
            Some(mod_enabled_overrides),
            progress_tx,
            false,
            true,
            true,
            None,
        )
        .await,
    )
}

async fn run_repository_pipeline(
    repository_url: String,
    local_path: String,
    mut mod_enabled_overrides: HashMap<String, bool>,
    progress_tx: Sender<ProgressEvent>,
    mode: SyncMode,
    options: RepositorySyncOptions,
    retries: &mut PipelineRetries,
) {
    let RepositorySyncOptions {
        operation_id,
        prepare_download_plan,
        repository_space_shared_path,
        repository_space_source,
        repository_space_members,
        auto_backup_directory,
        backup_local_drift,
        enrolled_link_targets,
        interactive_hash_checks,
        rollback_temp_directory,
        download_speed_limit_mbps,
        recent_local_path_reset,
        discard_prepared_queue,
        force_redownload,
        force_full_downloads,
        allow_suspect_full_redownload,
        mut download_pause_rx,
        mut cancel_rx,
        hash_algorithm_preference,
        hash_io_profile,
        trust_verified_hashes,
        persisted_addon_selection,
    } = options;
    let captured_space_dir = crate::core::game::spaces::active_game_space_dir();
    let builds_download_plan = should_build_download_plan(mode, prepare_download_plan);
    macro_rules! emit_progress {
        ($event:expr) => {
            send_progress_event(&progress_tx, $event, &operation_id)
        };
    }
    let overall_start = std::time::Instant::now();
    crate::core::utils::profiling::phase("pre-download");
    ensure_logger();
    // The hash pass logs the power state; take the slow first sample off its path.
    tokio::task::spawn_blocking(crate::core::utils::power::recent_sample);
    info!(
        "Starting sync: op={} mode={:?} repo={} path={}",
        operation_id,
        mode,
        sanitize_log_url(&repository_url),
        sanitize_log_path_str(&local_path)
    );
    // DATABASE_URL is set once at startup in main.rs to avoid unsafe env::set_var
    // race conditions in multi-threaded context.

    let mut stage = std::time::Instant::now();

    send_progress_event(
        &progress_tx,
        ProgressEvent::Stage {
            label: "Preparing".into(),
            percent: 0.05,
        },
        &operation_id,
    );

    // Normalize remote URL once so all stages use the same key that matches DB storage (trailing slash)
    let normalized_repo_url =
        crate::core::models::repository::normalize_repository_url(&repository_url);
    let mut summary = PipelineSummary::new(
        operation_id.clone(),
        format!("{:?}", mode),
        &normalized_repo_url,
        overall_start,
    );
    let mut sqlite_perf_guard = SqlitePerfRunGuard::start(
        normalized_repo_url.clone(),
        operation_id.clone(),
        mode,
        overall_start,
    );

    // Surface startup DB maintenance while context creation is blocked.
    if crate::core::tasks::db_turso::db_startup_compaction_active() {
        send_progress_event(
            &progress_tx,
            ProgressEvent::Stage {
                label: "Optimizing database".into(),
                percent: 0.05,
            },
            &operation_id,
        );
    }
    let base_context = tokio::select! {
        result = async {
            crate::core::tasks::db_schema_version::ensure_database_ready_for_updates().await?;
            Ok::<_, String>(create_context_with_recheck_level(RecheckLevel::DEFAULT).await)
        } => match result {
            Ok(context) => context,
            Err(message) => {
                error!("{}", message);
                summary.log_table("failed-database-schema");
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        },
        _ = sync_cancel_requested(&mut cancel_rx) => {
            info!(
                "Sync cancelled while waiting for database availability: op={} repo={}",
                operation_id,
                sanitize_log_url(&repository_url)
            );
            send_progress_event(&progress_tx, ProgressEvent::Cancelled, &operation_id);
            return;
        }
    };
    let context = Arc::new(
        base_context
            .as_ref()
            .clone()
            .with_download_target_queueing(builds_download_plan)
            .with_force_download_targets(mode == SyncMode::Download && force_redownload)
            .with_force_full_downloads(mode == SyncMode::Download && force_full_downloads)
            .with_target_local_path(local_path.clone())
            .with_repository_space_shared_path(repository_space_shared_path.clone())
            .with_repository_space_source(repository_space_source)
            .with_operation_id(operation_id.as_str())
            .with_hash_cancel_rx(cancel_rx.clone())
            .with_verified_hash_record(VerifiedHashRecordUse::for_active_space(
                trust_verified_hashes && mode != SyncMode::RecheckIntegrity && !force_redownload,
            ))
            .with_manifest_cache(ManifestCache::in_space(
                &crate::core::game::spaces::active_game_space_dir(),
            )),
    );
    context
        .hash_evidence
        .set_unattended(!interactive_hash_checks);
    emit_progress!(ProgressEvent::HashEvidence {
        state: context.hash_evidence.clone()
    });
    let mut remote_fresh = mode != SyncMode::QuickCheckOnly;
    macro_rules! emit_progress {
        ($event:expr) => {{
            let event = $event;
            if matches!(event, ProgressEvent::Diff { .. }) && context.hash_evidence.is_incomplete() {
                warn!("Withholding incomplete update diff; preserving prior pending state");
            } else if matches!(event, ProgressEvent::Finished) {
                if context.hash_evidence.is_incomplete() {
                    send_progress_event(&progress_tx, ProgressEvent::Failed("Verification is incomplete. Resolve the reported files or retry saving the result.".into()), &operation_id);
                } else {
                    if mode == SyncMode::Download {
                        context.hash_evidence.clear_repaired_missing_files();
                    }
                    send_progress_event(&progress_tx, ProgressEvent::VerificationBasis {
                        full: mode == SyncMode::RecheckIntegrity,
                        remote_fresh,
                    }, &operation_id);
                    send_progress_event(&progress_tx, event, &operation_id);
                }
            } else {
                send_progress_event(&progress_tx, event, &operation_id);
            }
        }};
    }
    summary.push(StageEntry::new("create_context", stage.elapsed()));
    stage = std::time::Instant::now();

    // `addons.enabled` is the scope signal every later DB-only read uses (quick
    // scan readiness, the repository content-hash rollup, pending updates), and
    // a metadata rebuild is skipped whenever the remote checksum is unchanged.
    // Refresh it from the caller's durable selection so a deselected optional
    // addon cannot keep the repository out of the quick scan fast path forever.
    if let Some(selection) = persisted_addon_selection.as_ref() {
        let selection: HashMap<String, bool> = selection
            .iter()
            .map(|(name, enabled)| (name.to_lowercase(), *enabled))
            .collect();
        crate::core::tasks::addon_enabled_state::persist_repository_addon_enabled_states(
            context.clone(),
            &normalized_repo_url,
            &local_path,
            &selection,
        )
        .await;
    }

    if mode == SyncMode::QuickCheckOnly && !force_redownload {
        let part_less = match load_repository_by_remote_url_and_local_path(
            context.clone(),
            &normalized_repo_url,
            &local_path,
        )
        .await
        {
            Ok(repo) => repository_has_files_but_no_parts(&context.db(), repo.id as i64).await,
            Err(_) => false,
        };
        if part_less {
            emit_progress!(ProgressEvent::Failed(
                "Local check is incomplete. Refresh repository metadata first.".into()
            ));
            summary.log_table("incomplete-local-metadata");
            return;
        }
    }

    if mode == SyncMode::Download && force_redownload {
        // The purge below deletes the local files; never start it unless the
        // remote can actually serve the replacement.
        send_progress_event(
            &progress_tx,
            ProgressEvent::Stage {
                label: "Checking repository connection".into(),
                percent: 0.05,
            },
            &operation_id,
        );
        if let Err(err) =
            ensure_remote_repository_reachable(&context.client, &normalized_repo_url).await
        {
            let message = format!(
                "Force redownload cancelled, local files were not removed: {}",
                err
            );
            error!("{}", message);
            summary.push(StageEntry::new(
                "force_redownload_reachability",
                stage.elapsed(),
            ));
            summary.log_table("failed-force-redownload-reachability");
            emit_progress!(ProgressEvent::Failed(message));
            return;
        }
        summary.push(StageEntry::new(
            "force_redownload_reachability",
            stage.elapsed(),
        ));
        stage = std::time::Instant::now();
        send_progress_event(
            &progress_tx,
            ProgressEvent::Stage {
                label: "Purging local repository".into(),
                percent: 0.06,
            },
            &operation_id,
        );
        match purge_repository_instance(context.clone(), &normalized_repo_url, &local_path).await {
            Ok(()) => {
                summary.push(StageEntry::new("force_redownload_purge", stage.elapsed()));
                stage = std::time::Instant::now();
            }
            Err(err) => {
                let message = format!(
                    "Failed to purge repository before force redownload for repo {}: {}",
                    sanitize_log_url(&normalized_repo_url),
                    err
                );
                error!("{}", message);
                summary.log_table("failed-force-redownload-purge");
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        }
    }

    let mut download_file_ids: HashSet<u64> = HashSet::new();
    let mut download_mod_ids: HashSet<u64> = HashSet::new();
    let mut quick_update_mod_names: HashSet<String> = HashSet::new();
    let mut delta_plan_estimate_refreshed = false;
    // The download-path mod diff. Normally produced by the post-remote quick
    // verify; for a reused confirmation queue it is loaded from the prepared
    // pending-update payload instead.
    let mut mods: Vec<ModDiffSummary> = Vec::new();
    let mut unexpected_by_mod: HashMap<String, Vec<String>> = HashMap::new();
    let mut cached_pending_scope =
        pending_update_mod_scope(context.clone(), &normalized_repo_url).await;
    let changed_kept_addons = if mode == SyncMode::Download && !force_redownload {
        addons_with_changed_kept_files(context.clone(), &normalized_repo_url).await
    } else {
        Some(HashSet::new())
    };
    let local_files_changed = changed_kept_addons
        .as_ref()
        .is_none_or(|addons| !addons.is_empty());
    if let Some(addons) = changed_kept_addons
        .as_ref()
        .filter(|addons| !addons.is_empty())
    {
        emit_progress!(ProgressEvent::LocalDrift {
            addons: addons.iter().cloned().collect()
        });
        info!(
            "Files of {} addon(s) changed on disk since the last check for repo={}; verifying them with the pending addons",
            addons.len(),
            normalized_repo_url
        );
        if let Some(scope) = cached_pending_scope.as_mut() {
            scope.extend(addons.iter().cloned());
        }
    }

    if *cancel_rx.borrow() {
        info!(
            "Sync cancelled before main pipeline: op={} repo={}",
            operation_id,
            sanitize_log_url(&normalized_repo_url)
        );
        send_progress_event(&progress_tx, ProgressEvent::Cancelled, &operation_id);
        return;
    }

    if mode == SyncMode::Download && discard_prepared_queue {
        info!(
            "Prepared download queue discarded for repo={}: the repository folder changed after it was built",
            normalized_repo_url
        );
    }
    let mut reuse_prepared_queue = mode == SyncMode::Download
        && !force_redownload
        && !recent_local_path_reset
        && !discard_prepared_queue
        && !local_files_changed
        && can_reuse_prepared_download_queue(
            context.clone(),
            &normalized_repo_url,
            hash_algorithm_preference,
        )
        .await;
    if reuse_prepared_queue {
        mods = load_pending_update_mods(context.clone(), &normalized_repo_url).await;
        if mods.iter().any(|m| m.needs_update) {
            info!(
                "Reusing confirmation-prepared download queue for repo={} (repository and addon versions unchanged; skipping remote refresh, hash bootstrap and queue rebuild)",
                normalized_repo_url
            );
            emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
            summary.push(StageEntry::new("reuse_prepared_queue", stage.elapsed()));
            stage = std::time::Instant::now();
        } else {
            warn!(
                "Prepared queue payload had no pending updates for repo={}; falling back to full prepare",
                normalized_repo_url
            );
            reuse_prepared_queue = false;
            mods.clear();
        }
    }

    let cached_local_check_ready = !reuse_prepared_queue
        && builds_download_plan
        && super::super::quick_scan::quick_scan_preflight_for_local_check(
            context.clone(),
            &normalized_repo_url,
        )
        .await
        .is_some_and(|preflight| preflight.remote_ready);
    if cached_local_check_ready {
        let quick_verify_start = std::time::Instant::now();
        send_progress_event(
            &progress_tx,
            ProgressEvent::Stage {
                label: "Quick local verify".into(),
                percent: 0.10,
            },
            &operation_id,
        );
        if let Some(scope) = cached_pending_scope.as_ref() {
            info!(
                "Scoping quick local verify to cached pending addons for repo={} addons={}",
                normalized_repo_url,
                scope.len()
            );
        }

        let mut quick_diffs = quick_local_change_diff(
            context.clone(),
            &normalized_repo_url,
            cached_pending_scope.as_ref(),
            Some(&mod_enabled_overrides),
            Some(&progress_tx),
            true,
            quick_verify_already_eligible(cached_pending_scope.as_ref()),
            false,
            None,
        )
        .await;
        if cached_pending_scope.is_some() && !quick_diffs.iter().any(|m| m.needs_update) {
            info!(
                "Scoped quick local verify found no updates for repo={}, falling back to full-repo quick verify",
                normalized_repo_url
            );
            quick_diffs = quick_local_change_diff(
                context.clone(),
                &normalized_repo_url,
                None,
                Some(&mod_enabled_overrides),
                Some(&progress_tx),
                true,
                false,
                false,
                None,
            )
            .await;
        }
        let has_quick_updates = quick_diffs.iter().any(|m| m.needs_update);
        quick_update_mod_names = quick_diffs
            .iter()
            .filter(|m| m.needs_update)
            .map(|m| m.name.to_lowercase())
            .collect();
        persist_pending_updates(context.clone(), &normalized_repo_url, &quick_diffs).await;
        info!(
            "Quick local verify finished in {:.2?} (updates={})",
            quick_verify_start.elapsed(),
            has_quick_updates
        );
        summary.push(
            StageEntry::new("quick_local_verify", quick_verify_start.elapsed())
                .with("mods", quick_diffs.len())
                .with("mods_with_updates", quick_update_mod_names.len())
                .with("scoped", cached_pending_scope.is_some()),
        );

        let (file_ids, _) =
            collect_repo_download_targets(context.clone(), &normalized_repo_url, None).await;
        if file_ids.is_empty() {
            info!(
                "No cached download targets for repo={}, rebuilding from remote recheck",
                normalized_repo_url
            );
        } else {
            info!(
                "Cached targets exist for repo={}; checking current remote metadata before rebuilding the queue",
                normalized_repo_url
            );
        }
    }

    if mode == SyncMode::RecheckIntegrity {
        if *cancel_rx.borrow() {
            emit_progress!(ProgressEvent::Cancelled);
            return;
        }
        let integrity_start = std::time::Instant::now();
        let mut integrity_stage = std::time::Instant::now();
        let cached_tree = Tree::load(context.clone(), &normalized_repo_url).await.ok();
        let cached_metadata_complete =
            super::super::quick_scan::quick_scan_preflight_for_local_check(
                context.clone(),
                &normalized_repo_url,
            )
            .await
            .is_some_and(|result| result.remote_ready);
        let mut offline_tree = None;

        // Phase 1: Full remote metadata fetch
        emit_progress!(ProgressEvent::Stage {
            label: "Fetching repository metadata".into(),
            percent: 0.05,
        });
        let repo_metadata = remote_repository(
            Arc::new(
                context
                    .as_ref()
                    .clone()
                    .with_recheck_level(RecheckLevel::MOD),
            ),
            &normalized_repo_url,
            Some(&local_path),
            Some(&mod_enabled_overrides),
            true, // force_refresh - always fetch remote for integrity recheck
            hash_algorithm_preference,
        )
        .await;
        if let Some(metadata) = &repo_metadata {
            if metadata.accepted_empty {
                emit_progress!(ProgressEvent::EmptyPublication {
                    repository_empty: true,
                    addons: Vec::new()
                });
                persist_pending_updates(context.clone(), &normalized_repo_url, &[]).await;
                emit_progress!(ProgressEvent::Diff { mods: Vec::new() });
                emit_progress!(ProgressEvent::Finished);
                return;
            }
            emit_progress!(ProgressEvent::RepositoryFoxyMode {
                is_foxy: metadata.foxy_mode.is_foxy(),
                app_update_url: metadata.app_update_url.clone(),
            });
        } else {
            remote_fresh = false;
            if cached_tree
                .as_ref()
                .is_none_or(|tree| tree.files.is_empty())
            {
                summary.log_table("failed-offline-metadata");
                emit_progress!(ProgressEvent::Failed(
                    "Integrity check cannot continue offline without accepted file metadata."
                        .into()
                ));
                return;
            }
            if !cached_metadata_complete {
                context.hash_evidence.record_issue(crate::core::tasks::calculate_hashes::HashIssue {
                    file_path: String::new(),
                    kind: crate::core::tasks::calculate_hashes::HashIssueKind::Skipped,
                    detail: Some("Cached file metadata is incomplete. Restore the server connection and refresh before relying on a full integrity verdict.".into()),
                });
            }
            offline_tree = cached_tree;
            emit_progress!(ProgressEvent::Stage {
                label: "Checking integrity against cached metadata; server not checked".into(),
                percent: 0.10
            });
        }
        summary.push(StageEntry::new(
            "remote_metadata_fetch",
            integrity_stage.elapsed(),
        ));
        integrity_stage = std::time::Instant::now();

        // Phase 1.5: Pre-propagate sibling checksums to avoid redundant hashing
        emit_progress!(ProgressEvent::Stage {
            label: "Pre-propagating sibling checksums".into(),
            percent: 0.15,
        });
        pre_propagate_sibling_checksums(context.clone(), &normalized_repo_url).await;
        summary.push(StageEntry::new(
            "pre_propagate_checksums",
            integrity_stage.elapsed(),
        ));
        integrity_stage = std::time::Instant::now();

        // Phase 2: Full local hash recalculation
        emit_progress!(ProgressEvent::Stage {
            label: "Recalculating file hashes".into(),
            percent: 0.20,
        });
        let hash_result = calculate_hashes_with_tree_and_profile_cancellable(
            context.clone(),
            &normalized_repo_url,
            offline_tree,
            Some(&progress_tx),
            hash_io_profile,
            Some(&cancel_rx),
        )
        .await;
        summary.push(StageEntry::new(
            "hash_recalculation",
            integrity_stage.elapsed(),
        ));
        integrity_stage = std::time::Instant::now();
        if matches!(hash_result, HashCalculationResult::Cancelled) {
            info!(
                "Integrity recheck cancelled during hash recalculation for repo={}",
                normalized_repo_url
            );
            summary.log_table("cancelled");
            emit_progress!(ProgressEvent::Cancelled);
            return;
        }
        if matches!(hash_result, HashCalculationResult::Failed)
            || context.hash_evidence.is_incomplete()
        {
            summary.log_table("incomplete-integrity");
            emit_progress!(ProgressEvent::Failed("Verification is incomplete. Resolve the reported files or retry saving the result.".into()));
            return;
        }

        emit_progress!(ProgressEvent::Stage {
            label: "Refreshing content hashes".into(),
            percent: 0.60,
        });
        let _ = refresh_content_hashes_for_repository(context.clone(), &normalized_repo_url, None)
            .await;
        summary.push(StageEntry::new(
            "content_hash_refresh",
            integrity_stage.elapsed(),
        ));
        integrity_stage = std::time::Instant::now();

        emit_progress!(ProgressEvent::Stage {
            label: "Propagating checksums to sibling repositories".into(),
            percent: 0.65,
        });
        let propagated_sibling_urls =
            propagate_checksums_to_siblings(context.clone(), &normalized_repo_url).await;
        if !propagated_sibling_urls.is_empty() {
            emit_progress!(ProgressEvent::SiblingPropagation {
                repo_urls: propagated_sibling_urls,
            });
        }
        summary.push(StageEntry::new(
            "propagate_to_siblings",
            integrity_stage.elapsed(),
        ));
        integrity_stage = std::time::Instant::now();

        info!(
            "Integrity recheck hash recalculation finished in {:.2?}",
            integrity_start.elapsed()
        );

        if *cancel_rx.borrow() {
            emit_progress!(ProgressEvent::Cancelled);
            return;
        }

        // Phase 3: Build update status
        emit_progress!(ProgressEvent::Stage {
            label: "Building update status".into(),
            percent: 0.85,
        });
        let mods = quick_local_change_diff(
            context.clone(),
            &normalized_repo_url,
            None,
            Some(&mod_enabled_overrides),
            Some(&progress_tx),
            false,
            true, // already_eligible: tree hashes + content baseline were just recalculated
            true, // force_fresh_addon_hash: ensure addon content hash reflects current disk state
            None,
        )
        .await;
        emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
        persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
        let mods_with_updates = mods.iter().filter(|m| m.needs_update).count();
        summary.push(
            StageEntry::new("build_update_status", integrity_stage.elapsed())
                .with("mods", mods.len())
                .with("mods_with_updates", mods_with_updates),
        );
        summary.log_table("completed");

        emit_progress!(ProgressEvent::Stage {
            label: "Done".into(),
            percent: 1.0,
        });
        emit_progress!(ProgressEvent::Finished);
        return;
    }

    if mode == SyncMode::QuickCheckOnly {
        let ready = quick_scan_preflight_for_local_check(context.clone(), &normalized_repo_url)
            .await
            .is_some_and(|preflight| preflight.remote_ready);
        if !ready {
            summary.log_table("incomplete-local-metadata");
            emit_progress!(ProgressEvent::Failed(
                "Local check is incomplete. Refresh repository metadata first.".into()
            ));
            return;
        }
        emit_progress!(ProgressEvent::Stage {
            label: "Quick local check".into(),
            percent: 0.20,
        });
        let quick_check_start = std::time::Instant::now();
        let quick_diff_start = std::time::Instant::now();
        let mods = quick_local_change_diff(
            context.clone(),
            &normalized_repo_url,
            None,
            Some(&mod_enabled_overrides),
            Some(&progress_tx),
            true,
            false,
            false,
            None,
        )
        .await;
        if *cancel_rx.borrow() {
            summary.log_table("cancelled");
            emit_progress!(ProgressEvent::Cancelled);
            return;
        }
        let quick_diff_elapsed = quick_diff_start.elapsed();
        let emit_diff_started = std::time::Instant::now();
        emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
        let emit_diff_elapsed = emit_diff_started.elapsed();
        let pending_persist_started = std::time::Instant::now();
        persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
        let pending_persist_elapsed = pending_persist_started.elapsed();
        let quick_check_elapsed = quick_check_start.elapsed();
        let quick_check_compact = format_compact_elapsed_duration(quick_check_elapsed);
        info!("Quick local check finished in {}", quick_check_compact);
        info!(
            "Quick local check finished in {:.2?} (updates={})",
            quick_check_elapsed,
            mods.iter().any(|m| m.needs_update)
        );
        info!(
            "Quick local check breakdown: repo={} total={:.2?} quick_diff={:.2?} emit_diff={:.2?} pending_persist={:.2?} mods={} mods_with_updates={}",
            normalized_repo_url,
            quick_check_elapsed,
            quick_diff_elapsed,
            emit_diff_elapsed,
            pending_persist_elapsed,
            mods.len(),
            mods.iter().filter(|m| m.needs_update).count()
        );
        summary.push(
            StageEntry::new("quick_local_check", quick_check_elapsed)
                .with("mods", mods.len())
                .with(
                    "mods_with_updates",
                    mods.iter().filter(|m| m.needs_update).count(),
                ),
        );
        summary.log_table("completed");
        emit_progress!(ProgressEvent::Stage {
            label: format!("Quick local check finished in {}", quick_check_compact),
            percent: 0.95,
        });
        emit_progress!(ProgressEvent::Stage {
            label: "Done".into(),
            percent: 1.0,
        });
        emit_progress!(ProgressEvent::Finished);
        return;
    }

    // Produce mod-level diff (needs_update + size) scoped to the current repository only
    let emit_diff_overrides = mod_enabled_overrides.clone();
    let emit_diff = |tree: &Tree, mod_filter: Option<&HashSet<u64>>| -> Vec<ModDiffSummary> {
        let mut repo_mod_indices: Vec<usize> = tree
            .repo_nodes
            .iter()
            .flat_map(|repo_node| repo_node.mods.iter().copied())
            .collect();
        repo_mod_indices.sort_unstable();
        repo_mod_indices.dedup();

        let mut mods = Vec::new();
        let mut mod_count = 0usize;
        let mut file_count = 0usize;
        let mut part_count = 0usize;

        for mod_idx in repo_mod_indices {
            let Some(m) = tree.mods.get(mod_idx) else {
                continue;
            };
            let is_enabled = emit_diff_overrides
                .get(&m.name.to_lowercase())
                .copied()
                .unwrap_or(m.enabled);
            if !is_enabled {
                continue;
            }
            if let Some(filter) = mod_filter
                && !filter.contains(&m.id)
            {
                continue;
            }

            let mut files = Vec::new();
            if let Some(node) = tree.mod_nodes.get(mod_idx) {
                for &file_idx in &node.files {
                    if let Some(f) = tree.files.get(file_idx) {
                        file_count += 1;
                        let mut changed_parts = 0usize;
                        if let Some(fnode) = tree.file_nodes.get(file_idx) {
                            part_count += fnode.parts.len();
                            for &part_idx in &fnode.parts {
                                if let Some(p) = tree.parts.get(part_idx)
                                    && p.local_checksum != p.remote_checksum
                                {
                                    changed_parts += 1;
                                }
                            }
                        }
                        let file_needs_update =
                            f.local_checksum != f.remote_checksum || changed_parts > 0;
                        if file_needs_update {
                            files.push(FileDiffSummary {
                                name: f.name.clone(),
                                needs_update: true,
                                total_bytes: f.length,
                                changed_parts,
                                change_kind: if f.local_checksum.is_empty() {
                                    FileDiffKind::Added
                                } else {
                                    FileDiffKind::Modified
                                },
                            });
                        }
                    }
                }
            }

            let total_bytes: u64 = files.iter().map(|f| f.total_bytes).sum();
            let needs_update = !files.is_empty() || m.local_checksum != m.remote_checksum;
            if needs_update {
                info!(
                    "Mod mismatch detected after recheck: repo={} mod={} local_checksum={} remote_checksum={} mismatched_files={} total_file_bytes={}",
                    normalized_repo_url,
                    m.name,
                    m.local_checksum,
                    m.remote_checksum,
                    files.len(),
                    total_bytes
                );
            }
            mods.push(ModDiffSummary {
                name: m.name.clone(),
                needs_update,
                total_bytes,
                files,
            });
            mod_count += 1;
        }

        emit_progress!(ProgressEvent::Diff { mods: mods.clone() });

        info!(
            "Recheck stats: mods={}, files={}, parts={}, elapsed_total={:.2?}",
            mod_count,
            file_count,
            part_count,
            overall_start.elapsed(),
        );

        mods
    };

    // Ensure download queues are clean for this repository run. Ordinary
    // check-only modes suppress target creation; confirmation preflight is the
    // explicit exception and leaves its freshly rebuilt queue for review.
    // When reusing a confirmation-prepared queue, this is exactly the queue we
    // intend to execute, so it must NOT be truncated here.
    if !reuse_prepared_queue {
        if let Err(e) = truncate_all_download_tables(context.clone()).await {
            warn!("Failed to clear download queue before sync: {}", e);
        } else {
            info!("Cleared download queue before sync");
        }
    }

    // Keep download path incremental: remote refresh + quick diff + targeted hash updates only.

    if *cancel_rx.borrow() {
        info!(
            "Sync cancelled before remote recheck for repo={}",
            normalized_repo_url
        );
        emit_progress!(ProgressEvent::Cancelled);
        return;
    }

    // Reuse has already validated fresh repository and addon indexes.
    let mut remote_recheck_elapsed = None;
    let repo_metadata = if reuse_prepared_queue {
        None
    } else {
        let recheck_start = std::time::Instant::now();
        let remote_metadata_queues_download_targets =
            should_queue_download_targets_during_remote_metadata(mode, force_redownload);
        let reapplied_addons = if builds_download_plan || force_redownload {
            HashSet::new()
        } else {
            let mut addons = recheck_reapplied_addons(
                &load_pending_update_mods(context.clone(), &normalized_repo_url).await,
            );
            // Also re-apply enabled addons whose stored checksums still
            // disagree after `pending_updates` was cleared on an app update.
            if let Ok(db_pending) =
                pending_remote_addon_scope(context.clone(), &normalized_repo_url).await
            {
                addons.extend(db_pending);
            }
            addons
        };
        let remote_refresh_context = if builds_download_plan
            && !force_redownload
            && !quick_update_mod_names.is_empty()
        {
            info!(
                "Scoping any needed remote metadata refresh to {} pending addons during download queue rebuild",
                quick_update_mod_names.len()
            );
            Arc::new(
                context
                    .as_ref()
                    .clone()
                    .with_forced_mod_refreshes(quick_update_mod_names.clone())
                    .with_download_target_queueing(remote_metadata_queues_download_targets),
            )
        } else if !reapplied_addons.is_empty() {
            info!(
                "Re-applying the manifests of {} addons with a saved pending update for repo={}",
                reapplied_addons.len(),
                normalized_repo_url
            );
            Arc::new(
                context
                    .as_ref()
                    .clone()
                    .with_reapplied_mod_manifests(reapplied_addons)
                    .with_download_target_queueing(remote_metadata_queues_download_targets),
            )
        } else {
            let refresh_context = context
                .as_ref()
                .clone()
                .with_download_target_queueing(remote_metadata_queues_download_targets);
            let refresh_context = if force_redownload {
                refresh_context.with_recheck_level(RecheckLevel::MOD)
            } else {
                refresh_context
            };
            Arc::new(refresh_context)
        };

        // A++ (after_turso_regression_analysis7.md): on a force-redownload, let the
        // per-mod part insert buffer its brand-new rows for one background INSERT
        // overlapped with the download instead of writing the 66k rows inline on the
        // critical path. The flag is an `Arc<AtomicBool>` shared across context
        // clones, so the per-mod fan-out spawned inside `remote_repository` sees it.
        let defer_remote_metadata_part_inserts =
            should_defer_remote_metadata_part_inserts(mode, force_redownload);
        info!(
            "Remote metadata refresh options: mode={:?} builds_download_plan={} force_redownload={} queue_download_targets={} defer_part_inserts={}",
            mode,
            builds_download_plan,
            force_redownload,
            remote_metadata_queues_download_targets,
            force_redownload || defer_remote_metadata_part_inserts
        );
        if force_redownload || defer_remote_metadata_part_inserts {
            context.set_defer_part_inserts(true);
        }
        context.clear_transient_metadata_failure();
        let repo_metadata = remote_repository(
            remote_refresh_context,
            &normalized_repo_url,
            Some(&local_path),
            Some(&mod_enabled_overrides),
            force_redownload,
            hash_algorithm_preference,
        )
        .await;
        let recheck_elapsed = recheck_start.elapsed();
        remote_recheck_elapsed = Some(recheck_elapsed);
        info!(
            "Remote data recheck finished in {}",
            format_compact_elapsed_duration(recheck_elapsed)
        );
        info!("Recheck finished in {:.2?}", recheck_elapsed);
        summary.push(StageEntry::new("remote_repository", stage.elapsed()));
        stage = std::time::Instant::now();
        // Every `None` here is a real failure (manifest fetch, manifest parse,
        // repository upsert, unset local path), never a benign no-op. Continuing
        // would run the rest of the pipeline against a repository that has no
        // rows, find nothing to update, and report the sync as clean.
        let Some(repo_metadata) = repo_metadata else {
            let message = format!(
                "Could not load remote repository metadata for {}; the sync cannot tell whether updates are pending",
                sanitize_log_url(&normalized_repo_url)
            );
            error!("{}", message);
            summary.log_table("failed-remote-metadata");
            if context.has_transient_metadata_failure() && !*cancel_rx.borrow() {
                emit_progress!(ProgressEvent::RetryableDownloadFailure);
            }
            emit_progress!(ProgressEvent::Failed(message));
            return;
        };
        Some(repo_metadata)
    };

    if *cancel_rx.borrow() {
        info!(
            "Sync cancelled after remote metadata refresh for repo={}",
            normalized_repo_url
        );
        summary.log_table("cancelled");
        emit_progress!(ProgressEvent::Cancelled);
        return;
    }

    if let Some(metadata) = &repo_metadata {
        if metadata.accepted_empty {
            emit_progress!(ProgressEvent::EmptyPublication {
                repository_empty: true,
                addons: Vec::new()
            });
            persist_pending_updates(context.clone(), &normalized_repo_url, &[]).await;
            emit_progress!(ProgressEvent::Diff { mods: Vec::new() });
            emit_progress!(ProgressEvent::Finished);
            return;
        }
        info!(
            "Remote repository gate result: repo={} skipped_clean={} remote_graph_complete={} remote_graph_fetched={}",
            normalized_repo_url,
            metadata.skipped,
            metadata.remote_graph_complete,
            metadata.remote_graph_fetched
        );
        emit_progress!(ProgressEvent::RepositoryFoxyMode {
            is_foxy: metadata.foxy_mode.is_foxy(),
            app_update_url: metadata.app_update_url.clone(),
        });
    }
    let (_, empty_addons) = match super::super::check_contracts::accepted_empty_scope(
        &context,
        &normalized_repo_url,
        &local_path,
    ) {
        Ok(scope) => scope,
        Err(message) => {
            emit_progress!(ProgressEvent::Failed(message));
            return;
        }
    };
    if !empty_addons.is_empty() {
        emit_progress!(ProgressEvent::EmptyPublication {
            repository_empty: false,
            addons: empty_addons.iter().cloned().collect()
        });
        for name in empty_addons {
            mod_enabled_overrides.insert(name, false);
        }
    }

    if !reuse_prepared_queue && (builds_download_plan || cached_pending_scope.is_some()) {
        match pending_remote_addon_scope(context.clone(), &normalized_repo_url).await {
            Ok(remote_scope) => {
                let scope = if builds_download_plan {
                    Some(&mut quick_update_mod_names)
                } else {
                    cached_pending_scope.as_mut()
                };
                if let Some(scope) = scope {
                    let previous_count = scope.len();
                    scope.extend(remote_scope);
                    if scope.len() > previous_count {
                        info!(
                            "Expanded pending addon scope after remote refresh: previous={} current={}",
                            previous_count,
                            scope.len()
                        );
                    }
                }
            }
            Err(error) => {
                let message = format!(
                    "Could not determine pending addons after remote refresh: {}",
                    error
                );
                summary.log_table("failed-remote-scope");
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        }
    }

    let recheck_completed_label = if mode == SyncMode::RemoteRefreshOnly {
        remote_recheck_elapsed
            .map(|elapsed| {
                format!(
                    "Remote data recheck finished in {}",
                    format_compact_elapsed_duration(elapsed)
                )
            })
            .unwrap_or_else(|| "Remote data recheck finished".into())
    } else {
        "Recheck completed".into()
    };
    emit_progress!(ProgressEvent::Stage {
        label: recheck_completed_label,
        percent: 0.25,
    });

    // When the repository is already complete (has linked addons, remote state,
    // and non-empty checksums), we can skip the expensive Tree::load + hash
    // bootstrap check and go straight to the quick scan with `already_eligible`.
    // Reusing the prepared queue means the tree is already as initialized as the
    // preflight left it; treat the repo as complete so the bootstrap pass is skipped.
    let repo_already_complete = reuse_prepared_queue
        || repo_metadata
            .as_ref()
            .is_some_and(|m| m.repository_complete);

    // Pre-propagate checksums from sibling repositories that share the same local
    // file paths. This lets the hashing phase skip files that were already hashed
    // by a previously-synced sibling, saving significant I/O and CPU time.
    // Note: remote_repository() also calls pre-propagation for the first-sync case
    // (empty checksums), but the metadata rebuild may have created new records since
    // then. This call covers those; the early bail-out makes it cheap when redundant.
    if !reuse_prepared_queue {
        emit_progress!(ProgressEvent::Stage {
            label: "Pre-propagating sibling checksums".into(),
            percent: 0.27,
        });
        pre_propagate_sibling_checksums(context.clone(), &normalized_repo_url).await;
    }

    // First run after fresh remote metadata can have empty local tree checksums.
    // Initialize them once so subsequent quick checks can rely on persisted tree state.
    // Load the tree once and reuse it for both the check and the hashing phase,
    // avoiding redundant 622K-row subfiles queries.
    // When the repo is already complete, skip this entirely - tree hashes are already
    // initialized and the quick scan preflight would just confirm that.
    let mut full_tree_hash_bootstrap = false;
    let mut targeted_tree_hash_init = false;
    let mut targeted_init_hashed_file_ids: HashSet<u64> = HashSet::new();
    let mut targeted_init_baseline_file_ids: HashSet<u64> = HashSet::new();
    let mut bootstrap_tree_for_content_hash: Option<Tree> = None;
    let scoped_tree_bootstrap = scopes_tree_bootstrap(
        builds_download_plan,
        !quick_update_mod_names.is_empty(),
        context.deferred_part_count() > 0 && context.deferred_part_inserts_are_fresh_load(),
    );
    summary.push(StageEntry::new("bootstrap_prepare", stage.elapsed()));
    stage = std::time::Instant::now();
    let bootstrap_tree_result =
        if should_load_bootstrap_tree(repo_already_complete, force_redownload, mode) {
            if scoped_tree_bootstrap {
                Tree::load_for_mod_names(
                    context.clone(),
                    &normalized_repo_url,
                    &quick_update_mod_names,
                )
                .await
            } else {
                Tree::load(context.clone(), &normalized_repo_url).await
            }
        } else {
            Ok(Tree::default())
        };
    summary.push(StageEntry::new("bootstrap_tree_load", stage.elapsed()));
    stage = std::time::Instant::now();
    if !repo_already_complete && let Ok(mut tree) = bootstrap_tree_result {
        if local_path_mismatch_guard_applies(mode) {
            let repo_label = tree
                .repositories
                .first()
                .map(|repo| repo.name.as_str())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(&normalized_repo_url);
            let availability = summarize_local_path_availability(&tree);
            log_local_path_availability(repo_label, &availability);
            if suspect_local_path_mismatch(&availability) {
                let message = format_local_path_mismatch_message(repo_label, &availability);
                error!("{message}");
                summary.push(
                    StageEntry::new("local_path_preflight", stage.elapsed())
                        .with("root_exists", availability.root_exists)
                        .with("expected_addons", availability.expected_addons)
                        .with("existing_addons", availability.existing_addons)
                        .with("missing_addon_dirs", availability.missing_addon_dirs)
                        .with("expected_files", availability.expected_files)
                        .with("existing_files", availability.existing_files)
                        .with("missing_files", availability.missing_files),
                );
                summary.log_table("failed-local-path-mismatch");
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        }

        summary.push(StageEntry::new("local_path_preflight", stage.elapsed()));
        stage = std::time::Instant::now();
        if force_redownload {
            // a#7 Step 1 / §3: skip the local tree-hash baseline init on a
            // force-redownload. Every file re-downloads unconditionally and
            // `force_redownload_hash_invalidate` clears all local checksums, so any
            // baseline we hash here is discarded and recomputed during the download.
            // On a missing baseline (after a schema wipe or first sync over a
            // pre-populated dir) this branch otherwise hashes all on-disk files
            // (~13.5s on a 1500-file repository) purely to throw the result away.
            info!(
                "Skipping tree hash bootstrap for force-redownload repo={} (baseline discarded; rehashed during download)",
                normalized_repo_url
            );
            summary.push(
                StageEntry::new("tree_hash_bootstrap", stage.elapsed())
                    .with("type", "skipped")
                    .with("reason", "force_redownload"),
            );
            stage = std::time::Instant::now();
        } else if tree_local_checksums_baseline_missing(&tree) {
            info!(
                "Local tree hash baseline is empty for repo {}, running full tree hash initialization",
                normalized_repo_url
            );
            emit_progress!(ProgressEvent::Stage {
                label: "Initializing local tree hashes".into(),
                percent: 0.30,
            });
            let bootstrap_tree = if scoped_tree_bootstrap {
                let file_ids = tree.files.iter().map(|file| file.id).collect();
                let _ = calculate_hashes_for_files_with_profile(
                    context.clone(),
                    &normalized_repo_url,
                    &file_ids,
                    Some(&progress_tx),
                    false,
                    hash_io_profile,
                    Some(&cancel_rx),
                )
                .await;
                if *cancel_rx.borrow() {
                    info!(
                        "Sync cancelled during scoped full tree hash bootstrap for repo={}",
                        normalized_repo_url
                    );
                    summary.push(
                        StageEntry::new("tree_hash_bootstrap", stage.elapsed())
                            .with("type", "scoped")
                            .with("cancelled", true),
                    );
                    summary.log_table("cancelled");
                    emit_progress!(ProgressEvent::Cancelled);
                    return;
                }
                // Every addon row, not only the pending ones, so the content
                // refresh can roll the repository baseline up; without it the
                // next quick scan re-samples every file to rebuild it.
                Tree::load_for_files(context.clone(), &normalized_repo_url, &file_ids)
                    .await
                    .ok()
            } else {
                match calculate_hashes_with_tree_and_profile_cancellable(
                    context.clone(),
                    &normalized_repo_url,
                    Some(tree),
                    Some(&progress_tx),
                    hash_io_profile,
                    Some(&cancel_rx),
                )
                .await
                {
                    HashCalculationResult::Completed(tree) => Some(*tree),
                    HashCalculationResult::Cancelled => {
                        info!(
                            "Sync cancelled during full tree hash bootstrap for repo={}",
                            normalized_repo_url
                        );
                        summary.push(
                            StageEntry::new("tree_hash_bootstrap", stage.elapsed())
                                .with("type", "full")
                                .with("cancelled", true),
                        );
                        summary.log_table("cancelled");
                        emit_progress!(ProgressEvent::Cancelled);
                        return;
                    }
                    HashCalculationResult::Failed => None,
                }
            };
            full_tree_hash_bootstrap = true;
            summary
                .push(StageEntry::new("tree_hash_bootstrap", stage.elapsed()).with("type", "full"));
            stage = std::time::Instant::now();
            // Reuse the computed tree for content-hash refresh to avoid a redundant Tree::load
            bootstrap_tree_for_content_hash = bootstrap_tree;
        } else if tree_local_checksums_missing(&tree) {
            let missing_file_ids = collect_hashable_files_with_missing_local_tree_hashes(&tree);
            if missing_file_ids.is_empty() {
                info!(
                    "Local tree hashes are partially missing for repo {}, but every unhashed file is absent on disk; nothing to initialize",
                    normalized_repo_url
                );
            } else {
                info!(
                    "Local tree hashes are partially missing for repo {}, running targeted tree hash initialization for {} files",
                    normalized_repo_url,
                    missing_file_ids.len()
                );
                emit_progress!(ProgressEvent::Stage {
                    label: format!(
                        "Initializing missing tree hashes ({})",
                        missing_file_ids.len()
                    ),
                    percent: 0.30,
                });
                let targeted_init_processed_file_ids: HashSet<u64>;
                if scoped_tree_bootstrap {
                    let scoped_file_ids: HashSet<u64> =
                        tree.files.iter().map(|file| file.id).collect();
                    let hashed = calculate_hashes_for_files_with_profile(
                        context.clone(),
                        &normalized_repo_url,
                        &missing_file_ids,
                        Some(&progress_tx),
                        false,
                        hash_io_profile,
                        Some(&cancel_rx),
                    )
                    .await;
                    targeted_init_hashed_file_ids.extend(hashed.processed_file_ids.iter());
                    targeted_init_processed_file_ids = hashed.processed_file_ids;
                    if *cancel_rx.borrow() {
                        info!(
                            "Sync cancelled during scoped targeted tree hash bootstrap for repo={}",
                            normalized_repo_url
                        );
                        summary.push(
                            StageEntry::new("tree_hash_bootstrap", stage.elapsed())
                                .with("type", "targeted")
                                .with("cancelled", true),
                        );
                        summary.log_table("cancelled");
                        emit_progress!(ProgressEvent::Cancelled);
                        return;
                    }
                    if let Ok(refreshed_tree) = Tree::load_for_files(
                        context.clone(),
                        &normalized_repo_url,
                        &scoped_file_ids,
                    )
                    .await
                    {
                        tree = refreshed_tree;
                    }
                } else {
                    let hashed = calculate_hashes_for_files_in_tree_with_profile(
                        context.clone(),
                        &mut tree,
                        &missing_file_ids,
                        Some(&progress_tx),
                        false,
                        hash_io_profile,
                        Some(&cancel_rx),
                    )
                    .await;
                    targeted_init_hashed_file_ids.extend(hashed.processed_file_ids.iter());
                    targeted_init_processed_file_ids = hashed.processed_file_ids;
                    if *cancel_rx.borrow() {
                        info!(
                            "Sync cancelled during targeted tree hash bootstrap for repo={}",
                            normalized_repo_url
                        );
                        summary.push(
                            StageEntry::new("tree_hash_bootstrap", stage.elapsed())
                                .with("type", "targeted")
                                .with("cancelled", true),
                        );
                        summary.log_table("cancelled");
                        emit_progress!(ProgressEvent::Cancelled);
                        return;
                    }
                }
                targeted_tree_hash_init = true;
                targeted_init_baseline_file_ids = collect_targeted_init_content_baseline_files(
                    &tree,
                    &missing_file_ids,
                    &targeted_init_processed_file_ids,
                );
                let skipped_without_baseline = targeted_init_baseline_file_ids
                    .len()
                    .saturating_sub(targeted_init_processed_file_ids.len());
                if skipped_without_baseline > 0 {
                    info!(
                        "Targeted tree hash init skipped {} sibling-synced files without a content-hash baseline for repo {}; including them in the baseline refresh",
                        skipped_without_baseline, normalized_repo_url
                    );
                }
                summary.push(
                    StageEntry::new("tree_hash_bootstrap", stage.elapsed())
                        .with("type", "targeted")
                        .with("files", missing_file_ids.len())
                        .with("skipped_without_baseline", skipped_without_baseline),
                );
                stage = std::time::Instant::now();
                bootstrap_tree_for_content_hash = Some(tree);
            }
        }
    }

    // A rebuild that deferred its part rows relies on the hash bootstrap to
    // persist them. Every path that skips hashing (repository already complete,
    // nothing hashable on disk, no local files yet) would otherwise leave the
    // manifest parts in memory only, and the next process would see files with
    // no parts. The force-redownload path flushes them itself at download start.
    if !force_redownload
        && context.deferred_part_count() > 0
        && context.deferred_part_inserts_are_fresh_load()
    {
        let stage_started = std::time::Instant::now();
        let rows = context.deferred_part_count();
        info!(
            "Persisting {} deferred manifest parts for repo {} after tree hash bootstrap",
            rows, normalized_repo_url
        );
        context.set_defer_part_inserts(false);
        if !flush_deferred_part_inserts(context.clone()).await {
            error!(
                "Failed to persist deferred manifest parts for repo {}; the next sync will rebuild the remote metadata",
                normalized_repo_url
            );
        }
        summary.push(
            StageEntry::new("deferred_parts_flush", stage_started.elapsed()).with("rows", rows),
        );
        stage = std::time::Instant::now();
    }

    // Refresh the content-hash baseline after a tree hash initialization so
    // the quick scan finds it present. A targeted init refreshes the files it
    // hashed plus any it skipped as sibling-synced without a baseline (and
    // their addons); the one-time full baseline refreshes all.
    if targeted_tree_hash_init && !targeted_init_baseline_file_ids.is_empty() {
        let stage_started = std::time::Instant::now();
        match bootstrap_tree_for_content_hash.take() {
            Some(tree) => {
                let _ = refresh_content_hashes_for_tree_files(
                    context.clone(),
                    &normalized_repo_url,
                    &tree,
                    &targeted_init_baseline_file_ids,
                )
                .await;
            }
            None => {
                let _ = refresh_content_hashes_for_file_ids(
                    context.clone(),
                    &normalized_repo_url,
                    &targeted_init_baseline_file_ids,
                )
                .await;
            }
        }
        summary.push(
            StageEntry::new("content_hash_refresh", stage_started.elapsed())
                .with("scope", "targeted")
                .with("files", targeted_init_baseline_file_ids.len()),
        );
        stage = std::time::Instant::now();
    }

    if full_tree_hash_bootstrap {
        let stage_started = std::time::Instant::now();
        if scoped_tree_bootstrap {
            if let Some(tree) = bootstrap_tree_for_content_hash.take() {
                let file_ids: HashSet<u64> = tree.files.iter().map(|file| file.id).collect();
                let _ = refresh_content_hashes_for_tree_files(
                    context.clone(),
                    &normalized_repo_url,
                    &tree,
                    &file_ids,
                )
                .await;
            }
        } else {
            let _ = refresh_content_hashes_for_repository(
                context.clone(),
                &normalized_repo_url,
                bootstrap_tree_for_content_hash.take(),
            )
            .await;
        }
        summary.push(
            StageEntry::new("content_hash_refresh", stage_started.elapsed()).with("scope", "full"),
        );
        stage = std::time::Instant::now();
    }

    if !builds_download_plan
        && (mode == SyncMode::RecheckOnly || mode == SyncMode::RemoteRefreshOnly)
        && full_tree_hash_bootstrap
    {
        info!(
            "Full tree hash bootstrap completed for repo={}; running post-bootstrap quick verify to build delta-aware pending updates",
            normalized_repo_url
        );
        let quick_post_bootstrap_started = Instant::now();
        if let Some(scope) = cached_pending_scope.as_ref() {
            info!(
                "Scoping post-bootstrap quick verify to cached pending addons for repo={} addons={}",
                normalized_repo_url,
                scope.len()
            );
        }
        let mut mods = quick_local_change_diff_with_prehashed(
            context.clone(),
            &normalized_repo_url,
            cached_pending_scope.as_ref(),
            Some(&mod_enabled_overrides),
            Some(&progress_tx),
            false,
            true, // already_eligible: tree hashes + content baseline were just initialized
            false,
            None,
            PreHashedFiles::All,
        )
        .await;
        let mut has_bootstrap_updates = mods.iter().any(|m| m.needs_update);
        if should_refresh_delta_plan_after_quick_verify(
            builds_download_plan,
            has_bootstrap_updates,
            delta_plan_estimate_refreshed,
        ) {
            emit_progress!(ProgressEvent::Stage {
                label: "Preparing delta estimate".into(),
                percent: 0.82,
            });
            let pending_mod_names: HashSet<String> = mods
                .iter()
                .filter(|m| m.needs_update)
                .map(|m| m.name.to_lowercase())
                .collect();
            let estimate_started = Instant::now();
            let refreshed_files = refresh_patch_plan_metadata_for_pending_updates(
                context.clone(),
                &normalized_repo_url,
                Some(&pending_mod_names),
            )
            .await;
            delta_plan_estimate_refreshed = refreshed_files > 0;
            summary.push(
                StageEntry::new("delta_plan_refresh", estimate_started.elapsed())
                    .with("files_considered", refreshed_files)
                    .with("mods", pending_mod_names.len()),
            );
        }
        if delta_plan_estimate_refreshed
            && let Some(adjusted_mods) = apply_patch_plan_estimates_to_pending_updates(
                context.clone(),
                &normalized_repo_url,
                &mods,
            )
            .await
        {
            mods = adjusted_mods;
        }
        has_bootstrap_updates = mods.iter().any(|m| m.needs_update);
        emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
        persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
        info!(
            "Post-bootstrap quick verify finished in {:.2?} (updates={})",
            quick_post_bootstrap_started.elapsed(),
            has_bootstrap_updates
        );
        if !has_bootstrap_updates
            && let Ok(rows_affected) =
                reconcile_target_repository_local_checksum(context.clone(), &normalized_repo_url)
                    .await
            && rows_affected > 0
        {
            info!(
                "Reconciled stale repo-level checksum for {} after bootstrap",
                normalized_repo_url
            );
        }
        let stage_name = if mode == SyncMode::RemoteRefreshOnly {
            "remote_refresh_only_total"
        } else {
            "recheck_only_total"
        };
        summary.push(StageEntry::new(stage_name, overall_start.elapsed()));
        summary.log_table("early-exit-bootstrap");
        emit_progress!(ProgressEvent::Finished);
        return;
    }

    // After remote metadata refresh creates/updates DB entries, run a local quick verification
    // against disk so recheck reflects actual local state and avoids false redownload prompts.
    let quick_post_remote_start = std::time::Instant::now();
    // Reusing the prepared queue keeps the prepared `mods` payload; re-running the
    // quick verify here would re-hash and overwrite it for no benefit.
    if !reuse_prepared_queue {
        if force_redownload {
            // a#7 Step 3b: on a force-redownload the verdict is trivially "everything
            // updates" and the actual queue is driven by `download_target_file` (built
            // in remote_repository), not by this diff. The `mods` payload here is only
            // cosmetic (UI diff + pending_updates) and is overwritten from the hashed
            // tree post-download. So skip the local-disk hashing + `subfiles` tree read
            // (the last pre-download `subfiles` reader, ~5.8s of wasted work) and
            // synthesize the payload directly from the freshly persisted download
            // targets. This also removes the only pre-download dependency on persisted
            // parts, which is what lets the part insert be deferred (A++).
            match fetch_all_download_targets_with_mod_and_name(context.clone()).await {
                Ok(targets) => {
                    let mut adjusted_mods = build_download_estimate_diffs(&targets);
                    super::super::quick_scan::preserve_removed_file_diffs(
                        &mods,
                        &mut adjusted_mods,
                    );
                    mods = adjusted_mods;
                }
                Err(err) => {
                    warn!(
                        "Force-redownload diff synthesis could not load download targets for repo={}: {}",
                        normalized_repo_url, err
                    );
                }
            }
        } else {
            let quick_verify_mod_filter = if builds_download_plan
                && !quick_update_mod_names.is_empty()
            {
                Some(&quick_update_mod_names)
            } else if !builds_download_plan {
                if let Some(scope) = cached_pending_scope.as_ref() {
                    info!(
                        "Scoping post-remote quick verify to cached pending addons for repo={} addons={}",
                        normalized_repo_url,
                        scope.len()
                    );
                }
                cached_pending_scope.as_ref()
            } else {
                None
            };
            let pre_hashed = if full_tree_hash_bootstrap {
                PreHashedFiles::All
            } else if targeted_init_hashed_file_ids.is_empty() {
                PreHashedFiles::None
            } else {
                PreHashedFiles::Files(&targeted_init_hashed_file_ids)
            };
            mods = quick_local_change_diff_with_prehashed(
                context.clone(),
                &normalized_repo_url,
                quick_verify_mod_filter,
                Some(&mod_enabled_overrides),
                Some(&progress_tx),
                !builds_download_plan,
                targeted_tree_hash_init || repo_already_complete, // skip bootstrap if tree is initialized or repo is already complete
                false,
                None,
                pre_hashed,
            )
            .await;
        }
    }
    let has_pending_updates = mods.iter().any(|m| m.needs_update);
    if should_refresh_delta_plan_after_quick_verify(
        builds_download_plan,
        has_pending_updates,
        delta_plan_estimate_refreshed,
    ) {
        emit_progress!(ProgressEvent::Stage {
            label: "Preparing delta estimate".into(),
            percent: 0.82,
        });
        let pending_mod_names: HashSet<String> = mods
            .iter()
            .filter(|m| m.needs_update)
            .map(|m| m.name.to_lowercase())
            .collect();
        let estimate_started = Instant::now();
        let refreshed_files = refresh_patch_plan_metadata_for_pending_updates(
            context.clone(),
            &normalized_repo_url,
            Some(&pending_mod_names),
        )
        .await;
        delta_plan_estimate_refreshed = refreshed_files > 0;
        summary.push(
            StageEntry::new("delta_plan_refresh", estimate_started.elapsed())
                .with("files_considered", refreshed_files)
                .with("mods", pending_mod_names.len()),
        );
    }
    if delta_plan_estimate_refreshed
        && let Some(adjusted_mods) = apply_patch_plan_estimates_to_pending_updates(
            context.clone(),
            &normalized_repo_url,
            &mods,
        )
        .await
    {
        mods = adjusted_mods;
    }
    emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
    persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
    let has_pending_updates = mods.iter().any(|m| m.needs_update);
    let post_remote_elapsed = quick_post_remote_start.elapsed();
    info!(
        "Quick local check finished in {}",
        format_compact_elapsed_duration(post_remote_elapsed)
    );
    info!(
        "Post-remote quick verify finished in {:.2?} (updates={})",
        post_remote_elapsed, has_pending_updates
    );

    // Reconcile stale repo-level checksum: when the quick scan confirms all addons
    // are up-to-date, ensure the repository's local_checksum equals remote_checksum.
    // This can drift when hash recomputation updates file/mod checksums but does not
    // roll up to the repository level, causing the fast-path early exit to miss on
    // every subsequent startup.
    if !has_pending_updates {
        match reconcile_target_repository_local_checksum(context.clone(), &normalized_repo_url)
            .await
        {
            Ok(rows_affected) if rows_affected > 0 => {
                info!(
                    "Reconciled stale repo-level checksum for {} (set local = remote)",
                    normalized_repo_url
                );
            }
            Err(err) => {
                warn!(
                    "Failed to reconcile repo-level checksum for {}: {}",
                    normalized_repo_url, err
                );
            }
            _ => {}
        }
    }

    summary.push(
        StageEntry::new("post_remote_quick_verify", stage.elapsed())
            .with("mods_checked", mods.len())
            .with(
                "mods_with_updates",
                mods.iter().filter(|m| m.needs_update).count(),
            ),
    );
    stage = std::time::Instant::now();

    let mut cleanup_mod_names: HashSet<String> = HashSet::new();
    if builds_download_plan {
        let pending_mod_names: HashSet<String> = mods
            .iter()
            .filter(|m| m.needs_update)
            .map(|m| m.name.to_lowercase())
            .collect();
        cleanup_mod_names = collect_cleanup_scope_mods(
            &context,
            &normalized_repo_url,
            &pending_mod_names,
            force_redownload,
            &mod_enabled_overrides,
        )
        .await;
        if prepare_download_plan && !cleanup_mod_names.is_empty() {
            match prepare_plan_cleanup_and_diff(
                &context,
                &normalized_repo_url,
                &repository_space_members,
                &cleanup_mod_names,
                &mod_enabled_overrides,
                &progress_tx,
                &operation_id,
                &mut mods,
            )
            .await
            {
                Ok(unexpected) => unexpected_by_mod = unexpected,
                Err((message, table_tag)) => {
                    summary.log_table(table_tag);
                    emit_progress!(ProgressEvent::Failed(message));
                    return;
                }
            }
        }

        // Path/layout guards and the patch-plan queue rebuild already ran during
        // the confirmation preflight; reusing its queue skips them. A force
        // redownload must still rebuild the queue even when quick verify found no
        // pending updates, so only the guards stay scoped to non-empty pending
        // mods.
        if !reuse_prepared_queue && (force_redownload || !pending_mod_names.is_empty()) {
            stage = std::time::Instant::now();
            if !pending_mod_names.is_empty()
                && let Some(missing_summary) = collect_missing_addon_path_summary(
                    context.clone(),
                    &normalized_repo_url,
                    &mod_enabled_overrides,
                )
                .await
            {
                if missing_summary.missing_addons > 0 {
                    let samples = missing_summary
                        .sample_paths
                        .iter()
                        .filter(|path| !path.is_empty())
                        .map(|path| sanitize_log_path_str(path))
                        .collect::<Vec<_>>()
                        .join("; ");
                    info!(
                        "Pre-download addon path check: repo={} root={} enabled_addons={} missing_or_not_dir={} samples=[{}]",
                        normalized_repo_url,
                        sanitize_log_path_str(&local_path),
                        missing_summary.enabled_addons,
                        missing_summary.missing_addons,
                        samples
                    );
                    // In-depth on-disk layout snapshot before a download that
                    // would (re)fetch whole addons, so the actual paths/contents
                    // are captured whether the redownload proceeds or is blocked
                    // by the suspect guard below.
                    log_addon_path_disk_state(
                        &normalized_repo_url,
                        &local_path,
                        &missing_summary.sample_paths,
                    );
                }

                if suspect_full_redownload_guard_applies(
                    &missing_summary,
                    recent_local_path_reset,
                    repo_already_complete,
                    allow_suspect_full_redownload,
                ) {
                    let message =
                        format_suspect_full_redownload_message(&local_path, &missing_summary);
                    error!("{}", message);
                    summary.push(
                        StageEntry::new("suspect_full_redownload_guard", stage.elapsed())
                            .with("enabled_addons", missing_summary.enabled_addons)
                            .with("missing_addons", missing_summary.missing_addons)
                            .with("recent_local_path_reset", recent_local_path_reset)
                            .with("repo_already_complete", repo_already_complete),
                    );
                    summary.log_table("failed-suspect-full-redownload");
                    emit_progress!(ProgressEvent::Failed(message));
                    return;
                }

                // Layout/path-mismatch guard: every enabled addon folder is
                // present (none counted missing above), but if their expected
                // files do not resolve while real content sits on disk, then
                // "downloading the missing files" would be a near-full
                // redownload of content the user already has. Probe only when no
                // addon dir is missing, so a genuine fresh download into empty
                // folders is never penalised, and let an explicit force bypass
                // it.
                if !allow_suspect_full_redownload
                    && missing_summary.missing_addons == 0
                    && let Ok(tree) = Tree::load_for_mod_names(
                        context.clone(),
                        &normalized_repo_url,
                        &pending_mod_names,
                    )
                    .await
                {
                    let availability = summarize_local_path_availability(&tree);
                    if availability.layout_mismatch_suspected() {
                        let repo_label = tree
                            .repositories
                            .first()
                            .map(|repo| repo.name.as_str())
                            .filter(|name| !name.trim().is_empty())
                            .unwrap_or(&normalized_repo_url);
                        log_local_path_availability(repo_label, &availability);
                        let message = format_local_path_mismatch_message(repo_label, &availability);
                        error!("{message}");
                        summary.push(
                            StageEntry::new("layout_mismatch_guard", stage.elapsed())
                                .with("expected_files", availability.expected_files)
                                .with("existing_files", availability.existing_files)
                                .with(
                                    "addons_with_disk_content_unresolved",
                                    availability.addons_with_disk_content_unresolved,
                                ),
                        );
                        summary.log_table("failed-layout-mismatch");
                        emit_progress!(ProgressEvent::Failed(message));
                        return;
                    }
                }
            }

            summary.push(StageEntry::new("addon_path_check", stage.elapsed()));
            stage = std::time::Instant::now();
            let existing_targets = if force_redownload {
                HashSet::new()
            } else {
                collect_repo_download_targets(
                    context.clone(),
                    &normalized_repo_url,
                    Some(&pending_mod_names),
                )
                .await
                .0
            };
            summary.push(StageEntry::new("download_target_collect", stage.elapsed()));
            stage = std::time::Instant::now();
            let rebuilt_files = if force_redownload {
                // a#6 Step 3 / P2: on a force-redownload the local files are deleted, so
                // there are no patch sources and patch planning is a no-op (every measured
                // run shows planned_patches=0). The part metadata and the
                // `download_target_file` rows were already (re)built during
                // `remote_repository`; `refresh_patch_plan_metadata_for_pending_updates`
                // here only re-reads all ~66k `subfiles` rows and re-runs
                // `remote_file_parts_batch` over them to produce identical data - pure
                // redundant work on the critical path (~5s). Skip it. The download queue is
                // rebuilt independently below from the existing download targets via
                // `collect_repo_download_targets`.
                0
            } else if existing_download_targets_are_tiny(context.clone(), &existing_targets).await {
                info!(
                    "Skipping patch-plan metadata refresh for repo={} because existing scoped download targets are tiny files (files={})",
                    normalized_repo_url,
                    existing_targets.len()
                );
                0
            } else {
                refresh_patch_plan_metadata_for_pending_updates(
                    context.clone(),
                    &normalized_repo_url,
                    Some(&pending_mod_names),
                )
                .await
            };
            summary.push(
                StageEntry::new("existing_graph_queue_rebuild", stage.elapsed())
                    .with("files_considered", rebuilt_files)
                    .with("mods", pending_mod_names.len()),
            );
            stage = std::time::Instant::now();
        }

        let (file_ids, mod_ids) = collect_repo_download_targets(
            context.clone(),
            &normalized_repo_url,
            if force_redownload {
                None
            } else {
                Some(&pending_mod_names)
            },
        )
        .await;
        download_file_ids = file_ids;
        download_mod_ids = mod_ids;
        summary.push(
            StageEntry::new("download_queue_build", stage.elapsed())
                .with("files", download_file_ids.len())
                .with("mods", download_mod_ids.len()),
        );
        stage = std::time::Instant::now();
        // A reused queue may still list files a cancelled run already finished
        // and hashed; the incremental hash pass left their checksums verified.
        if reuse_prepared_queue && !download_file_ids.is_empty() {
            match prune_verified_download_targets(context.clone(), &download_file_ids).await {
                Ok(pruned) if !pruned.is_empty() => {
                    for file_id in &pruned {
                        download_file_ids.remove(file_id);
                    }
                    info!(
                        "Pruned {} verified files from the reused download queue for repo={} (remaining={})",
                        pruned.len(),
                        normalized_repo_url,
                        download_file_ids.len()
                    );
                    summary.push(
                        StageEntry::new("prepared_queue_prune", stage.elapsed())
                            .with("files", pruned.len())
                            .with("remaining", download_file_ids.len()),
                    );
                    stage = std::time::Instant::now();
                    if download_file_ids.is_empty() {
                        // Everything queued was already finished: let the quick
                        // verify settle the repository state instead of failing
                        // on an empty queue.
                        mods = quick_local_change_diff(
                            context.clone(),
                            &normalized_repo_url,
                            Some(&pending_mod_names),
                            Some(&mod_enabled_overrides),
                            Some(&progress_tx),
                            false,
                            true,
                            false,
                            None,
                        )
                        .await;
                        emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
                        persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
                    }
                }
                Ok(_) => {}
                Err(err) => warn!(
                    "Could not prune verified files from the reused download queue for repo={}: {}",
                    normalized_repo_url, err
                ),
            }
        }
        if force_redownload && !download_file_ids.is_empty() {
            match invalidate_local_hash_baseline(context.clone(), &download_file_ids).await {
                Ok(rows) => {
                    info!(
                        "Force redownload hash baseline invalidated: repo={} files={} rows={}",
                        normalized_repo_url,
                        download_file_ids.len(),
                        rows
                    );
                    summary.push(
                        StageEntry::new("force_redownload_hash_invalidate", stage.elapsed())
                            .with("files", download_file_ids.len())
                            .with("rows", rows),
                    );
                    stage = std::time::Instant::now();
                }
                Err(err) => {
                    let message = format!(
                        "Failed to invalidate hash baseline before force redownload for repo {}: {}",
                        normalized_repo_url, err
                    );
                    error!("{}", message);
                    summary.log_table("failed-force-redownload-hash-invalidate");
                    emit_progress!(ProgressEvent::Failed(message));
                    return;
                }
            }
        }

        if !force_redownload && !download_file_ids.is_empty() {
            if let Some(adjusted_mods) = apply_download_target_estimates_to_pending_updates(
                context.clone(),
                &normalized_repo_url,
                &mods,
            )
            .await
            {
                mods = adjusted_mods;
                emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
                persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
            } else if let Some(adjusted_mods) = apply_patch_plan_estimates_to_pending_updates(
                context.clone(),
                &normalized_repo_url,
                &mods,
            )
            .await
            {
                mods = adjusted_mods;
                emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
                persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
            }
        }

        if prepare_download_plan && !download_file_ids.is_empty() {
            match fetch_all_download_targets_with_mod_and_name(context.clone()).await {
                Ok(mut targets) => {
                    targets.retain(|target| download_file_ids.contains(&target.download.file_id));
                    attach_part_change_details(context.clone(), &mut targets).await;
                    let (patchable_file_ids, planned_bytes, full_bytes) =
                        apply_download_plan_bytes(context.clone(), &mut targets).await;
                    let mut adjusted_mods = build_download_estimate_diffs(&targets);
                    super::super::quick_scan::preserve_removed_file_diffs(
                        &mods,
                        &mut adjusted_mods,
                    );
                    mods = adjusted_mods;
                    info!(
                        "Final confirmation plan prepared: repo={} mods={} files={} patch_files={} planned_transfer_bytes={} full_bytes={}",
                        normalized_repo_url,
                        mods.len(),
                        targets.len(),
                        patchable_file_ids.len(),
                        planned_bytes,
                        full_bytes
                    );
                    emit_progress!(ProgressEvent::Diff { mods: mods.clone() });
                    persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
                    emit_progress!(ProgressEvent::DownloadPlan {
                        files_total: targets.len(),
                        planned_bytes,
                        full_bytes,
                        patch_files: patchable_file_ids.len(),
                    });
                    summary.push(
                        StageEntry::new("confirmation_download_plan", stage.elapsed())
                            .with("mods", mods.len())
                            .with("files", targets.len())
                            .with("planned_bytes", planned_bytes),
                    );
                }
                Err(err) => {
                    let message = format!(
                        "Failed to load the final download plan for repo {}: {}",
                        normalized_repo_url, err
                    );
                    error!("{}", message);
                    summary.log_table("failed-confirmation-plan");
                    emit_progress!(ProgressEvent::Failed(message));
                    return;
                }
            }
        }

        // Queue may still contain stale targets when quick verification proves files are already valid.
        if should_early_exit_clean_before_queue(
            force_redownload,
            prepare_download_plan,
            &mods,
            &cleanup_mod_names,
            &unexpected_by_mod,
        ) {
            if let Err(err) = truncate_all_download_tables(context.clone()).await {
                warn!(
                    "Failed to clear download queue after clean post-remote quick verify: {}",
                    err
                );
            }
            summary.push(StageEntry::new(
                "download_skip_after_quick_verify",
                overall_start.elapsed(),
            ));
            summary.log_table("early-exit-clean");
            emit_progress!(ProgressEvent::Finished);
            return;
        }

        if prepare_download_plan
            && download_file_ids.is_empty()
            && unexpected_by_mod.values().all(Vec::is_empty)
        {
            if try_settle_empty_queue_clean(
                &context,
                &normalized_repo_url,
                &mod_enabled_overrides,
                &progress_tx,
                &operation_id,
                force_redownload,
                overall_start,
                &mut summary,
            )
            .await
            {
                return;
            }
            if !fall_back_from_empty_queue(
                &context,
                &normalized_repo_url,
                &mods,
                None,
                &mut download_file_ids,
                &mut download_mod_ids,
                &progress_tx,
                &operation_id,
                overall_start,
                &mut summary,
                retries,
            )
            .await
            {
                return;
            }
        }

        if prepare_download_plan {
            summary.push(StageEntry::new(
                "prepare_download_total",
                overall_start.elapsed(),
            ));
            summary.log_table("prepared-download-confirmation");
            emit_progress!(ProgressEvent::Finished);
            return;
        }
    }

    if mode == SyncMode::RecheckOnly || mode == SyncMode::RemoteRefreshOnly {
        let stage_name = if mode == SyncMode::RemoteRefreshOnly {
            "remote_refresh_only_total"
        } else {
            "recheck_only_total"
        };
        summary.push(StageEntry::new(stage_name, overall_start.elapsed()));
        summary.log_table("completed");
        emit_progress!(ProgressEvent::Finished);
        return;
    }

    if !wait_for_download_resume(&mut download_pause_rx, &mut cancel_rx).await {
        info!(
            "Sync cancelled before download phase for repo={}",
            normalized_repo_url
        );
        emit_progress!(ProgressEvent::Cancelled);
        return;
    }

    if *cancel_rx.borrow() {
        info!(
            "Sync cancelled before download phase for repo={}",
            normalized_repo_url
        );
        emit_progress!(ProgressEvent::Cancelled);
        return;
    }

    if context.hash_evidence.is_incomplete() {
        summary.log_table("failed-incomplete-verification");
        emit_progress!(ProgressEvent::Failed(
            "Verification is incomplete. Resolve the reported files or retry saving the result."
                .into()
        ));
        return;
    }
    let write_roots = match super::super::check_contracts::selected_addon_write_roots(
        context.clone(),
        &normalized_repo_url,
        &mod_enabled_overrides,
    )
    .await
    {
        Ok(roots) => roots,
        Err(message) => {
            summary.log_table("failed-write-roots");
            emit_progress!(ProgressEvent::Failed(message));
            return;
        }
    };
    let write_targets = match super::super::check_contracts::bind_write_targets(
        &local_path,
        repository_space_shared_path.as_deref(),
        &enrolled_link_targets,
        &captured_space_dir,
        Some(&write_roots),
    )
    .await
    {
        Ok(targets) => targets,
        Err(message) => {
            emit_progress!(ProgressEvent::Failed(message));
            return;
        }
    };
    if let Err(message) = write_targets.validate_current() {
        emit_progress!(ProgressEvent::Failed(message));
        return;
    }
    let _addon_write_claims = match super::super::check_contracts::claim_addon_writes(
        context.clone(),
        &normalized_repo_url,
        &mod_enabled_overrides,
        Some(write_targets.clone()),
    )
    .await
    {
        Ok(claims) => claims,
        Err(message) => {
            emit_progress!(ProgressEvent::Failed(message));
            return;
        }
    };
    context.pin_hash_targets(write_targets.clone());

    let configured_rollback_root = rollback_temp_directory
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(app_paths::foxy_data_dir);
    let rollback_roots = UpdateRollbackSession::rollback_roots(&configured_rollback_root);
    let recovery_targets = write_targets.recovery_targets();
    let mut redownload_paths = Vec::new();
    for root in &rollback_roots {
        match UpdateRollbackSession::cleanup_stale_sessions_for_targets(
            root,
            &recovery_targets,
            Some(&progress_tx),
            false,
        )
        .await
        {
            Ok(outcome) => redownload_paths.extend(outcome.redownload_paths),
            Err(err) => {
                warn!("Could not finish interrupted update recovery before downloading: {err}")
            }
        }
    }
    let mut recovered_redownloads = 0usize;
    if !redownload_paths.is_empty() {
        let requeued = super::queue_fallback::queue_whole_files_at_paths(
            &context,
            &normalized_repo_url,
            &redownload_paths,
            &write_roots,
        )
        .await;
        recovered_redownloads = requeued.file_ids.len();
        info!(
            "Queued {recovered_redownloads} files for a whole-file download after interrupted update recovery"
        );
        download_file_ids.extend(requeued.file_ids);
        download_mod_ids.extend(requeued.mod_ids);
    }
    let mut stale_repositories = std::collections::BTreeSet::new();
    let resolved_cleanup = loop {
        let resolved = match resolve_cleanup_and_shared_conflicts(
            context.clone(),
            &normalized_repo_url,
            &repository_space_members,
            &cleanup_mod_names,
            &mod_enabled_overrides,
        )
        .await
        {
            Ok(resolved) => resolved,
            Err((message, table_tag)) => {
                summary.log_table(table_tag);
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        };
        let previous_count = stale_repositories.len();
        stale_repositories.extend(resolved.conflicts.stale_repositories.iter().cloned());
        if stale_repositories.len() != previous_count {
            emit_progress!(ProgressEvent::UpdateNotice(
                UpdateNotice::StaleSharedMetadata {
                    repositories: stale_repositories.iter().cloned().collect()
                }
            ));
        }
        if !download_file_ids.is_empty() || !resolved.unexpected_by_mod.is_empty() {
            break resolved;
        }
        if try_settle_empty_queue_clean(
            &context,
            &normalized_repo_url,
            &mod_enabled_overrides,
            &progress_tx,
            &operation_id,
            force_redownload,
            overall_start,
            &mut summary,
        )
        .await
            || !fall_back_from_empty_queue(
                &context,
                &normalized_repo_url,
                &mods,
                Some(&write_roots),
                &mut download_file_ids,
                &mut download_mod_ids,
                &progress_tx,
                &operation_id,
                overall_start,
                &mut summary,
                retries,
            )
            .await
        {
            return;
        }
    };
    unexpected_by_mod = resolved_cleanup.unexpected_by_mod;
    let unexpected_total: usize = unexpected_by_mod.values().map(Vec::len).sum();
    if unexpected_total > 0 {
        info!(
            "Detected {} unexpected local files across {} addons for repo={}",
            unexpected_total,
            unexpected_by_mod.len(),
            normalized_repo_url
        );
        emit_progress!(ProgressEvent::CleanupPlan {
            files: unexpected_by_mod.values().flatten().cloned().collect()
        });
    }
    let shared_version_advisory = !resolved_cleanup.conflicts.advisory.is_empty();
    if shared_version_advisory {
        emit_progress!(ProgressEvent::SharedVersionWarning {
            repositories: resolved_cleanup.conflicts.advisory
        });
    }
    if let Some(backup_root) = auto_backup_directory
        .as_deref()
        .or(backup_local_drift.then_some(""))
        && let Err(err) = backup_pending_addons_for_download(
            backup_root,
            &local_path,
            &mods,
            &progress_tx,
            &operation_id,
            Some(&crate::core::utils::addon_backup::AddonBackupOrigin {
                game_space_id: crate::core::game::spaces::active_game_space().space_id,
                repository_url: normalized_repo_url.clone(),
                local_path: local_path.clone(),
            }),
        )
    {
        let message = format!("Automatic addon backup failed: {}", err);
        error!("{}", message);
        summary.log_table("failed-backup");
        emit_progress!(ProgressEvent::Failed(message));
        return;
    }
    crate::core::utils::profiling::phase("download");
    emit_progress!(ProgressEvent::UpdatePhase(
        crate::core::utils::update_estimate::UpdatePhase::Transferring,
    ));
    let download_start = std::time::Instant::now();
    let mut hashed_download_file_ids: HashSet<u64> = HashSet::new();
    let mut incremental_hash_duration = Duration::ZERO;
    let mut incremental_hash_tree_context: Option<RepositoryHashContext> = None;
    let mut sticky_auto_hash_profile: Option<HashIoProfilePreference> = None;
    let mut addon_hash_metrics: Vec<AddonHashMetrics> = Vec::new();
    let mut hash_phase_timings = HashPhaseTimings::default();
    let mut hash_tree_loads = 0usize;
    let mut rollback_session = None;
    let mut rollback_prepare_error = None;
    for root in &rollback_roots {
        match UpdateRollbackSession::new_for_instance(root, &normalized_repo_url, &local_path).await
        {
            Ok(session) => {
                if rollback_prepare_error.is_some() {
                    warn!(
                        "Update recovery records for repo={} use the default data folder because the configured temporary folder is not writable",
                        normalized_repo_url
                    );
                }
                rollback_session = Some(Arc::new(Mutex::new(session)));
                break;
            }
            Err(err) => rollback_prepare_error = Some(err),
        }
    }
    if rollback_session.is_none() {
        let message = format!(
            "Failed to prepare update rollback: {}",
            rollback_prepare_error
                .map(|err| err.to_string())
                .unwrap_or_default()
        );
        error!("{}", message);
        summary.log_table("failed-rollback-prepare");
        emit_progress!(ProgressEvent::Failed(message));
        return;
    }
    let mut skipped_cleanup: HashSet<String> = HashSet::new();
    if let Some(session) = rollback_session.as_ref() {
        for path in unexpected_by_mod.values().flatten() {
            if *cancel_rx.borrow() {
                let mut rollback = session.lock().await;
                match rollback.restore_all(Some(progress_tx.clone())).await {
                    Ok(()) => emit_progress!(ProgressEvent::Cancelled),
                    Err(error) => emit_progress!(ProgressEvent::Failed(format!(
                        "Cleanup rollback failed: {error}"
                    ))),
                }
                return;
            }
            let mut rollback = session.lock().await;
            // A file that cannot be removed stays in place and pending; it never
            // stops the rest of the update.
            let pinned_path = match write_targets.resolve(Path::new(path)) {
                Ok(path) => path,
                Err(message) => {
                    warn!(
                        "Leaving an unexpected file outside the update targets in place: {message}"
                    );
                    skipped_cleanup.insert(path.clone());
                    continue;
                }
            };
            if let Err(error) = rollback.remove_file(0, &pinned_path).await {
                warn!("Could not remove an unexpected local file; it stays in place: {error}");
                if let Err(restore) = rollback.restore_entry(0, &pinned_path).await {
                    warn!("Could not put back a partially removed unexpected file: {restore}");
                }
                skipped_cleanup.insert(path.clone());
            }
        }
    }
    if !skipped_cleanup.is_empty() {
        for paths in unexpected_by_mod.values_mut() {
            paths.retain(|path| !skipped_cleanup.contains(path));
        }
        unexpected_by_mod.retain(|_, paths| !paths.is_empty());
        warn!(
            "Skipped removing {} unexpected local files for repo={}; they stay pending for a later update",
            skipped_cleanup.len(),
            normalized_repo_url
        );
    }
    let mut cancel_watch = cancel_rx.clone();
    let allowed_ids_for_download = Some(download_file_ids.clone());
    let estimated_download_bytes =
        estimate_download_queue_bytes(context.clone(), &download_file_ids).await;
    let mut auto_rebenchmark_schedule = AutoRebenchmarkSchedule::new(estimated_download_bytes);
    if hash_io_profile == HashIoProfilePreference::Auto
        && let Some(first_milestone) = auto_rebenchmark_schedule
            .as_ref()
            .and_then(AutoRebenchmarkSchedule::next_milestone)
    {
        info!(
            "Auto hash profile re-benchmarks scheduled every {}% of download bytes: first_percent={} first_threshold_bytes={} estimated_total_bytes={}",
            AUTO_REBENCHMARK_DOWNLOAD_PERCENT_STEP,
            first_milestone.percent,
            first_milestone.threshold_bytes,
            estimated_download_bytes
        );
    }
    // A++ (after_turso_regression_analysis7.md): on a force-redownload the part
    // insert was deferred (buffered by the per-mod batch), so kick it off now as one
    // background transaction overlapped with the download. The incremental hash worker
    // awaits this handle before its first tree load, so the rows are guaranteed present
    // by the time any reader needs them. No-op when nothing was deferred.
    let deferred_part_insert_handle: Option<tokio::task::JoinHandle<bool>> = if force_redownload
        && context.should_defer_part_inserts()
    {
        let flush_context = context.clone();
        let handle = tokio::spawn(async move { flush_deferred_part_inserts(flush_context).await });
        // Close the defer window now that the buffer has been handed to the flush
        // task; any later writes in this session use the normal inline path.
        context.set_defer_part_inserts(false);
        Some(handle)
    } else {
        None
    };
    // The worker blocks on the deferred insert (~22s) before its first tree load, so
    // the channel must hold the completions that arrive during that window without
    // spilling them to the (post-download) final hash stage. 2048 comfortably covers
    // the ~10% of files that finish in the first ~22s of a multi-minute download.
    let mod_completion_channel_bound = if deferred_part_insert_handle.is_some() {
        2048
    } else {
        128
    };
    let (mod_completion_tx, mut mod_completion_rx) =
        mpsc::channel::<DownloadModCompletion>(mod_completion_channel_bound);
    let incremental_hash_context = context.clone();
    let incremental_hash_repo_url = normalized_repo_url.clone();
    let incremental_hash_progress = progress_tx.clone();
    // Shared origin for every telemetry lane on the speed graph. The download
    // worker sets it once real transfer begins (after pre-download validation);
    // the hash lanes read it so they sit on the same timeline as the download
    // lane instead of trailing it by the remote-refresh/prep gap. Falls back to
    // `overall_start` only if a hash sample somehow precedes the download start.
    let telemetry_epoch: Arc<std::sync::OnceLock<std::time::Instant>> =
        Arc::new(std::sync::OnceLock::new());
    let incremental_hash_started_at = overall_start;
    let hash_telemetry_epoch = telemetry_epoch.clone();
    let incremental_hash_cancel = cancel_rx.clone();
    let incremental_hash_worker = tokio::spawn(async move {
        // A++: ensure the deferred part insert has completed before the first tree
        // load (the only `subfiles` reader on the force path). Completions that arrive
        // during this wait buffer in the widened channel rather than spilling.
        if let Some(handle) = deferred_part_insert_handle {
            match handle.await {
                Ok(true) => {}
                Ok(false) => {
                    warn!("Deferred part insert task failed before incremental hashing");
                }
                Err(err) => {
                    warn!("Deferred part insert task failed before incremental hashing: {err}");
                }
            }
        }
        let mut hashed_file_ids: HashSet<u64> = HashSet::new();
        let mut pending_file_ids: HashSet<u64> = HashSet::new();
        let mut pending_segments: Vec<PatchedFileSegments> = Vec::new();
        let mut pending_bytes = 0u64;
        let mut completed_download_bytes = 0u64;
        let mut hash_duration = Duration::ZERO;
        let mut hash_context: Option<RepositoryHashContext> = None;
        let mut tree_loads = 0usize;
        let mut sticky_auto_profile: Option<HashIoProfilePreference> = None;
        let mut addon_hash_metrics: Vec<AddonHashMetrics> = Vec::new();
        let mut hash_phase_timings = HashPhaseTimings::default();
        let mut auto_rebenchmark_pending: Option<AutoRebenchmarkMilestone> = None;
        while let Some(completion) = mod_completion_rx.recv().await {
            if !completion.success || completion.file_ids.is_empty() {
                continue;
            }
            completed_download_bytes = completed_download_bytes.saturating_add(completion.bytes);
            let crossed_milestone = auto_rebenchmark_schedule.as_mut().and_then(|schedule| {
                schedule.next_milestone().and_then(|milestone| {
                    should_rebenchmark_auto_profile(
                        hash_io_profile,
                        auto_rebenchmark_pending.is_some(),
                        completed_download_bytes,
                        milestone.threshold_bytes,
                    )
                    .then(|| {
                        schedule
                            .take_crossed_milestone(completed_download_bytes)
                            .unwrap_or(milestone)
                    })
                })
            });
            if let Some(milestone) = crossed_milestone {
                if let Some(previous_profile) = sticky_auto_profile.take() {
                    info!(
                        "Auto hash profile re-benchmark milestone reached: percent={} completed_bytes={} threshold_bytes={} previous_profile={} next_eligible_batch_will_rebenchmark=true",
                        milestone.percent,
                        completed_download_bytes,
                        milestone.threshold_bytes,
                        previous_profile
                    );
                } else {
                    auto_rebenchmark_pending = Some(milestone);
                    info!(
                        "Auto hash profile re-benchmark milestone reached before a sticky profile was selected: percent={} completed_bytes={} threshold_bytes={} rebenchmark_pending=true",
                        milestone.percent, completed_download_bytes, milestone.threshold_bytes
                    );
                }
            }
            let file_ids: HashSet<u64> = completion
                .file_ids
                .iter()
                .filter(|file_id| {
                    !hashed_file_ids.contains(file_id) && !pending_file_ids.contains(file_id)
                })
                .copied()
                .collect();
            if file_ids.is_empty() {
                continue;
            }
            pending_file_ids.extend(file_ids);
            pending_bytes = pending_bytes.saturating_add(completion.bytes);
            let completed_from_segments = completion.patched_segments.is_some();
            if let Some(segments) = completion.patched_segments {
                pending_segments.push(segments);
            }
            let pending_mod_label = completion.mod_name.clone();
            if !should_flush_incremental_hash_batch(
                pending_file_ids.len(),
                pending_bytes,
                completion.bytes,
                completed_from_segments,
            ) {
                continue;
            }

            let file_ids = std::mem::take(&mut pending_file_ids);
            let batch_segments = std::mem::take(&mut pending_segments);
            let batch_bytes = pending_bytes;
            pending_bytes = 0;
            info!(
                "Starting incremental hash for completed download batch: repo={} mod_id={} mod={} files={} bytes={}",
                incremental_hash_repo_url,
                completion.mod_id,
                pending_mod_label,
                file_ids.len(),
                batch_bytes
            );
            let _ = incremental_hash_progress.send(ProgressEvent::Stage {
                label: format!("Hashing downloaded files ({})", pending_mod_label),
                percent: 0.86,
            });
            let batch_start = std::time::Instant::now();
            let hash_result = run_incremental_hash_batch(
                incremental_hash_context.clone(),
                &incremental_hash_repo_url,
                &mut hash_context,
                &file_ids,
                &mut hashed_file_ids,
                &mut hash_duration,
                &mut tree_loads,
                Some(&incremental_hash_progress),
                hash_io_profile,
                &mut sticky_auto_profile,
                &mut addon_hash_metrics,
                0.86,
                force_redownload,
                &batch_segments,
            )
            .await;
            hash_phase_timings.merge(&hash_result.phase_timings);
            let batch_elapsed = batch_start.elapsed();
            let hashed_files = hash_result.processed_file_ids.len();
            if hashed_files > 0 && batch_elapsed.as_secs_f64() > 0.0 {
                let _ = incremental_hash_progress.send(ProgressEvent::HashTelemetry {
                    elapsed_ms: hash_telemetry_epoch
                        .get()
                        .copied()
                        .unwrap_or(incremental_hash_started_at)
                        .elapsed()
                        .as_millis() as u64,
                    files_per_sec: hashed_files as f64 / batch_elapsed.as_secs_f64(),
                });
                // Surface the running incremental hash total so the in-progress
                // download summary shows a live "Cumulative hash" value instead of
                // 0ms until the final summary lands. After-download hashing has not
                // started yet, so its share is still zero here.
                let _ = incremental_hash_progress.send(ProgressEvent::HashSummary {
                    cumulative_hash_ms: hash_duration.as_millis() as u64,
                    after_download_hash_ms: 0,
                });
            }
            if let Some(milestone) = auto_rebenchmark_pending
                && let Some(previous_profile) = sticky_auto_profile.take()
            {
                auto_rebenchmark_pending = None;
                info!(
                    "Auto hash profile re-benchmark armed after initial sticky selection: percent={} completed_bytes={} threshold_bytes={} previous_profile={} next_eligible_batch_will_rebenchmark=true",
                    milestone.percent,
                    completed_download_bytes,
                    milestone.threshold_bytes,
                    previous_profile
                );
            }
        }
        // A cancelled run is about to roll its promoted files back; hashing
        // them now would record checksums the disk is about to lose.
        if *incremental_hash_cancel.borrow() && !pending_file_ids.is_empty() {
            info!(
                "Skipping the final incremental hash batch after cancellation: repo={} files={}",
                incremental_hash_repo_url,
                pending_file_ids.len()
            );
            pending_file_ids.clear();
            pending_segments.clear();
        }
        if !pending_file_ids.is_empty() {
            let file_ids = std::mem::take(&mut pending_file_ids);
            let batch_segments = std::mem::take(&mut pending_segments);
            info!(
                "Flushing final incremental hash batch after download: repo={} files={} bytes={}",
                incremental_hash_repo_url,
                file_ids.len(),
                pending_bytes
            );
            let batch_start = std::time::Instant::now();
            let hash_result = run_incremental_hash_batch(
                incremental_hash_context.clone(),
                &incremental_hash_repo_url,
                &mut hash_context,
                &file_ids,
                &mut hashed_file_ids,
                &mut hash_duration,
                &mut tree_loads,
                Some(&incremental_hash_progress),
                hash_io_profile,
                &mut sticky_auto_profile,
                &mut addon_hash_metrics,
                0.86,
                force_redownload,
                &batch_segments,
            )
            .await;
            hash_phase_timings.merge(&hash_result.phase_timings);
            let batch_elapsed = batch_start.elapsed();
            let hashed_files = hash_result.processed_file_ids.len();
            if hashed_files > 0 && batch_elapsed.as_secs_f64() > 0.0 {
                let _ = incremental_hash_progress.send(ProgressEvent::HashTelemetry {
                    elapsed_ms: hash_telemetry_epoch
                        .get()
                        .copied()
                        .unwrap_or(incremental_hash_started_at)
                        .elapsed()
                        .as_millis() as u64,
                    files_per_sec: hashed_files as f64 / batch_elapsed.as_secs_f64(),
                });
                let _ = incremental_hash_progress.send(ProgressEvent::HashSummary {
                    cumulative_hash_ms: hash_duration.as_millis() as u64,
                    after_download_hash_ms: 0,
                });
            }
        }
        (
            hashed_file_ids,
            hash_duration,
            hash_context,
            tree_loads,
            sticky_auto_profile,
            addon_hash_metrics,
            hash_phase_timings,
        )
    });
    let mut download_worker = tokio::spawn(download_files(
        context.clone(),
        Some(progress_tx.clone()),
        download_speed_limit_mbps,
        download_pause_rx.clone(),
        cancel_rx.clone(),
        rollback_session.clone(),
        Some(mod_completion_tx),
        allowed_ids_for_download,
        operation_id.clone(),
        telemetry_epoch.clone(),
        Some(write_targets.clone()),
        crate::core::tasks::download_files::DownloadTransfer::Standard,
    ));
    let mut cancelled_during_download = false;
    let download_result = loop {
        tokio::select! {
            _ = cancel_watch.changed(), if !cancelled_during_download => {
                if *cancel_watch.borrow() {
                    info!("Sync cancelled during download phase for repo={}", normalized_repo_url);
                    cancelled_during_download = true;
                    if let Some(session) = rollback_session.as_ref()
                        && let Err(err) = session.lock().await.request_restore().await {
                        warn!("Could not record cancellation recovery intent: {err}");
                    }
                    emit_progress!(ProgressEvent::Stage {
                        label: "Cancelling...".into(),
                        percent: 0.84,
                    });
                }
            }
            join_res = &mut download_worker => {
                break match join_res {
                    Ok(result) => result,
                    Err(err) => Err(anyhow::anyhow!("download worker task failed: {}", err)),
                };
            }
        }
    };

    if cancelled_during_download || *cancel_rx.borrow() {
        // Join rather than abort: a batch in flight persists its checksums
        // from tasks an abort would not reach, and the rollback below must
        // run after the last of them.
        settle_incremental_hash_worker(incremental_hash_worker, "cancel").await;
        info!(
            "Sync cancelled after download phase for repo={}",
            normalized_repo_url
        );
        emit_progress!(ProgressEvent::Stage {
            label: "Reverting changes".into(),
            percent: 0.0,
        });
        if let Some(session) = rollback_session.as_ref() {
            let mut rollback = session.lock().await;
            let restore_result = rollback.restore_all(Some(progress_tx.clone())).await;
            forget_reverted_hashes(context.clone(), &rollback.touched_file_ids(), "cancel").await;
            if let Err(err) = restore_result {
                let message = format!("Failed to revert cancelled update: {}", err);
                error!("{}", message);
                summary.log_table("failed-rollback");
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        }
        if download_result
            .as_ref()
            .is_err_and(|err| err.is::<MissingRemoteFiles>())
            && let Err(err) = invalidate_remote_graph(context.clone(), &normalized_repo_url).await
        {
            warn!("Could not invalidate unavailable remote metadata: {}", err);
        }
        summary.log_table("cancelled");
        emit_progress!(ProgressEvent::Cancelled);
        return;
    }

    let download_report: DownloadRunReport = match download_result {
        Ok(report) => report,
        Err(err) => {
            settle_incremental_hash_worker(incremental_hash_worker, "failure").await;
            let retryable =
                err.is::<crate::core::tasks::download_files::TransientDownloadFailure>();
            let mut rollback_succeeded = true;
            let message = format!("Download failed: {}", err);
            error!("{}", message);
            if let Some(session) = rollback_session.as_ref() {
                emit_progress!(ProgressEvent::Stage {
                    label: "Reverting changes".into(),
                    percent: 0.0,
                });
                let mut rollback = session.lock().await;
                if let Err(rollback_err) = rollback.restore_all(Some(progress_tx.clone())).await {
                    rollback_succeeded = false;
                    warn!(
                        "Rollback after download failure failed for repo={}: {}",
                        normalized_repo_url, rollback_err
                    );
                }
                forget_reverted_hashes(context.clone(), &rollback.touched_file_ids(), "failure")
                    .await;
            }
            if err.is::<MissingRemoteFiles>() {
                match invalidate_remote_graph(context.clone(), &normalized_repo_url).await {
                    Ok(()) => info!(
                        "Invalidated prepared queue and remote file lists after a missing server file; next attempt will refresh metadata"
                    ),
                    Err(invalidation_err) => {
                        let message = format!(
                            "Download failed and the server file list could not be invalidated: {}. Recheck repository integrity before retrying.",
                            invalidation_err
                        );
                        summary.log_table("failed-remote-invalidation");
                        emit_progress!(ProgressEvent::Failed(message));
                        return;
                    }
                }
            }
            summary.log_table("failed-download");
            if retryable && rollback_succeeded {
                emit_progress!(ProgressEvent::RetryableDownloadFailure);
            }
            emit_progress!(ProgressEvent::Failed(message));
            return;
        }
    };

    match incremental_hash_worker.await {
        Ok((
            hashed_ids,
            hash_duration,
            hash_context,
            tree_load_count,
            selected_profile,
            collected_addon_hash_metrics,
            collected_hash_phase_timings,
        )) => {
            hashed_download_file_ids = hashed_ids;
            incremental_hash_duration = hash_duration;
            incremental_hash_tree_context = hash_context;
            hash_tree_loads = tree_load_count;
            sticky_auto_hash_profile = selected_profile;
            addon_hash_metrics = collected_addon_hash_metrics;
            hash_phase_timings = collected_hash_phase_timings;
        }
        Err(err) => {
            warn!(
                "Incremental hash worker failed for repo={}: {}. Final hash stage will process remaining files.",
                normalized_repo_url, err
            );
        }
    }
    info!(
        "Incremental hash tree loads during download stage for repo={}: {} hashed_files={} hash_time={:.2}s",
        normalized_repo_url,
        hash_tree_loads,
        hashed_download_file_ids.len(),
        incremental_hash_duration.as_secs_f64()
    );
    info!(
        "Download stage finished in {:.2?}",
        download_start.elapsed()
    );
    emit_progress!(ProgressEvent::UpdatePhase(
        crate::core::utils::update_estimate::UpdatePhase::Verifying,
    ));
    emit_progress!(ProgressEvent::Stage {
        label: format!("Download {:.1}s", download_start.elapsed().as_secs_f32()),
        percent: 0.85,
    });

    if !wait_for_download_resume(&mut download_pause_rx, &mut cancel_rx).await {
        info!(
            "Sync cancelled before hash finalization for repo={}",
            normalized_repo_url
        );
        emit_progress!(ProgressEvent::Stage {
            label: "Reverting changes".into(),
            percent: 0.0,
        });
        if let Some(session) = rollback_session.as_ref() {
            let mut rollback = session.lock().await;
            let restore_result = rollback.restore_all(Some(progress_tx.clone())).await;
            forget_reverted_hashes(context.clone(), &rollback.touched_file_ids(), "cancel").await;
            if let Err(err) = restore_result {
                let message = format!("Failed to revert cancelled update: {}", err);
                error!("{}", message);
                summary.log_table("failed-rollback");
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        }
        summary.log_table("cancelled");
        emit_progress!(ProgressEvent::Cancelled);
        return;
    }

    if *cancel_rx.borrow() {
        info!(
            "Sync cancelled before hash finalization for repo={}",
            normalized_repo_url
        );
        emit_progress!(ProgressEvent::Stage {
            label: "Reverting changes".into(),
            percent: 0.0,
        });
        if let Some(session) = rollback_session.as_ref() {
            let mut rollback = session.lock().await;
            let restore_result = rollback.restore_all(Some(progress_tx.clone())).await;
            forget_reverted_hashes(context.clone(), &rollback.touched_file_ids(), "cancel").await;
            if let Err(err) = restore_result {
                let message = format!("Failed to revert cancelled update: {}", err);
                error!("{}", message);
                summary.log_table("failed-rollback");
                emit_progress!(ProgressEvent::Failed(message));
                return;
            }
        }
        summary.log_table("cancelled");
        emit_progress!(ProgressEvent::Cancelled);
        return;
    }

    // Recalculate hashes
    crate::core::utils::profiling::phase("hash");
    let hash_start = std::time::Instant::now();
    emit_progress!(ProgressEvent::Stage {
        label: "Hashing...".into(),
        percent: 0.90,
    });
    let remaining_file_ids: HashSet<u64> = download_file_ids
        .difference(&hashed_download_file_ids)
        .copied()
        .collect();
    if remaining_file_ids.is_empty() {
        info!(
            "All downloaded files were already hashed incrementally for repo={}",
            normalized_repo_url
        );
    } else {
        info!(
            "Finalizing hash stage for repo={} with {} files not hashed incrementally",
            normalized_repo_url,
            remaining_file_ids.len()
        );
        let hashed_before = hashed_download_file_ids.len();
        let final_hash_batch_start = std::time::Instant::now();
        let final_hash_result = run_incremental_hash_batch(
            context.clone(),
            &normalized_repo_url,
            &mut incremental_hash_tree_context,
            &remaining_file_ids,
            &mut hashed_download_file_ids,
            &mut incremental_hash_duration,
            &mut hash_tree_loads,
            Some(&progress_tx),
            hash_io_profile,
            &mut sticky_auto_hash_profile,
            &mut addon_hash_metrics,
            0.91,
            force_redownload,
            &[],
        )
        .await;
        hash_phase_timings.merge(&final_hash_result.phase_timings);
        let final_hash_batch_elapsed = final_hash_batch_start.elapsed();
        let final_hash_files = final_hash_result.processed_file_ids.len();
        if final_hash_files > 0 && final_hash_batch_elapsed.as_secs_f64() > 0.0 {
            emit_progress!(ProgressEvent::HashTelemetry {
                elapsed_ms: telemetry_epoch
                    .get()
                    .copied()
                    .unwrap_or(overall_start)
                    .elapsed()
                    .as_millis() as u64,
                files_per_sec: final_hash_files as f64 / final_hash_batch_elapsed.as_secs_f64(),
            });
        }
        if hashed_download_file_ids.len() == hashed_before {
            warn!(
                "Final hash stage returned no updates for repo={} (remaining_files={})",
                normalized_repo_url,
                remaining_file_ids.len()
            );
        }
    }
    info!(
        "Total incremental hash tree loads for repo={} before final consistency pass: {}",
        normalized_repo_url, hash_tree_loads
    );
    if let Err(detail) = write_targets.validate_current() {
        context
            .hash_evidence
            .record_issue(crate::core::tasks::calculate_hashes::HashIssue {
                file_path: local_path.clone(),
                kind: crate::core::tasks::calculate_hashes::HashIssueKind::Unstable,
                detail: Some(detail),
            });
    }
    let hash_work_performed =
        incremental_hash_tree_context.is_some() || !addon_hash_metrics.is_empty();
    let mut verification = finalize_and_verify_downloads(
        &context,
        &normalized_repo_url,
        &mut incremental_hash_tree_context,
        hash_work_performed,
        &download_file_ids,
    )
    .await;
    // Before rolling back, transfer only the failing files again, each rung
    // changing what the previous transfer relied on.
    for transfer in super::verification_repair::REPAIR_LADDER {
        if verification.is_ok() || *cancel_rx.borrow() || context.hash_evidence.is_incomplete() {
            break;
        }
        let check =
            match check_downloaded_files(context.clone(), &normalized_repo_url, &download_file_ids)
                .await
            {
                Ok(check) => check,
                Err(err) => {
                    warn!("Could not list the downloaded files that failed verification: {err}");
                    break;
                }
            };
        if check.mismatched.is_empty() || !check.absent.is_empty() {
            break;
        }
        let mismatched: HashSet<u64> = check.mismatched.iter().copied().collect();
        let repairable = match super::verification_repair::reset_for_whole_file_download(
            &context,
            &mismatched,
            write_targets.clone(),
        )
        .await
        {
            Ok(ids) if !ids.is_empty() => ids,
            Ok(_) => break,
            Err(err) => {
                warn!("Could not prepare a repair of the files that failed verification: {err}");
                break;
            }
        };
        warn!(
            "Downloaded files failed verification; transferring them again before any rollback: repo={} files={} strategy={}",
            normalized_repo_url,
            repairable.len(),
            super::verification_repair::repair_label(transfer)
        );
        emit_progress!(ProgressEvent::Stage {
            label: format!(
                "Downloading {} file(s) again that failed verification",
                repairable.len()
            ),
            percent: 0.87,
        });
        if let Err(err) = download_files(
            context.clone(),
            Some(progress_tx.clone()),
            download_speed_limit_mbps,
            download_pause_rx.clone(),
            cancel_rx.clone(),
            rollback_session.clone(),
            None,
            Some(repairable.clone()),
            operation_id.clone(),
            telemetry_epoch.clone(),
            Some(write_targets.clone()),
            transfer,
        )
        .await
        {
            warn!(
                "Repair transfer did not complete: repo={} strategy={} error={err}",
                normalized_repo_url,
                super::verification_repair::repair_label(transfer)
            );
            continue;
        }
        for id in &repairable {
            hashed_download_file_ids.remove(id);
        }
        let repair_hash = run_incremental_hash_batch(
            context.clone(),
            &normalized_repo_url,
            &mut incremental_hash_tree_context,
            &repairable,
            &mut hashed_download_file_ids,
            &mut incremental_hash_duration,
            &mut hash_tree_loads,
            Some(&progress_tx),
            hash_io_profile,
            &mut sticky_auto_hash_profile,
            &mut addon_hash_metrics,
            0.91,
            force_redownload,
            &[],
        )
        .await;
        hash_phase_timings.merge(&repair_hash.phase_timings);
        verification = finalize_and_verify_downloads(
            &context,
            &normalized_repo_url,
            &mut incremental_hash_tree_context,
            true,
            &download_file_ids,
        )
        .await;
        if verification.is_ok() {
            info!(
                "Repaired downloaded files that failed verification: repo={} files={} strategy={}",
                normalized_repo_url,
                repairable.len(),
                super::verification_repair::repair_label(transfer)
            );
        }
    }
    let cancelled = *cancel_rx.borrow();
    if let Err(error) = verification.and_then(|()| {
        anyhow::ensure!(!cancelled, "Update cancelled");
        Ok(())
    }) {
        let rollback_error = if let Some(session) = rollback_session.as_ref() {
            emit_progress!(ProgressEvent::Stage {
                label: "Reverting changes".into(),
                percent: 0.0,
            });
            let mut rollback = session.lock().await;
            let restore_result = rollback.restore_all(Some(progress_tx.clone())).await;
            forget_reverted_hashes(
                context.clone(),
                &rollback.touched_file_ids(),
                "verification failure",
            )
            .await;
            restore_result.err()
        } else {
            None
        };
        if cancelled || *cancel_rx.borrow() {
            if let Some(error) = rollback_error {
                summary.log_table("failed-rollback");
                emit_progress!(ProgressEvent::Failed(format!(
                    "Failed to revert cancelled update: {error}"
                )));
            } else {
                summary.log_table("cancelled");
                emit_progress!(ProgressEvent::Cancelled);
            }
            return;
        }
        let message = format!("Update verification failed: {error}");
        error!("{message}");
        if let Err(error) = invalidate_remote_graph(context.clone(), &normalized_repo_url).await {
            warn!(
                "Could not invalidate remote metadata after verification failure: {}",
                error
            );
        }
        if let Some(error) = rollback_error.as_ref() {
            error!("{} Rollback also failed: {}", message, error);
        }
        // The retry downloads whole files, and its stale recovery settles
        // whatever an incomplete rollback left behind.
        if !context.hash_evidence.is_incomplete() && retries.request(PipelineRetry::Verification) {
            summary.log_table("retrying-verification");
            emit_progress!(ProgressEvent::Stage {
                label: "Verification failed; retrying with fresh metadata".into(),
                percent: 0.0
            });
            return;
        }
        if let Some(error) = rollback_error {
            let message = format!("{} Rollback also failed: {}", message, error);
            summary.log_table("failed-rollback");
            emit_progress!(ProgressEvent::Failed(message));
            return;
        }
        summary.log_table("failed-verification");
        emit_progress!(ProgressEvent::Failed(message));
        return;
    }
    info!("Hash stage finished in {:.2?}", hash_start.elapsed());
    // Only the files this run wrote or patched changed on disk; the rest of the
    // repository keeps its stored baseline.
    if download_file_ids.is_empty() {
    } else if let Some(hash_context) = incremental_hash_tree_context.as_ref() {
        let _ = refresh_content_hashes_for_tree_files(
            context.clone(),
            &normalized_repo_url,
            &hash_context.tree,
            &download_file_ids,
        )
        .await;
    } else {
        let _ = refresh_content_hashes_for_file_ids(
            context.clone(),
            &normalized_repo_url,
            &download_file_ids,
        )
        .await;
    }
    clear_local_state_for_removed_paths(&context.db(), &normalized_repo_url, &unexpected_by_mod)
        .await;
    let mut post_cleanup_diff = settle_cleanup_only_addons_after_removal(
        context.clone(),
        &normalized_repo_url,
        &download_file_ids,
        &unexpected_by_mod,
        &mod_enabled_overrides,
        Some(&progress_tx),
    )
    .await;

    emit_progress!(ProgressEvent::UpdatePhase(
        crate::core::utils::update_estimate::UpdatePhase::Saving,
    ));
    // Propagate checksums to sibling repositories sharing the same addon paths,
    // so subsequent syncs in the same space skip already-downloaded files.
    if shared_version_advisory {
        match shared_conflicts::invalidate_conflicting_siblings(
            context.clone(),
            &normalized_repo_url,
        )
        .await
        {
            Ok(repo_urls) => emit_progress!(ProgressEvent::SiblingPropagation { repo_urls }),
            Err(err) => {
                summary.log_table("failed-shared-version-state");
                if let Some(session) = rollback_session.as_ref() {
                    let mut rollback = session.lock().await;
                    let restored = rollback.restore_all(Some(progress_tx.clone())).await;
                    forget_reverted_hashes(
                        context.clone(),
                        &rollback.touched_file_ids(),
                        "shared-version-failure",
                    )
                    .await;
                    if let Err(restore_err) = restored {
                        emit_progress!(ProgressEvent::Failed(format!(
                            "Failed to revert shared-file update: {restore_err}"
                        )));
                        return;
                    }
                }
                emit_progress!(ProgressEvent::Failed(format!(
                    "Could not invalidate conflicting shared-file state: {err}"
                )));
                return;
            }
        }
    }
    let propagated_sibling_urls =
        propagate_checksums_to_siblings(context.clone(), &normalized_repo_url).await;
    if !propagated_sibling_urls.is_empty() {
        emit_progress!(ProgressEvent::SiblingPropagation {
            repo_urls: propagated_sibling_urls,
        });
    }

    let total_hash_duration = incremental_hash_duration + hash_start.elapsed();
    emit_progress!(ProgressEvent::HashSummary {
        cumulative_hash_ms: total_hash_duration.as_millis() as u64,
        after_download_hash_ms: hash_start.elapsed().as_millis() as u64,
    });
    let total_download_bytes = estimated_download_bytes;
    let selected_hash_profile = sticky_auto_hash_profile
        .map(|profile| profile.to_string())
        .unwrap_or_else(|| hash_io_profile.to_string());
    let critical_tail_after_download = hash_start.elapsed();
    let overlapped_with_download = total_hash_duration
        .checked_sub(critical_tail_after_download)
        .unwrap_or_default();
    let hash_total_summary = HashTotalSummary {
        repo: &normalized_repo_url,
        files: download_file_ids.len(),
        bytes: total_download_bytes,
        incremental_files: hashed_download_file_ids.len(),
        remaining_files: remaining_file_ids.len(),
        tree_loads: hash_tree_loads,
        finalized: !context.hash_evidence.is_incomplete(),
        total_elapsed: total_hash_duration,
        incremental_elapsed: incremental_hash_duration,
        finalize_elapsed: hash_start.elapsed(),
        selected_profile: &selected_hash_profile,
        phase_timings: hash_phase_timings.clone(),
        critical_tail_after_download,
        overlapped_with_download,
    };
    emit_progress!(ProgressEvent::Stage {
        label: format!("Hash {:.1}s", total_hash_duration.as_secs_f32()),
        percent: 0.95,
    });
    crate::core::utils::profiling::phase("finalize");

    if let Err(detail) = write_targets.validate_current() {
        context
            .hash_evidence
            .record_issue(crate::core::tasks::calculate_hashes::HashIssue {
                file_path: local_path.clone(),
                kind: crate::core::tasks::calculate_hashes::HashIssueKind::Unstable,
                detail: Some(detail),
            });
    }
    // Emit a fresh diff after hashes so UI can update downloaded states immediately
    if download_file_ids.is_empty() {
        let cleaned = match post_cleanup_diff.take() {
            Some(cleaned) => cleaned,
            None => {
                quick_local_change_diff(
                    context.clone(),
                    &normalized_repo_url,
                    None,
                    Some(&mod_enabled_overrides),
                    Some(&progress_tx),
                    false,
                    true,
                    true,
                    None,
                )
                .await
            }
        };
        persist_pending_updates(context.clone(), &normalized_repo_url, &cleaned).await;
        emit_progress!(ProgressEvent::Diff { mods: cleaned });
    } else if let Some(hash_context) = incremental_hash_tree_context.as_ref() {
        let diff_filter = if download_mod_ids.is_empty() {
            None
        } else {
            Some(&download_mod_ids)
        };
        let mut mods = emit_diff(&hash_context.tree, diff_filter);
        if let Some(cleanup_diff) = post_cleanup_diff.take() {
            mods.extend(cleanup_diff.into_iter().filter(|m| m.needs_update));
        }
        persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
    } else if let Ok(tree_after_hash) = Tree::load(context.clone(), &normalized_repo_url).await {
        let diff_filter = if download_mod_ids.is_empty() {
            None
        } else {
            Some(&download_mod_ids)
        };
        let mut mods = emit_diff(&tree_after_hash, diff_filter);
        if let Some(cleanup_diff) = post_cleanup_diff.take() {
            mods.extend(cleanup_diff.into_iter().filter(|m| m.needs_update));
        }
        persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
    } else {
        warn!("Failed to build diff tree after hash stage");
    }

    if context.hash_evidence.is_incomplete() {
        if let Some(session) = rollback_session.as_ref() {
            let mut rollback = session.lock().await;
            let _ = rollback.restore_all(Some(progress_tx.clone())).await;
            forget_reverted_hashes(
                context.clone(),
                &rollback.touched_file_ids(),
                "verification evidence save failure",
            )
            .await;
        }
        emit_progress!(ProgressEvent::Failed(
            "Verification evidence could not be saved. Restore database access and retry.".into()
        ));
        return;
    }

    // Only clear queued downloads after a successful full download cycle
    if let Err(err) = truncate_all_download_tables(context.clone()).await {
        warn!("Failed to clear download queue after sync: {}", err);
    } else {
        info!("Cleared download queue after sync");
    }
    if let Some(session) = rollback_session.as_ref() {
        let mut rollback = session.lock().await;
        let touched_files = rollback.touched_file_ids().len();
        // The files are in place; a record left uncommitted is settled by forward
        // recovery at the next start, which keeps every promoted file.
        match rollback.commit().await {
            Ok(()) => {
                UpdateRollbackSession::clear_recovery_notice(&normalized_repo_url, &local_path);
                info!(
                    "Committed update rollback session for repo={} touched_files={}",
                    normalized_repo_url, touched_files
                );
            }
            Err(err) => warn!(
                "Could not clean up the update recovery record for repo={}; the next start settles it: {}",
                normalized_repo_url, err
            ),
        }
    }
    summary.push(
        StageEntry::new("download", download_start.elapsed())
            .with("files", download_file_ids.len())
            .with("mods", download_mod_ids.len())
            .with("incremental_hashes", hashed_download_file_ids.len())
            .with("tree_loads", hash_tree_loads)
            .with(
                "incremental_hash_time",
                format!("{:.2}s", incremental_hash_duration.as_secs_f64()),
            ),
    );
    summary.push(
        StageEntry::new("hash_finalize", hash_start.elapsed())
            .with("remaining_files", remaining_file_ids.len()),
    );
    if recovered_redownloads > 0 {
        emit_progress!(ProgressEvent::UpdateNotice(
            UpdateNotice::InterruptedUpdateRedownloaded {
                files: recovered_redownloads,
            }
        ));
    }
    summary.log_table("completed");
    emit_progress!(ProgressEvent::Stage {
        label: "Done".into(),
        percent: 1.0,
    });
    emit_progress!(ProgressEvent::Finished);
    info!(
        "{}",
        render_final_update_report(
            &operation_id,
            &normalized_repo_url,
            overall_start.elapsed(),
            &download_report,
            &hash_total_summary,
            &addon_hash_metrics,
            &sqlite_perf_guard,
        )
    );
    sqlite_perf_guard.mark_final_report_logged();
}

pub fn spawn_repository_sync(
    repository_url: String,
    local_path: String,
    selected_mod_states: Vec<(String, bool)>,
    progress_tx: Sender<ProgressEvent>,
    mode: SyncMode,
    options: RepositorySyncOptions,
    repaint_ctx: Option<egui::Context>,
) -> std::thread::JoinHandle<()> {
    if let Some(repaint_ctx) = repaint_ctx {
        let mut repaint_rx = progress_tx.subscribe();
        std::thread::spawn(move || {
            // The progress banner redraws at the spinner's pace; faster only costs frames.
            let mut last_repaint = Instant::now() - crate::ui::app::progress_frame_interval();

            loop {
                match repaint_rx.blocking_recv() {
                    Ok(_) => {
                        let now = Instant::now();
                        let elapsed = now.duration_since(last_repaint);
                        // Through the pacing helper even when due: a plain immediate
                        // request makes egui draw two frames.
                        let wait =
                            crate::ui::app::progress_frame_interval().saturating_sub(elapsed);
                        crate::ui::app::request_frame_after(&repaint_ctx, wait);
                        if wait.is_zero() {
                            last_repaint = now;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    std::thread::spawn(move || {
        let operation_id = options.operation_id.clone();
        let mod_enabled_overrides: HashMap<String, bool> = selected_mod_states
            .into_iter()
            .map(|(name, enabled)| (name.to_lowercase(), enabled))
            .collect();
        info!("Spawning repository sync worker for mode {:?}", mode);
        crate::core::utils::work_priority::apply_to_current_thread();
        let rt = match crate::core::utils::work_priority::work_runtime_builder().build() {
            Ok(rt) => rt,
            Err(err) => {
                error!("Failed to build tokio runtime for repository sync: {}", err);
                send_progress_event(
                    &progress_tx,
                    ProgressEvent::Failed(format!("Failed to initialize sync runtime: {}", err)),
                    &operation_id,
                );
                return;
            }
        };
        rt.block_on(async {
            let mut retries = PipelineRetries::default();
            let mut attempt_options = options;
            loop {
                run_repository_pipeline(
                    repository_url.clone(),
                    local_path.clone(),
                    mod_enabled_overrides.clone(),
                    progress_tx.clone(),
                    mode,
                    attempt_options.clone(),
                    &mut retries,
                )
                .await;
                let Some(reason) = retries.next.take() else {
                    break;
                };
                if *attempt_options.cancel_rx.borrow() {
                    send_progress_event(
                        &progress_tx,
                        ProgressEvent::Cancelled,
                        &attempt_options.operation_id,
                    );
                    break;
                }
                attempt_options.discard_prepared_queue = true;
                attempt_options.force_redownload = false;
                attempt_options.force_full_downloads |=
                    matches!(reason, PipelineRetry::Verification);
            }
        });
    })
}

#[cfg(test)]
#[path = "rollback_tests.rs"]
mod rollback_tests;

#[cfg(test)]
#[path = "prepared_queue_tests.rs"]
mod prepared_queue_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::db::{FoxyDb, params};

    #[test]
    fn queue_rebuild_and_verification_retry_have_independent_limits() {
        let mut retries = PipelineRetries::default();
        assert!(retries.request(PipelineRetry::EmptyQueue));
        assert!(matches!(
            retries.next.take(),
            Some(PipelineRetry::EmptyQueue)
        ));
        assert!(!retries.request(PipelineRetry::EmptyQueue));
        assert!(retries.request(PipelineRetry::Verification));
        assert!(matches!(
            retries.next.take(),
            Some(PipelineRetry::Verification)
        ));
        assert!(!retries.request(PipelineRetry::Verification));
        assert!(retries.next.is_none());
    }

    #[tokio::test]
    async fn reverted_shared_files_invalidate_siblings_and_parent_baselines() {
        let db = crate::core::tasks::db_turso::build_test_database().await;
        let fdb = FoxyDb::from_turso(db.clone());
        for (id, repo_url, root, checksum) in [
            (
                1i64,
                "https://repo.example.invalid/RepoAlpha/",
                "R:/Mods/Shared",
                "NEW",
            ),
            (
                2,
                "https://repo.example.invalid/RepoBeta/",
                "R:/Mods/Shared",
                "NEW",
            ),
            (
                3,
                "https://repo.example.invalid/RepoGamma/",
                "R:/Mods/Shared",
                "OLD",
            ),
            (
                4,
                "https://repo.example.invalid/RepoAlpha/",
                "R:/Mods/Other",
                "NEW",
            ),
        ] {
            let file_path = format!("{root}/@mod_01/data.pbo");
            let file_path = if id == 3 && cfg!(windows) {
                file_path.replace('/', "\\").to_lowercase()
            } else {
                file_path
            };
            fdb.execute(
                "INSERT INTO repositories (id, name, remote_url, local_path, local_checksum, remote_checksum, local_content_hash) \
                 VALUES (?, 'RepoAlpha', ?, ?, ?, ?, 'BASELINE')",
                params![id, repo_url, root, checksum, checksum],
            ).await.unwrap();
            fdb.execute(
                "INSERT INTO addons (id, name, remote_path, local_path, required, enabled, local_checksum, remote_checksum, local_content_hash) \
                 VALUES (?, '@mod_01', ?, ?, 1, 1, ?, ?, 'BASELINE')",
                params![id, format!("{repo_url}@mod_01/"), format!("{root}/@mod_01"), checksum, checksum],
            ).await.unwrap();
            fdb.execute(
                "INSERT INTO files (id, name, remote_path, local_path, local_checksum, remote_checksum, local_content_hash, length) \
                 VALUES (?, 'data.pbo', ?, ?, ?, ?, 'BASELINE', 4)",
                params![id, format!("{repo_url}@mod_01/data.pbo"), file_path, checksum, checksum],
            ).await.unwrap();
            fdb.execute(
                "INSERT INTO subfiles (file_id, path, local_checksum, remote_checksum, local_length, remote_length, local_start, remote_start) \
                 VALUES (?, 'part0', ?, ?, 4, 4, 1, 1)",
                params![id, checksum, checksum],
            ).await.unwrap();
            fdb.execute(
                "INSERT INTO repository_addons (repository_id, addon_id) VALUES (?, ?)",
                params![id, id],
            )
            .await
            .unwrap();
            fdb.execute(
                "INSERT INTO addon_files (addon_id, file_id) VALUES (?, ?)",
                params![id, id],
            )
            .await
            .unwrap();
        }
        fdb.execute(
            "INSERT INTO files (id, local_path, local_checksum, remote_checksum, local_content_hash) VALUES (5, NULL, 'NEW', 'NEW', 'BASELINE')",
            params![],
        ).await.unwrap();
        fdb.execute(
            "INSERT INTO files (id, local_path, local_checksum, remote_checksum, local_content_hash) VALUES (6, 'R:/Mods/Shared/@mod_01/untouched.pbo', 'NEW', 'NEW', 'BASELINE')",
            params![],
        ).await.unwrap();
        fdb.execute(
            "INSERT INTO addon_files (addon_id, file_id) VALUES (1, 6)",
            params![],
        )
        .await
        .unwrap();
        let context = Arc::new(FoxyContext::new(db, reqwest::Client::new()));
        let sibling_url = "https://repo.example.invalid/RepoBeta/";
        let sibling_context = Arc::new(
            context
                .as_ref()
                .clone()
                .with_target_local_path("R:/Mods/Shared"),
        );
        let payload = serde_json::to_string(&vec![ModDiffSummary {
            name: "@mod_02".into(),
            needs_update: true,
            total_bytes: 4,
            files: Vec::new(),
        }])
        .unwrap();
        save_pending_update_for_context(sibling_context.clone(), sibling_url, &payload)
            .await
            .unwrap();
        assert_eq!(
            pending_update_mod_scope(sibling_context.clone(), sibling_url).await,
            Some(HashSet::from(["@mod_02".to_string()]))
        );
        assert_eq!(
            invalidate_local_hash_baseline(context.clone(), &HashSet::new())
                .await
                .unwrap(),
            0
        );
        invalidate_local_hash_baseline(context.clone(), &HashSet::from([1]))
            .await
            .unwrap();
        assert_eq!(
            pending_update_mod_scope(sibling_context.clone(), sibling_url).await,
            Some(HashSet::from([
                "@mod_01".to_string(),
                "@mod_02".to_string()
            ]))
        );
        assert_eq!(
            fetch_pending_update_for_context(sibling_context, sibling_url)
                .await
                .unwrap(),
            Some(payload)
        );
        assert_eq!(
            pre_propagate_sibling_checksums(
                context.clone(),
                "https://repo.example.invalid/RepoAlpha/"
            )
            .await,
            0
        );
        assert_eq!(
            pre_propagate_sibling_checksums(
                context.clone(),
                "https://repo.example.invalid/RepoBeta/"
            )
            .await,
            0
        );
        assert_eq!(
            invalidate_local_hash_baseline(context, &HashSet::from([1]))
                .await
                .unwrap(),
            0
        );

        for table in ["files", "addons", "repositories"] {
            let rows = fdb.query_all(&format!("SELECT id, local_checksum, remote_checksum, local_content_hash FROM {table} ORDER BY id"), params![]).await.unwrap();
            for row in &rows[..3] {
                let local = row.get_string("local_checksum").unwrap();
                if table == "files" {
                    assert!(local.is_empty());
                } else {
                    assert!(!local.is_empty());
                    assert_ne!(local, row.get_string("remote_checksum").unwrap());
                }
                assert_eq!(row.get_string("local_content_hash").unwrap(), "", "{table}");
                assert!(!row.get_string("remote_checksum").unwrap().is_empty());
            }
            assert_eq!(
                rows[3].get_string("local_checksum").unwrap(),
                "NEW",
                "{table}"
            );
            assert_eq!(
                rows[3].get_string("local_content_hash").unwrap(),
                "BASELINE",
                "{table}"
            );
            if table == "files" {
                assert_eq!(rows[4].get_string("local_checksum").unwrap(), "NEW");
                assert_eq!(rows[5].get_string("local_checksum").unwrap(), "NEW");
                assert_eq!(
                    rows[5].get_string("local_content_hash").unwrap(),
                    "BASELINE"
                );
            }
        }
        let parts = fdb.query_all("SELECT file_id, local_checksum, local_length, local_start FROM subfiles ORDER BY file_id", params![]).await.unwrap();
        for part in &parts[..3] {
            assert_eq!(part.get_string("local_checksum").unwrap(), "");
            assert_eq!(part.get_i64("local_length").unwrap(), 0);
            assert_eq!(part.get_i64("local_start").unwrap(), 0);
        }
        assert_eq!(parts[3].get_string("local_checksum").unwrap(), "NEW");
        assert_eq!(parts[3].get_i64("local_length").unwrap(), 4);
        assert_eq!(parts[3].get_i64("local_start").unwrap(), 1);
    }

    #[tokio::test]
    async fn checksum_reconciliation_updates_only_target_repository_instance() {
        let db = crate::core::tasks::db_turso::build_test_database().await;
        let fdb = FoxyDb::from_turso(db.clone());
        fdb.execute(
            "INSERT INTO repositories \
                 (id, name, remote_url, local_path, local_checksum, remote_checksum) \
             VALUES \
                 (1, 'Shared', 'https://example.invalid/repo/', 'C:/shared', 'SHARED_OLD', 'REMOTE'), \
                 (2, 'Standalone', 'https://example.invalid/repo/', 'D:/standalone', 'TARGET_OLD', 'REMOTE')",
            params![],
        )
        .await
        .expect("insert repository instances");

        let context = Arc::new(
            FoxyContext::new(db.clone(), reqwest::Client::new())
                .with_target_local_path("D:/standalone"),
        );
        assert_eq!(
            reconcile_target_repository_local_checksum(context, "https://example.invalid/repo/")
                .await
                .expect("reconcile target checksum"),
            1
        );

        let shared = fdb
            .query_one(
                "SELECT local_checksum FROM repositories WHERE id = 1",
                params![],
            )
            .await
            .expect("load shared instance")
            .expect("shared instance missing");
        let standalone = fdb
            .query_one(
                "SELECT local_checksum FROM repositories WHERE id = 2",
                params![],
            )
            .await
            .expect("load standalone instance")
            .expect("standalone instance missing");
        assert_eq!(shared.get_string("local_checksum").unwrap(), "SHARED_OLD");
        assert_eq!(standalone.get_string("local_checksum").unwrap(), "REMOTE");
    }

    #[tokio::test]
    async fn part_less_repository_detection_is_scoped_to_repository_instance() {
        let db = crate::core::tasks::db_turso::build_test_database().await;
        let fdb = FoxyDb::from_turso(db.clone());
        // Two repository instances of the same URL in different folders.
        fdb.execute(
            "INSERT INTO repositories (id, name, remote_url, local_path) VALUES \
                 (1, 'Healthy', 'https://example.invalid/repo/', 'C:/space'), \
                 (2, 'PartLess', 'https://example.invalid/repo/', 'D:/standalone'), \
                 (3, 'WholeFile', 'https://example.invalid/repo/', 'E:/wholefile')",
            params![],
        )
        .await
        .expect("insert repositories");
        fdb.execute(
            "INSERT INTO addons (id, name, remote_path, local_path, required) VALUES \
                 (10, 'a1', 'rp1', 'lp1', 1), (20, 'a2', 'rp2', 'lp2', 1), (30, 'a3', 'rp3', 'lp3', 1)",
            params![],
        )
        .await
        .expect("insert addons");
        // file 100/200 have NULL tree hash; file 300 carries a tree hash (a
        // legitimate whole-file manifest entry).
        fdb.execute(
            "INSERT INTO files (id, name, remote_path, local_path, local_checksum) VALUES \
                 (100, 'f1', 'frp1', 'flp1', ''), (200, 'f2', 'frp2', 'flp2', ''), \
                 (300, 'f3', 'frp3', 'flp3', 'TREEHASH')",
            params![],
        )
        .await
        .expect("insert files");
        fdb.execute(
            "INSERT INTO repository_addons (repository_id, addon_id) VALUES (1, 10), (2, 20), (3, 30)",
            params![],
        )
        .await
        .expect("insert repository_addons");
        fdb.execute(
            "INSERT INTO addon_files (addon_id, file_id) VALUES (10, 100), (20, 200), (30, 300)",
            params![],
        )
        .await
        .expect("insert addon_files");
        // Only the healthy instance (repo 1) has a part row; the standalone
        // instance (repo 2) has unhashed files but zero parts.
        fdb.execute(
            "INSERT INTO subfiles (file_id, path, remote_length, remote_start, remote_checksum, data_order) \
                 VALUES (100, 'p1', 1, 0, 'c1', 0)",
            params![],
        )
        .await
        .expect("insert subfile");

        assert!(
            !repository_has_files_but_no_parts(&fdb, 1).await,
            "healthy instance has parts and must not be flagged"
        );
        assert!(
            repository_has_files_but_no_parts(&fdb, 2).await,
            "standalone instance has unhashed files but no parts and must be flagged"
        );
        assert!(
            !repository_has_files_but_no_parts(&fdb, 3).await,
            "legitimate whole-file manifest (tree hash present, no parts) must not be flagged"
        );
    }

    #[tokio::test]
    async fn repository_with_no_files_is_not_flagged_as_part_less() {
        let db = crate::core::tasks::db_turso::build_test_database().await;
        let fdb = FoxyDb::from_turso(db.clone());
        fdb.execute(
            "INSERT INTO repositories (id, name, remote_url, local_path) VALUES \
                 (1, 'Empty', 'https://example.invalid/repo/', 'C:/empty')",
            params![],
        )
        .await
        .expect("insert repository");
        // No addons/files linked: an empty repo is not the part-less corruption.
        assert!(!repository_has_files_but_no_parts(&fdb, 1).await);
    }

    #[test]
    fn pending_update_recorded_requires_known_differing_remote() {
        // No remote checksum known yet → not a recorded pending update.
        assert!(!pending_update_recorded("", "LOCAL"));
        assert!(!pending_update_recorded("   ", "LOCAL"));
        // Remote equals local (case/whitespace-insensitive) → already up to date.
        assert!(!pending_update_recorded("ABC", "abc"));
        assert!(!pending_update_recorded(" ABC ", "abc"));
        // Remote differs from local → genuine pending update.
        assert!(pending_update_recorded("ABC", "DEF"));
        assert!(pending_update_recorded("ABC", ""));
    }

    #[test]
    fn addons_whose_kept_files_are_missing_or_resized_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("kept.pbo");
        std::fs::write(&kept, b"12345").unwrap();
        let kept = kept.to_string_lossy().into_owned();
        let missing = dir
            .path()
            .join("missing.pbo")
            .to_string_lossy()
            .into_owned();
        let file = |addon: &str, path: &str, length: Option<u64>| KeptFile {
            addon: addon.to_string(),
            path: path.to_string(),
            length,
            content_hash: String::new(),
        };

        assert!(addons_with_changed_files(&[file("@mod_01", &kept, Some(5))]).is_empty());
        assert!(addons_with_changed_files(&[file("@mod_01", &kept, None)]).is_empty());
        assert_eq!(
            addons_with_changed_files(&[file("@mod_01", &kept, Some(4))]),
            HashSet::from(["@mod_01".to_string()])
        );
        assert_eq!(
            addons_with_changed_files(&[
                file("@mod_01", &kept, Some(5)),
                file("@mod_02", &missing, Some(5)),
            ]),
            HashSet::from(["@mod_02".to_string()])
        );
    }

    #[test]
    fn same_size_content_drift_outside_the_queue_invalidates_reuse() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("kept.bin");
        std::fs::write(&path, b"original").unwrap();
        let baseline =
            crate::core::utils::content_hash::fast_file_content_hash(path.to_str().unwrap())
                .unwrap();
        let file = KeptFile {
            addon: "@mod_02".into(),
            path: path.to_string_lossy().into_owned(),
            length: Some(8),
            content_hash: baseline,
        };
        assert!(addons_with_changed_files(std::slice::from_ref(&file)).is_empty());
        std::fs::write(&path, b"replaced").unwrap();
        assert_eq!(
            addons_with_changed_files(&[file]),
            HashSet::from(["@mod_02".into()])
        );
    }

    #[test]
    fn prepared_queue_reuse_requires_pending_update_and_unchanged_remote() {
        // No pending update → never reuse, regardless of probe.
        assert!(!prepared_queue_reuse_is_safe("ABC", "ABC", Some("ABC")));
        assert!(!prepared_queue_reuse_is_safe("", "", Some("")));
        // Pending update but the probe could not be obtained → do not reuse.
        assert!(!prepared_queue_reuse_is_safe("REMOTE", "LOCAL", None));
        // Pending update but the remote changed since the queue was built → rebuild.
        assert!(!prepared_queue_reuse_is_safe(
            "REMOTE",
            "LOCAL",
            Some("REMOTE_NEW")
        ));
        // Pending update and the probe matches the stored remote → safe to reuse.
        assert!(prepared_queue_reuse_is_safe(
            "REMOTE",
            "LOCAL",
            Some("REMOTE")
        ));
        // Match is case- and whitespace-insensitive like the rest of the gate.
        assert!(prepared_queue_reuse_is_safe(
            "REMOTE",
            "LOCAL",
            Some(" remote ")
        ));
    }

    #[test]
    fn auto_rebenchmark_waits_for_threshold() {
        assert!(!should_rebenchmark_auto_profile(
            HashIoProfilePreference::Auto,
            false,
            99,
            100
        ));
        assert!(should_rebenchmark_auto_profile(
            HashIoProfilePreference::Auto,
            false,
            100,
            100
        ));
    }

    #[test]
    fn auto_rebenchmark_requires_auto_without_pending_work() {
        assert!(!should_rebenchmark_auto_profile(
            HashIoProfilePreference::Auto,
            true,
            200,
            100
        ));
        assert!(!should_rebenchmark_auto_profile(
            HashIoProfilePreference::Balanced,
            false,
            200,
            100
        ));
        assert!(!should_rebenchmark_auto_profile(
            HashIoProfilePreference::Auto,
            false,
            200,
            0
        ));
    }

    #[test]
    fn auto_rebenchmark_schedule_uses_ten_percent_milestones() {
        let mut schedule = AutoRebenchmarkSchedule::new(1_000).unwrap();

        assert_eq!(
            schedule.next_milestone(),
            Some(AutoRebenchmarkMilestone {
                percent: 10,
                threshold_bytes: 100,
            })
        );
        assert_eq!(schedule.take_crossed_milestone(99), None);
        assert_eq!(
            schedule.take_crossed_milestone(100),
            Some(AutoRebenchmarkMilestone {
                percent: 10,
                threshold_bytes: 100,
            })
        );
        assert_eq!(
            schedule.next_milestone(),
            Some(AutoRebenchmarkMilestone {
                percent: 20,
                threshold_bytes: 200,
            })
        );
    }

    #[test]
    fn auto_rebenchmark_schedule_skips_milestones_already_crossed_by_a_completion_jump() {
        let mut schedule = AutoRebenchmarkSchedule::new(1_000).unwrap();

        assert_eq!(
            schedule.take_crossed_milestone(450),
            Some(AutoRebenchmarkMilestone {
                percent: 10,
                threshold_bytes: 100,
            })
        );
        assert_eq!(
            schedule.next_milestone(),
            Some(AutoRebenchmarkMilestone {
                percent: 50,
                threshold_bytes: 500,
            })
        );
    }

    #[test]
    fn auto_rebenchmark_schedule_stops_before_download_completion() {
        let mut schedule = AutoRebenchmarkSchedule::new(10).unwrap();

        assert_eq!(schedule.take_crossed_milestone(10).unwrap().percent, 10);
        assert_eq!(schedule.next_milestone(), None);
    }

    #[test]
    fn confirmation_preflight_builds_a_download_plan_without_downloading() {
        assert!(should_build_download_plan(SyncMode::RecheckOnly, true));
        assert!(!should_build_download_plan(SyncMode::RecheckOnly, false));
        assert!(should_build_download_plan(SyncMode::Download, false));
    }

    #[test]
    fn large_full_downloads_are_hashed_on_arrival_and_small_ones_batched() {
        assert!(should_flush_incremental_hash_batch(
            1,
            64 * 1024 * 1024,
            64 * 1024 * 1024,
            false
        ));
        assert!(!should_flush_incremental_hash_batch(
            1,
            4 * 1024 * 1024,
            4 * 1024 * 1024,
            false
        ));
        // A patched file brings its own checksums; nothing to read while warm.
        assert!(!should_flush_incremental_hash_batch(
            1,
            64 * 1024 * 1024,
            64 * 1024 * 1024,
            true
        ));
        assert!(should_flush_incremental_hash_batch(
            INCREMENTAL_HASH_MIN_FILES,
            0,
            0,
            true
        ));
        assert!(should_flush_incremental_hash_batch(
            1,
            INCREMENTAL_HASH_MIN_BYTES,
            0,
            true
        ));
    }

    #[test]
    fn local_quick_check_does_not_prepare_a_remote_download_plan() {
        assert!(!should_build_download_plan(SyncMode::QuickCheckOnly, false));
    }

    #[test]
    fn prepared_queue_from_a_check_is_reusable_when_the_probe_matches() {
        assert!(prepared_queue_reuse_is_safe(
            "REMOTE",
            "LOCAL",
            Some("remote")
        ));
        assert!(!prepared_queue_reuse_is_safe(
            "REMOTE",
            "LOCAL",
            Some("MOVED")
        ));
    }

    #[test]
    fn check_only_delta_refresh_waits_for_pending_updates() {
        assert!(!should_refresh_delta_plan_after_quick_verify(
            false, false, false
        ));
        assert!(should_refresh_delta_plan_after_quick_verify(
            false, true, false
        ));
    }

    #[test]
    fn delta_refresh_skips_download_plan_or_already_refreshed_paths() {
        assert!(!should_refresh_delta_plan_after_quick_verify(
            true, true, false
        ));
        assert!(!should_refresh_delta_plan_after_quick_verify(
            false, true, true
        ));
    }

    #[test]
    fn cached_pending_scope_prevalidates_quick_verify() {
        let mut scope = HashSet::new();
        scope.insert("@ace3".to_string());

        assert!(quick_verify_already_eligible(Some(&scope)));
    }

    #[test]
    fn missing_or_empty_pending_scope_keeps_quick_verify_preflight() {
        let empty_scope = HashSet::new();

        assert!(!quick_verify_already_eligible(None));
        assert!(!quick_verify_already_eligible(Some(&empty_scope)));
    }

    #[test]
    fn remote_metadata_rechecks_defer_fresh_part_inserts_until_tree_load() {
        assert!(should_defer_remote_metadata_part_inserts(
            SyncMode::RemoteRefreshOnly,
            false
        ));
        assert!(should_defer_remote_metadata_part_inserts(
            SyncMode::RecheckOnly,
            false
        ));
        assert!(should_defer_remote_metadata_part_inserts(
            SyncMode::Download,
            false
        ));
    }

    #[test]
    fn part_insert_deferral_skips_quick_check_and_force_redownload() {
        assert!(!should_defer_remote_metadata_part_inserts(
            SyncMode::QuickCheckOnly,
            false
        ));
        assert!(!should_defer_remote_metadata_part_inserts(
            SyncMode::RemoteRefreshOnly,
            true
        ));
    }

    #[test]
    fn only_force_redownload_queues_targets_during_remote_metadata() {
        assert!(should_queue_download_targets_during_remote_metadata(
            SyncMode::Download,
            true
        ));
        assert!(!should_queue_download_targets_during_remote_metadata(
            SyncMode::RemoteRefreshOnly,
            false
        ));
        assert!(!should_queue_download_targets_during_remote_metadata(
            SyncMode::RemoteRefreshOnly,
            true
        ));
        assert!(!should_queue_download_targets_during_remote_metadata(
            SyncMode::Download,
            false
        ));
    }

    #[test]
    fn force_redownload_skips_bootstrap_tree_load_on_download() {
        assert!(!should_load_bootstrap_tree(false, true, SyncMode::Download));
        assert!(!should_load_bootstrap_tree(true, false, SyncMode::Download));
        assert!(should_load_bootstrap_tree(false, false, SyncMode::Download));
        assert!(should_load_bootstrap_tree(
            false,
            true,
            SyncMode::RecheckOnly
        ));
    }

    #[test]
    fn a_fresh_part_load_bootstraps_the_whole_tree_even_with_a_pending_scope() {
        assert!(scopes_tree_bootstrap(true, true, false));
        assert!(!scopes_tree_bootstrap(true, true, true));
        assert!(!scopes_tree_bootstrap(true, false, false));
        assert!(!scopes_tree_bootstrap(false, true, false));
    }

    #[test]
    fn a_recheck_reapplies_the_manifests_of_the_saved_pending_addons() {
        let saved = |name: &str, needs_update: bool| ModDiffSummary {
            name: name.to_string(),
            needs_update,
            total_bytes: 0,
            files: Vec::new(),
        };

        assert_eq!(
            recheck_reapplied_addons(&[saved("@Mod_01", true), saved("@mod_02", false)]),
            HashSet::from(["@mod_01".to_string()])
        );
        assert!(recheck_reapplied_addons(&[]).is_empty());
    }

    #[test]
    fn missing_addon_ratio_is_suspect_at_ninety_percent() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 10,
            missing_addons: 9,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };

        assert!(missing_addon_ratio_is_suspect(&summary));
    }

    #[test]
    fn missing_addon_ratio_ignores_small_repositories() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 4,
            missing_addons: 4,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };

        assert!(!missing_addon_ratio_is_suspect(&summary));
    }

    #[test]
    fn partial_missing_addon_ratio_catches_large_partial_redownloads() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 96,
            missing_addons: 51,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };

        assert!(!missing_addon_ratio_is_suspect(&summary));
        assert!(partial_missing_addon_ratio_is_suspect(&summary));
        assert!(suspect_full_redownload_guard_applies(
            &summary, false, true, false
        ));
    }

    #[test]
    fn partial_missing_addon_ratio_ignores_small_partial_updates() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 30,
            missing_addons: 10,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };

        assert!(!partial_missing_addon_ratio_is_suspect(&summary));
    }

    #[test]
    fn suspect_guard_requires_existing_state_or_recent_path_reset() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 20,
            missing_addons: 20,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };

        assert!(!suspect_full_redownload_guard_applies(
            &summary, false, false, false
        ));
        assert!(suspect_full_redownload_guard_applies(
            &summary, true, false, false
        ));
        assert!(suspect_full_redownload_guard_applies(
            &summary, false, true, false
        ));
        assert!(!suspect_full_redownload_guard_applies(
            &summary, true, true, true
        ));
    }

    // ── local_path_mismatch_guard_applies ───────────────────────────────

    #[test]
    fn suspect_guard_allows_empty_root_as_fresh_download_destination() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 20,
            missing_addons: 20,
            empty_repo_root: true,
            sample_paths: Vec::new(),
        };

        assert!(!suspect_full_redownload_guard_applies(
            &summary, true, true, false
        ));
    }

    #[test]
    fn local_path_mismatch_guard_applies_for_check_only_modes() {
        assert!(local_path_mismatch_guard_applies(SyncMode::RecheckOnly));
        assert!(local_path_mismatch_guard_applies(
            SyncMode::RemoteRefreshOnly
        ));
    }

    #[test]
    fn local_path_mismatch_guard_skips_download_and_other_modes() {
        assert!(!local_path_mismatch_guard_applies(SyncMode::Download));
        assert!(!local_path_mismatch_guard_applies(SyncMode::QuickCheckOnly));
        assert!(!local_path_mismatch_guard_applies(
            SyncMode::RecheckIntegrity
        ));
    }

    // ── format_suspect_full_redownload_message ──────────────────────────

    #[test]
    fn format_suspect_message_includes_missing_counts() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 10,
            missing_addons: 9,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };
        let message = format_suspect_full_redownload_message("C:/repo", &summary);
        assert!(message.contains("9/10 enabled addon folders are missing"));
        assert!(message.contains("Force redownload"));
    }

    #[test]
    fn format_suspect_message_without_samples_omits_sample_suffix() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 10,
            missing_addons: 9,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };
        let message = format_suspect_full_redownload_message("C:/repo", &summary);
        assert!(!message.contains("Sample missing addon paths"));
    }

    #[test]
    fn format_suspect_message_with_samples_lists_them() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 10,
            missing_addons: 9,
            empty_repo_root: false,
            sample_paths: vec!["C:/repo/@ace".to_string(), String::new()],
        };
        let message = format_suspect_full_redownload_message("C:/repo", &summary);
        assert!(message.contains("Sample missing addon paths:"));
        assert!(message.contains("@ace"));
    }

    // ── AutoRebenchmarkSchedule edges ───────────────────────────────────

    #[test]
    fn auto_rebenchmark_schedule_zero_total_is_none() {
        assert!(AutoRebenchmarkSchedule::new(0).is_none());
    }

    #[test]
    fn auto_rebenchmark_threshold_rounds_up_and_floors_at_one() {
        let schedule = AutoRebenchmarkSchedule::new(1_000).unwrap();
        assert_eq!(schedule.threshold_for_percent(10), 100);
        assert_eq!(schedule.threshold_for_percent(25), 250);

        // Tiny totals still produce a threshold of at least one byte.
        let tiny = AutoRebenchmarkSchedule::new(5).unwrap();
        assert_eq!(tiny.threshold_for_percent(10), 1);
    }

    #[test]
    fn auto_rebenchmark_advance_past_skips_multiple_milestones() {
        let mut schedule = AutoRebenchmarkSchedule::new(1_000).unwrap();
        // Jumping straight past 30% should leave 40% as the next milestone.
        assert_eq!(schedule.take_crossed_milestone(350).unwrap().percent, 10);
        assert_eq!(schedule.next_milestone().unwrap().percent, 40);
    }

    // ── suspect ratio boundaries ────────────────────────────────────────

    #[test]
    fn missing_addon_ratio_below_ninety_percent_is_not_suspect() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 10,
            missing_addons: 8,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };
        assert!(!missing_addon_ratio_is_suspect(&summary));
    }

    #[test]
    fn partial_missing_requires_minimum_missing_count() {
        let just_below = MissingAddonPathSummary {
            enabled_addons: 30,
            missing_addons: 19,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };
        let at_minimum = MissingAddonPathSummary {
            enabled_addons: 30,
            missing_addons: 20,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };
        assert!(!partial_missing_addon_ratio_is_suspect(&just_below));
        assert!(partial_missing_addon_ratio_is_suspect(&at_minimum));
    }

    #[test]
    fn suspect_guard_respects_allow_override() {
        let summary = MissingAddonPathSummary {
            enabled_addons: 10,
            missing_addons: 10,
            empty_repo_root: false,
            sample_paths: Vec::new(),
        };
        // Would be suspect, but the explicit force-redownload override disables it.
        assert!(suspect_full_redownload_guard_applies(
            &summary, true, false, false
        ));
        assert!(!suspect_full_redownload_guard_applies(
            &summary, true, false, true
        ));
    }

    struct SharedCleanupSeed {
        temp: tempfile::TempDir,
        context: Arc<FoxyContext>,
        main_url: &'static str,
        sibling_url: String,
        root_str: String,
        kept: std::path::PathBuf,
        candidate: std::path::PathBuf,
        server: tokio::task::JoinHandle<()>,
    }

    async fn seed_shared_cleanup_fixture(
        sibling_publishes_candidate: bool,
        sibling_already_at_new_checksum: bool,
        sibling_enabled: bool,
    ) -> SharedCleanupSeed {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Shared");
        let addon_dir = root.join("@mod_01");
        std::fs::create_dir_all(&addon_dir).unwrap();
        let kept = addon_dir.join("kept.pbo");
        let candidate = addon_dir.join("obsolete.pbo");
        std::fs::write(&kept, b"keep").unwrap();
        std::fs::write(&candidate, b"drop").unwrap();

        let kept_content_hash =
            crate::core::utils::content_hash::fast_file_content_hash(&kept.to_string_lossy())
                .unwrap();
        let stale_folder_hash =
            crate::core::utils::content_hash::calculate_addon_folder_content_hash(&addon_dir)
                .unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sibling_url = format!("http://{}/", listener.local_addr().unwrap());
        let addon_checksum = if sibling_publishes_candidate {
            "ADDON_WITH_OBSOLETE"
        } else {
            "ADDON_NEW"
        };
        let repo_addons_body = serde_json::json!({
            "checksum": "REPO_NEW",
            "requiredMods": [{"modName": "@mod_01", "checkSum": addon_checksum, "enabled": sibling_enabled}],
            "optionalMods": []
        })
        .to_string();
        let addon_manifest_body = if sibling_publishes_candidate {
            serde_json::json!({
                "checksum": addon_checksum,
                "files": [
                    {
                        "path": "kept.pbo", "checksum": "KEPT", "length": 4,
                        "parts": [{"path": "kept.pbo", "checksum": "KEPT_PART", "start": 0, "length": 4}]
                    },
                    {
                        "path": "obsolete.pbo", "checksum": "OBSOLETE", "length": 4,
                        "parts": [{"path": "obsolete.pbo", "checksum": "OBSOLETE_PART", "start": 0, "length": 4}]
                    }
                ]
            })
            .to_string()
        } else {
            serde_json::json!({
                "checksum": addon_checksum,
                "files": [{
                    "path": "kept.pbo", "checksum": "KEPT", "length": 4,
                    "parts": [{"path": "kept.pbo", "checksum": "KEPT_PART", "start": 0, "length": 4}]
                }]
            })
            .to_string()
        };
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let length = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..length]);
                let path = request.split_whitespace().nth(1).unwrap_or_default();
                let body = match path {
                    "/repo.json" => {
                        r#"{"repoName":"RepoAlpha","checksum":"REPO_NEW","foxyMode":"FoxyModeV1"}"#
                    }
                    "/foxy_addons.json" => &repo_addons_body,
                    "/@mod_01/foxy_addon.json" => &addon_manifest_body,
                    _ => panic!("Unexpected fixture request: {path}"),
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let root_str = root.to_string_lossy().replace('\\', "/");
        let addon_str = addon_dir.to_string_lossy().replace('\\', "/");
        let kept_str = kept.to_string_lossy().replace('\\', "/");
        let candidate_str = candidate.to_string_lossy().replace('\\', "/");
        let sibling_repo_checksum = if sibling_already_at_new_checksum {
            "REPO_NEW"
        } else {
            "REPO_OLD"
        };
        let sibling_addon_checksum = if sibling_already_at_new_checksum {
            addon_checksum
        } else {
            "ADDON_OLD"
        };

        let db_handle = crate::core::tasks::db_turso::build_test_database().await;
        let db = FoxyDb::from_turso(db_handle.clone());
        let main_url = "http://repo.example.invalid:8080/";
        db.execute(
            "INSERT INTO repositories \
             (id,name,remote_url,local_path,local_checksum,remote_checksum,local_content_hash,foxy_mode) VALUES \
             (1,'MainRepo',?,?,'ADDON_OLD','ADDON_NEW',?,'FoxyModeV1'), \
             (2,'RepoAlpha',?,?,'REPO_OLD',?,'sibling-content','FoxyModeV1')",
            params![
                main_url,
                format!("{root_str}/"),
                stale_folder_hash.clone(),
                sibling_url.clone(),
                format!("{root_str}/"),
                sibling_repo_checksum
            ],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO addons \
             (id,name,remote_path,local_path,enabled,required,local_checksum,remote_checksum,local_content_hash,data_order) VALUES \
             (1,'@mod_01',?,?,1,1,'ADDON_OLD','ADDON_NEW',?,0), \
             (2,'@mod_01',?,?,?,1,?,?,'',0)",
            params![
                format!("{main_url}@mod_01"),
                addon_str.clone(),
                stale_folder_hash,
                format!("{sibling_url}@mod_01"),
                addon_str,
                sibling_enabled,
                sibling_addon_checksum,
                sibling_addon_checksum
            ],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO repository_addons (repository_id,addon_id) VALUES (1,1),(2,2)",
            params![],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO files \
             (id,name,remote_path,local_path,local_checksum,remote_checksum,local_content_hash,length,data_order) VALUES \
             (10,'kept.pbo',?,?, 'KEPT','KEPT',?,4,0), \
             (11,'obsolete.pbo',?,?,'OBSOLETE','OBSOLETE','',4,1), \
             (20,'kept.pbo',?,?, 'KEPT','KEPT',?,4,0), \
             (21,'obsolete.pbo',?,?,'OBSOLETE','OBSOLETE','',4,1)",
            params![
                format!("{main_url}@mod_01/kept.pbo"),
                kept_str.clone(),
                kept_content_hash.clone(),
                format!("{main_url}@mod_01/obsolete.pbo"),
                candidate_str.clone(),
                format!("{sibling_url}@mod_01/kept.pbo"),
                kept_str.clone(),
                kept_content_hash,
                format!("{sibling_url}@mod_01/obsolete.pbo"),
                candidate_str
            ],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO addon_files (addon_id,file_id) VALUES (1,10),(2,20),(2,21)",
            params![],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO subfiles (file_id,path,local_length,local_start,remote_length,remote_start,local_checksum,remote_checksum,data_order) VALUES \
             (10,'kept.pbo#0',4,0,4,0,'KEPT_PART','KEPT_PART',0), \
             (20,'kept.pbo#0',4,0,4,0,'KEPT_PART','KEPT_PART',0), \
             (21,'obsolete.pbo#0',4,0,4,0,'OBSOLETE_PART','OBSOLETE_PART',0)",
            params![],
        )
        .await
        .unwrap();

        let context = Arc::new(
            FoxyContext::new(db_handle, reqwest::Client::new()).with_target_local_path(&root_str),
        );
        SharedCleanupSeed {
            temp,
            context,
            main_url,
            sibling_url,
            root_str,
            kept,
            candidate,
            server,
        }
    }

    async fn run_shared_cleanup_fixture(
        sibling_publishes_candidate: bool,
        sibling_already_at_new_checksum: bool,
    ) -> (
        tempfile::TempDir,
        Arc<FoxyContext>,
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        let seed = seed_shared_cleanup_fixture(
            sibling_publishes_candidate,
            sibling_already_at_new_checksum,
            true,
        )
        .await;
        let overrides = HashMap::new();
        let cleanup_mods = collect_cleanup_scope_mods(
            &seed.context,
            seed.main_url,
            &HashSet::new(),
            false,
            &overrides,
        )
        .await;
        assert!(cleanup_mods.contains("@mod_01"));

        let resolved = resolve_cleanup_and_shared_conflicts(
            seed.context.clone(),
            seed.main_url,
            &[(seed.sibling_url, format!("{}/", seed.root_str))],
            &cleanup_mods,
            &overrides,
        )
        .await
        .unwrap();
        seed.server.abort();

        if !resolved.unexpected_by_mod.is_empty() {
            let mut rollback = UpdateRollbackSession::new_for_instance(
                seed.temp.path(),
                seed.main_url,
                &seed.root_str,
            )
            .await
            .unwrap();
            for path in resolved.unexpected_by_mod.values().flatten() {
                rollback.remove_file(0, Path::new(path)).await.unwrap();
            }
            rollback.commit().await.unwrap();

            let settled = settle_cleanup_only_addons_after_removal(
                seed.context.clone(),
                seed.main_url,
                &HashSet::new(),
                &resolved.unexpected_by_mod,
                &overrides,
                None,
            )
            .await
            .unwrap();
            assert!(!settled.iter().any(|m| m.needs_update));
            propagate_checksums_to_siblings(seed.context.clone(), seed.main_url).await;
        }

        (seed.temp, seed.context, seed.kept, seed.candidate)
    }

    #[test]
    fn early_exit_clean_respects_prepare_plan_unexpected_files() {
        let clean_mods = Vec::new();
        let cleanup_mods = HashSet::from(["@mod_01".to_string()]);
        let empty_unexpected = HashMap::new();
        let non_empty_unexpected = HashMap::from([(
            "@mod_01".to_string(),
            vec!["R:/Mods/@mod_01/obsolete.pbo".to_string()],
        )]);

        assert!(should_early_exit_clean_before_queue(
            false,
            true,
            &clean_mods,
            &cleanup_mods,
            &empty_unexpected
        ));
        assert!(!should_early_exit_clean_before_queue(
            false,
            true,
            &clean_mods,
            &cleanup_mods,
            &non_empty_unexpected
        ));
        assert!(!should_early_exit_clean_before_queue(
            false,
            false,
            &clean_mods,
            &cleanup_mods,
            &empty_unexpected
        ));
        assert!(!should_early_exit_clean_before_queue(
            true,
            true,
            &clean_mods,
            &HashSet::new(),
            &empty_unexpected
        ));
    }

    #[tokio::test]
    async fn prepare_plan_exits_cleanly_when_sibling_still_owns_shared_file() {
        let seed = seed_shared_cleanup_fixture(true, false, true).await;
        let overrides = HashMap::new();
        let cleanup_mods = collect_cleanup_scope_mods(
            &seed.context,
            seed.main_url,
            &HashSet::new(),
            false,
            &overrides,
        )
        .await;
        assert!(cleanup_mods.contains("@mod_01"));

        let (tx, _rx) = tokio::sync::broadcast::channel(32);
        let mut mods = Vec::new();
        let unexpected = prepare_plan_cleanup_and_diff(
            &seed.context,
            seed.main_url,
            &[(seed.sibling_url, format!("{}/", seed.root_str))],
            &cleanup_mods,
            &overrides,
            &tx,
            "op-prepare-clean",
            &mut mods,
        )
        .await
        .unwrap();
        seed.server.abort();

        assert!(unexpected.is_empty());
        assert!(mods.is_empty());
        assert!(should_early_exit_clean_before_queue(
            false,
            true,
            &mods,
            &cleanup_mods,
            &unexpected
        ));
    }

    #[tokio::test]
    async fn prepare_plan_unshields_and_diffs_obsolete_file_from_stale_sibling() {
        for sibling_enabled in [true, false] {
            let seed = seed_shared_cleanup_fixture(false, false, sibling_enabled).await;
            let overrides = HashMap::new();
            let cleanup_mods = collect_cleanup_scope_mods(
                &seed.context,
                seed.main_url,
                &HashSet::new(),
                false,
                &overrides,
            )
            .await;
            assert!(cleanup_mods.contains("@mod_01"));

            let (tx, mut rx) = tokio::sync::broadcast::channel(32);
            let mut mods = Vec::new();
            let unexpected = prepare_plan_cleanup_and_diff(
                &seed.context,
                seed.main_url,
                &[(seed.sibling_url, format!("{}/", seed.root_str))],
                &cleanup_mods,
                &overrides,
                &tx,
                "op-prepare-unshield",
                &mut mods,
            )
            .await
            .unwrap();
            seed.server.abort();

            assert_eq!(unexpected.get("@mod_01").map(Vec::len), Some(1));
            assert_eq!(mods.len(), 1);
            assert!(mods[0].needs_update);
            assert_eq!(mods[0].files.len(), 1);
            assert_eq!(mods[0].files[0].change_kind, FileDiffKind::Deleted);
            assert!(!should_early_exit_clean_before_queue(
                false,
                true,
                &mods,
                &cleanup_mods,
                &unexpected
            ));
            let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
            assert!(events.iter().any(
                |event| matches!(event, ProgressEvent::CleanupPlan { files } if files.len() == 1)
            ));
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, ProgressEvent::Diff { .. }))
            );
        }
    }

    #[tokio::test]
    async fn shared_cleanup_removes_obsolete_file_after_refreshing_stale_sibling_even_for_deletion_only_update()
     {
        for sibling_at_new_checksum in [false, true] {
            let (_temp, context, kept, obsolete) =
                run_shared_cleanup_fixture(false, sibling_at_new_checksum).await;
            assert!(kept.exists(), "kept file must remain");
            assert!(
                !obsolete.exists(),
                "obsolete file must be deleted after sibling refresh (sibling_at_new_checksum={sibling_at_new_checksum})"
            );
            let db = context.db();
            let addons = db
                .query_all(
                    "SELECT id, local_checksum, remote_checksum, local_content_hash FROM addons ORDER BY id ASC",
                    params![],
                )
                .await
                .unwrap();
            assert_eq!(addons.len(), 2);
            for row in addons {
                assert_eq!(
                    row.get_string("local_checksum").unwrap(),
                    "ADDON_NEW",
                    "addon checksum must settle and propagate cleanly"
                );
                assert!(
                    !row.get_string("local_content_hash").unwrap().is_empty(),
                    "addon content hash must settle and propagate"
                );
            }
        }
    }

    #[tokio::test]
    async fn shared_cleanup_preserves_file_still_owned_by_refreshed_sibling() {
        let (_temp, _context, kept, shared_file) = run_shared_cleanup_fixture(true, false).await;
        assert!(kept.exists());
        assert!(
            shared_file.exists(),
            "file still published by refreshed sibling must stay on disk"
        );
    }

    #[tokio::test]
    async fn clearing_local_state_for_removed_paths_resets_unlinked_rows_only() {
        let db = FoxyDb::from_turso(crate::core::tasks::db_turso::build_test_database().await);
        db.execute(
            "INSERT INTO addons (id, name, remote_path, local_path, required, enabled) VALUES (1, '@mod_01', 'https://repo.example.invalid/@mod_01', 'R:/Mods/MainRepo/@mod_01', 1, 1)",
            params![],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO files (id, name, remote_path, local_path, local_checksum, remote_checksum, local_content_hash, length, data_order) VALUES \
             (10, 'old.bisign', 'https://repo.example.invalid/@mod_01/old.bisign', 'R:/Mods/MainRepo/@mod_01/old.bisign', 'OLD', 'OLD', 'HASH', 10, 0), \
             (11, 'kept.pbo', 'https://repo.example.invalid/@mod_01/kept.pbo', 'R:/Mods/MainRepo/@mod_01/kept.pbo', 'KEPT', 'KEPT', 'HASH', 10, 1)",
            params![],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO addon_files (addon_id, file_id) VALUES (1, 11)",
            params![],
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO subfiles (id, file_id, path, local_length, local_start, remote_length, remote_start, local_checksum, remote_checksum, data_order) VALUES \
             (100, 10, 'p0', 10, 0, 10, 0, 'PART_OLD', 'PART_OLD', 0), \
             (101, 11, 'p0', 10, 0, 10, 0, 'PART_KEPT', 'PART_KEPT', 0)",
            params![],
        )
        .await
        .unwrap();

        let mut unexpected = HashMap::new();
        unexpected.insert(
            "@mod_01".to_string(),
            vec![
                r"R:\Mods\MainRepo\@mod_01\old.bisign".to_string(),
                r"R:\Mods\MainRepo\@mod_01\kept.pbo".to_string(),
            ],
        );
        clear_local_state_for_removed_paths(&db, "https://repo.example.invalid/", &unexpected)
            .await;

        let unlinked = db
            .query_one(
                "SELECT local_checksum, local_content_hash FROM files WHERE id = 10",
                params![],
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unlinked.get_string("local_checksum").unwrap(), "");
        assert_eq!(unlinked.get_string("local_content_hash").unwrap(), "");
        let unlinked_part = db
            .query_one(
                "SELECT local_checksum FROM subfiles WHERE file_id = 10",
                params![],
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unlinked_part.get_string("local_checksum").unwrap(), "");

        let linked = db
            .query_one(
                "SELECT local_checksum, local_content_hash FROM files WHERE id = 11",
                params![],
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(linked.get_string("local_checksum").unwrap(), "KEPT");
        assert_eq!(linked.get_string("local_content_hash").unwrap(), "HASH");
    }
}
