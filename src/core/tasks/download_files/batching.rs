use crate::core::api::ProgressEvent;
use crate::core::models::context::FoxyContext;
use crate::core::models::download_target_file::DownloadTargetFile;
use crate::core::tasks::calculate_hashes::PatchedFileSegments;
use crate::core::tasks::delta_patch::{PatchRequestBudget, try_patch_first};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use log::{debug, error, info, warn};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::broadcast::Sender;
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::time::sleep;

use super::SharedRollbackSession;
use super::bandwidth::AdaptiveBandwidthLimiter;
use super::failure::{DownloadStop, is_missing_remote_file, is_target_in_use, target_still_held};
use super::metrics::{DownloadMetrics, DownloadSchedulerState, FileMetric};
use super::progress::{ModProgressEntry, summarize_mod_progress};
use super::transfer::{
    TransferStats, cancellation_requested, download_cancelled_error, download_file_ranges,
    is_download_cancelled_error, wait_for_download_resume,
};
use super::{LARGE_FILE_THRESHOLD, MAX_FILE_RETRIES, RangeRequests};

/// Files at or below this size are classified as "tiny" and skip patch plan
/// checks and per-file progress DB writes, reducing overhead for the many
/// small metadata/signature files typical in mod repositories.
const TINY_FILE_THRESHOLD: usize = 64 * 1024;
const MOD_PROGRESS_TICK_INTERVAL: Duration = Duration::from_millis(500);

struct ModAttemptProgressEntry {
    file_id: u64,
    file_size: usize,
    transfer_size: AtomicUsize,
    download_cycle: Arc<AtomicUsize>,
    active: Arc<AtomicBool>,
}

#[derive(Clone)]
struct ModAttemptProgress {
    attempt: Arc<AtomicUsize>,
    files_total: Arc<AtomicUsize>,
    bytes_total: Arc<AtomicUsize>,
    generation: Arc<AtomicUsize>,
    update_lock: Arc<Mutex<()>>,
    entries: Arc<Vec<ModAttemptProgressEntry>>,
}

fn summarize_attempt_progress(entries: &[ModAttemptProgressEntry]) -> (usize, u64) {
    let mut files_done = 0usize;
    let mut bytes_done = 0u64;
    for entry in entries {
        if !entry.active.load(Ordering::Relaxed) {
            continue;
        }
        let transfer_size = entry.transfer_size.load(Ordering::Relaxed);
        let done = entry
            .download_cycle
            .load(Ordering::Relaxed)
            .min(transfer_size);
        bytes_done += done as u64;
        if done >= transfer_size {
            files_done += 1;
        }
    }
    (files_done, bytes_done)
}

fn progress_snapshot_is_current(generation_before: usize, generation_after: usize) -> bool {
    generation_before == generation_after && generation_before.is_multiple_of(2)
}

fn restart_file_progress_for_fallback(
    file_id: u64,
    entries: &[ModAttemptProgressEntry],
) -> (usize, u64, usize, usize) {
    if let Some(entry) = entries.iter().find(|entry| entry.file_id == file_id) {
        entry.transfer_size.store(entry.file_size, Ordering::SeqCst);
        entry.download_cycle.store(0, Ordering::SeqCst);
    }
    let (files_done, bytes_done) = summarize_attempt_progress(entries);
    let files_total = entries
        .iter()
        .filter(|entry| entry.active.load(Ordering::SeqCst))
        .count();
    let bytes_total = entries
        .iter()
        .filter(|entry| entry.active.load(Ordering::SeqCst))
        .map(|entry| entry.transfer_size.load(Ordering::SeqCst))
        .sum::<usize>();
    (
        files_done,
        bytes_done,
        files_total,
        bytes_total.max(bytes_done as usize),
    )
}

pub(super) struct ModDownloadBatch {
    pub(super) mod_id: u64,
    pub(super) mod_name: String,
    pub(super) files: Vec<DownloadTargetFile>,
    pub(super) total_size: usize,
    /// File IDs that have a delta patch plan available.
    /// Files not in this set skip `try_patch_first` entirely.
    pub(super) patchable_file_ids: HashSet<u64>,
}

#[derive(Debug, Clone)]
pub(crate) struct DownloadModCompletion {
    pub(crate) mod_id: u64,
    pub(crate) mod_name: String,
    pub(crate) file_ids: HashSet<u64>,
    pub(crate) bytes: u64,
    pub(crate) success: bool,
    /// Part checksums a delta-patch apply verified while writing the file, so
    /// the hash stage can record them instead of re-reading the output.
    pub(crate) patched_segments: Option<PatchedFileSegments>,
}

