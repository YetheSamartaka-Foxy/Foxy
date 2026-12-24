use std::sync::mpsc::TryRecvError as StdTryRecvError;
use std::time::{Duration, Instant};

use log::{debug, info, warn};
use tokio::sync::broadcast::error::TryRecvError;

use crate::core::api::{ProgressEvent, SyncMode};
use crate::ui::app::{Foxy, RepositoryCheckCompletionState, RepositoryDbWipeCompletionState};
use crate::ui::types::{DownloadSummary, DownloadTelemetrySample, RepoState};

impl Foxy {
    fn should_record_progress_event(evt: &ProgressEvent) -> bool {
        !matches!(
            evt,
            ProgressEvent::Diff { .. } | ProgressEvent::HashEvidence { .. }
        )
    }

    fn record_progress_event(&mut self, evt: &ProgressEvent) {
        const PROGRESS_EVENT_HISTORY_LIMIT: usize = 256;

        if !Self::should_record_progress_event(evt) {
            return;
        }

        if self.progress_events.len() >= PROGRESS_EVENT_HISTORY_LIMIT {
            self.progress_events.pop_front();
        }
        self.progress_events.push_back(evt.clone());
    }

    pub(in crate::ui::app) fn clear_progress_event_history(&mut self) {
        self.progress_events.clear();
        if self.progress_events.capacity() > 256 {
            self.progress_events.shrink_to(256);
        }
    }

    pub(crate) fn repository_sync_active(&self) -> bool {
        if self.hash_evidence_retry_in_flight {
            return true;
        }
        self.database_wipe_in_flight
            || self.syncing_repository.is_some()
            || self.current_sync_mode.is_some()
            || self
                .backend_worker
                .as_ref()
                .is_some_and(|handle| !handle.is_finished())
    }

    pub(crate) fn startup_check_planning_active(&self) -> bool {
        self.startup_quick_scan_filter_worker.is_some()
            || self.startup_quick_scan_filter_rx.is_some()
            || self.startup_pending_restore_worker.is_some()
            || self.startup_pending_restore_rx.is_some()
    }

    #[cfg(test)]
    pub(crate) fn set_startup_quick_scan_filter_worker_for_test(
        &mut self,
        handle: std::thread::JoinHandle<()>,
    ) {
        self.startup_quick_scan_filter_worker = Some(handle);
    }

    #[cfg(test)]
    pub(crate) fn join_startup_quick_scan_filter_worker_for_test(&mut self) {
        if let Some(worker) = self.startup_quick_scan_filter_worker.take() {
            worker.join().expect("startup filter worker");
        }
    }

    pub(crate) fn background_check_active(&self) -> bool {
        self.quick_scan_worker.is_some()
            || !self.active_quick_scan_instance_keys.is_empty()
            || self.startup_check_planning_active()
            || self.startup_probe_retry_worker.is_some()
            || self.startup_probe_retry_rx.is_some()
    }

    pub(crate) fn repository_check_or_sync_active(&self) -> bool {
        self.repository_sync_active() || self.background_check_active()
    }

    pub(crate) fn repository_sync_or_check_busy_reason(&self) -> Option<String> {
        if let Some(repo) = self
            .syncing_repository
            .and_then(|idx| self.repository_view_state.repositories.get(idx))
        {
            return Some(self.t_fmt(
                "Operation in progress: {repo}",
                &[("repo", repo.name.clone())],
            ));
        }
        if self.quick_scan_worker.is_some() || !self.active_quick_scan_instance_keys.is_empty() {
            return Some(self.t("Quick local check in progress"));
        }
        if self.repository_check_or_sync_active()
            || !self.startup_recheck_queue.is_empty()
            || self.is_direct_download_running()
        {
            return Some(self.t("Operation in progress"));
        }
        None
    }

    pub(in crate::ui::app) fn poll_finished_backend_worker(&mut self) {
        let Some(handle) = self.backend_worker.as_ref() else {
            return;
        };
        if !handle.is_finished() {
            return;
        }

        if let Some(handle) = self.backend_worker.take() {
            if handle.join().is_err() {
                warn!("Repository sync worker panicked during shutdown");
            } else {
                debug!("Cleaned up finished repository sync worker");
            }
            self.needs_repaint = true;
        }
    }

    pub(in crate::ui::app) fn poll_repository_db_wipe_results(&mut self) {
        if self.client_worker_handoff_active {
            return;
        }
        loop {
            match self.repository_db_wipe_rx.try_recv() {
                Ok(result) => {
                    if !self.scoped_result_applies(&result.space_id, result.generation) {
                        continue;
                    }
                    self.pending_repository_db_wipes
                        .remove(&result.repository_url);
                    self.pending_repository_force_redownloads
                        .remove(&result.repository_url);
                    self.pending_repository_db_wipe_started_at
                        .remove(&result.repository_url);
                    let force_redownload_after_purge = result.force_redownload_after_purge;
                    self.completed_repository_db_wipe_banner = (!force_redownload_after_purge
                        || result.result.is_err())
                    .then_some(RepositoryDbWipeCompletionState {
                        repository_url: result.repository_url.clone(),
                        success: result.result.is_ok(),
                        elapsed: result.elapsed,
                        error_message: result.result.as_ref().err().cloned(),
                    });

                    match result.result {
                        Ok(()) => {
                            info!(
                                "Repository database entries wiped for repository {} in {:.2?}",
                                result.repository_name, result.elapsed
                            );
                            let summary_notice_count =
                                self.settings_view_state.update_summary_notices.len();
                            let url_is_unique = self
                                .repository_view_state
                                .repositories
                                .iter()
                                .filter(|repo| {
                                    Self::normalize_repo_url(&repo.address) == result.repository_url
                                })
                                .count()
                                == 1;
                            self.repo_db_reset_pending_recheck
                                .insert(result.repository_url.clone());
                            // A purge only clears progress for its own repository; another repository's sync or confirmation state must remain.
                            let diff_owner = self
                                .syncing_repository
                                .or(self.update_ready_repo)
                                .or(self.download_finished_repo);
                            let diff_owned_by_wiped = diff_owner.is_none_or(|idx| {
                                self.repository_view_state.repositories.get(idx).is_none_or(
                                    |repo| {
                                        Self::normalize_repo_url(&repo.address)
                                            == result.repository_url
                                            && Self::repo_instance_path_key(&repo.path)
                                                == Self::repo_instance_path_key(&result.local_path)
                                    },
                                )
                            });
                            if diff_owned_by_wiped {
                                self.clear_mod_diff_cache();
                                self.clear_progress_event_history();
                                self.update_ready_repo = None;
                            }
                            self.clear_repo_state_for_url(
                                &result.repository_url,
                                &result.local_path,
                            );
                            self.quick_scan_pending.remove(&result.repository_url);
                            self.pending_quick_scan_urls.remove(&result.repository_url);
                            self.pending_quick_scan_prevalidated_urls
                                .remove(&result.repository_url);
                            self.pending_quick_scan_force_fresh_addon_hash_urls
                                .remove(&result.repository_url);
                            self.clear_pending_update_cache_for_url(
                                &result.repository_url,
                                &result.local_path,
                            );
                            self.settings_view_state
                                .update_summary_notices
                                .retain(|notice| {
                                    !Self::update_record_matches_instance(
                                        &notice.repository_url,
                                        &notice.local_path,
                                        &result.repository_url,
                                        &result.local_path,
                                        url_is_unique,
                                    )
                                });
                            self.clear_active_update_session_for_url(
                                &result.repository_url,
                                &result.local_path,
                            );
                            if self.settings_view_state.update_summary_notices.len()
                                != summary_notice_count
                            {
                                self.save_settings();
                            }

                            if force_redownload_after_purge {
                                if let Some(repo_idx) =
                                    self.repository_view_state.repositories.iter().position(
                                        |repo| {
                                            Self::normalize_repo_url(&repo.address)
                                                == result.repository_url
                                        },
                                    )
                                {
                                    info!(
                                        "Repository reset complete, starting forced download for {}",
                                        result.repository_name
                                    );
                                    self.repository_view_state.selected_repository = Some(repo_idx);
                                    self.arm_benchmark(
                                        crate::core::benchmarks::BenchmarkKind::ForceRedownload,
                                        Vec::new(),
                                    );
                                    self.start_core_sync_with_selected_mod_states(
                                        repo_idx,
                                        SyncMode::Download,
                                        None,
                                        true,
                                    );
                                } else {
                                    warn!(
                                        "Forced download skipped after purge: repository {} is no longer configured",
                                        result.repository_name
                                    );
                                }
                            }
                        }
                        Err(err) => {
                            log::error!(
                                "Failed to wipe repository database entries for {} after {:.2?}: {}",
                                result.repository_name,
                                result.elapsed,
                                err
                            );
                        }
                    }

                    self.needs_repaint = true;
                }
                Err(StdTryRecvError::Empty) => break,
                Err(StdTryRecvError::Disconnected) => {
                    warn!("Repository database wipe result channel disconnected");
                    break;
                }
            }
        }
    }

