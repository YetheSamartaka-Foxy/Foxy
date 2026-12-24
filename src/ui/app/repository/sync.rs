use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use log::{info, warn};
use tokio::runtime::Runtime;
use tokio::sync::broadcast;
use tokio::sync::watch;

use crate::core::api::{self, ModDiffSummary, SyncMode};
use crate::core::benchmarks::BenchmarkKind;
use crate::core::tasks::create_web_client::create_web_client;
use crate::core::tasks::remote_reachability::ensure_remote_repository_reachable;
use crate::ui::app::{AddonForceRedownloadProbeResult, AddonHashRecalcResult, Foxy};
use crate::ui::types::{DownloadSummary, RepoState, Repository, sanitize_user_path};

impl Foxy {
    pub(crate) fn resolve_selected_mod_states(
        repo: &Repository,
        selected_mod_states_override: Option<Vec<(String, bool)>>,
    ) -> Vec<(String, bool)> {
        if let Some(selected_mod_states) = selected_mod_states_override {
            return selected_mod_states;
        }

        let mut effective = repo.clone();
        if let Some(profile_name) = &repo.selected_profile
            && let Some(profile) = repo.profiles.iter().find(|p| &p.name == profile_name)
        {
            Self::apply_profile_to_repository(&mut effective, profile);
        }

        effective
            .addons
            .iter()
            .chain(effective.optional_addons.iter())
            .map(|(name, enabled)| (name.clone(), *enabled))
            .collect()
    }

    pub(in crate::ui::app) fn start_core_sync_with_selected_mod_states(
        &mut self,
        repo_idx: usize,
        mode: SyncMode,
        selected_mod_states_override: Option<Vec<(String, bool)>>,
        force_redownload: bool,
    ) {
        self.start_core_sync_internal(
            repo_idx,
            mode,
            selected_mod_states_override,
            force_redownload,
            false,
            false,
        );
    }

    pub(in crate::ui::app) fn start_core_sync_full_download_control(&mut self, repo_idx: usize) {
        self.start_core_sync_internal(repo_idx, SyncMode::Download, None, false, false, true);
    }

