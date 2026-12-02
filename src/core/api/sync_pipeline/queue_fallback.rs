//! Last-resort download queueing. When the ordinary planner cannot produce a
//! queue for work the repository still reports, or recovery leaves files whose
//! bytes are unknown, those files are queued for a whole-file download instead
//! of failing the update.

use crate::core::api::{FileDiffKind, ModDiffSummary};
use crate::core::db::{DbErr, DbValue};
use crate::core::models::context::FoxyContext;
use crate::core::models::repository::load_repository_by_remote_url;
use crate::core::tasks::init_database::read_chunk_ids;
use crate::core::utils::content_hash::normalize_path;
use log::warn;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Default)]
pub(super) struct FallbackQueue {
    pub(super) file_ids: HashSet<u64>,
    pub(super) mod_ids: HashSet<u64>,
}

#[derive(Debug)]
pub(super) enum PendingFallback {
    Queued(FallbackQueue),
    /// Every pending change is a removal the cleanup planner did not authorize.
    DeletionOnly(Vec<String>),
    Nothing,
}

#[derive(Clone, Debug)]
struct FileCandidate {
    file_id: u64,
    mod_id: u64,
    addon_name: String,
    file_name: String,
    remote_url: String,
    local_path: String,
    length: u64,
    local_checksum: String,
    remote_checksum: String,
}

#[derive(Debug, Default)]
struct PendingScope {
    /// Lowercase addon name -> lowercase names of files the diff says change.
    changed_files: HashMap<String, HashSet<String>>,
    deletion_only: Vec<String>,
}

fn pending_scope(mods: &[ModDiffSummary]) -> PendingScope {
    let mut scope = PendingScope::default();
    for addon in mods.iter().filter(|addon| addon.needs_update) {
        let changed: Vec<_> = addon
            .files
            .iter()
            .filter(|file| file.needs_update)
            .collect();
        if !changed.is_empty()
            && changed
                .iter()
                .all(|file| file.change_kind == FileDiffKind::Deleted)
        {
            scope.deletion_only.push(addon.name.clone());
            continue;
        }
        scope.changed_files.insert(
            addon.name.to_lowercase(),
            changed
                .iter()
                .filter(|file| file.change_kind != FileDiffKind::Deleted)
                .map(|file| file.name.to_lowercase())
                .collect(),
        );
    }
    scope
}

fn not_proven_clean(candidate: &FileCandidate, listed: bool, on_disk_length: Option<u64>) -> bool {
    listed
        || candidate.remote_checksum.trim().is_empty()
        || !candidate
            .local_checksum
            .trim()
            .eq_ignore_ascii_case(candidate.remote_checksum.trim())
        || on_disk_length != Some(candidate.length)
}

/// Comparison key for a path in database or canonical form; a canonical Windows
/// path carries a verbatim prefix the stored paths do not.
fn path_identity(raw: &str) -> String {
    let key = normalize_path(raw);
    if let Some(rest) = key.strip_prefix("//?/unc/") {
        return format!("//{rest}");
    }
    key.strip_prefix("//?/").map(str::to_string).unwrap_or(key)
}

fn within_roots(local_path: &str, roots: Option<&[PathBuf]>) -> bool {
    let Some(roots) = roots else {
        return true;
    };
    let path = path_identity(local_path);
    roots.iter().any(|root| {
        let root = path_identity(&root.to_string_lossy());
        path == root
            || path
                .strip_prefix(&root)
                .is_some_and(|suffix| suffix.starts_with('/'))
    })
}