    pub(in crate::ui::app) fn poll_database_wipe_result(&mut self, ctx: &egui::Context) {
        if self.client_worker_handoff_active {
            return;
        }
        loop {
            match self.database_wipe_rx.try_recv() {
                Ok(delivery) => {
                    if !self.scoped_result_applies(&delivery.space_id, delivery.generation) {
                        continue;
                    }
                    match delivery.outcome {
                        Ok(()) => {
                            let repair_required = self.pending_db_schema_wipe.is_some();
                            self.database_wipe_in_flight = false;
                            self.pending_db_schema_wipe = None;
                            self.show_db_schema_wipe_prompt = false;
                            self.fs_watch_index_dirty = true;
                            let mut cleared_repo_results = false;
                            for repo in &mut self.repository_view_state.repositories {
                                cleared_repo_results |=
                                    crate::core::tasks::check_cache_version::clear_in_memory_repository_check_results(repo);
                            }
                            if cleared_repo_results {
                                self.save_repositories();
                            }
                            self.repo_states.clear();
                            self.repo_states_version = self.repo_states_version.wrapping_add(1);
                            self.pending_update_cache.clear();
                            self.clear_mod_diff_cache();
                            self.update_ready_repo = None;
                            self.show_success_toast(self.t("Database wiped successfully"));
                            if repair_required && self.startup_tasks_started {
                                self.start_database_startup_tasks();
                            }
                            if self.startup_tasks_started
                                && std::mem::take(&mut self.recheck_all_after_database_wipe)
                            {
                                self.queue_recheck_all_repositories();
                            }
                            self.needs_repaint = true;
                            self.resume_database_launch(ctx);
                        }
                        Err(err) => {
                            self.database_wipe_in_flight = false;
                            self.recheck_all_after_database_wipe = false;
                            self.show_error_toast(
                                self.t("Failed to wipe database") + &format!(": {err}"),
                            );
                            self.needs_repaint = true;
                        }
                    }
                }
                Err(StdTryRecvError::Empty) => break,
                Err(StdTryRecvError::Disconnected) => {
                    warn!("Database wipe result channel disconnected");
                    break;
                }
            }
        }
    }

    /// Surface failed downloads in a toast and completion banner because no modal remains open to show the error.
    fn report_download_failure(
        &mut self,
        repo_index: Option<usize>,
        message: &str,
        elapsed: Option<Duration>,
    ) {
        let repo_name = repo_index
            .and_then(|idx| self.repository_view_state.repositories.get(idx))
            .map(|repo| repo.name.clone())
            .unwrap_or_default();
        let toast = match self
            .download_disk_space_shortfall
            .as_ref()
            .filter(|(index, _)| Some(*index) == repo_index)
        {
            Some((_, shortfall)) => self.disk_space_shortfall_toast(&repo_name, shortfall),
            None => self.t_fmt("Update failed for {name}", &[("name", repo_name)]),
        };
        self.show_error_toast(toast);
        if repo_index.is_some() && repo_index == self.repository_view_state.selected_repository {
            self.completed_repository_check_banner =
                repo_index.map(|repo_index| RepositoryCheckCompletionState {
                    repo_index,
                    mode: SyncMode::Download,
                    success: false,
                    had_updates: false,
                    update_count: 0,
                    elapsed,
                    error_message: Some(message.to_string()),
                });
        }
        self.needs_repaint = true;
    }

    pub(in crate::ui::app) fn poll_addon_delete_results(&mut self) {
        if self.client_worker_handoff_active {
            return;
        }
        loop {
            match self.addon_delete_result_rx.try_recv() {
                Ok(result) => {
                    if !self.scoped_result_applies(&result.space_id, result.generation) {
                        continue;
                    }
                    let delete_key = Self::normalize_path_for_addon_match(&result.addon_path);
                    self.pending_addon_deletes.remove(&delete_key);

                    match result.outcome {
                        Ok(deleted_rows) => {
                            info!(
                                "Addon {} deleted from storage and database references removed ({})",
                                result.addon_name, deleted_rows
                            );
                            let mut repository_data_changed = false;
                            for repo in &mut self.repository_view_state.repositories {
                                let before = repo.external_addons.len();
                                repo.external_addons.retain(|(_, _, path)| {
                                    Self::normalize_path_for_addon_match(path) != delete_key
                                });
                                repository_data_changed |= repo.external_addons.len() != before;

                                for profile in &mut repo.profiles {
                                    let before = profile.external_addons.len();
                                    profile.external_addons.retain(|(_, _, path)| {
                                        Self::normalize_path_for_addon_match(path) != delete_key
                                    });
                                    repository_data_changed |=
                                        profile.external_addons.len() != before;
                                }
                            }
                            if repository_data_changed {
                                self.save_repositories();
                            }
                            self.invalidate_addon_inventory_cache();
                            self.show_success_toast(
                                self.t_fmt("Addon deleted: {name}", &[("name", result.addon_name)]),
                            );
                        }
                        Err(err) => {
                            warn!("Addon delete failed for {}: {}", result.addon_name, err);
                            self.show_error_toast(self.t_fmt(
                                "Failed to delete addon {name}: {error}",
                                &[("name", result.addon_name), ("error", err)],
                            ));
                        }
                    }
                    self.needs_repaint = true;
                }
                Err(StdTryRecvError::Empty) => break,
                Err(StdTryRecvError::Disconnected) => break,
            }
        }
    }