    pub(crate) fn start_core_sync_internal(
        &mut self,
        repo_idx: usize,
        mode: SyncMode,
        selected_mod_states_override: Option<Vec<(String, bool)>>,
        force_redownload: bool,
        prepare_download_plan: bool,
        force_full_downloads: bool,
    ) {
        if self
            .repository_view_state
            .repositories
            .get(repo_idx)
            .is_some_and(Repository::is_local)
        {
            return;
        }
        if self.close_requested_at.is_some() {
            warn!("Sync request ignored: Foxy is closing");
            return;
        }
        if mode == SyncMode::Download
            && self
                .repository_view_state
                .repositories
                .get(repo_idx)
                .is_some_and(|repo| self.is_repository_paused(repo))
        {
            self.show_error_toast(self.t("This update is paused. Resume it before downloading."));
            return;
        }
        if self.block_database_update_request() {
            return;
        }
        if self.has_pending_hash_save() {
            self.hash_evidence_notice_open = true;
            return;
        }
        if self.hash_evidence_retry_in_flight
            || self.retained_files_cleanup_in_flight
            || self.pending_retained_file_removal.is_some()
        {
            self.show_error_toast(self.t("Finish reviewing retained files before starting another repository check or update."));
            return;
        }
        let benchmark_arm = self.benchmark_armed.take();
        self.poll_finished_backend_worker();
        if self.syncing_repository.is_some() {
            warn!("Sync request ignored: another repository sync is already in progress");
            return;
        }
        // Keep a deleted repository's cancelled worker progress channel until the worker reports, or a replacement could orphan it.
        if self.current_sync_mode.is_some()
            || self
                .backend_worker
                .as_ref()
                .is_some_and(|handle| !handle.is_finished())
            || self.database_wipe_in_flight
        {
            warn!("Sync request ignored: the previous sync worker is still winding down");
            return;
        }
        if self.background_check_active() {
            warn!("Sync request ignored: an automatic repository check is already in progress");
            if !self.dispatching_background_sync {
                let message = if self.quick_scan_worker.is_some()
                    || !self.active_quick_scan_instance_keys.is_empty()
                {
                    self.t("Quick local check in progress")
                } else {
                    self.t("Operation in progress")
                };
                self.show_error_toast(message);
            }
            return;
        }
        if !self.dispatching_background_sync && !self.startup_recheck_queue.is_empty() {
            warn!("Sync request ignored: queued startup repository checks are still running");
            self.show_error_toast(self.t("Operation in progress"));
            return;
        }
        if self.is_direct_download_running() {
            warn!("Sync request ignored: direct download is currently active");
            return;
        }
        if let Some(repo) = self
            .repository_view_state
            .repositories
            .get(repo_idx)
            .cloned()
        {
            if repo.address.trim().is_empty() || repo.path.trim().is_empty() {
                warn!(
                    "Sync request ignored for repository {} due to incomplete configuration",
                    repo.name
                );
                const INCOMPLETE_CONFIG_TOAST_THROTTLE: Duration = Duration::from_secs(4);
                let now = Instant::now();
                let should_toast = self
                    .last_incomplete_config_sync_toast_at
                    .is_none_or(|prev| {
                        now.duration_since(prev) >= INCOMPLETE_CONFIG_TOAST_THROTTLE
                    });
                if should_toast {
                    let message = self.t_fmt(
                        "Sync ignored for {name}: repository URL or local path is not configured.",
                        &[("name", repo.name.clone())],
                    );
                    self.show_error_toast(message);
                    self.last_incomplete_config_sync_toast_at = Some(now);
                }
                return;
            }
            self.forget_startup_probe_unknown(&repo.address, &repo.path);
            info!(
                "Starting repository sync: repo={} mode={:?}",
                repo.name, mode
            );
            let normalized_repo_url = Self::normalize_repo_url(&repo.address);
            if self
                .pending_repository_db_wipes
                .contains(&normalized_repo_url)
            {
                warn!(
                    "Sync request ignored for repository {}: database wipe is still in progress",
                    repo.name
                );
                return;
            }
            if !self.client_db_admission.allows() {
                return;
            }
            // Probe download-folder write access before transfer so permission failures are reported before file-by-file work begins.
            if mode == SyncMode::Download {
                let local_path = sanitize_user_path(&repo.path);
                if !crate::core::utils::fs_safety::destination_is_writable(Path::new(&local_path)) {
                    warn!(
                        "Sync request ignored for repository {}: the local path is not writable",
                        repo.name
                    );
                    let message = self.t_fmt(
                        "Foxy cannot write to {path}. Choose a folder outside Program Files, or grant your account write access to it.",
                        &[("path", local_path)],
                    );
                    self.show_error_toast(message);
                    return;
                }
            }
            if self.maybe_start_linked_target_preview(
                &repo,
                mode,
                selected_mod_states_override.clone(),
                force_redownload,
                prepare_download_plan,
                force_full_downloads,
            ) {
                return;
            }
            let recent_local_path_reset = self
                .repo_db_reset_pending_recheck
                .contains(&normalized_repo_url);
            let repo_path_key = Self::repo_instance_path_key(&repo.path);
            if self
                .empty_publication_status
                .as_ref()
                .is_some_and(|(url, path, _, _)| {
                    url == &normalized_repo_url && path == &repo_path_key
                })
            {
                self.empty_publication_status = None;
            }
            // Only queue-building runs consume the watcher change mark; a plain recheck leaves it for the next download.
            let discard_prepared_queue = (mode == SyncMode::Download || prepare_download_plan)
                && self.fs_changed_since_prepare.remove(&normalized_repo_url);
            let (tx, rx) = broadcast::channel(4096);
            let (download_pause_tx, download_pause_rx) = watch::channel(false);
            let (cancel_tx, cancel_rx) = watch::channel(false);
            self.sync_retryable_failure = false;
            self.sync_is_bulk = false;
            self.sync_visual_folder_id = None;
            self.backend_progress_rx = Some(rx);
            self.cancel_tx = Some(cancel_tx);
            self.clear_progress_event_history();
            if mode != SyncMode::Download || discard_prepared_queue {
                self.cleanup_plan_files.clear();
                self.cleanup_plan_addons.clear();
            }
            // An update must not forget which addons the user declined, or it removes their files.
            if mode != SyncMode::Download {
                self.cleanup_plan_repo = None;
                self.skipped_cleanup_addons.clear();
            }
            self.hash_evidence_state = None;
            self.hash_evidence_notice_open = false;
            self.hash_evidence_notice_seen = (0, 0, false);
            self.hash_stall_acknowledged.clear();
            self.clear_quick_scan_instance_active(&repo.address, &repo.path);
            self.clear_queued_quick_scan_for_url(&repo.address);
            // Keep another repository's completed-download summary visible unless this sync is a new download or targets that repository.
            let preserve_completed_download = mode != SyncMode::Download
                && self.download_finished
                && self.download_finished_repo.is_some()
                && self.download_finished_repo != Some(repo_idx);
            if mode != SyncMode::Download && !preserve_completed_download {
                self.clear_mod_diff_cache();
            }
            self.direct_download_update_view = false;
            self.syncing_repository = Some(repo_idx);
            self.current_sync_mode = Some(mode);
            self.note_addon_selection_synced(repo_idx);
            if Self::sync_writes_repository_files(mode, prepare_download_plan) {
                self.suppress_fs_watch_for_active_download();
            }
            if !preserve_completed_download {
                self.download_progress = None;
                self.download_finished = false;
                self.download_finished_repo = None;
            }
            self.recheck_stage_label = Self::initial_recheck_stage_label(mode).map(str::to_owned);
            self.recheck_stage_percent = Self::initial_recheck_stage_label(mode).map(|_| 0.05);
            self.recheck_hash_counter = None;
            self.recheck_hash_part_counter = None;
            self.recheck_hash_byte_counter = None;
            self.recheck_progress_peak = None;
            self.recheck_progress_floor = None;
            self.recheck_hash_estimate = None;
            self.last_hash_progress_repaint = None;
            self.download_hash_sample_at = None;
            self.download_hash_sample_files = 0;
            self.download_hash_sample_parts = 0;
            self.completed_repository_check_banner = None;
            if self
                .completed_repository_db_wipe_banner
                .as_ref()
                .is_some_and(|banner| banner.repository_url == normalized_repo_url)
            {
                self.completed_repository_db_wipe_banner = None;
            }
            self.needs_repaint = true;
            if !self.mod_download_progress.is_empty() {
                self.mod_download_progress.clear();
                self.invalidate_update_modal_sort_cache();
            }
            self.mod_download_attempts.clear();
            if mode == SyncMode::Download {
                self.invalidate_preset_checks_for_instance(&repo.address, &repo.path);
                if self
                    .download_disk_space_shortfall
                    .as_ref()
                    .is_some_and(|(index, _)| *index == repo_idx)
                {
                    self.download_disk_space_shortfall = None;
                }
                self.set_repo_state_for_address(&repo.address, &repo.path, RepoState::Updating);
                let instance_key = Self::repo_instance_key(&repo.address, &repo.path);
                let current_pending_source: Vec<ModDiffSummary> = self
                    .pending_update_cache
                    .get(&instance_key)
                    .cloned()
                    .or_else(|| {
                        if self.update_ready_repo == Some(repo_idx) {
                            Some(self.mod_diff_cache.clone())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                let summary_source = self
                    .active_update_session_mods_for_url(&normalized_repo_url, &repo.path)
                    .unwrap_or_else(|| current_pending_source.clone());
                if !summary_source.is_empty() {
                    self.ensure_active_update_session_for_url(
                        &normalized_repo_url,
                        &repo.path,
                        &summary_source,
                    );
                }
                let (mods_updated, files_updated, parts_updated) =
                    self.count_update_work(Some(repo_idx), &summary_source);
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
                self.download_started_at = None;
                self.download_stage_started_at = None;
                self.hash_stage_started_at = None;
                self.download_stage_duration = None;
                self.hash_stage_duration = None;
                self.cumulative_hash_duration = Duration::ZERO;
                self.download_speed_bps = 0.0;
                self.download_speed_sample_at = None;
                self.download_speed_sample_bytes = 0;
                self.total_downloaded_bytes = 0;
                self.download_eta_remaining = None;
                self.download_eta_updated_at = None;
                self.download_pause_tx = Some(download_pause_tx);
                self.download_paused = false;
            } else {
                if !preserve_completed_download {
                    self.download_summary = None;
                }
                self.download_started_at = None;
                self.download_stage_started_at = None;
                self.hash_stage_started_at = None;
                self.download_stage_duration = None;
                self.hash_stage_duration = None;
                self.cumulative_hash_duration = Duration::ZERO;
                self.download_speed_bps = 0.0;
                self.download_speed_sample_at = None;
                self.download_speed_sample_bytes = 0;
                self.total_downloaded_bytes = 0;
                self.download_eta_remaining = None;
                self.download_eta_updated_at = None;
                self.download_pause_tx = None;
                self.download_paused = false;
            }
            self.memory_diagnostics_last_logged_stage_key = None;
            self.sync_started_at = Some(Instant::now());
            self.frame_cost_at_sync_start = Some(self.frame_cost.clone());
            self.capture_memory_diagnostics_snapshot(
                format!("sync-start {:?} {}", mode, repo.name),
                true,
            );
            let download_speed_limit_mbps = self
                .settings_view_state
                .download_speed_limit_mbps
                .filter(|limit| *limit > 0);
            let auto_backup_directory = if mode == SyncMode::Download
                && (self.repo_auto_backup_on_update(&repo) || self.backup_local_drift_requested)
            {
                Some(sanitize_user_path(
                    &self.settings_view_state.backup_directory,
                ))
            } else {
                None
            };
            let rollback_temp_directory = (mode == SyncMode::Download)
                .then(|| sanitize_user_path(&self.effective_temp_directory()));
            // Use the profile's selection, not a transient override such as standalone addon download.
            let persisted_addon_selection = Self::resolve_selected_mod_states(&repo, None);
            let selected_mod_states =
                Self::resolve_selected_mod_states(&repo, selected_mod_states_override);
            self.active_sync_selection = Some(selected_mod_states.clone());
            self.begin_update_completion_estimate(repo_idx);
            self.active_sync_modifiers = Some((
                force_redownload,
                prepare_download_plan,
                force_full_downloads,
                self.backup_local_drift_requested,
            ));
            if mode == SyncMode::Download {
                self.download_transfer_attempt = 1;
            }
            let repository_space_shared_path = repo.repository_space_id.as_deref().and_then(|id| {
                self.repository_spaces
                    .iter()
                    .find(|space| space.id == id)
                    .map(|space| sanitize_user_path(&space.shared_path))
                    .filter(|path| {
                        !path.trim().is_empty()
                            && crate::core::utils::content_hash::normalize_path(path)
                                != crate::core::utils::content_hash::normalize_path(&repo.path)
                    })
            });
            let repository_space_source = repo.repository_space_id.as_deref().and_then(|id| {
                self.repository_spaces
                    .iter()
                    .find(|space| space.id == id)
                    .and_then(crate::ui::types::RepositorySpace::manifest_source)
            });
            self.begin_benchmark_capture(benchmark_arm, repo_idx);
            self.backend_worker = Some(api::spawn_repository_sync(
                repo.address.clone(),
                sanitize_user_path(&repo.path),
                selected_mod_states,
                tx,
                mode,
                api::RepositorySyncOptions {
                    operation_id: api::next_operation_id("repo-sync"),
                    prepare_download_plan,
                    backup_local_drift: self.backup_local_drift_requested,
                    skip_cleanup_addons: if mode == SyncMode::Download {
                        self.declined_cleanup_addons(&repo)
                    } else {
                        std::collections::HashSet::new()
                    },
                    enrolled_link_targets: if mode == SyncMode::Download {
                        std::mem::take(&mut self.enrolled_link_targets)
                    } else {
                        Vec::new()
                    },
                    interactive_hash_checks: self.scheduler_active_run.is_none()
                        && !self.dispatching_background_sync,
                    repository_space_shared_path,
                    repository_space_source,
                    repository_space_members: repo
                        .repository_space_id
                        .as_ref()
                        .map(|space_id| {
                            self.repository_view_state
                                .repositories
                                .iter()
                                .filter(|member| {
                                    member.repository_space_id.as_ref() == Some(space_id)
                                })
                                .map(|member| (member.address.clone(), member.path.clone()))
                                .collect()
                        })
                        .unwrap_or_default(),
                    auto_backup_directory,
                    rollback_temp_directory,
                    download_speed_limit_mbps,
                    recent_local_path_reset,
                    discard_prepared_queue,
                    force_redownload,
                    force_full_downloads,
                    allow_suspect_full_redownload: force_redownload,
                    download_pause_rx,
                    cancel_rx,
                    hash_algorithm_preference: repo.hash_algorithm_preference,
                    hash_io_profile: self.settings_view_state.hash_io_profile,
                    trust_verified_hashes: self.settings_view_state.trust_verified_hashes,
                    persisted_addon_selection: Some(persisted_addon_selection),
                },
                self.repaint_ctx.clone(),
            ));
        } else {
            warn!(
                "Sync request ignored: invalid repository index {}",
                repo_idx
            );
        }
    }

    pub fn start_core_sync(&mut self, repo_idx: usize, mode: SyncMode) {
        if mode == SyncMode::RecheckIntegrity
            && self.current_sync_mode == Some(SyncMode::QuickCheckOnly)
            && self.syncing_repository == Some(repo_idx)
        {
            if let Some(repo) = self.repository_view_state.repositories.get(repo_idx) {
                self.pending_integrity_recheck_prompt =
                    Some((repo.address.clone(), sanitize_user_path(&repo.path)));
            }
            self.needs_repaint = true;
            return;
        }
        self.start_core_sync_with_selected_mod_states(repo_idx, mode, None, false);
    }

    pub(crate) fn process_pending_integrity_recheck(&mut self) {
        let Some((address, path)) = self.integrity_recheck_after_settlement.clone() else {
            return;
        };
        if self.repository_check_or_sync_active()
            || !self.startup_recheck_queue.is_empty()
            || self.retained_files_cleanup_in_flight
            || self.pending_retained_file_removal.is_some()
        {
            return;
        }
        self.integrity_recheck_after_settlement = None;
        let Some(index) = self
            .repository_view_state
            .repositories
            .iter()
            .position(|repo| {
                Self::normalize_repo_url(&repo.address) == Self::normalize_repo_url(&address)
                    && Self::repo_instance_path_key(&repo.path)
                        == Self::repo_instance_path_key(&path)
            })
        else {
            self.show_error_toast(
                self.t("The repository changed before the integrity recheck could start."),
            );
            return;
        };
        self.start_core_sync_internal(index, SyncMode::RecheckIntegrity, None, false, false, false);
    }

    /// Suppress the watcher only while approved updates can change payloads.
    pub(in crate::ui::app) fn sync_writes_repository_files(
        mode: SyncMode,
        _prepare_download_plan: bool,
    ) -> bool {
        mode == SyncMode::Download
    }

    pub(crate) fn prepare_update_confirmation(&mut self, repo_idx: usize) {
        if self.block_database_update_request() {
            return;
        }
        self.update_modal_open = false;
        self.open_update_after_sync = true;
        self.start_core_sync_internal(repo_idx, SyncMode::RecheckOnly, None, false, true, false);
        if self.syncing_repository.is_none() {
            self.open_update_after_sync = false;
        }
    }

    pub(crate) fn start_remote_recheck_with_plan(&mut self, repo_idx: usize) {
        self.open_update_after_sync = false;
        self.start_core_sync_internal(
            repo_idx,
            SyncMode::RemoteRefreshOnly,
            None,
            false,
            true,
            false,
        );
    }

    pub fn standalone_download_addon(&mut self, repo_idx: usize, addon_name: &str) -> bool {
        self.standalone_download_addons(repo_idx, &[addon_name.to_owned()])
    }

    pub fn standalone_download_addons(&mut self, repo_idx: usize, addon_names: &[String]) -> bool {
        if self.block_database_update_request() {
            return false;
        }
        if self.repository_check_or_sync_active()
            || !self.startup_recheck_queue.is_empty()
            || self.is_direct_download_running()
        {
            warn!("Standalone addon download ignored: sync or background check worker is currently active");
            return false;
        }

        let requested_addons = addon_names
            .iter()
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>();
        if requested_addons.is_empty() {
            warn!("Standalone addon download ignored: no addon names were provided");
            return false;
        }

        let repo = match self.repository_view_state.repositories.get(repo_idx) {
            Some(repo) => repo.clone(),
            None => {
                warn!(
                    "Standalone addon download ignored: invalid repository index {}",
                    repo_idx
                );
                return false;
            }
        };

        let mut selected_mod_states = Self::resolve_selected_mod_states(&repo, None);
        let mut found_targets = Vec::new();
        for (name, enabled) in &mut selected_mod_states {
            let matches_target = requested_addons
                .iter()
                .any(|addon_name| name.eq_ignore_ascii_case(addon_name));
            *enabled = matches_target;
            if matches_target {
                found_targets.push(name.clone());
            }
        }

        if found_targets.is_empty() {
            warn!(
                "Standalone addon download ignored: addons {:?} are not available in repository {} local/optional addon list",
                requested_addons, repo.name
            );
            return false;
        }

        let selected_count = selected_mod_states
            .iter()
            .filter(|(_, enabled)| *enabled)
            .count();
        info!(
            "Standalone addon download requested: repo={} url={} addons={:?} selected_mod_count={}",
            repo.name,
            Self::normalize_repo_url(&repo.address),
            found_targets,
            selected_count
        );
        for (name, enabled) in &selected_mod_states {
            if *enabled {
                info!(
                    "Standalone addon download selected target: repo={} addon={}",
                    repo.name, name
                );
            }
        }

        self.repository_view_state.selected_repository = Some(repo_idx);
        self.selected_repository_space_id = None;
        self.clear_completed_repository_check_banner_for_repo_change(Some(repo_idx));
        self.update_modal_open = true;
        self.open_update_after_sync = false;
        self.arm_benchmark(BenchmarkKind::AddonDownload, found_targets.clone());
        self.start_core_sync_with_selected_mod_states(
            repo_idx,
            SyncMode::Download,
            Some(selected_mod_states),
            false,
        );

        self.syncing_repository.is_some()
    }

    pub fn force_redownload_repository(&mut self, repo_idx: usize) {
        if self.block_database_update_request() {
            return;
        }
        if self.repository_check_or_sync_active()
            || !self.startup_recheck_queue.is_empty()
            || self.is_direct_download_running()
        {
            warn!("Force redownload ignored: sync or background check worker is currently active");
            return;
        }

        let repo = match self
            .repository_view_state
            .repositories
            .get(repo_idx)
            .cloned()
        {
            Some(r) => r,
            None => {
                warn!(
                    "Force redownload ignored: invalid repository index {}",
                    repo_idx
                );
                return;
            }
        };
        info!("Force redownload requested for repository {}", repo.name);

        let normalized_url = Self::normalize_repo_url(&repo.address);
        if self.pending_repository_db_wipes.contains(&normalized_url) {
            warn!(
                "Force redownload ignored: repository purge is still in progress for {}",
                repo.name
            );
            return;
        }
        self.repo_db_reset_pending_recheck.remove(&normalized_url);
        self.clear_mod_diff_cache();
        self.clear_progress_event_history();
        self.syncing_repository = None;
        self.current_sync_mode = None;
        self.update_ready_repo = None;
        self.clear_pending_update_cache_for_url(&repo.address, &repo.path);
        // Clear the update notice because purged repository contents will be downloaded again.
        self.acknowledge_update_summary_for_repo(repo_idx);
        self.repository_view_state.selected_repository = Some(repo_idx);
        self.clear_completed_repository_check_banner_for_repo_change(Some(repo_idx));
        self.download_progress = None;
        self.download_finished = false;
        self.download_finished_repo = None;
        self.update_modal_open = false;
        self.open_update_after_sync = false;
        self.needs_repaint = true;

        self.arm_benchmark(
            crate::core::benchmarks::BenchmarkKind::ForceRedownload,
            Vec::new(),
        );
        self.start_core_sync_with_selected_mod_states(repo_idx, SyncMode::Download, None, true);
    }

    pub(in crate::ui::app) fn normalize_path_for_addon_match(path: &str) -> String {
        crate::core::utils::content_hash::normalize_path(path)
    }

    pub(in crate::ui::app) fn is_safe_addon_path(base_path: &str, addon_path: &Path) -> bool {
        if base_path.trim().is_empty() {
            return false;
        }
        let base_normalized = Self::normalize_path_for_addon_match(base_path.trim());
        let addon_normalized = Self::normalize_path_for_addon_match(&addon_path.to_string_lossy());
        let prefix = format!("{}/", base_normalized);
        addon_normalized.starts_with(&prefix)
    }

    pub fn recalculate_addon_hashes(&mut self, repo_idx: usize, addon_name: &str) -> bool {
        if self.block_database_update_request() {
            return false;
        }
        let addon_name = addon_name.trim();
        if addon_name.is_empty() {
            warn!("Addon hash recalculation ignored: addon name is empty");
            return false;
        }

        let repo = match self
            .repository_view_state
            .repositories
            .get(repo_idx)
            .cloned()
        {
            Some(r) => r,
            None => {
                warn!(
                    "Addon hash recalculation ignored: invalid repository index {}",
                    repo_idx
                );
                return false;
            }
        };

        let normalized_url = Self::normalize_repo_url(&repo.address);
        let same_action_running = self.current_sync_mode == Some(SyncMode::RecheckOnly)
            && self
                .syncing_repository
                .and_then(|idx| self.repository_view_state.repositories.get(idx))
                .map(|active_repo| Self::normalize_repo_url(&active_repo.address) == normalized_url)
                .unwrap_or(false);
        if same_action_running {
            warn!(
                "Addon hash recalculation ignored: action is already running for repository {}",
                repo.name
            );
            return false;
        }

        // Wait for blocking sync, background-check, direct-download, or hash-recalculation work before recalculating addon hashes.
        if self.repository_check_or_sync_active()
            || !self.startup_recheck_queue.is_empty()
            || self.is_direct_download_running()
            || self.addon_hash_recalc_in_flight
        {
            self.queue_addon_hash_recalc(normalized_url, addon_name, &repo.name);
            return true;
        }

        // Hash addons off the UI thread; apply results before starting the follow-up recheck.
        info!(
            "Starting background addon hash recalculation for {} in {}",
            addon_name, repo.name
        );
        let tx = self.addon_hash_recalc_result_tx.clone();
        let repaint_ctx = self.repaint_ctx.clone();
        let worker_url = normalized_url;
        let worker_addon = addon_name.to_string();
        let worker_repo_name = repo.name.clone();
        self.addon_hash_recalc_in_flight = true;
        self.needs_repaint = true;
        let Some(scope) = self.capture_worker_scope() else {
            self.addon_hash_recalc_in_flight = false;
            return false;
        };
        let admission = self.client_db_admission.clone();
        let space_id = scope.space_id().to_string();
        let generation = scope.generation();
        let handle = std::thread::spawn(move || {
            let outcome = if !crate::ui::app::admit_database_section(&admission) {
                Err("Database admission is closed".to_string())
            } else {
                match Runtime::new() {
                    Ok(rt) => rt
                        .block_on(api::recalculate_hashes_for_addon_by_name(
                            &worker_url,
                            &worker_addon,
                        ))
                        .map_err(|err| err.to_string()),
                    Err(err) => Err(err.to_string()),
                }
            };
            if tx
                .send(AddonHashRecalcResult {
                    space_id,
                    generation,
                    repo_url: worker_url,
                    addon_name: worker_addon,
                    repo_name: worker_repo_name,
                    outcome,
                })
                .is_ok()
            {
                Self::request_background_repaint(repaint_ctx.as_ref());
            }
        });
        crate::ui::app::runtime::client_workers::reap_worker(
            &mut self.addon_hash_recalc_worker,
            "Addon hash recalculation worker failed.",
        );
        self.addon_hash_recalc_worker = Some(handle);
        true
    }

    /// Queue one hash recalculation per addon and repository after current work finishes.
    fn queue_addon_hash_recalc(
        &mut self,
        normalized_url: String,
        addon_name: &str,
        repo_name: &str,
    ) {
        let already_queued =
            self.addon_hash_recalc_queue
                .iter()
                .any(|(queued_url, queued_addon)| {
                    queued_url == &normalized_url && queued_addon.eq_ignore_ascii_case(addon_name)
                });
        if already_queued {
            info!(
                "Addon hash recalculation already queued for {} in {}",
                addon_name, repo_name
            );
            return;
        }
        self.addon_hash_recalc_queue
            .push_back((normalized_url, addon_name.to_string()));
        info!(
            "Queued addon hash recalculation for {} in {}",
            addon_name, repo_name
        );
        self.needs_repaint = true;
    }

    pub(in crate::ui::app) fn poll_addon_hash_recalc_results(&mut self) {
        if self.client_worker_handoff_active {
            return;
        }
        while let Ok(result) = self.addon_hash_recalc_result_rx.try_recv() {
            if !self.scoped_result_applies(&result.space_id, result.generation) {
                continue;
            }
            self.addon_hash_recalc_in_flight = false;
            let AddonHashRecalcResult {
                repo_url,
                addon_name,
                repo_name,
                outcome,
                ..
            } = result;
            match outcome {
                Ok(true) => {
                    info!(
                        "Addon hash recalculation complete for {} in {}",
                        addon_name, repo_name
                    );
                    // Re-resolve the repository index by URL because the list may change while the worker runs.
                    match self.repo_index_by_normalized_url(&repo_url) {
                        Some(repo_idx) => {
                            self.open_update_after_sync = false;
                            self.start_core_sync(repo_idx, SyncMode::RecheckOnly);
                        }
                        None => warn!(
                            "Addon hash recalculation finished for {} but repository {} no longer exists",
                            addon_name, repo_url
                        ),
                    }
                }
                Ok(false) => warn!(
                    "Addon hash recalculation skipped: addon {} not found in repository {}",
                    addon_name, repo_name
                ),
                Err(err) => log::error!(
                    "Failed to recalculate addon hashes for {} in {}: {}",
                    addon_name,
                    repo_name,
                    err
                ),
            }
            self.needs_repaint = true;
        }
    }

    /// Remove the local folder only after the background probe confirms `repo.json` is reachable; then recheck the repository.
    pub fn force_redownload_addon(
        &mut self,
        repo_idx: usize,
        addon_name: &str,
        addon_path: Option<&str>,
    ) -> bool {
        if self.block_database_update_request() {
            return false;
        }
        if self.repository_check_or_sync_active()
            || !self.startup_recheck_queue.is_empty()
            || self.is_direct_download_running()
        {
            warn!("Addon force redownload ignored: sync or background check worker is currently active");
            return false;
        }

        let addon_name = addon_name.trim();
        if addon_name.is_empty() {
            warn!("Addon force redownload ignored: addon name is empty");
            return false;
        }

        let repo = match self
            .repository_view_state
            .repositories
            .get(repo_idx)
            .cloned()
        {
            Some(r) => r,
            None => {
                warn!(
                    "Addon force redownload ignored: invalid repository index {}",
                    repo_idx
                );
                return false;
            }
        };

        if self.is_repository_db_wipe_pending(&repo.address) {
            warn!(
                "Addon force redownload ignored: repository {} has a database wipe in progress",
                repo.name
            );
            self.show_error_toast(self.t("Repository database wipe in progress"));
            return false;
        }

        let repo_path = repo.path.trim();
        if repo_path.is_empty() {
            warn!(
                "Addon force redownload ignored: repository {} has no local path",
                repo.name
            );
            return false;
        }

        let fallback_path = crate::core::utils::fs_safety::resolve_child_dir_case_insensitive(
            Path::new(repo_path),
            addon_name,
        )
        .unwrap_or_else(|| Path::new(repo_path).join(addon_name));
        let requested_path = addon_path
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        let target_path = if let Some(path) = requested_path {
            if Self::is_safe_addon_path(repo_path, &path) {
                path
            } else {
                warn!(
                    "Resolved addon path is outside repository root for {}; falling back to repo-local path",
                    addon_name
                );
                fallback_path
            }
        } else {
            fallback_path
        };

        if !Self::is_safe_addon_path(repo_path, &target_path) {
            warn!(
                "Addon force redownload ignored: unsafe addon path for {} in {}",
                addon_name, repo.name
            );
            return false;
        }

        if target_path.exists() && !target_path.is_dir() {
            warn!(
                "Addon force redownload ignored: target path is not a directory for {} in {}",
                addon_name, repo.name
            );
            return false;
        }

        let pending_key = Self::normalize_path_for_addon_match(&target_path.to_string_lossy());
        let Some(scope) = self.capture_worker_scope() else {
            return false;
        };
        if !self.pending_addon_force_redownloads.insert(pending_key) {
            warn!(
                "Addon force redownload ignored: already checking the repository connection for {} in {}",
                addon_name, repo.name
            );
            return false;
        }

        info!(
            "Checking repository connection before force redownload of {} in {}",
            addon_name, repo.name
        );
        self.needs_repaint = true;

        let tx = self.addon_force_redownload_result_tx.clone();
        let repaint_ctx = self.repaint_ctx.clone();
        let result = AddonForceRedownloadProbeResult {
            space_id: scope.space_id().to_string(),
            generation: scope.generation(),
            repo_address: repo.address.clone(),
            repo_path: repo.path.clone(),
            repo_name: repo.name.clone(),
            addon_name: addon_name.to_string(),
            target_path,
            outcome: Ok(()),
        };
        let handle = std::thread::spawn(move || {
            let outcome = match Runtime::new() {
                Ok(rt) => rt.block_on(async {
                    let client = create_web_client().await;
                    ensure_remote_repository_reachable(&client, &result.repo_address).await
                }),
                Err(err) => Err(err.to_string()),
            };
            if tx
                .send(AddonForceRedownloadProbeResult { outcome, ..result })
                .is_ok()
            {
                Self::request_background_repaint(repaint_ctx.as_ref());
            } else {
                warn!("Failed to report addon force redownload probe completion");
            }
        });
        self.force_redownload_workers.push(handle);
        true
    }

    pub fn is_addon_force_redownload_pending_for_repo(&self, repo_path: &str) -> bool {
        if self.pending_addon_force_redownloads.is_empty() || repo_path.trim().is_empty() {
            return false;
        }
        let prefix = format!(
            "{}/",
            Self::normalize_path_for_addon_match(repo_path.trim())
        );
        self.pending_addon_force_redownloads
            .iter()
            .any(|key| key.starts_with(&prefix))
    }

    pub(in crate::ui::app) fn poll_addon_force_redownload_results(&mut self) {
        if self.client_worker_handoff_active {
            return;
        }
        while let Ok(result) = self.addon_force_redownload_result_rx.try_recv() {
            if !self.scoped_result_applies(&result.space_id, result.generation) {
                continue;
            }
            let pending_key =
                Self::normalize_path_for_addon_match(&result.target_path.to_string_lossy());
            self.pending_addon_force_redownloads.remove(&pending_key);
            self.needs_repaint = true;
            self.complete_addon_force_redownload(result);
        }
    }

    fn complete_addon_force_redownload(&mut self, result: AddonForceRedownloadProbeResult) {
        if self.block_database_update_request() {
            return;
        }
        let AddonForceRedownloadProbeResult {
            repo_address,
            repo_path,
            repo_name,
            addon_name,
            target_path,
            outcome,
            ..
        } = result;

        if let Err(err) = outcome {
            warn!(
                "Addon force redownload cancelled for {} in {}, local files were not removed: {}",
                addon_name, repo_name, err
            );
            let message = self.t_fmt(
                "Force redownload of {name} cancelled: the repository is not reachable. Local files were not removed.",
                &[("name", addon_name)],
            );
            self.show_error_toast(message);
            return;
        }

        // The repository list may have changed while the probe was in flight.
        let Some(repo_idx) = self
            .repository_view_state
            .repositories
            .iter()
            .position(|repo| repo.address == repo_address && repo.path == repo_path)
        else {
            warn!(
                "Addon force redownload cancelled for {}: repository {} is no longer configured",
                addon_name, repo_name
            );
            return;
        };

        // Do not remove the folder if a pending wipe or active check will refuse the follow-up download.
        if self.repository_check_or_sync_active()
            || !self.startup_recheck_queue.is_empty()
            || self.is_direct_download_running()
            || self.is_repository_db_wipe_pending(&repo_address)
            || self.close_requested_at.is_some()
        {
            warn!(
                "Addon force redownload cancelled for {} in {}: a sync or database wipe became active during the connection check",
                addon_name, repo_name
            );
            self.show_error_toast(self.t("Operation cancelled"));
            return;
        }

        if target_path.exists() {
            if !target_path.is_dir() {
                warn!(
                    "Addon force redownload ignored: target path is not a directory for {} in {}",
                    addon_name, repo_name
                );
                return;
            }
            if let Err(err) = fs::remove_dir_all(&target_path) {
                warn!(
                    "Failed to remove addon directory for {} in {}: {}",
                    addon_name, repo_name, err
                );
                self.show_error_toast(self.t_fmt(
                    "Failed to remove addon {name}: {error}",
                    &[("name", addon_name), ("error", err.to_string())],
                ));
                return;
            }
            info!(
                "Removed addon directory for {} in {} before recheck",
                addon_name, repo_name
            );
        } else {
            info!(
                "Addon directory already missing for {} in {}; continuing with recheck",
                addon_name, repo_name
            );
        }

        self.update_modal_open = false;
        self.arm_benchmark(
            BenchmarkKind::AddonForceRedownload,
            vec![addon_name.to_string()],
        );
        self.prepare_update_confirmation(repo_idx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_is_suppressed_only_for_syncs_that_may_write_repository_files() {
        assert!(Foxy::sync_writes_repository_files(
            SyncMode::Download,
            false
        ));
        assert!(!Foxy::sync_writes_repository_files(
            SyncMode::QuickCheckOnly,
            false
        ));
        assert!(!Foxy::sync_writes_repository_files(
            SyncMode::RemoteRefreshOnly,
            true
        ));
        assert!(!Foxy::sync_writes_repository_files(
            SyncMode::RecheckOnly,
            true
        ));
        assert!(!Foxy::sync_writes_repository_files(
            SyncMode::RemoteRefreshOnly,
            false
        ));
        assert!(!Foxy::sync_writes_repository_files(
            SyncMode::RecheckOnly,
            false
        ));
        assert!(!Foxy::sync_writes_repository_files(
            SyncMode::RecheckIntegrity,
            false
        ));
    }

    fn app_with_configured_repo() -> Foxy {
        let mut app = Foxy::new_headless(&eframe::egui::Context::default());
        app.repository_view_state.repositories = vec![Repository {
            name: "RepoAlpha".to_string(),
            address: "https://repo.example.invalid/RepoAlpha/".to_string(),
            path: "R:/Mods/RepoAlpha".to_string(),
            addons: vec![("@mod_01".to_string(), true)],
            ..Repository::default()
        }];
        app
    }

    fn parked_worker() -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let _ = rx.recv();
        });
        (tx, handle)
    }

    #[test]
    fn manual_checks_and_actions_are_blocked_while_autostart_quick_scan_runs() {
        let mut app = app_with_configured_repo();
        let (release, worker) = parked_worker();
        app.quick_scan_worker = Some(worker);

        assert!(app.background_check_active());
        assert!(app.repository_check_or_sync_active());
        assert_eq!(
            app.repository_sync_or_check_busy_reason().as_deref(),
            Some("Quick local check in progress")
        );

        app.start_core_sync(0, SyncMode::QuickCheckOnly);
        app.start_remote_recheck_with_plan(0);
        app.start_core_sync(0, SyncMode::RecheckIntegrity);
        app.force_redownload_repository(0);
        assert!(!app.standalone_download_addon(0, "@mod_01"));
        assert!(!app.force_redownload_addon(0, "@mod_01", None));

        assert!(app.syncing_repository.is_none());
        assert!(app.current_sync_mode.is_none());
        assert!(app.backend_worker.is_none());
        assert!(app.pending_integrity_recheck_prompt.is_none());

        assert!(app.recalculate_addon_hashes(0, "@mod_01"));
        assert!(!app.addon_hash_recalc_in_flight);
        assert_eq!(app.addon_hash_recalc_queue.len(), 1);

        drop(release);
        if let Some(worker) = app.quick_scan_worker.take() {
            worker.join().expect("parked quick scan worker");
        }
    }

    #[test]
    fn manual_checks_are_blocked_while_startup_planning_or_queue_is_active() {
        let mut app = app_with_configured_repo();
        let (release, worker) = parked_worker();
        app.startup_quick_scan_filter_worker = Some(worker);

        assert!(app.startup_check_planning_active());
        assert!(app.background_check_active());
        assert_eq!(
            app.repository_sync_or_check_busy_reason().as_deref(),
            Some("Operation in progress")
        );

        app.start_remote_recheck_with_plan(0);
        assert!(app.syncing_repository.is_none());
        assert!(app.backend_worker.is_none());

        drop(release);
        if let Some(worker) = app.startup_quick_scan_filter_worker.take() {
            worker.join().expect("parked filter worker");
        }

        app.startup_recheck_queue.push_back((
            "https://repo.example.invalid/RepoAlpha/".to_string(),
            "R:/Mods/RepoAlpha".to_string(),
            SyncMode::RemoteRefreshOnly,
        ));
        assert_eq!(
            app.repository_sync_or_check_busy_reason().as_deref(),
            Some("Operation in progress")
        );
        app.start_core_sync(0, SyncMode::QuickCheckOnly);
        assert!(app.syncing_repository.is_none());
        assert!(app.backend_worker.is_none());
    }

    #[test]
    fn manual_checks_wait_while_previous_backend_worker_winds_down() {
        let mut app = app_with_configured_repo();
        let (release, worker) = parked_worker();
        app.backend_worker = Some(worker);

        assert!(app.repository_sync_active());
        app.start_core_sync(0, SyncMode::QuickCheckOnly);
        assert!(app.syncing_repository.is_none());
        assert!(app.current_sync_mode.is_none());

        drop(release);
        if let Some(worker) = app.backend_worker.take() {
            worker.join().expect("parked backend worker");
        }
    }
}