async fn repository_file_candidates(
    context: &Arc<FoxyContext>,
    repository_url: &str,
) -> anyhow::Result<Vec<FileCandidate>> {
    let repository = load_repository_by_remote_url(context.clone(), repository_url).await?;
    let repository_id = i64::try_from(repository.id)?;
    let rows = context
        .db()
        .query_all(
            "SELECT DISTINCT f.id, af.addon_id, a.name AS addon_name, f.name AS file_name, \
             f.remote_path, f.local_path, f.length, f.local_checksum, f.remote_checksum \
             FROM repository_addons ra \
             JOIN addon_files af ON af.addon_id = ra.addon_id \
             JOIN addons a ON a.id = af.addon_id \
             JOIN files f ON f.id = af.file_id \
             WHERE ra.repository_id = ?",
            vec![DbValue::Int(repository_id)],
        )
        .await?;
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let (Ok(file_id), Ok(mod_id)) = (row.get_i64("id"), row.get_i64("addon_id")) else {
            continue;
        };
        let text = |column: &str| {
            row.get_opt_string(column)
                .ok()
                .flatten()
                .unwrap_or_default()
        };
        candidates.push(FileCandidate {
            file_id: u64::try_from(file_id).unwrap_or_default(),
            mod_id: u64::try_from(mod_id).unwrap_or_default(),
            addon_name: text("addon_name"),
            file_name: text("file_name"),
            remote_url: text("remote_path"),
            local_path: text("local_path"),
            length: row
                .get_opt_i64("length")
                .ok()
                .flatten()
                .and_then(|length| u64::try_from(length).ok())
                .unwrap_or_default(),
            local_checksum: text("local_checksum"),
            remote_checksum: text("remote_checksum"),
        });
    }
    Ok(candidates)
}