    pub fn poll_backend_progress(&mut self) {
        if self.client_worker_handoff_active {
            return;
        }
        const MAX_PROGRESS_EVENTS_PER_POLL: usize = 512;
        let mut processed_events = 0usize;

        loop {
            if processed_events >= MAX_PROGRESS_EVENTS_PER_POLL {
                self.needs_repaint = true;
                break;
            }

            let evt = {
                let Some(rx) = self.backend_progress_rx.as_mut() else {
                    break;
                };
                match rx.try_recv() {
                    Ok(evt) => Some(evt),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => {
                        self.finish_update_completion_estimate(false);
                        let was_active =
                            self.syncing_repository.is_some() || self.current_sync_mode.is_some();
                        if was_active {
                            warn!("Core progress channel closed unexpectedly");
                        } else {
                            debug!("Core progress channel closed");
                        }
                        let last_repo = self.syncing_repository;
                        let last_mode = self.current_sync_mode;
                        if let Some(repo) = last_repo
                            .and_then(|idx| self.repository_view_state.repositories.get(idx))
                        {
                            let instance = Self::repo_instance_key(&repo.address, &repo.path);
                            self.finish_queued_update_launch(&instance, false);
                        }
                        // Count a missing terminal event as failure so bulk and scheduled runs cannot wait forever.
                        self.record_repository_space_bulk_completion(
                            last_repo, last_mode, false, false,
                        );
                        self.record_scheduled_job_completion(last_repo, last_mode, false, false);
                        self.backend_progress_rx = None;
                        self.syncing_repository = None;
                        self.current_sync_mode = None;
                        self.active_sync_selection = None;
                        self.refresh_repository_space_bulk_current_repo();
                        self.download_pause_tx = None;
                        self.download_paused = false;
                        self.cancel_tx = None;
                        break;
                    }
                    Err(TryRecvError::Lagged(skipped)) => {
                        self.invalidate_update_completion_estimate();
                        warn!("Core progress receiver lagged; skipped {} events", skipped);
                        continue;
                    }
                }
            };

            let Some(evt) = evt else { continue };
            processed_events += 1;
            self.benchmark_observe_event(&evt);
            self.observe_update_completion_event(&evt);

            match &evt {
                ProgressEvent::HashEvidence { state } => {
                    self.hash_evidence_state = Some(state.clone());
                    if state.is_incomplete() || !state.stalled_snapshot().is_empty() {
                        self.hash_evidence_notice_open = true;
                    }
                    self.needs_repaint = true;
                }
                ProgressEvent::RetryableDownloadFailure => {
                    self.sync_retryable_failure = true;
                    self.mod_download_attempts.clear();
                    self.download_transfer_attempt =
                        self.download_transfer_attempt.saturating_add(1).max(2);
                    if !self.mod_download_progress.is_empty() {
                        self.mod_download_progress.clear();
                        self.invalidate_update_modal_sort_cache();
                    }
                }
                ProgressEvent::SharedVersionWarning { repositories } => {
                    self.show_error_toast(self.t_fmt(
                        "Updating shared files will require updates in: {repositories}",
                        &[("repositories", repositories.join(", "))],
                    ));
                }
                ProgressEvent::UpdateNotice(notice) => match notice {
                    crate::core::api::UpdateNotice::InterruptedUpdateRedownloaded { files } => {
                        let message = self.i18n.tr_plural_fmt(
                            "Foxy downloaded {count} files again while recovering an interrupted update. Any remaining recovery backups were kept.",
                            *files as u64,
                            &[("count", files.to_string())],
                        );
                        self.show_success_toast(message);
                    }
                    crate::core::api::UpdateNotice::StaleSharedMetadata { repositories } => {
                        self.show_error_toast(self.t_fmt(
                            "Could not refresh {repositories}. Foxy is checking shared files against their last known versions.",
                            &[("repositories", repositories.join(", "))],
                        ));
                    }
                },
                ProgressEvent::Diff { mods } => {
                    if let Some(repo_idx) = self.syncing_repository
                        && let Some((repo_address, repo_path)) = self
                            .repository_view_state
                            .repositories
                            .get(repo_idx)
                            .map(|repo| (repo.address.clone(), repo.path.clone()))
                    {
                        self.cache_pending_updates_for_url(&repo_address, &repo_path, mods.clone());
                    }
                    if self.current_sync_mode == Some(SyncMode::Download) {
                        let has_updates = mods.iter().any(|m| m.needs_update);
                        if has_updates {
                            self.set_download_mod_diff_cache_preserving_finished(mods.clone());
                            let (mods_updated, files_updated, parts_updated) =
                                self.count_update_work(self.syncing_repository, mods);
                            if let Some(summary) = self.download_summary.as_mut() {
                                summary.mods_updated = summary.mods_updated.max(mods_updated);
                                summary.files_updated = summary.files_updated.max(files_updated);
                                summary.parts_updated = summary.parts_updated.max(parts_updated);
                            } else {
                                self.download_summary = Some(DownloadSummary {
                                    mods_updated,
                                    files_updated,
                                    parts_updated,
                                    downloaded_bytes: 0,
                                    planned_transfer_bytes: 0,
                                    full_download_bytes: 0,
                                    patch_savings_bytes: 0,
                                    patched_files: 0,
                                    download_stage_duration: Duration::from_secs(0),
                                    cumulative_hash_duration: Duration::from_secs(0),
                                    after_download_hash_duration: Duration::from_secs(0),
                                    hash_stage_duration: Duration::from_secs(0),
                                    total_duration: Duration::from_secs(0),
                                    avg_speed_bps: 0.0,
                                    telemetry_samples: Vec::new(),
                                });
                            }
                        } else {
                            debug!(
                                "Ignoring clean post-download diff in UI to preserve final update summary display"
                            );
                        }
                    } else {
                        // Keep another repository's recheck from replacing the completed-download summary currently shown in the update modal.
                        let preserve_completed_download = self.download_finished
                            && self.download_finished_repo.is_some()
                            && self.syncing_repository != self.download_finished_repo;
                        if !preserve_completed_download {
                            self.set_mod_diff_cache(mods.clone());
                        }
                    }
                    self.needs_repaint = true;
                }
                ProgressEvent::DiskSpaceShortfall(shortfall) => {
                    if let Some(repo_index) = self.syncing_repository {
                        self.download_disk_space_shortfall = Some((repo_index, shortfall.clone()));
                        self.update_modal_disk_space_probe = None;
                    }
                    self.needs_repaint = true;
                }
                ProgressEvent::SiblingPropagation { repo_urls } => {
                    // Settle shared addons only; the synced repository's quick scan handles the rest.
                    self.queue_quick_scan_for_urls(repo_urls.clone());
                    self.needs_repaint = true;
                }
                ProgressEvent::DownloadPlan {
                    files_total,
                    planned_bytes,
                    full_bytes,
                    patch_files,
                } => {
                    if self.current_sync_mode == Some(SyncMode::Download) {
                        if let Some(summary) = self.download_summary.as_mut() {
                            summary.files_updated = summary.files_updated.max(*files_total);
                            summary.planned_transfer_bytes = *planned_bytes;
                            summary.full_download_bytes = *full_bytes;
                            summary.patch_savings_bytes = full_bytes.saturating_sub(*planned_bytes);
                            summary.patched_files = *patch_files;
                        } else {
                            self.download_summary = Some(DownloadSummary {
                                mods_updated: 0,
                                files_updated: *files_total,
                                parts_updated: 0,
                                downloaded_bytes: 0,
                                planned_transfer_bytes: *planned_bytes,
                                full_download_bytes: *full_bytes,
                                patch_savings_bytes: full_bytes.saturating_sub(*planned_bytes),
                                patched_files: *patch_files,
                                download_stage_duration: Duration::from_secs(0),
                                cumulative_hash_duration: Duration::from_secs(0),
                                after_download_hash_duration: Duration::from_secs(0),
                                hash_stage_duration: Duration::from_secs(0),
                                total_duration: Duration::from_secs(0),
                                avg_speed_bps: 0.0,
                                telemetry_samples: Vec::new(),
                            });
                        }
                        self.needs_repaint = true;
                    }
                }
                ProgressEvent::DownloadTelemetry {
                    elapsed_ms,
                    download_bps,
                    disk_write_bps,
                    cpu_percent,
                    memory_bytes,
                } => {
                    if self.current_sync_mode == Some(SyncMode::Download) {
                        // Snapshot live totals so the in-progress summary reflects work before the terminal event.
                        let downloaded_bytes = self.total_downloaded_bytes;
                        let stage_elapsed = self.download_stage_started_at.map(|t| t.elapsed());
                        if let Some(summary) = self.download_summary.as_mut() {
                            summary.push_telemetry_sample(DownloadTelemetrySample {
                                elapsed_ms: *elapsed_ms,
                                download_bps: *download_bps,
                                disk_write_bps: *disk_write_bps,
                                hash_files_per_sec: 0.0,
                                cpu_percent: *cpu_percent,
                                memory_bytes: *memory_bytes,
                            });
                            summary.downloaded_bytes = downloaded_bytes;
                            if let Some(elapsed) = stage_elapsed {
                                summary.download_stage_duration = elapsed;
                                let stage_secs = elapsed.as_secs_f64();
                                if stage_secs > 0.0 {
                                    summary.avg_speed_bps = downloaded_bytes as f64 / stage_secs;
                                }
                            }
                        }
                        self.needs_repaint = true;
                    }
                }
                ProgressEvent::HashTelemetry {
                    elapsed_ms,
                    files_per_sec,
                } => {
                    if self.current_sync_mode == Some(SyncMode::Download) {
                        if let Some(summary) = self.download_summary.as_mut() {
                            summary.push_telemetry_sample(DownloadTelemetrySample {
                                elapsed_ms: *elapsed_ms,
                                download_bps: 0.0,
                                disk_write_bps: 0.0,
                                hash_files_per_sec: *files_per_sec,
                                cpu_percent: 0.0,
                                memory_bytes: 0,
                            });
                        }
                        self.needs_repaint = true;
                    }
                }
                ProgressEvent::HashEstimate {
                    remaining_bytes,
                    bytes_per_sec,
                } => {
                    self.recheck_hash_estimate = Some((*remaining_bytes, *bytes_per_sec));
                    self.needs_repaint = true;
                }
                ProgressEvent::HashSummary {
                    cumulative_hash_ms,
                    after_download_hash_ms,
                } => {
                    if self.current_sync_mode == Some(SyncMode::Download) {
                        let cumulative_hash_duration = Duration::from_millis(*cumulative_hash_ms);
                        let after_download_hash_duration =
                            Duration::from_millis(*after_download_hash_ms);
                        self.cumulative_hash_duration =
                            cumulative_hash_duration.saturating_sub(after_download_hash_duration);
                        self.hash_stage_duration = Some(after_download_hash_duration);
                        if let Some(summary) = self.download_summary.as_mut() {
                            summary.cumulative_hash_duration = cumulative_hash_duration;
                            summary.after_download_hash_duration = after_download_hash_duration;
                            summary.hash_stage_duration = after_download_hash_duration;
                        }
                        self.needs_repaint = true;
                    }
                }
                ProgressEvent::VerificationBasis { full, remote_fresh } => {
                    if let Some(repo_index) = self.syncing_repository
                        && let Some(repo) =
                            self.repository_view_state.repositories.get_mut(repo_index)
                    {
                        let checked_at = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|duration| duration.as_secs())
                            .unwrap_or_default();
                        repo.last_check_at = Some(checked_at);
                        repo.last_check_full = *full;
                        repo.last_check_remote_fresh = *remote_fresh;
                        if *full {
                            repo.last_full_verification_at = Some(checked_at);
                        }
                        self.save_repositories();
                    }
                    self.needs_repaint = true;
                }
                ProgressEvent::LocalDrift { addons } => {
                    self.local_drift_addons = addons.clone();
                    self.backup_local_drift_requested = self
                        .syncing_repository
                        .and_then(|idx| self.repository_view_state.repositories.get(idx))
                        .is_some_and(|repo| self.repo_auto_backup_on_update(repo));
                    self.needs_repaint = true;
                }
                ProgressEvent::CleanupPlan { files, addons } => {
                    let instance = self
                        .syncing_repository
                        .and_then(|idx| self.repository_view_state.repositories.get(idx))
                        .map(Self::cleanup_plan_instance);
                    // A running update lists only what it removes; a retry still needs the rest declined.
                    if self.current_sync_mode != Some(SyncMode::Download)
                        || self.cleanup_plan_repo != instance
                    {
                        self.skipped_cleanup_addons.clear();
                    }
                    self.cleanup_plan_files.clone_from(files);
                    self.cleanup_plan_addons.clone_from(addons);
                    self.cleanup_plan_repo = instance;
                    self.needs_repaint = true;
                }
                ProgressEvent::EmptyPublication {
                    repository_empty,
                    addons,
                } => {
                    if let Some(repo) = self
                        .syncing_repository
                        .and_then(|idx| self.repository_view_state.repositories.get(idx))
                    {
                        self.empty_publication_status = Some((
                            Self::normalize_repo_url(&repo.address),
                            Self::repo_instance_path_key(&repo.path),
                            *repository_empty,
                            addons.clone(),
                        ));
                    }
                    self.needs_repaint = true;
                }
                ProgressEvent::DownloadMod {
                    mod_name,
                    attempt,
                    percent,
                    files_done,
                    files_total,
                    bytes_done,
                    bytes_total,
                } => {
                    let current_attempt = self
                        .mod_download_attempts
                        .entry(mod_name.clone())
                        .or_insert(*attempt);
                    if *attempt < *current_attempt {
                        continue;
                    }
                    if *attempt > *current_attempt {
                        *current_attempt = *attempt;
                        self.mod_download_progress
                            .insert(mod_name.clone(), (0.0, 0, 0, 0, 0));
                    }
                    if self.current_sync_mode == Some(SyncMode::Download) {
                        let now = Instant::now();
                        if self.download_stage_started_at.is_none() {
                            self.download_stage_started_at = Some(now);
                        }
                        if self.download_started_at.is_none() {
                            self.download_started_at = Some(now);
                        }
                    }
                    let prev_rank = self.mod_download_sort_rank(mod_name);
                    let (
                        prev_percent,
                        prev_files_done,
                        prev_files_total,
                        prev_bytes_done,
                        prev_bytes_total,
                    ) = self
                        .mod_download_progress
                        .get(mod_name)
                        .copied()
                        .unwrap_or((0.0, 0, 0, 0, 0));

                    // Keep displayed addon progress monotonic when core retries emit lower intermediate snapshots.
                    let merged_files_total = prev_files_total.max(*files_total);
                    let merged_files_done =
                        prev_files_done.max((*files_done).min(merged_files_total));
                    let merged_bytes_total = prev_bytes_total.max(*bytes_total);
                    let merged_bytes_done =
                        prev_bytes_done.max((*bytes_done).min(merged_bytes_total));
                    let merged_percent = {
                        let pct_from_event = (*percent).clamp(0.0, 1.0);
                        let pct_from_bytes = if merged_bytes_total == 0 {
                            1.0
                        } else {
                            (merged_bytes_done as f32 / merged_bytes_total as f32).min(1.0)
                        };
                        prev_percent.max(pct_from_event).max(pct_from_bytes)
                    };

                    self.mod_download_progress.insert(
                        mod_name.clone(),
                        (
                            merged_percent,
                            merged_files_done,
                            merged_files_total,
                            merged_bytes_done,
                            merged_bytes_total,
                        ),
                    );
                    let new_rank = Self::download_sort_rank(Some(merged_percent));
                    if prev_rank != new_rank {
                        self.invalidate_update_modal_sort_cache();
                        self.update_modal_sort_last_progress_invalidation = Some(Instant::now());
                    } else if merged_percent != prev_percent {
                        const SORT_THROTTLE: Duration = Duration::from_secs(2);
                        let should_invalidate = self
                            .update_modal_sort_last_progress_invalidation
                            .map(|t| t.elapsed() >= SORT_THROTTLE)
                            .unwrap_or(true);
                        if should_invalidate {
                            self.invalidate_update_modal_sort_cache();
                            self.update_modal_sort_last_progress_invalidation =
                                Some(Instant::now());
                        }
                    }
                    self.total_downloaded_bytes = self
                        .total_downloaded_bytes
                        .saturating_add(merged_bytes_done.saturating_sub(prev_bytes_done));
                    self.recheck_hash_counter = None;
                    self.recheck_hash_part_counter = None;
                    self.recheck_hash_byte_counter = None;
                    self.update_download_speed();
                    self.needs_repaint = true;
                }
                ProgressEvent::RecheckHashProgress {
                    checked_files,
                    total_files,
                    checked_parts,
                    total_parts,
                    checked_bytes,
                    total_bytes,
                } if self.current_sync_mode == Some(SyncMode::Download) => {
                    if self.download_transfer_progress_active() {
                        continue;
                    }
                    self.recheck_hash_counter = Some((*checked_files, *total_files));
                    self.recheck_hash_part_counter = Some((*checked_parts, *total_parts));
                    self.recheck_hash_byte_counter =
                        (*total_bytes > 0).then_some((*checked_bytes, *total_bytes));
                    self.needs_repaint = true;
                }
                ProgressEvent::RecheckHashProgress {
                    checked_files,
                    total_files,
                    checked_parts,
                    total_parts,
                    checked_bytes,
                    total_bytes,
                } if matches!(
                    self.current_sync_mode,
                    Some(
                        SyncMode::RemoteRefreshOnly
                            | SyncMode::QuickCheckOnly
                            | SyncMode::RecheckOnly
                            | SyncMode::RecheckIntegrity
                    )
                ) =>
                {
                    if self.recheck_progress_floor.is_none() {
                        self.recheck_progress_floor =
                            Some(self.recheck_progress_fraction().unwrap_or(0.0));
                    }
                    self.recheck_hash_counter = Some((*checked_files, *total_files));
                    self.recheck_hash_part_counter = Some((*checked_parts, *total_parts));
                    self.recheck_hash_byte_counter =
                        (*total_bytes > 0).then_some((*checked_bytes, *total_bytes));
                    if let Some(fraction) = self.floored_recheck_hash_fraction() {
                        self.recheck_progress_peak =
                            Some(self.recheck_progress_peak.unwrap_or(0.0).max(fraction));
                    }
                    // Throttle hash-progress repaints under high event volume.
                    let now = Instant::now();
                    let should_repaint = *checked_files == *total_files
                        || *checked_parts == *total_parts
                        || self
                            .last_hash_progress_repaint
                            .is_none_or(|last| now.duration_since(last).as_millis() >= 250);
                    if should_repaint {
                        self.last_hash_progress_repaint = Some(now);
                        self.needs_repaint = true;
                    }
                }
                ProgressEvent::RepositoryFoxyMode {
                    is_foxy,
                    app_update_url,
                } => {
                    if let Some(idx) = self.syncing_repository
                        && let Some(repo_address) = self
                            .repository_view_state
                            .repositories
                            .get(idx)
                            .map(|repo| repo.address.clone())
                    {
                        self.set_repo_foxy_mode_for_address(&repo_address, *is_foxy);
                        if self.set_repo_app_update_url_for_address(
                            &repo_address,
                            app_update_url.as_deref(),
                        ) {
                            self.needs_repaint = true;
                        }
                    }
                }
                ProgressEvent::Finished | ProgressEvent::Failed(_) | ProgressEvent::Cancelled => {
                    let finished_successfully = matches!(evt, ProgressEvent::Finished);
                    let was_cancelled = matches!(evt, ProgressEvent::Cancelled);
                    let last_repo = self.syncing_repository;
                    let last_mode = self.current_sync_mode;
                    self.finish_update_completion_estimate(finished_successfully);
                    let retry_scheduled = matches!(evt, ProgressEvent::Failed(_))
                        && last_mode == Some(SyncMode::Download)
                        && self.sync_retryable_failure
                        && last_repo.is_some_and(|idx| self.queue_failed_download_retry(idx));
                    if let Some(idx) = last_repo
                        && let Some(repo) = self.repository_view_state.repositories.get(idx)
                    {
                        let instance = Self::repo_instance_key(&repo.address, &repo.path);
                        if last_mode == Some(SyncMode::Download) {
                            self.finish_queued_update_launch(&instance, finished_successfully);
                        }
                        if !retry_scheduled {
                            self.download_retry_attempts.remove(&instance);
                        }
                        if finished_successfully && last_mode == Some(SyncMode::Download) {
                            self.interrupted_update_instances.remove(&instance);
                            self.settle_cleanup_choices(idx);
                        }
                    }
                    if matches!(&evt, ProgressEvent::Failed(message) if message.contains("revert") || message.contains("rollback"))
                    {
                        self.close_requested_at = None;
                        self.close_worker_wait_started_at = None;
                    }
                    let sync_elapsed = self.sync_started_at.map(|started_at| started_at.elapsed());
                    let mut update_count = self
                        .mod_diff_cache
                        .iter()
                        .filter(|m| m.needs_update)
                        .count();
                    if let Some(idx) = last_repo
                        && let Some(repo) = self.repository_view_state.repositories.get(idx)
                    {
                        let instance_key = Self::repo_instance_key(&repo.address, &repo.path);
                        if self.pending_update_cache.contains_key(&instance_key) {
                            update_count =
                                self.pending_update_count_for_address(&repo.address, &repo.path);
                        }
                    }
                    let had_updates = last_mode != Some(SyncMode::Download) && update_count > 0;
                    let unfinished_removals = last_repo
                        .filter(|_| finished_successfully && last_mode == Some(SyncMode::Download))
                        .map_or(0, |idx| self.unfinished_removal_count(idx));
                    if unfinished_removals > 0 {
                        self.show_error_toast(self.i18n.tr_plural(
                            "Foxy could not remove {count} extra files. Close programs that use them, then update again.",
                            unfinished_removals as u64,
                        ));
                    }
                    if finished_successfully
                        && update_count == 0
                        && let Some(repo) = last_repo
                            .and_then(|idx| self.repository_view_state.repositories.get(idx))
                            .cloned()
                    {
                        self.interrupted_update_instances
                            .remove(&Self::repo_instance_key(&repo.address, &repo.path));
                        crate::core::tasks::download_files::UpdateRollbackSession::clear_recovery_notice(&repo.address, &repo.path);
                    }
                    if finished_successfully
                        && matches!(
                            last_mode,
                            Some(
                                SyncMode::RemoteRefreshOnly
                                    | SyncMode::RecheckOnly
                                    | SyncMode::Download
                            )
                        )
                        && let Some(repo) = last_repo
                            .and_then(|idx| self.repository_view_state.repositories.get(idx))
                            .cloned()
                    {
                        self.note_successful_remote_check(&repo.address, &repo.path);
                    }
                    if finished_successfully
                        && matches!(
                            last_mode,
                            Some(
                                SyncMode::QuickCheckOnly
                                    | SyncMode::RecheckIntegrity
                                    | SyncMode::RecheckOnly
                                    | SyncMode::RemoteRefreshOnly
                                    | SyncMode::Download
                            )
                        )
                        && let Some(repo_idx) = last_repo
                    {
                        self.note_preset_check_complete(
                            repo_idx,
                            if had_updates || unfinished_removals > 0 {
                                crate::ui::types::RepositoryPresetCheckOutcome::PendingUpdate
                            } else {
                                crate::ui::types::RepositoryPresetCheckOutcome::Synced
                            },
                        );
                    }
                    self.syncing_repository = None;
                    self.current_sync_mode = None;
                    self.active_sync_selection = None;
                    // The filesystem watcher indexes addon rows when it starts, so the first sync must create them.
                    if finished_successfully {
                        self.mark_fs_watch_index_dirty();
                    }
                    if self.fs_watch_suppressed_for_active_sync() {
                        self.suppress_fs_watch_after_download();
                    }
                    self.refresh_repository_space_bulk_current_repo();
                    if last_mode == Some(SyncMode::Download) {
                        if was_cancelled {
                            self.download_progress = None;
                            self.download_finished = false;
                            self.download_finished_repo = None;
                            self.download_summary = None;
                            self.update_modal_open = false;
                        } else if finished_successfully {
                            self.invalidate_addon_inventory_cache();
                            if let Some(idx) = last_repo {
                                self.mark_repository_updated(idx);
                            }
                            self.download_progress = Some(("Finished".to_string(), 1.0));
                            self.download_finished = true;
                            self.download_finished_repo = last_repo;
                            self.needs_repaint = true;
                            let now = Instant::now();
                            let download_stage_duration = self
                                .download_stage_duration
                                .or_else(|| {
                                    if let (Some(start), Some(hash_start)) =
                                        (self.download_stage_started_at, self.hash_stage_started_at)
                                    {
                                        Some(hash_start.duration_since(start))
                                    } else {
                                        self.download_stage_started_at
                                            .map(|start| now.duration_since(start))
                                    }
                                })
                                .unwrap_or_else(|| Duration::from_secs(0));
                            let hash_stage_duration = self
                                .hash_stage_duration
                                .or_else(|| {
                                    self.hash_stage_started_at
                                        .map(|start| now.duration_since(start))
                                })
                                .unwrap_or_else(|| Duration::from_secs(0));
                            let (cumulative_hash_duration, after_download_hash_duration) = self
                                .download_summary
                                .as_ref()
                                .map(|summary| {
                                    (
                                        summary.cumulative_hash_duration,
                                        summary.after_download_hash_duration,
                                    )
                                })
                                .filter(|(cumulative, after_download)| {
                                    *cumulative > Duration::ZERO || *after_download > Duration::ZERO
                                })
                                .unwrap_or_else(|| {
                                    (
                                        self.cumulative_hash_duration + hash_stage_duration,
                                        hash_stage_duration,
                                    )
                                });
                            let total_duration =
                                download_stage_duration + after_download_hash_duration;
                            let bytes_downloaded = self.total_downloaded_bytes;
                            let avg_speed_bps = if download_stage_duration.as_secs_f64() > 0.0 {
                                bytes_downloaded as f64 / download_stage_duration.as_secs_f64()
                            } else if total_duration.as_secs_f64() > 0.0 {
                                bytes_downloaded as f64 / total_duration.as_secs_f64()
                            } else {
                                0.0
                            };
                            if let Some(summary) = self.download_summary.as_mut() {
                                summary.downloaded_bytes = bytes_downloaded;
                                summary.download_stage_duration = download_stage_duration;
                                summary.cumulative_hash_duration = cumulative_hash_duration;
                                summary.after_download_hash_duration = after_download_hash_duration;
                                summary.hash_stage_duration = after_download_hash_duration;
                                summary.total_duration = total_duration;
                                summary.avg_speed_bps = avg_speed_bps;
                            } else {
                                self.download_summary = Some(DownloadSummary {
                                    mods_updated: 0,
                                    files_updated: 0,
                                    parts_updated: 0,
                                    downloaded_bytes: bytes_downloaded,
                                    planned_transfer_bytes: 0,
                                    full_download_bytes: 0,
                                    patch_savings_bytes: 0,
                                    patched_files: 0,
                                    download_stage_duration,
                                    cumulative_hash_duration,
                                    after_download_hash_duration,
                                    hash_stage_duration: after_download_hash_duration,
                                    total_duration,
                                    avg_speed_bps,
                                    telemetry_samples: Vec::new(),
                                });
                            }
                            if let Some(repo_idx) = last_repo {
                                self.register_update_summary_notice_for_repo(repo_idx);
                                self.check_ts3_plugin_updates_for_repo(repo_idx);
                            }
                        } else {
                            self.download_progress = None;
                            self.download_finished = false;
                            self.download_finished_repo = None;
                            if let ProgressEvent::Failed(message) = &evt {
                                let message = self
                                    .download_disk_space_shortfall
                                    .as_ref()
                                    .filter(|(repo_index, _)| Some(*repo_index) == last_repo)
                                    .map(|(_, shortfall)| {
                                        self.disk_space_shortfall_message(shortfall)
                                    })
                                    .unwrap_or_else(|| message.clone());
                                self.report_download_failure(last_repo, &message, sync_elapsed);
                            }
                        }
                    }
                    if last_mode == Some(SyncMode::RecheckOnly)
                        || last_mode == Some(SyncMode::RemoteRefreshOnly)
                        || last_mode == Some(SyncMode::QuickCheckOnly)
                        || last_mode == Some(SyncMode::RecheckIntegrity)
                    {
                        self.completed_repository_check_banner = if was_cancelled {
                            if last_repo == self.repository_view_state.selected_repository {
                                last_repo.zip(last_mode).map(|(repo_index, mode)| {
                                    RepositoryCheckCompletionState {
                                        repo_index,
                                        mode,
                                        success: false,
                                        had_updates: false,
                                        update_count: 0,
                                        elapsed: sync_elapsed,
                                        error_message: Some(self.t("Operation cancelled")),
                                    }
                                })
                            } else {
                                None
                            }
                        } else if finished_successfully || matches!(evt, ProgressEvent::Failed(_)) {
                            if last_repo == self.repository_view_state.selected_repository {
                                last_repo.zip(last_mode).map(|(repo_index, mode)| {
                                    RepositoryCheckCompletionState {
                                        repo_index,
                                        mode,
                                        success: finished_successfully,
                                        had_updates,
                                        update_count,
                                        elapsed: sync_elapsed,
                                        error_message: match &evt {
                                            ProgressEvent::Failed(message) => Some(message.clone()),
                                            _ => None,
                                        },
                                    }
                                })
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        self.update_ready_repo = if had_updates { last_repo } else { None };
                        if had_updates
                            && let Some(idx) = last_repo
                            && self.repository_view_state.selected_repository == Some(idx)
                        {
                            self.apply_pending_update_cache_for_repo(idx);
                        }
                        if finished_successfully && !had_updates {
                            if let Some(idx) = last_repo {
                                if let Some((repo_address, repo_path)) = self
                                    .repository_view_state
                                    .repositories
                                    .get(idx)
                                    .map(|repo| (repo.address.clone(), repo.path.clone()))
                                {
                                    self.clear_pending_update_cache_for_url(
                                        &repo_address,
                                        &repo_path,
                                    );
                                }
                                self.clear_cached_pending_update(idx);
                            }
                            self.open_update_after_sync = false;
                        } else if (last_mode == Some(SyncMode::RecheckOnly)
                            || last_mode == Some(SyncMode::RemoteRefreshOnly)
                            || last_mode == Some(SyncMode::QuickCheckOnly))
                            && self.open_update_after_sync
                            && had_updates
                        {
                            self.direct_download_update_view = false;
                            self.update_modal_open = true;
                            self.open_update_after_sync = false;
                        } else {
                            self.open_update_after_sync = false;
                        }
                    } else if last_mode == Some(SyncMode::Download) {
                        if !matches!(evt, ProgressEvent::Failed(_)) {
                            self.completed_repository_check_banner = None;
                        }
                        self.update_ready_repo = if finished_successfully || update_count == 0 {
                            None
                        } else {
                            last_repo
                        };
                        if finished_successfully && let Some(idx) = last_repo {
                            if let Some((repo_address, repo_path)) = self
                                .repository_view_state
                                .repositories
                                .get(idx)
                                .map(|repo| (repo.address.clone(), repo.path.clone()))
                            {
                                let normalized_url = Self::normalize_repo_url(&repo_address);
                                self.repo_db_reset_pending_recheck.remove(&normalized_url);
                                self.clear_active_update_session_for_url(&repo_address, &repo_path);
                                if unfinished_removals == 0 {
                                    self.clear_pending_update_cache_for_url(
                                        &repo_address,
                                        &repo_path,
                                    );
                                }
                            }
                            if unfinished_removals == 0 {
                                self.clear_cached_pending_update(idx);
                            }
                        }
                    }
                    if !finished_successfully {
                        if was_cancelled {
                            info!("Repository sync was cancelled by user");
                        } else if let ProgressEvent::Failed(message) = &evt {
                            log::error!("Repository sync failed: {}", message);
                        }
                        self.open_update_after_sync = false;
                    }
                    if let Some(ref handle) = self.backend_worker
                        && handle.is_finished()
                        && let Some(h) = self.backend_worker.take()
                    {
                        let _ = h.join();
                    }
                    self.backend_progress_rx = None;
                    if finished_successfully {
                        if let Some(idx) = last_repo
                            && let Some((repo_address, repo_path)) = self
                                .repository_view_state
                                .repositories
                                .get(idx)
                                .map(|repo| (repo.address.clone(), repo.path.clone()))
                        {
                            let normalized_url = Self::normalize_repo_url(&repo_address);
                            self.repo_db_reset_pending_recheck.remove(&normalized_url);
                            if matches!(
                                last_mode,
                                Some(
                                    SyncMode::Download
                                        | SyncMode::RemoteRefreshOnly
                                        | SyncMode::RecheckOnly
                                )
                            ) {
                                // A completed remote check or download already covers queued startup rechecks for this instance.
                                let queue_len = self.startup_recheck_queue.len();
                                let completed_path = Self::repo_instance_path_key(&repo_path);
                                self.startup_recheck_queue.retain(|(address, path, _)| {
                                    Self::normalize_repo_url(address) != normalized_url
                                        || Self::repo_instance_path_key(path) != completed_path
                                });
                                if self.startup_recheck_queue.len() != queue_len {
                                    info!(
                                        "Dropped queued startup recheck for {} after successful {:?}",
                                        normalized_url, last_mode
                                    );
                                }
                            }
                        }

                        self.maybe_auto_fill_app_update_url_from_metadata();

                        // Refresh repository metadata only for modes that query the server.
                        if let Some(idx) = last_repo
                            && matches!(
                                last_mode,
                                Some(
                                    SyncMode::RemoteRefreshOnly
                                        | SyncMode::RecheckOnly
                                        | SyncMode::Download
                                )
                            )
                        {
                            self.pending_repo_metadata_refresh.push(idx);
                        }
                    }

                    if let Some(idx) = last_repo
                        && let Some(repo) = self.repository_view_state.repositories.get(idx)
                    {
                        let repo_name = repo.name.clone();
                        let address = repo.address.clone();
                        let path = repo.path.clone();
                        self.clear_quick_scan_instance_active(&address, &path);
                        if finished_successfully {
                            self.clear_queued_quick_scan_for_url(&address);
                            if had_updates || unfinished_removals > 0 {
                                self.set_repo_state_for_address(
                                    &address,
                                    &path,
                                    RepoState::PendingUpdate,
                                );
                            } else {
                                self.set_repo_state_for_address(&address, &path, RepoState::Synced);
                            }
                        } else if last_mode == Some(SyncMode::Download) && update_count > 0 {
                            self.set_repo_state_for_address(
                                &address,
                                &path,
                                RepoState::PendingUpdate,
                            );
                        } else {
                            self.set_repo_state_for_address(&address, &path, RepoState::Unknown);
                        }
                        info!(
                            "Repository sync finished: repo={} success={} mode={:?}",
                            repo_name, finished_successfully, last_mode
                        );
                        if let Some(start_time) = self.sync_started_at {
                            info!(
                                "Total repository sync duration: {:.2}s",
                                start_time.elapsed().as_secs_f64()
                            );
                            if let Some(frames_at_start) = self.frame_cost_at_sync_start.take() {
                                info!(
                                    "UI frame cost during sync: mode={:?} {}",
                                    last_mode,
                                    super::frame_cost::describe(
                                        &frames_at_start,
                                        &self.frame_cost,
                                        start_time.elapsed()
                                    )
                                );
                            }
                            self.sync_started_at = None;
                        }
                        self.capture_memory_diagnostics_snapshot(
                            format!(
                                "sync-finish {:?} {} success={}",
                                last_mode.unwrap_or(SyncMode::RecheckOnly),
                                repo_name,
                                finished_successfully
                            ),
                            true,
                        );
                    }
                    self.benchmark_finish_capture(&evt, last_mode, update_count);
                    if !retry_scheduled {
                        self.record_repository_space_bulk_completion(
                            last_repo,
                            last_mode,
                            finished_successfully,
                            had_updates,
                        );
                        self.record_scheduled_job_completion(
                            last_repo,
                            last_mode,
                            finished_successfully,
                            had_updates,
                        );
                    }
                    if !self.mod_download_progress.is_empty() {
                        self.mod_download_progress.clear();
                        self.invalidate_update_modal_sort_cache();
                    }
                    self.mod_download_attempts.clear();
                    self.download_speed_bps = 0.0;
                    self.download_speed_sample_at = None;
                    self.download_speed_sample_bytes = 0;
                    self.total_downloaded_bytes = 0;
                    self.download_started_at = None;
                    self.download_stage_started_at = None;
                    self.hash_stage_started_at = None;
                    self.download_stage_duration = None;
                    self.hash_stage_duration = None;
                    self.cumulative_hash_duration = Duration::ZERO;
                    self.download_eta_remaining = None;
                    self.download_eta_updated_at = None;
                    self.download_pause_tx = None;
                    self.download_paused = false;
                    self.download_hash_sample_at = None;
                    self.download_hash_sample_files = 0;
                    self.download_hash_sample_parts = 0;
                    self.cancel_tx = None;
                    self.recheck_stage_label = None;
                    self.recheck_stage_percent = None;
                    self.recheck_hash_counter = None;
                    self.recheck_hash_part_counter = None;
                    self.recheck_hash_byte_counter = None;
                    self.recheck_progress_peak = None;
                    self.recheck_progress_floor = None;
                    self.recheck_hash_estimate = None;
                    self.memory_diagnostics_last_logged_stage_key = None;
                    self.needs_repaint = true;
                }
                ProgressEvent::Stage { label, percent } => {
                    let cancel_requested = self.cancel_tx.as_ref().is_some_and(|tx| *tx.borrow());
                    if Self::stage_hidden_by_cancel(cancel_requested, label) {
                        continue;
                    }
                    if self.current_sync_mode == Some(SyncMode::Download) {
                        let hash_stage_label = Self::stage_label_is_download_hashing(label)
                            || Self::stage_label_uses_hash_counter(label);
                        if hash_stage_label && self.download_transfer_progress_active() {
                            continue;
                        }

                        let display_label = match label.as_str() {
                            "Cancelling..." => self.t("Cancelling..."),
                            "Reverting changes" => self.t("Reverting changes"),
                            _ => label.clone(),
                        };
                        let now = Instant::now();
                        if label.starts_with("Download 0/") {
                            if self.download_stage_started_at.is_none() {
                                self.download_stage_started_at = Some(now);
                            }
                            if self.download_started_at.is_none() {
                                self.download_started_at = Some(now);
                            }
                            self.recheck_hash_counter = None;
                            self.recheck_hash_part_counter = None;
                            self.recheck_hash_byte_counter = None;
                        } else if label == "Hashing..." {
                            if self.hash_stage_started_at.is_none() {
                                self.hash_stage_started_at = Some(now);
                            }
                            if self.download_stage_duration.is_none()
                                && let Some(start) = self.download_stage_started_at
                            {
                                self.download_stage_duration = Some(now.duration_since(start));
                            }
                        } else if label.starts_with("Hash ") {
                            let has_backend_hash_summary =
                                self.download_summary.as_ref().is_some_and(|summary| {
                                    summary.cumulative_hash_duration > Duration::ZERO
                                        || summary.after_download_hash_duration > Duration::ZERO
                                });
                            if has_backend_hash_summary {
                                // `Hash {total}s` is display-only; authoritative cumulative hash durations are emitted separately.
                            } else if let Some(parsed_duration) =
                                Self::parse_hash_stage_duration_label(label)
                            {
                                self.hash_stage_duration = Some(parsed_duration);
                            } else if self.hash_stage_duration.is_none()
                                && let Some(start) = self.hash_stage_started_at
                            {
                                self.hash_stage_duration = Some(now.duration_since(start));
                            }
                        }
                        self.download_progress = Some((display_label, *percent));
                        self.download_finished = false;
                        self.download_finished_repo = None;
                        self.needs_repaint = true;
                    } else if self.current_sync_mode == Some(SyncMode::RemoteRefreshOnly)
                        || self.current_sync_mode == Some(SyncMode::RecheckOnly)
                        || self.current_sync_mode == Some(SyncMode::QuickCheckOnly)
                        || self.current_sync_mode == Some(SyncMode::RecheckIntegrity)
                    {
                        let stage_key = Self::memory_diagnostics_stage_key(label);
                        if self.memory_diagnostics_last_logged_stage_key.as_deref()
                            != Some(stage_key.as_str())
                        {
                            self.memory_diagnostics_last_logged_stage_key = Some(stage_key.clone());
                            self.capture_memory_diagnostics_snapshot(
                                format!("recheck-stage {stage_key}"),
                                true,
                            );
                        }
                        self.recheck_stage_label = Some(label.clone());
                        self.recheck_stage_percent = Some(*percent);
                        if !Self::stage_label_uses_hash_counter(label) {
                            self.recheck_hash_counter = None;
                            self.recheck_hash_part_counter = None;
                            self.recheck_hash_byte_counter = None;
                            self.recheck_hash_estimate = None;
                        }
                        self.needs_repaint = true;
                    }
                }
                _ => {}
            }
            self.record_progress_event(&evt);
        }
    }

    fn parse_hash_stage_duration_label(label: &str) -> Option<Duration> {
        let seconds_text = label.strip_prefix("Hash ")?.strip_suffix('s')?.trim();
        let seconds = seconds_text.parse::<f32>().ok()?;
        Some(Duration::from_secs_f32(seconds.max(0.0)))
    }

    fn download_transfer_progress_active(&self) -> bool {
        self.current_sync_mode == Some(SyncMode::Download)
            && self.download_stage_duration.is_none()
            && self.mod_download_progress.values().any(
                |(percent, files_done, files_total, bytes_done, bytes_total)| {
                    *percent < 1.0
                        || (*files_total > 0 && *files_done < *files_total)
                        || (*bytes_total > 0 && *bytes_done < *bytes_total)
                },
            )
    }

    pub(in crate::ui::app) fn initial_recheck_stage_label(mode: SyncMode) -> Option<&'static str> {
        match mode {
            SyncMode::RemoteRefreshOnly => Some("Starting remote data recheck"),
            SyncMode::QuickCheckOnly => Some("Starting quick local check"),
            SyncMode::RecheckOnly => Some("Starting repository recheck"),
            SyncMode::RecheckIntegrity => Some("Starting integrity recheck"),
            SyncMode::Download => None,
        }
    }