#[allow(clippy::too_many_arguments)]
async fn download_single_file(
    context: Arc<FoxyContext>,
    file: DownloadTargetFile,
    rate_limiter: Arc<AdaptiveBandwidthLimiter>,
    large_file_permits: Arc<Semaphore>,
    small_file_permits: Arc<Semaphore>,
    completed: Arc<AtomicUsize>,
    mod_id: u64,
    mod_name: Arc<str>,
    mod_files_done: Arc<AtomicUsize>,
    mod_bytes_done: Arc<AtomicUsize>,
    mut download_pause_rx: watch::Receiver<bool>,
    cancel_rx: watch::Receiver<bool>,
    rollback_session: Option<SharedRollbackSession>,
    range_requests: RangeRequests,
    metrics: Arc<DownloadMetrics>,
    has_patch_plan: bool,
    scheduler: Arc<DownloadSchedulerState>,
    download_completion_tx: Option<mpsc::Sender<DownloadModCompletion>>,
    progress: ModAttemptProgress,
    progress_tx: Option<Sender<ProgressEvent>>,
) -> Result<(), anyhow::Error> {
    let (permit_pool, permit_type) = if file.size > LARGE_FILE_THRESHOLD {
        (Arc::clone(&large_file_permits), "large")
    } else {
        (Arc::clone(&small_file_permits), "small")
    };

    let mut permit_cancel_rx = cancel_rx.clone();
    wait_for_download_resume(&mut download_pause_rx, &mut permit_cancel_rx).await?;
    if cancellation_requested(&cancel_rx) {
        return Err(download_cancelled_error());
    }

    let is_large = file.size > LARGE_FILE_THRESHOLD;
    let permit_wait_started = std::time::Instant::now();
    let _permit = match permit_pool.acquire_owned().await {
        Ok(permit) => permit,
        Err(_) => {
            error!(
                "Download semaphore closed for mod {} file {}, skipping",
                mod_id, file.download_remote_url
            );
            return Err(anyhow::anyhow!("Download semaphore closed"));
        }
    };
    let permit_wait = permit_wait_started.elapsed();
    metrics
        .counters
        .active_files
        .fetch_add(1, Ordering::Relaxed);
    if is_large {
        scheduler.active_large_files.fetch_add(1, Ordering::Relaxed);
        // Saturating decrement - avoids wrapping to usize::MAX on retries
        // (a retried file has already been dequeued on the first attempt).
        let _ =
            scheduler
                .queued_large_files
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_sub(1));
    }
    let expected_transfer_bytes = file.expected_download_bytes.min(file.size);
    let file_download_started = std::time::Instant::now();

    debug!(
        "Downloading file: file_id={} mod_id={} url={} path={} expected={} bytes full={} bytes permit={}",
        file.file_id,
        mod_id,
        &file.download_remote_url,
        &file.download_local_path,
        expected_transfer_bytes,
        file.size,
        permit_type
    );

    let mut patched_segments: Option<PatchedFileSegments> = None;
    let (result, download_method): (Result<Option<TransferStats>, anyhow::Error>, &str) =
        if has_patch_plan {
            match try_patch_first(
                context.clone(),
                &file,
                download_pause_rx.clone(),
                cancel_rx.clone(),
                rollback_session.clone(),
                rate_limiter.clone(),
                metrics.clone(),
                scheduler.patch_apply_permits.clone(),
                // The global permits bound the total; the per-file cap is the
                // ceiling so the last blob in flight can take the permits the
                // finished files freed instead of the fair share at dispatch.
                PatchRequestBudget {
                    range_permits: scheduler.range_permits.clone(),
                    per_file_requests: scheduler.limits.max_ranges_per_file,
                    max_run_bytes: scheduler.limits.range_chunk_target as u64,
                },
            )
            .await
            {
                Ok(Some(segments)) => {
                    file.download_total
                        .store(expected_transfer_bytes, Ordering::SeqCst);
                    file.download_cycle
                        .store(expected_transfer_bytes, Ordering::SeqCst);
                    patched_segments = Some(segments);
                    (Ok(None), "delta_patch")
                }
                Ok(None) => {
                    progress.begin_full_fallback(&file, &progress_tx, &mod_name);
                    let r = download_file_ranges(
                        context.clone(),
                        &file,
                        &file.download_remote_url,
                        &file.download_local_path,
                        rate_limiter.clone(),
                        download_pause_rx,
                        cancel_rx.clone(),
                        rollback_session,
                        range_requests,
                        metrics.clone(),
                        scheduler.clone(),
                    )
                    .await;
                    (r.map(Some), "full_download")
                }
                Err(err) if cancellation_requested(&cancel_rx) => (Err(err), "cancelled"),
                Err(err) => {
                    warn!(
                        "Patch-first attempt failed unexpectedly: file_id={} mod_id={} file={} error={}",
                        file.file_id, mod_id, &file.download_remote_url, err
                    );
                    progress.begin_full_fallback(&file, &progress_tx, &mod_name);
                    let r = download_file_ranges(
                        context.clone(),
                        &file,
                        &file.download_remote_url,
                        &file.download_local_path,
                        rate_limiter.clone(),
                        download_pause_rx,
                        cancel_rx.clone(),
                        rollback_session,
                        range_requests,
                        metrics.clone(),
                        scheduler.clone(),
                    )
                    .await;
                    (r.map(Some), "full_after_patch_error")
                }
            }
        } else {
            let r = download_file_ranges(
                context.clone(),
                &file,
                &file.download_remote_url,
                &file.download_local_path,
                rate_limiter.clone(),
                download_pause_rx,
                cancel_rx.clone(),
                rollback_session,
                range_requests,
                metrics.clone(),
                scheduler.clone(),
            )
            .await;
            (r.map(Some), "full_download")
        };

    metrics
        .counters
        .active_files
        .fetch_sub(1, Ordering::Relaxed);
    if is_large {
        scheduler.active_large_files.fetch_sub(1, Ordering::Relaxed);
        scheduler.range_cap_changed.notify_waiters();
    }

    match &result {
        Ok(transfer_stats) => {
            let file_elapsed = file_download_started.elapsed();
            let actual_bytes = file.download_total.load(Ordering::SeqCst);
            let speed_mbps = if file_elapsed.as_secs_f64() > 0.0 {
                (actual_bytes as f64 / (1024.0 * 1024.0)) / file_elapsed.as_secs_f64()
            } else {
                0.0
            };
            let split_count = transfer_stats.as_ref().map(|s| s.split_count).unwrap_or(0);
            let disk_write_time = transfer_stats
                .as_ref()
                .map(|s| s.disk_write_time)
                .unwrap_or(Duration::ZERO);
            let disk_write_count = transfer_stats
                .as_ref()
                .map(|s| s.disk_write_count)
                .unwrap_or(0);
            let promote_time = transfer_stats
                .as_ref()
                .map(|s| s.promote_time)
                .unwrap_or(Duration::ZERO);
            metrics
                .counters
                .files_completed
                .fetch_add(1, Ordering::Relaxed);
            let actual_network_bytes = if download_method == "delta_patch" {
                expected_transfer_bytes
            } else {
                actual_bytes.min(file.size)
            };
            metrics.record_file(FileMetric {
                file_id: file.file_id,
                mod_id,
                size: file.size,
                expected_network_bytes: actual_network_bytes,
                method: download_method,
                split_count,
                permit_wait,
                first_byte_latency: None,
                transfer_time: file_elapsed,
                promote_time,
                disk_write_time,
                disk_write_count,
                retries: 0,
                avg_mbps: speed_mbps,
            });

            let is_tiny = file.size <= TINY_FILE_THRESHOLD;
            // Tiny files use debug-level logging to reduce log noise
            if is_tiny {
                debug!(
                    "Tiny file download completed: file_id={} mod_id={} size={} elapsed={:.2?} method={}",
                    file.file_id, mod_id, file.size, file_elapsed, download_method
                );
            } else {
                debug!(
                    "File download completed: file_id={} mod_id={} file_size={} actual_bytes={} elapsed={:.2?} speed={:.2} MB/s method={} permit={}",
                    file.file_id,
                    mod_id,
                    file.size,
                    actual_bytes,
                    file_elapsed,
                    speed_mbps,
                    download_method,
                    permit_type
                );
            }

            mod_files_done.fetch_add(1, Ordering::SeqCst);
            let file_network_bytes = file.download_total.load(Ordering::SeqCst).min(file.size);
            mod_bytes_done.fetch_add(file_network_bytes, Ordering::SeqCst);

            if let Some(tx) = download_completion_tx.as_ref() {
                let completion = DownloadModCompletion {
                    mod_id,
                    mod_name: mod_name.to_string(),
                    file_ids: [file.file_id].into_iter().collect(),
                    bytes: file.size as u64,
                    success: true,
                    patched_segments: patched_segments.take(),
                };
                if tx.try_send(completion).is_err() {
                    warn!(
                        "Incremental hash queue full or closed; file will be covered by final hash stage: file_id={} mod_id={}",
                        file.file_id, mod_id
                    );
                }
            }

            completed.fetch_add(1, Ordering::SeqCst);
        }
        Err(err) => {
            let file_elapsed = file_download_started.elapsed();
            if cancellation_requested(&cancel_rx) || is_download_cancelled_error(err) {
                info!(
                    "File download cancelled: file_id={} mod_id={} file={} elapsed={:.2?} method={}",
                    file.file_id, mod_id, &file.download_remote_url, file_elapsed, download_method
                );
            } else {
                error!(
                    "File download failed: file_id={} mod_id={} elapsed={:.2?} method={} error={:#}",
                    file.file_id, mod_id, file_elapsed, download_method, err
                );
            }
        }
    }

    result.map(|_| ())
}