async fn on_disk_lengths(candidates: &[FileCandidate]) -> Vec<Option<u64>> {
    let paths: Vec<String> = candidates.iter().map(|c| c.local_path.clone()).collect();
    tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .map(|path| {
                std::fs::symlink_metadata(path)
                    .ok()
                    .filter(std::fs::Metadata::is_file)
                    .map(|meta| meta.len())
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Queue whole-file downloads for `candidates`. A file that already has a queue
/// row keeps it (and any patch plan); a new row drops stale patch and part rows
/// so the file transfers whole.
async fn queue_whole_files(
    context: &Arc<FoxyContext>,
    candidates: &[FileCandidate],
) -> Result<FallbackQueue, DbErr> {
    let mut queue = FallbackQueue::default();
    let usable: Vec<&FileCandidate> = candidates
        .iter()
        .filter(|candidate| {
            !candidate.remote_url.trim().is_empty() && !candidate.local_path.trim().is_empty()
        })
        .collect();
    let skipped = candidates.len() - usable.len();
    if skipped > 0 {
        warn!("Download fallback skipped {skipped} files without a download address or folder");
    }
    for chunk in usable.chunks(read_chunk_ids().max(1)) {
        let ids: Vec<i64> = chunk
            .iter()
            .filter_map(|candidate| i64::try_from(candidate.file_id).ok())
            .collect();
        let placeholders = vec!["?"; ids.len()].join(", ");
        let existing: HashSet<i64> = context
            .db()
            .query_all(
                &format!(
                    "SELECT file_id FROM download_target_file WHERE file_id IN ({placeholders})"
                ),
                ids.iter().copied().map(DbValue::Int).collect(),
            )
            .await?
            .iter()
            .filter_map(|row| row.get_i64("file_id").ok())
            .collect();
        let fresh: Vec<&&FileCandidate> = chunk
            .iter()
            .filter(|candidate| {
                i64::try_from(candidate.file_id).is_ok_and(|id| !existing.contains(&id))
            })
            .collect();
        if !fresh.is_empty() {
            let rows: Vec<(i64, String, String, i64)> = fresh
                .iter()
                .map(|candidate| {
                    (
                        candidate.file_id as i64,
                        candidate.remote_url.clone(),
                        candidate.local_path.clone(),
                        i64::try_from(candidate.length).unwrap_or(i64::MAX),
                    )
                })
                .collect();
            context
                .db()
                .transaction("queue whole-file download fallback", move |txn| {
                    let rows = rows.clone();
                    Box::pin(async move {
                        for (file_id, remote_url, local_path, size) in rows {
                            txn.execute(
                                "INSERT INTO download_target_file \
                                 (file_id, download_remote_url, download_local_path, size) \
                                 VALUES (?, ?, ?, ?) ON CONFLICT (file_id) DO NOTHING",
                                vec![
                                    DbValue::Int(file_id),
                                    DbValue::from(remote_url),
                                    DbValue::from(local_path),
                                    DbValue::Int(size),
                                ],
                            )
                            .await?;
                            txn.execute(
                                "DELETE FROM download_patch_op WHERE file_id = ?",
                                vec![DbValue::Int(file_id)],
                            )
                            .await?;
                            txn.execute(
                                "DELETE FROM download_patch_file WHERE file_id = ?",
                                vec![DbValue::Int(file_id)],
                            )
                            .await?;
                            txn.execute(
                                "DELETE FROM download_target_file_part WHERE subfile_id IN \
                                 (SELECT id FROM subfiles WHERE file_id = ?)",
                                vec![DbValue::Int(file_id)],
                            )
                            .await?;
                        }
                        Ok(())
                    })
                })
                .await?;
        }
        for candidate in chunk {
            queue.file_ids.insert(candidate.file_id);
            queue.mod_ids.insert(candidate.mod_id);
        }
    }
    Ok(queue)
}

/// Queue the managed files at `paths` (recovery changed them, or could not
/// settle them) for a whole-file download in the running update. Only files
/// inside `write_roots`, the selected addon folders, are queued.
pub(super) async fn queue_whole_files_at_paths(
    context: &Arc<FoxyContext>,
    repository_url: &str,
    paths: &[PathBuf],
    write_roots: &[PathBuf],
) -> FallbackQueue {
    if paths.is_empty() {
        return FallbackQueue::default();
    }
    let keys: HashSet<String> = paths
        .iter()
        .map(|path| path_identity(&path.to_string_lossy()))
        .collect();
    let candidates = match repository_file_candidates(context, repository_url).await {
        Ok(candidates) => candidates,
        Err(err) => {
            warn!("Could not resolve recovered files for a fallback download: {err}");
            return FallbackQueue::default();
        }
    };
    let matched: Vec<FileCandidate> = candidates
        .into_iter()
        .filter(|candidate| {
            keys.contains(&path_identity(&candidate.local_path))
                && within_roots(&candidate.local_path, Some(write_roots))
        })
        .collect();
    match queue_whole_files(context, &matched).await {
        Ok(queue) => queue,
        Err(err) => {
            warn!("Could not queue recovered files for a fallback download: {err}");
            FallbackQueue::default()
        }
    }
}

/// The planner found nothing to transfer although addons still report updates:
/// queue the pending addons' files that are not proven clean, or every file of
/// those addons when none stands out. `write_roots`, when known, bounds the
/// files to the selected addon folders.
pub(super) async fn queue_pending_addons(
    context: &Arc<FoxyContext>,
    repository_url: &str,
    mods: &[ModDiffSummary],
    write_roots: Option<&[PathBuf]>,
) -> PendingFallback {
    let scope = pending_scope(mods);
    if scope.changed_files.is_empty() {
        return if scope.deletion_only.is_empty() {
            PendingFallback::Nothing
        } else {
            PendingFallback::DeletionOnly(scope.deletion_only)
        };
    }
    let candidates = match repository_file_candidates(context, repository_url).await {
        Ok(candidates) => candidates,
        Err(err) => {
            warn!("Could not load pending addon files for a fallback download: {err}");
            return PendingFallback::Nothing;
        }
    };
    let pending: Vec<FileCandidate> = candidates
        .into_iter()
        .filter(|candidate| {
            scope
                .changed_files
                .contains_key(&candidate.addon_name.to_lowercase())
                && within_roots(&candidate.local_path, write_roots)
        })
        .collect();
    let lengths = on_disk_lengths(&pending).await;
    let unproven: Vec<FileCandidate> = pending
        .iter()
        .zip(lengths)
        .filter(|(candidate, length)| {
            let listed = scope
                .changed_files
                .get(&candidate.addon_name.to_lowercase())
                .is_some_and(|names| names.contains(&candidate.file_name.to_lowercase()));
            not_proven_clean(candidate, listed, *length)
        })
        .map(|(candidate, _)| candidate.clone())
        .collect();
    let chosen = if unproven.is_empty() {
        &pending
    } else {
        &unproven
    };
    match queue_whole_files(context, chosen).await {
        Ok(queue) if !queue.file_ids.is_empty() => PendingFallback::Queued(queue),
        Ok(_) => PendingFallback::Nothing,
        Err(err) => {
            warn!("Could not queue pending addon files for a fallback download: {err}");
            PendingFallback::Nothing
        }
    }
}

#[cfg(test)]
#[path = "queue_fallback_tests.rs"]
mod tests;