    pub(in crate::ui::app) fn stage_label_uses_hash_counter(label: &str) -> bool {
        // Only hashing stages retain the hash counter; persistence stages report progress in their own label.
        label == "Calculating file hashes"
            || label == "Recalculating file hashes"
            || Self::hashing_files_stage_has_progress(label)
    }

    fn stage_label_is_download_hashing(label: &str) -> bool {
        label == "Hashing..." || label.starts_with("Hashing downloaded files")
    }

    /// Keep the cancelling state visible while cancellation unwinds through later stages.
    fn stage_hidden_by_cancel(cancel_requested: bool, label: &str) -> bool {
        cancel_requested && !matches!(label, "Cancelling..." | "Reverting changes")
    }

    fn hashing_files_stage_has_progress(label: &str) -> bool {
        let Some(progress) = label
            .strip_prefix("Hashing ")
            .and_then(|value| value.strip_suffix(" files"))
        else {
            return false;
        };
        let Some((checked, total)) = progress.split_once('/') else {
            return false;
        };
        checked.parse::<usize>().is_ok() && total.parse::<usize>().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::app::Foxy;

    #[test]
    fn a_requested_cancel_keeps_its_label_over_late_stages() {
        assert!(Foxy::stage_hidden_by_cancel(true, "Download 361/864 50.9%"));
        assert!(Foxy::stage_hidden_by_cancel(true, "Hashing..."));
        assert!(!Foxy::stage_hidden_by_cancel(true, "Cancelling..."));
        assert!(!Foxy::stage_hidden_by_cancel(true, "Reverting changes"));
        assert!(!Foxy::stage_hidden_by_cancel(
            false,
            "Download 361/864 50.9%"
        ));
    }

    #[test]
    fn progress_event_history_excludes_hash_evidence_and_diff() {
        let state =
            std::sync::Arc::new(crate::core::tasks::calculate_hashes::HashEvidenceState::default());
        assert!(!Foxy::should_record_progress_event(
            &crate::core::api::ProgressEvent::HashEvidence { state }
        ));
        assert!(!Foxy::should_record_progress_event(
            &crate::core::api::ProgressEvent::Diff { mods: Vec::new() }
        ));
        assert!(Foxy::should_record_progress_event(
            &crate::core::api::ProgressEvent::Finished
        ));
    }

    #[test]
    fn completed_remote_recheck_drops_matching_instance_from_startup_queue_only() {
        let mut app = Foxy::new_headless(&eframe::egui::Context::default());
        app.repository_view_state.repositories = vec![
            crate::ui::types::Repository {
                name: "RepoAlpha".to_string(),
                address: "https://repo.example.invalid/pack/".to_string(),
                path: "R:/Mods/PackA".to_string(),
                ..Default::default()
            },
            crate::ui::types::Repository {
                name: "RepoAlphaCopy".to_string(),
                address: "https://repo.example.invalid/pack/".to_string(),
                path: "R:/Mods/PackB".to_string(),
                ..Default::default()
            },
        ];
        app.startup_recheck_queue.push_back((
            "https://repo.example.invalid/pack/".to_string(),
            "R:/Mods/PackA".to_string(),
            crate::core::api::SyncMode::RemoteRefreshOnly,
        ));
        app.startup_recheck_queue.push_back((
            "https://repo.example.invalid/pack/".to_string(),
            "R:/Mods/PackB".to_string(),
            crate::core::api::SyncMode::RemoteRefreshOnly,
        ));

        let (tx, rx) = tokio::sync::broadcast::channel(8);
        app.backend_progress_rx = Some(rx);
        app.syncing_repository = Some(0);
        app.current_sync_mode = Some(crate::core::api::SyncMode::RemoteRefreshOnly);
        tx.send(crate::core::api::ProgressEvent::Finished).unwrap();

        app.poll_backend_progress();
        assert_eq!(app.startup_recheck_queue.len(), 1);
        assert_eq!(app.startup_recheck_queue[0].1, "R:/Mods/PackB");
    }
}