impl ModAttemptProgress {
    fn begin_full_fallback(
        &self,
        file: &DownloadTargetFile,
        progress_tx: &Option<Sender<ProgressEvent>>,
        mod_name: &str,
    ) {
        let _update_guard = self
            .update_lock
            .lock()
            .expect("progress update lock poisoned");
        self.generation.fetch_add(1, Ordering::SeqCst);
        let next_attempt = self
            .attempt
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        let (files_done, bytes_done, total_files, total_bytes) =
            restart_file_progress_for_fallback(file.file_id, &self.entries);
        self.files_total.store(total_files, Ordering::SeqCst);
        self.bytes_total.store(total_bytes, Ordering::SeqCst);
        if let Some(tx) = progress_tx {
            let _ = tx.send(ProgressEvent::DownloadMod {
                mod_name: mod_name.to_string(),
                attempt: next_attempt,
                files_done,
                files_total: total_files,
                bytes_done,
                bytes_total: total_bytes as u64,
                percent: if total_bytes == 0 {
                    1.0
                } else {
                    (bytes_done as f32 / total_bytes as f32).min(1.0)
                },
            });
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn process_mod_batch(
    mut batch: ModDownloadBatch,
    context: Arc<FoxyContext>,
    rate_limiter: Arc<AdaptiveBandwidthLimiter>,
    large_file_permits: Arc<Semaphore>,
    small_file_permits: Arc<Semaphore>,
    progress_tx: Option<Sender<ProgressEvent>>,
    completed: Arc<AtomicUsize>,
    slots_assigned: usize,
    mut download_pause_rx: watch::Receiver<bool>,
    mut cancel_rx: watch::Receiver<bool>,
    rollback_session: Option<SharedRollbackSession>,
    range_requests: RangeRequests,
    metrics: Arc<DownloadMetrics>,
    scheduler_state: Arc<DownloadSchedulerState>,
    download_completion_tx: Option<mpsc::Sender<DownloadModCompletion>>,
    download_stop: Arc<DownloadStop>,
) -> (usize, ModDownloadBatch, bool) {
    info!(
        "Starting download for mod {} ({} files, {} bytes)",
        batch.mod_id,
        batch.files.len(),
        batch.total_size
    );

    let total_slots =
        scheduler_state.limits.max_large_files + scheduler_state.limits.max_small_files;
    let slot_budget = slots_assigned.clamp(1, total_slots.max(1));

    let mod_files_total = batch.files.len();
    let mod_bytes_total = batch.total_size;
    let progress_attempt = Arc::new(AtomicUsize::new(0));
    let progress_files_total = Arc::new(AtomicUsize::new(mod_files_total));
    let progress_bytes_total = Arc::new(AtomicUsize::new(mod_bytes_total));
    let progress_generation = Arc::new(AtomicUsize::new(0));
    let progress_update_lock = Arc::new(Mutex::new(()));
    let mod_name_arc: Arc<str> = Arc::from(batch.mod_name.clone());

    // Extract lightweight progress entries (just size + download counter)
    // instead of cloning the entire DownloadTargetFile vec.
    let progress_entries: Arc<Vec<ModProgressEntry>> = Arc::new(
        batch
            .files
            .iter()
            .map(|f| ModProgressEntry {
                size: f.size,
                download_total: f.download_total.clone(),
            })
            .collect(),
    );
    let attempt_entries: Arc<Vec<ModAttemptProgressEntry>> = Arc::new(
        batch
            .files
            .iter()
            .map(|file| ModAttemptProgressEntry {
                file_id: file.file_id,
                file_size: file.size,
                transfer_size: AtomicUsize::new(file.expected_download_bytes.min(file.size)),
                download_cycle: file.download_cycle.clone(),
                active: Arc::new(AtomicBool::new(false)),
            })
            .collect(),
    );
    let progress_state = ModAttemptProgress {
        attempt: progress_attempt.clone(),
        files_total: progress_files_total.clone(),
        bytes_total: progress_bytes_total.clone(),
        generation: progress_generation.clone(),
        update_lock: progress_update_lock.clone(),
        entries: attempt_entries.clone(),
    };
    let batch_files = batch.files.clone();
    let mut remaining = std::mem::take(&mut batch.files);
    batch.files = batch_files;
    let mut attempt = 0usize;

    let progress_stop = Arc::new(AtomicBool::new(false));
    let progress_wake = Arc::new(tokio::sync::Notify::new());
    let progress_handle = if let Some(tx) = progress_tx.clone() {
        let mod_name = mod_name_arc.clone();
        let entries = attempt_entries.clone();
        let stop_signal = progress_stop.clone();
        let wake_signal = progress_wake.clone();
        let attempt_signal = progress_attempt.clone();
        let files_total_signal = progress_files_total.clone();
        let bytes_total_signal = progress_bytes_total.clone();
        let generation_signal = progress_generation.clone();
        Some(tokio::spawn(async move {
            let mut last_sent: Option<(usize, u64)> = None;
            loop {
                if stop_signal.load(Ordering::SeqCst) {
                    break;
                }
                let generation_before = generation_signal.load(Ordering::SeqCst);
                let attempt = attempt_signal.load(Ordering::SeqCst);
                let files_total = files_total_signal.load(Ordering::SeqCst);
                let (files_done, bytes_done) = summarize_attempt_progress(&entries);
                let generation_after = generation_signal.load(Ordering::SeqCst);
                if !progress_snapshot_is_current(generation_before, generation_after) {
                    let _ =
                        tokio::time::timeout(MOD_PROGRESS_TICK_INTERVAL, wake_signal.notified())
                            .await;
                    continue;
                }
                let snapshot = (files_done, bytes_done);
                if last_sent != Some(snapshot) {
                    let effective_total = bytes_total_signal
                        .load(Ordering::SeqCst)
                        .max(bytes_done as usize);
                    let percent = if effective_total == 0 {
                        1.0
                    } else {
                        (bytes_done as f32 / effective_total as f32).min(1.0)
                    };
                    let _ = tx.send(ProgressEvent::DownloadMod {
                        mod_name: mod_name.to_string(),
                        attempt,
                        files_done,
                        files_total,
                        bytes_done,
                        bytes_total: effective_total as u64,
                        percent,
                    });
                    last_sent = Some(snapshot);
                }
                let _ =
                    tokio::time::timeout(MOD_PROGRESS_TICK_INTERVAL, wake_signal.notified()).await;
            }
            let (files_done, bytes_done) = summarize_attempt_progress(&entries);
            let attempt = attempt_signal.load(Ordering::SeqCst);
            let files_total = files_total_signal.load(Ordering::SeqCst);
            let effective_total = bytes_total_signal
                .load(Ordering::SeqCst)
                .max(bytes_done as usize);
            let percent = if effective_total == 0 {
                1.0
            } else {
                (bytes_done as f32 / effective_total as f32).min(1.0)
            };
            let _ = tx.send(ProgressEvent::DownloadMod {
                mod_name: mod_name.to_string(),
                attempt,
                files_done,
                files_total,
                bytes_done,
                bytes_total: effective_total as u64,
                percent,
            });
        }))
    } else {
        None
    };

    let mut total_retried_files = 0usize;
    let mut saw_cancelled_error = false;

    while !remaining.is_empty() && attempt < MAX_FILE_RETRIES && !cancellation_requested(&cancel_rx)
    {
        if wait_for_download_resume(&mut download_pause_rx, &mut cancel_rx)
            .await
            .is_err()
        {
            break;
        }
        attempt += 1;

        let attempt_bytes_total = remaining
            .iter()
            .filter_map(|file| {
                attempt_entries
                    .iter()
                    .find(|entry| entry.file_id == file.file_id)
                    .map(|entry| entry.transfer_size.load(Ordering::SeqCst))
            })
            .sum::<usize>();
        let _progress_update_guard = progress_update_lock
            .lock()
            .expect("progress update lock poisoned");
        progress_generation.fetch_add(1, Ordering::SeqCst);
        for entry in attempt_entries.iter() {
            entry.active.store(false, Ordering::SeqCst);
        }
        for file in &remaining {
            file.download_cycle.store(0, Ordering::SeqCst);
            if let Some(entry) = attempt_entries
                .iter()
                .find(|entry| entry.file_id == file.file_id)
            {
                entry.active.store(true, Ordering::SeqCst);
            }
        }
        let progress_attempt_number = progress_attempt
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        progress_files_total.store(remaining.len(), Ordering::SeqCst);
        progress_bytes_total.store(attempt_bytes_total, Ordering::SeqCst);
        progress_generation.fetch_add(1, Ordering::SeqCst);
        drop(_progress_update_guard);
        if let Some(tx) = &progress_tx {
            let _ = tx.send(ProgressEvent::DownloadMod {
                mod_name: batch.mod_name.clone(),
                attempt: progress_attempt_number,
                files_done: 0,
                files_total: remaining.len(),
                bytes_done: 0,
                bytes_total: attempt_bytes_total as u64,
                percent: if attempt_bytes_total == 0 { 1.0 } else { 0.0 },
            });
        }

        let mut small_queue: VecDeque<DownloadTargetFile> = VecDeque::new();
        let mut large_files: Vec<DownloadTargetFile> = Vec::new();
        for file in remaining.drain(..) {
            if file.size > LARGE_FILE_THRESHOLD {
                large_files.push(file);
            } else {
                small_queue.push_back(file);
            }
        }
        // Longest-processing-time first: the biggest file claims a permit
        // earliest, so it is not left transferring alone at the end of the run.
        large_files.sort_by_key(|file| std::cmp::Reverse(file.size));
        let mut large_queue: VecDeque<DownloadTargetFile> = VecDeque::from(large_files);

        let mut running_total = 0usize;
        let mut inflight: FuturesUnordered<_> = FuturesUnordered::new();

        let mut failed = Vec::new();

        let mod_files_done = Arc::new(AtomicUsize::new(0));
        let mod_bytes_done = Arc::new(AtomicUsize::new(0));

        let push_task = |inflight: &mut FuturesUnordered<_>,
                         file: DownloadTargetFile,
                         is_large: bool,
                         context: Arc<FoxyContext>,
                         limiter: Arc<AdaptiveBandwidthLimiter>,
                         large: Arc<Semaphore>,
                         small: Arc<Semaphore>,
                         completed: Arc<AtomicUsize>,
                         mod_id: u64,
                         mod_name: Arc<str>,
                         mod_files_done: Arc<AtomicUsize>,
                         mod_bytes_done: Arc<AtomicUsize>,
                         download_pause_rx: watch::Receiver<bool>,
                         cancel_rx: watch::Receiver<bool>,
                         rollback_session: Option<SharedRollbackSession>,
                         range_requests: RangeRequests,
                         metrics: Arc<DownloadMetrics>,
                         has_patch_plan: bool,
                         scheduler: Arc<DownloadSchedulerState>,
                         download_completion_tx: Option<mpsc::Sender<DownloadModCompletion>>,
                         progress: ModAttemptProgress,
                         progress_tx: Option<Sender<ProgressEvent>>| {
            inflight.push(tokio::spawn(async move {
                let res = download_single_file(
                    context,
                    file.clone(),
                    limiter,
                    large,
                    small,
                    completed,
                    mod_id,
                    mod_name,
                    mod_files_done,
                    mod_bytes_done,
                    download_pause_rx,
                    cancel_rx,
                    rollback_session,
                    range_requests,
                    metrics,
                    has_patch_plan,
                    scheduler,
                    download_completion_tx,
                    progress,
                    progress_tx,
                )
                .await;
                (res, is_large, file)
            }));
        };

        let ctx = context.clone();
        let limiter = rate_limiter.clone();
        let large_sem = large_file_permits.clone();
        let small_sem = small_file_permits.clone();

        // Kick off initial batch up to slot budget
        while running_total < slot_budget && !cancellation_requested(&cancel_rx) {
            if let Some(file) = large_queue.pop_front() {
                let patchable = batch.patchable_file_ids.contains(&file.file_id);
                push_task(
                    &mut inflight,
                    file,
                    true,
                    ctx.clone(),
                    limiter.clone(),
                    large_sem.clone(),
                    small_sem.clone(),
                    completed.clone(),
                    batch.mod_id,
                    mod_name_arc.clone(),
                    mod_files_done.clone(),
                    mod_bytes_done.clone(),
                    download_pause_rx.clone(),
                    cancel_rx.clone(),
                    rollback_session.clone(),
                    range_requests,
                    metrics.clone(),
                    patchable,
                    scheduler_state.clone(),
                    download_completion_tx.clone(),
                    progress_state.clone(),
                    progress_tx.clone(),
                );
                running_total += 1;
                continue;
            }
            if let Some(file) = small_queue.pop_front() {
                let patchable = batch.patchable_file_ids.contains(&file.file_id);
                push_task(
                    &mut inflight,
                    file,
                    false,
                    ctx.clone(),
                    limiter.clone(),
                    large_sem.clone(),
                    small_sem.clone(),
                    completed.clone(),
                    batch.mod_id,
                    mod_name_arc.clone(),
                    mod_files_done.clone(),
                    mod_bytes_done.clone(),
                    download_pause_rx.clone(),
                    cancel_rx.clone(),
                    rollback_session.clone(),
                    range_requests,
                    metrics.clone(),
                    patchable,
                    scheduler_state.clone(),
                    download_completion_tx.clone(),
                    progress_state.clone(),
                    progress_tx.clone(),
                );
                running_total += 1;
                continue;
            }
            break;
        }

        let mut final_wave =
            if running_total == 1 && large_queue.is_empty() && small_queue.is_empty() {
                let (_, bytes_done) = summarize_mod_progress(&progress_entries);
                Some((
                    Instant::now(),
                    mod_bytes_total.saturating_sub(bytes_done as usize),
                ))
            } else {
                None
            };

        while let Some(res) = inflight.next().await {
            match res {
                Ok((Ok(()), _is_large, _file)) => {
                    running_total = running_total.saturating_sub(1);
                }
                Ok((Err(err), _is_large, file)) => {
                    if !cancellation_requested(&cancel_rx) {
                        download_stop.record_failure(&err);
                    }
                    running_total = running_total.saturating_sub(1);
                    if is_missing_remote_file(&err) {
                        download_stop.remote_file_missing();
                        warn!(
                            "Stopping download: queued file is no longer available on the server"
                        );
                    } else if is_target_in_use(&err)
                        && target_still_held(&file.download_local_path).await
                    {
                        download_stop.target_held_open();
                        warn!("Stopping download: a target file is held open by another process");
                    }
                    if cancellation_requested(&cancel_rx) || is_download_cancelled_error(&err) {
                        saw_cancelled_error = true;
                        info!(
                            "Download attempt {} for mod {} file {} stopped by cancellation",
                            attempt, batch.mod_id, &file.download_remote_url
                        );
                    } else {
                        warn!(
                            "Download attempt {} for mod {} file {} failed: {}",
                            attempt, batch.mod_id, &file.download_remote_url, err
                        );
                    }
                    failed.push(file);
                }
                Err(join_err) => {
                    warn!(
                        "Download task join error for mod {}: {}",
                        batch.mod_id, join_err
                    );
                    running_total = running_total.saturating_sub(1);
                }
            }

            while running_total < slot_budget
                && !cancellation_requested(&cancel_rx)
                && !saw_cancelled_error
            {
                if let Some(file) = large_queue.pop_front() {
                    let patchable = batch.patchable_file_ids.contains(&file.file_id);
                    push_task(
                        &mut inflight,
                        file,
                        true,
                        ctx.clone(),
                        limiter.clone(),
                        large_sem.clone(),
                        small_sem.clone(),
                        completed.clone(),
                        batch.mod_id,
                        mod_name_arc.clone(),
                        mod_files_done.clone(),
                        mod_bytes_done.clone(),
                        download_pause_rx.clone(),
                        cancel_rx.clone(),
                        rollback_session.clone(),
                        range_requests,
                        metrics.clone(),
                        patchable,
                        scheduler_state.clone(),
                        download_completion_tx.clone(),
                        progress_state.clone(),
                        progress_tx.clone(),
                    );
                    running_total += 1;
                    continue;
                }
                if let Some(file) = small_queue.pop_front() {
                    let patchable = batch.patchable_file_ids.contains(&file.file_id);
                    push_task(
                        &mut inflight,
                        file,
                        false,
                        ctx.clone(),
                        limiter.clone(),
                        large_sem.clone(),
                        small_sem.clone(),
                        completed.clone(),
                        batch.mod_id,
                        mod_name_arc.clone(),
                        mod_files_done.clone(),
                        mod_bytes_done.clone(),
                        download_pause_rx.clone(),
                        cancel_rx.clone(),
                        rollback_session.clone(),
                        range_requests,
                        metrics.clone(),
                        patchable,
                        scheduler_state.clone(),
                        download_completion_tx.clone(),
                        progress_state.clone(),
                        progress_tx.clone(),
                    );
                    running_total += 1;
                    continue;
                }
                break;
            }
            if running_total == 1
                && large_queue.is_empty()
                && small_queue.is_empty()
                && final_wave.is_none()
            {
                let (_, bytes_done) = summarize_mod_progress(&progress_entries);
                final_wave = Some((
                    Instant::now(),
                    mod_bytes_total.saturating_sub(bytes_done as usize),
                ));
            }
        }

        if let Some((started, remaining_bytes)) = final_wave {
            info!(
                "Download final wave: op_id={} mod_id={} attempt={} remaining_bytes={} last_byte_tail_s={:.3} outcome={}",
                context.operation_id().unwrap_or("none"),
                batch.mod_id,
                attempt,
                remaining_bytes,
                started.elapsed().as_secs_f64(),
                if failed.is_empty() && !saw_cancelled_error {
                    "completed"
                } else {
                    "incomplete"
                }
            );
        }

        if cancellation_requested(&cancel_rx) || saw_cancelled_error {
            remaining.extend(large_queue);
            remaining.extend(small_queue);
            break;
        }

        if failed.is_empty() {
            if attempt > 1 {
                info!(
                    "Retry recovery: mod_id={} all files succeeded on attempt {} total_retried_files={}",
                    batch.mod_id, attempt, total_retried_files
                );
            }
            remaining.clear();
            break;
        }

        total_retried_files += failed.len();

        if attempt < MAX_FILE_RETRIES {
            let backoff_ms = 2000 * (1u64 << (attempt.saturating_sub(1)).min(3));
            warn!(
                "Retrying {} files for mod {} (attempt {}/{}) after {}ms",
                failed.len(),
                batch.mod_id,
                attempt + 1,
                MAX_FILE_RETRIES,
                backoff_ms
            );
            tokio::select! {
                _ = sleep(Duration::from_millis(backoff_ms)) => {}
                changed = cancel_rx.changed() => {
                    if changed.is_err() || cancellation_requested(&cancel_rx) {
                        remaining = failed;
                        break;
                    }
                }
            }
            // Reset per-file cycle counters so retried downloads don't double-count bytes
            for file in &failed {
                file.download_cycle.store(0, Ordering::SeqCst);
            }
            remaining = failed;
        } else {
            remaining = failed;
            break;
        }
    }

    let cancelled = cancellation_requested(&cancel_rx) || saw_cancelled_error;
    if !remaining.is_empty() && cancelled {
        info!(
            "Stopped download for mod {} with {} unfinished file(s) due to cancellation",
            batch.mod_id,
            remaining.len()
        );
    } else if !remaining.is_empty() {
        error!(
            "Failed to download {} files for mod {} after {} attempts",
            remaining.len(),
            batch.mod_id,
            MAX_FILE_RETRIES
        );
    }

    if let Some(handle) = progress_handle {
        progress_stop.store(true, Ordering::SeqCst);
        progress_wake.notify_one();
        let _ = handle.await;
    }

    (slot_budget, batch, remaining.is_empty() && !cancelled)
}

#[cfg(test)]
mod attempt_progress_tests {
    use super::{
        ModAttemptProgressEntry, progress_snapshot_is_current, restart_file_progress_for_fallback,
        summarize_attempt_progress,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn attempt_progress_excludes_files_from_prior_attempts() {
        let entries = [
            ModAttemptProgressEntry {
                file_id: 1,
                file_size: 100,
                transfer_size: AtomicUsize::new(100),
                download_cycle: Arc::new(AtomicUsize::new(100)),
                active: Arc::new(AtomicBool::new(false)),
            },
            ModAttemptProgressEntry {
                file_id: 2,
                file_size: 200,
                transfer_size: AtomicUsize::new(200),
                download_cycle: Arc::new(AtomicUsize::new(50)),
                active: Arc::new(AtomicBool::new(true)),
            },
        ];

        assert_eq!(summarize_attempt_progress(&entries), (0, 50));
    }

    #[test]
    fn attempt_progress_caps_transferred_bytes_at_file_size() {
        let entries = [ModAttemptProgressEntry {
            file_id: 3,
            file_size: 100,
            transfer_size: AtomicUsize::new(100),
            download_cycle: Arc::new(AtomicUsize::new(150)),
            active: Arc::new(AtomicBool::new(true)),
        }];

        assert_eq!(summarize_attempt_progress(&entries), (1, 100));
    }

    #[test]
    fn successful_patch_completes_its_planned_transfer_bytes() {
        let entries = [ModAttemptProgressEntry {
            file_id: 9,
            file_size: 100,
            transfer_size: AtomicUsize::new(20),
            download_cycle: Arc::new(AtomicUsize::new(20)),
            active: Arc::new(AtomicBool::new(true)),
        }];

        assert_eq!(summarize_attempt_progress(&entries), (1, 20));
    }

    #[test]
    fn full_fallback_starts_a_new_attempt_without_counting_patch_bytes() {
        let entries = [
            ModAttemptProgressEntry {
                file_id: 1,
                file_size: 100,
                transfer_size: AtomicUsize::new(20),
                download_cycle: Arc::new(AtomicUsize::new(80)),
                active: Arc::new(AtomicBool::new(true)),
            },
            ModAttemptProgressEntry {
                file_id: 2,
                file_size: 50,
                transfer_size: AtomicUsize::new(50),
                download_cycle: Arc::new(AtomicUsize::new(20)),
                active: Arc::new(AtomicBool::new(true)),
            },
        ];

        let fallback = restart_file_progress_for_fallback(1, &entries);

        assert_eq!(fallback, (0, 20, 2, 150));
        assert_eq!(entries[0].transfer_size.load(Ordering::SeqCst), 100);
    }

    #[test]
    fn stale_or_in_progress_ticker_generations_are_not_publishable() {
        assert!(progress_snapshot_is_current(4, 4));
        assert!(!progress_snapshot_is_current(4, 6));
        assert!(!progress_snapshot_is_current(5, 5));
    }
}
