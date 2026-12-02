//! In-run repair of downloaded files that fail verification: the failing files
//! are transferred again as whole files before the update is rolled back.

use crate::core::db::DbValue;
use crate::core::models::context::FoxyContext;
use crate::core::tasks::download_files::{DownloadTransfer, PinnedDownloadTargets};
use crate::core::utils::format::sanitize_log_path_str;
use anyhow::Context;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

/// Each repair rung changes what the previous attempt relied on: first a fresh
/// whole-file transfer without patch or resume state, then whole-body requests
/// that start from the first byte after an interruption.
pub(super) const REPAIR_LADDER: [DownloadTransfer; 2] =
    [DownloadTransfer::Standard, DownloadTransfer::SingleStream];

pub(super) fn repair_label(transfer: DownloadTransfer) -> &'static str {
    match transfer {
        DownloadTransfer::Standard => "whole-file",
        DownloadTransfer::SingleStream => "single-stream",
    }
}

/// Make the queued targets of `file_ids` download whole files from the first
/// byte: no patch plan, no resumable part and no recorded progress. Returns the
/// ids that have a queued target; only those can be repaired.
pub(super) async fn reset_for_whole_file_download(
    context: &FoxyContext,
    file_ids: &HashSet<u64>,
    write_targets: Arc<PinnedDownloadTargets>,
) -> anyhow::Result<HashSet<u64>> {
    let db = context.db();
    let mut queued = HashSet::new();
    let mut local_paths = Vec::new();
    for file_id in file_ids {
        let Ok(id) = i64::try_from(*file_id) else {
            continue;
        };
        let row = db
            .query_one(
                "SELECT download_local_path FROM download_target_file WHERE file_id = ?",
                vec![DbValue::Int(id)],
            )
            .await?;
        let Some(row) = row else {
            continue;
        };
        local_paths.push(row.get_string("download_local_path")?);
        queued.insert(*file_id);
    }
    let repair_paths = tokio::task::spawn_blocking(move || {
        write_targets.validate_current()?;
        local_paths
            .iter()
            .map(|path| write_targets.resolve(Path::new(path)))
            .collect::<Result<Vec<_>, _>>()
    })
    .await
    .context("verification repair target binding stopped")?
    .map_err(anyhow::Error::msg)?;
    for path in repair_paths {
        for suffix in [".foxy.part", ".foxy.part.meta"] {
            let leftover = format!("{}{suffix}", path.to_string_lossy());
            match tokio::fs::remove_file(&leftover).await {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(err).with_context(|| {
                        format!(
                            "could not clear partial download {} before verification repair",
                            sanitize_log_path_str(&leftover)
                        )
                    });
                }
            }
        }
    }
    let ids: Vec<i64> = queued
        .iter()
        .filter_map(|id| i64::try_from(*id).ok())
        .collect();
    db.transaction("reset downloads for verification repair", move |txn| {
        let ids = ids.clone();
        Box::pin(async move {
            for id in ids {
                txn.execute(
                    "UPDATE download_target_file SET download_total = 0, download_cycle = 0 \
                     WHERE file_id = ?",
                    vec![DbValue::Int(id)],
                )
                .await?;
                txn.execute(
                    "DELETE FROM download_patch_op WHERE file_id = ?",
                    vec![DbValue::Int(id)],
                )
                .await?;
                txn.execute(
                    "DELETE FROM download_patch_file WHERE file_id = ?",
                    vec![DbValue::Int(id)],
                )
                .await?;
                txn.execute(
                    "DELETE FROM download_target_file_part WHERE subfile_id IN \
                     (SELECT id FROM subfiles WHERE file_id = ?)",
                    vec![DbValue::Int(id)],
                )
                .await?;
            }
            Ok(())
        })
    })
    .await?;
    Ok(queued)
}
