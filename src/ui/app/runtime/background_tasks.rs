use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::TryRecvError as StdTryRecvError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use log::{debug, info, warn};

use crate::core::api::{self, SyncMode};
use crate::ui::app::{Foxy, QuickScanProgressState, StartupQuickScanFilterResult};
use crate::ui::types::{RepoState, Repository, sanitize_user_path};

const FS_WATCH_DOWNLOAD_GRACE_MS: u64 = 3_000;
const FS_WATCH_IDLE_RETRY_INTERVAL: Duration = Duration::from_secs(30);
const FS_WATCH_CLEAN_BACKOFF_BASE: Duration = Duration::from_secs(5);
const FS_WATCH_CLEAN_BACKOFF_MAX: Duration = Duration::from_secs(60);

fn unix_time_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

impl Foxy {
    pub(in crate::ui::app) fn start_database_startup_tasks(&mut self) {
        if self.database_updates_blocked() {
            return;
        }
        if !self.settings_view_state.debug_mode {
            self.restore_pending_updates();
            if self.settings_view_state.auto_quick_scan_on_launch
                && self.startup_quick_scan_filter_worker.is_none()
                && self.startup_quick_scan_filter_rx.is_none()
            {
                self.start_quick_local_scan();
            }
            self.start_fs_watcher();
        }
        self.queue_startup_rechecks();
    }

    fn mark_quick_scan_instances_active(
        &mut self,
        repositories: impl IntoIterator<Item = api::StartupRepositoryInstance>,
    ) {
        let mut changed = false;
        let now = std::time::Instant::now();
        for repository in repositories {
            let key = Self::repo_instance_key(&repository.repo_url, &repository.local_path);
            changed |= self.active_quick_scan_instance_keys.insert(key);
            self.quick_scan_progress_by_instance
                .entry(Self::repo_instance_key(
                    &repository.repo_url,
                    &repository.local_path,
                ))
                .or_insert_with(|| QuickScanProgressState::new(now));
        }
        if changed {
            self.needs_repaint = true;
        }
    }

    fn mark_quick_scan_urls_active(&mut self, repo_urls: &[String]) {
        let normalized_urls: HashSet<String> = repo_urls
            .iter()
            .map(|url| Self::normalize_repo_url(url))
            .collect();
        let repositories = self
            .repository_view_state
            .repositories
            .iter()
            .filter(|repo| normalized_urls.contains(&Self::normalize_repo_url(&repo.address)))
            .map(|repo| api::StartupRepositoryInstance {
                repo_url: repo.address.clone(),
                local_path: repo.path.clone(),
            })
            .collect::<Vec<_>>();
        self.mark_quick_scan_instances_active(repositories);
    }

    pub(in crate::ui::app) fn clear_quick_scan_instance_active(
        &mut self,
        repo_url: &str,
        local_path: &str,
    ) {
        let key = Self::repo_instance_key(repo_url, local_path);
        self.quick_scan_progress_by_instance.remove(&key);
        if self.active_quick_scan_instance_keys.remove(&key) {
            self.needs_repaint = true;
        }
    }

    pub(in crate::ui::app) fn clear_queued_quick_scan_for_url(&mut self, repo_url: &str) {
        let normalized = Self::normalize_repo_url(repo_url);
        self.pending_quick_scan_urls.remove(&normalized);
        self.pending_quick_scan_prevalidated_urls
            .remove(&normalized);
        self.pending_quick_scan_force_fresh_addon_hash_urls
            .remove(&normalized);
    }

    pub(in crate::ui::app) fn suppress_fs_watch_for_active_download(&self) {
        self.fs_watch_suppressed_until_ms
            .store(u64::MAX, Ordering::Relaxed);
    }

    pub(in crate::ui::app) fn fs_watch_suppressed_for_active_sync(&self) -> bool {
        self.fs_watch_suppressed_until_ms.load(Ordering::Relaxed) == u64::MAX
    }

    pub(in crate::ui::app) fn suppress_fs_watch_after_download(&self) {
        self.fs_watch_suppressed_until_ms.store(
            unix_time_millis().saturating_add(FS_WATCH_DOWNLOAD_GRACE_MS),
            Ordering::Relaxed,
        );
    }

    pub(in crate::ui::app) fn discard_stale_repository_check_cache(&mut self) {
        if self.settings_view_state.debug_mode
            || self.db_lock_conflict.is_some()
            || self.database_updates_blocked()
        {
            return;
        }
        let Some(runtime) = crate::core::api::background_runtime() else {
            warn!("Shared background runtime unavailable; keeping the repository check cache");
            return;
        };
        match runtime.block_on(
            crate::core::tasks::check_cache_version::align_check_cache_with_app_version(
                self.settings_view_state
                    .recheck_repositories_after_app_update,
            ),
        ) {
            Ok(crate::core::tasks::check_cache_version::CheckCacheAlign::Invalidated) => {
                self.startup_remote_recheck_after_app_update = true;
            }
            Ok(_) => {}
            Err(err) => {
                warn!("Could not discard the repository check cache for this app version: {err}");
            }
        }
    }

    pub fn queue_startup_rechecks(&mut self) {
        if !self.client_db_admission.allows() || self.database_updates_blocked() {
            return;
        }
        self.startup_recheck_queue.clear();
        let mut candidates: Vec<(String, String, String)> = Vec::new();
        let mut skipped_incomplete = 0usize;
        let mut skipped_quick_scan = 0usize;
        let startup_quick_scan_active = !self.settings_view_state.debug_mode
            && self.settings_view_state.auto_quick_scan_on_launch;
        if !startup_quick_scan_active {
            self.startup_remote_recheck_after_app_update = false;
        }
        for repo in &self.repository_view_state.repositories {
            if !self.repo_auto_recheck_on_launch(repo) {
                continue;
            }
            if startup_quick_scan_active && self.repo_auto_quick_scan_on_launch(repo) {
                skipped_quick_scan += 1;
                continue;
            }
            if repo.address.trim().is_empty() || repo.path.trim().is_empty() {
                debug!(
                    "Skipping startup recheck for repo {} due to incomplete configuration",
                    repo.name
                );
                skipped_incomplete += 1;
                continue;
            }
            let normalized_url = Self::normalize_repo_url(&repo.address);
            candidates.push((
                repo.address.clone(),
                normalized_url,
                sanitize_user_path(&repo.path),
            ));
        }

        if candidates.is_empty() {
            info!(
                "Startup rechecks queued: 0 (incomplete_skipped={} quick_scan_skipped={})",
                skipped_incomplete, skipped_quick_scan
            );
            return;
        }

        let candidate_instances: Vec<api::StartupRepositoryInstance> = candidates
            .iter()
            .map(|(_, normalized_url, path)| api::StartupRepositoryInstance {
                repo_url: normalized_url.clone(),
                local_path: path.clone(),
            })
            .collect();
        let existing_instances = api::filter_repo_instances_with_db_entry(candidate_instances);

        let mut queued = 0usize;
        let mut skipped_no_db = 0usize;
        for (address, normalized_url, path) in candidates {
            let instance = api::StartupRepositoryInstance {
                repo_url: normalized_url,
                local_path: path.clone(),
            };
            if !existing_instances.contains(&instance) {
                debug!(
                    "Skipping startup recheck for {}: no prior database entry for this folder",
                    address
                );
                skipped_no_db += 1;
                continue;
            }
            self.startup_recheck_queue
                .push_back((address, path, SyncMode::RecheckOnly));
            queued += 1;
        }
        info!(
            "Startup rechecks queued: {} (incomplete_skipped={} no_db_entry_skipped={} quick_scan_skipped={})",
            queued, skipped_incomplete, skipped_no_db, skipped_quick_scan
        );
        self.note_startup_rechecks_queued(queued);
    }

    pub(crate) fn maybe_queue_periodic_remote_checks(&mut self) {
        if !self.client_db_admission.allows()
            || !self.settings_view_state.periodic_remote_check_enabled
            || !self.startup_tasks_started
            || self.database_updates_blocked()
            || self.repository_check_or_sync_active()
            || self.has_pending_hash_save()
            || self.is_direct_download_running()
            || self.scheduler_active_run.is_some()
            || !self.startup_recheck_queue.is_empty()
            || !self.repository_space_sync_queue.is_empty()
            || !self.repository_visual_folder_sync_queue.is_empty()
            || self.retained_files_cleanup_in_flight
            || self.pending_retained_file_removal.is_some()
        {
            return;
        }

        let now = Instant::now();
        let interval = Duration::from_secs(
            u64::from(
                self.settings_view_state
                    .periodic_remote_check_interval_minutes
                    .max(5),
            )
            .saturating_mul(60),
        );
        let Some(last_run) = self.periodic_remote_check_last_run else {
            self.periodic_remote_check_last_run = Some(now);
            return;
        };
        if now.duration_since(last_run) < interval {
            return;
        }

        let repositories = self
            .repository_view_state
            .repositories
            .iter()
            .filter(|repo| !repo.address.trim().is_empty() && !repo.path.trim().is_empty())
            .map(|repo| (repo.address.clone(), sanitize_user_path(&repo.path)))
            .collect::<Vec<_>>();
        if repositories.is_empty() {
            self.periodic_remote_check_last_run = Some(now);
            return;
        }

        self.startup_recheck_queue.extend(
            repositories
                .into_iter()
                .map(|(address, path)| (address, path, SyncMode::RemoteRefreshOnly)),
        );
        self.periodic_remote_check_last_run = Some(now);
    }

    fn queue_startup_remote_refreshes(
        &mut self,
        repositories: Vec<api::StartupRepositoryInstance>,
    ) {
        if !self.client_db_admission.allows() {
            return;
        }
        let mut queued = 0usize;
        for repository in repositories {
            let normalized_url = Self::normalize_repo_url(&repository.repo_url);
            let local_path_key = Self::repo_instance_path_key(&repository.local_path);
            let Some(repo) = self.repository_view_state.repositories.iter().find(|repo| {
                Self::normalize_repo_url(&repo.address) == normalized_url
                    && Self::repo_instance_path_key(&repo.path) == local_path_key
            }) else {
                warn!(
                    "Startup remote refresh ignored for unknown repository {}",
                    normalized_url
                );
                continue;
            };
            if repo.path.trim().is_empty() {
                warn!(
                    "Startup remote refresh ignored for repository {} due to missing local path",
                    repo.name
                );
                continue;
            }
            let already_queued = self.startup_recheck_queue.iter().any(|(address, path, _)| {
                Self::normalize_repo_url(address) == normalized_url
                    && Self::repo_instance_path_key(path) == local_path_key
            });
            if already_queued {
                continue;
            }
            self.startup_recheck_queue.push_back((
                repo.address.clone(),
                sanitize_user_path(&repo.path),
                SyncMode::RemoteRefreshOnly,
            ));
            queued += 1;
        }
        if queued > 0 {
            info!("Startup remote refreshes queued: {}", queued);
        }
        self.note_startup_rechecks_queued(queued);
    }

    pub(in crate::ui::app) fn queue_recheck_all_repositories(&mut self) {
        if !self.client_db_admission.allows() {
            return;
        }
        let mut queued = 0usize;
        for repo in &self.repository_view_state.repositories {
            if repo.address.trim().is_empty() || repo.path.trim().is_empty() {
                continue;
            }
            let path = sanitize_user_path(&repo.path);
            let already_queued = self
                .startup_recheck_queue
                .iter()
                .any(|(address, queued_path, _)| *address == repo.address && *queued_path == path);
            if already_queued {
                continue;
            }
            self.startup_recheck_queue.push_back((
                repo.address.clone(),
                path,
                SyncMode::RemoteRefreshOnly,
            ));
            queued += 1;
        }
        info!("Recheck of all repositories queued: {}", queued);
    }

    /// Start the database preflight and repository probes before first paint so network latency overlaps renderer initialization (O8); skip when the database must not be opened.
    pub(in crate::ui::app) fn start_startup_quick_scan_planning(&mut self) {
        if !self.client_db_admission.allows()
            || self.settings_view_state.debug_mode
            || !self.settings_view_state.auto_quick_scan_on_launch
            || self.db_lock_conflict.is_some()
            || self.pending_db_schema_wipe.is_some()
        {
            return;
        }
        self.start_quick_local_scan();
    }

    pub fn start_quick_local_scan(&mut self) {
        if !self.client_db_admission.allows() || self.database_updates_blocked() {
            return;
        }
        let mut requested_repositories = Vec::new();
        for repo in &self.repository_view_state.repositories {
            if !self.repo_auto_quick_scan_on_launch(repo) {
                continue;
            }
            if repo.address.trim().is_empty() || repo.path.trim().is_empty() {
                continue;
            }
            requested_repositories.push(api::StartupRepositoryInstance {
                repo_url: repo.address.clone(),
                local_path: repo.path.clone(),
            });
        }

        self.spawn_startup_quick_scan_filter(requested_repositories);
    }

    fn spawn_startup_quick_scan_filter(
        &mut self,
        requested_repositories: Vec<api::StartupRepositoryInstance>,
    ) {
        if !self.client_db_admission.allows() {
            return;
        }
        let mut normalized_requested_repositories = Vec::new();
        let mut seen = HashSet::new();
        for repository in requested_repositories {
            if repository.repo_url.trim().is_empty() || repository.local_path.trim().is_empty() {
                continue;
            }
            let normalized = api::StartupRepositoryInstance {
                repo_url: Self::normalize_repo_url(&repository.repo_url),
                local_path: Self::repo_instance_path_key(&repository.local_path),
            };
            if seen.insert(normalized.clone()) {
                normalized_requested_repositories.push(normalized);
            }
        }

        let requested = normalized_requested_repositories.len();
        if requested == 0 {
            self.startup_quick_scan_requested = 0;
            self.startup_remote_recheck_after_app_update = false;
            info!("Scheduling startup quick scan for 0 of 0 repositories");
            return;
        }
        let Some(scope) = self.capture_worker_scope() else {
            return;
        };
        self.startup_quick_scan_requested = requested;

        if self.startup_quick_scan_filter_worker.is_some() {
            info!(
                "Startup quick scan eligibility worker already active; queueing {} repositories without waiting",
                requested
            );
            self.queue_quick_scan_for_urls_with_flags(
                normalized_requested_repositories
                    .into_iter()
                    .map(|repository| repository.repo_url)
                    .collect(),
                false,
                false,
            );
            return;
        }

        let (tx, rx) = std::sync::mpsc::channel::<StartupQuickScanFilterResult>();
        self.startup_quick_scan_filter_rx = Some(rx);
        let repaint_ctx = self.repaint_ctx.clone();
        let admission = self.client_db_admission.clone();
        let space_id = scope.space_id().to_string();
        let generation = scope.generation();
        info!(
            "Starting startup quick scan eligibility worker for {} repositories",
            requested
        );
        self.startup_quick_scan_filter_worker = Some(std::thread::spawn(move || {
            if !crate::ui::app::admit_database_section(&admission) {
                let _ = tx.send(StartupQuickScanFilterResult {
                    space_id,
                    generation,
                    requested_repositories: requested,
                    eligible_repositories: normalized_requested_repositories,
                    prevalidated_repositories: Vec::new(),
                    remote_changed_repositories: Vec::new(),
                    pending_update_repositories: Vec::new(),
                    remote_unknown_repositories: Vec::new(),
                    unchanged_ineligible_repositories: Vec::new(),
                });
                return;
            }
            let requested_repositories = normalized_requested_repositories;
            let mut plan = api::plan_startup_quick_scan_repos(requested_repositories.clone());

            if requested > 0
                && !plan.completed
                && plan.eligible_repositories.is_empty()
                && plan.remote_changed_repositories.is_empty()
                && plan.pending_update_repositories.is_empty()
                && plan.unchanged_ineligible_repositories.is_empty()
            {
                info!(
                    "Startup quick scan eligibility worker could not run for {} repositories; falling back to requested set",
                    requested
                );
                plan.eligible_repositories = requested_repositories;
            } else if plan.completed
                && plan.eligible_repositories.is_empty()
                && plan.remote_changed_repositories.is_empty()
                && plan.pending_update_repositories.is_empty()
                && plan.unchanged_ineligible_repositories.is_empty()
            {
                info!(
                    "Startup quick scan eligibility found 0 of {} repositories ready; respecting the verdict",
                    requested
                );
            }
            if tx
                .send(StartupQuickScanFilterResult {
                    space_id,
                    generation,
                    requested_repositories: requested,
                    eligible_repositories: plan.eligible_repositories,
                    prevalidated_repositories: plan.prevalidated_repositories,
                    remote_changed_repositories: plan.remote_changed_repositories,
                    pending_update_repositories: plan.pending_update_repositories,
                    remote_unknown_repositories: plan.remote_unknown_repositories,
                    unchanged_ineligible_repositories: plan.unchanged_ineligible_repositories,
                })
                .is_ok()
            {
                Self::request_background_repaint(repaint_ctx.as_ref());
            }
        }));
    }

    pub(in crate::ui::app) fn poll_startup_quick_scan_filter_results(&mut self) {
        let mut result = None;
        let mut disconnected = false;
        if let Some(rx) = self.startup_quick_scan_filter_rx.as_ref() {
            match rx.try_recv() {
                Ok(payload) => result = Some(payload),
                Err(StdTryRecvError::Empty) => {}
                Err(StdTryRecvError::Disconnected) => disconnected = true,
            }
        }

        if let Some(payload) = result {
            let active_space = crate::core::game::spaces::active_game_space().space_id;
            if self.database_updates_blocked()
                || !crate::ui::app::current_worker_result(
                    &self.server_query_generation,
                    &active_space,
                    &payload.space_id,
                    payload.generation,
                )
            {
                self.startup_quick_scan_filter_rx = None;
                return;
            }
            self.note_startup_eligibility_plan(
                payload.eligible_repositories.len(),
                payload.prevalidated_repositories.len(),
                payload.remote_changed_repositories.len(),
                payload.pending_update_repositories.len(),
            );
            for instance in payload
                .prevalidated_repositories
                .iter()
                .chain(&payload.remote_changed_repositories)
                .chain(&payload.pending_update_repositories)
            {
                self.note_successful_remote_check(&instance.repo_url, &instance.local_path);
            }
            let force_remote_recheck =
                std::mem::take(&mut self.startup_remote_recheck_after_app_update);
            let (remote_refreshes, eligible_repositories, prevalidated_repositories): (
                Vec<_>,
                Vec<_>,
                HashSet<api::StartupRepositoryInstance>,
            ) = if force_remote_recheck {
                self.startup_probe_retry_force_remote_recheck = payload
                    .remote_unknown_repositories
                    .iter()
                    .cloned()
                    .collect();
                let routed: api::AppUpdateStartupRoute = api::route_startup_after_app_update(
                    payload.eligible_repositories,
                    payload.prevalidated_repositories,
                    payload.remote_changed_repositories,
                    payload.pending_update_repositories,
                    payload.unchanged_ineligible_repositories,
                    &payload.remote_unknown_repositories,
                );
                info!(
                    "Scheduling startup remote recheck for {} repositories after an app update (local fallback {})",
                    routed.remote_refresh.len(),
                    routed.quick_scan.len()
                );
                (
                    routed.remote_refresh,
                    routed.quick_scan,
                    routed.prevalidated.into_iter().collect(),
                )
            } else {
                self.startup_probe_retry_force_remote_recheck.clear();
                let mut remote_refreshes = payload.remote_changed_repositories;
                if !remote_refreshes.is_empty() {
                    info!(
                        "Scheduling startup remote refresh for {} repositories with changed remote checksums",
                        remote_refreshes.len()
                    );
                }
                if !payload.pending_update_repositories.is_empty() {
                    info!(
                        "Scheduling startup remote refresh for {} repositories with a saved pending update",
                        payload.pending_update_repositories.len()
                    );
                    remote_refreshes.extend(payload.pending_update_repositories);
                }
                (
                    remote_refreshes,
                    payload.eligible_repositories,
                    payload.prevalidated_repositories.into_iter().collect(),
                )
            };
            if !remote_refreshes.is_empty() {
                self.queue_startup_remote_refreshes(remote_refreshes);
            }
            self.startup_probe_unknown = payload.remote_unknown_repositories;
            self.startup_probe_retry_armed_at = None;
            self.startup_probe_retries_completed = 0;
            info!(
                "Scheduling startup quick scan for {} of {} repositories",
                eligible_repositories.len(),
                payload.requested_repositories
            );
            if !eligible_repositories.is_empty() {
                if !self.repository_sync_active()
                    && !self.is_direct_download_running()
                    && self.quick_scan_worker.is_none()
                    && self.pending_link_target_sync.is_none()
                    && !self.retained_files_cleanup_in_flight
                    && self.pending_retained_file_removal.is_none()
                    && self.client_db_admission.allows()
                {
                    self.mark_quick_scan_instances_active(eligible_repositories.iter().cloned());
                    self.quick_scan_worker = Some(api::spawn_quick_local_scan_instances(
                        eligible_repositories,
                        prevalidated_repositories,
                        HashSet::new(),
                        self.quick_scan_tx.clone(),
                        Some(self.quick_scan_progress_tx.clone()),
                        self.repaint_ctx.clone(),
                    ));
                } else {
                    self.queue_quick_scan_for_urls_with_flags(
                        eligible_repositories
                            .into_iter()
                            .map(|repository| repository.repo_url)
                            .collect(),
                        false,
                        false,
                    );
                }
            }
            self.startup_quick_scan_filter_rx = None;
            self.needs_repaint = true;
        } else if disconnected {
            self.startup_remote_recheck_after_app_update = false;
            self.startup_probe_retry_force_remote_recheck.clear();
            warn!("Startup quick scan eligibility worker disconnected before delivering results");
            self.startup_quick_scan_filter_rx = None;
        }

        crate::ui::app::runtime::client_workers::reap_worker(
            &mut self.startup_quick_scan_filter_worker,
            "Startup quick scan eligibility worker failed.",
        );
    }

    pub fn queue_quick_scan_for_urls(&mut self, repo_urls: Vec<String>) {
        self.queue_quick_scan_for_urls_with_flags(repo_urls, false, false);
    }

    pub fn queue_quick_scan_for_urls_from_fs(&mut self, repo_urls: Vec<String>) {
        if !self.client_db_admission.allows() {
            return;
        }
        self.fs_watch_scan_urls.extend(
            repo_urls
                .iter()
                .map(|repo_url| Self::normalize_repo_url(repo_url)),
        );
        self.queue_quick_scan_for_urls_with_flags(repo_urls, false, true);
    }

    pub(in crate::ui::app) fn queue_quick_scan_for_urls_with_flags(
        &mut self,
        repo_urls: Vec<String>,
        prevalidated: bool,
        force_fresh_addon_hash: bool,
    ) {
        if !self.client_db_admission.allows() {
            return;
        }
        if self.block_database_update_request() {
            return;
        }
        let mut newly_added = 0usize;
        for repo_url in repo_urls {
            if repo_url.trim().is_empty() {
                continue;
            }
            let normalized = Self::normalize_repo_url(&repo_url);
            if self.pending_quick_scan_urls.insert(normalized.clone()) {
                newly_added += 1;
            }
            if prevalidated {
                self.pending_quick_scan_prevalidated_urls
                    .insert(normalized.clone());
            } else {
                self.pending_quick_scan_prevalidated_urls
                    .remove(&normalized);
            }
            if force_fresh_addon_hash {
                self.pending_quick_scan_force_fresh_addon_hash_urls
                    .insert(normalized);
            }
        }

        if self.repository_check_or_sync_active()
            || self.is_direct_download_running()
            || self.pending_link_target_sync.is_some()
            || self.retained_files_cleanup_in_flight
            || self.pending_retained_file_removal.is_some()
        {
            if newly_added > 0 {
                debug!(
                    "Deferring {} quick-scan repositories because another check or sync is active",
                    newly_added
                );
            }
            return;
        }

        self.flush_deferred_quick_scans();
    }

    fn take_ready_deferred_quick_scan_batch(
        deferred_fs_scan: &mut HashSet<String>,
        fs_watch_scan_urls: &mut HashSet<String>,
        pending_quick_scan_urls: &mut HashSet<String>,
        pending_quick_scan_prevalidated_urls: &mut HashSet<String>,
        pending_quick_scan_force_fresh_addon_hash_urls: &mut HashSet<String>,
        pending_repository_db_wipes: &HashSet<String>,
    ) -> Option<(Vec<String>, HashSet<String>, HashSet<String>)> {
        if !deferred_fs_scan.is_empty() {
            for repo_url in deferred_fs_scan.drain() {
                if repo_url.trim().is_empty() {
                    continue;
                }
                let normalized = Self::normalize_repo_url(&repo_url);
                fs_watch_scan_urls.insert(normalized.clone());
                pending_quick_scan_urls.insert(normalized.clone());
                pending_quick_scan_prevalidated_urls.remove(&normalized);
                pending_quick_scan_force_fresh_addon_hash_urls.insert(normalized);
            }
        }

        if pending_quick_scan_urls.is_empty() {
            return None;
        }

        // Discard scans racing a purge so they cannot write results back over wiped rows.
        let (repo_urls, held_urls): (Vec<String>, Vec<String>) = pending_quick_scan_urls
            .drain()
            .partition(|url| !pending_repository_db_wipes.contains(&Self::normalize_repo_url(url)));
        pending_quick_scan_urls.extend(held_urls);
        if repo_urls.is_empty() {
            return None;
        }

        let prevalidated_repo_urls: HashSet<String> = repo_urls
            .iter()
            .filter(|url| pending_quick_scan_prevalidated_urls.remove(*url))
            .cloned()
            .collect();
        let force_fresh_addon_hash_repo_urls: HashSet<String> = repo_urls
            .iter()
            .filter(|url| pending_quick_scan_force_fresh_addon_hash_urls.remove(*url))
            .cloned()
            .collect();
        Some((
            repo_urls,
            prevalidated_repo_urls,
            force_fresh_addon_hash_repo_urls,
        ))
    }

    pub(in crate::ui::app) fn flush_deferred_quick_scans(&mut self) {
        if self.database_updates_blocked()
            || !self.client_db_admission.allows()
            || self.repository_check_or_sync_active()
            || self.is_direct_download_running()
            || self.pending_link_target_sync.is_some()
            || self.retained_files_cleanup_in_flight
            || self.pending_retained_file_removal.is_some()
        {
            return;
        }

        let Some((repo_urls, prevalidated_repo_urls, force_fresh_addon_hash_repo_urls)) =
            Self::take_ready_deferred_quick_scan_batch(
                &mut self.deferred_fs_scan,
                &mut self.fs_watch_scan_urls,
                &mut self.pending_quick_scan_urls,
                &mut self.pending_quick_scan_prevalidated_urls,
                &mut self.pending_quick_scan_force_fresh_addon_hash_urls,
                &self.pending_repository_db_wipes,
            )
        else {
            return;
        };

        info!(
            "Starting quick scan worker for {} repositories",
            repo_urls.len()
        );
        self.mark_quick_scan_urls_active(&repo_urls);
        self.quick_scan_worker = Some(api::spawn_quick_local_scan(
            repo_urls,
            prevalidated_repo_urls,
            force_fresh_addon_hash_repo_urls,
            self.quick_scan_tx.clone(),
            Some(self.quick_scan_progress_tx.clone()),
            self.repaint_ctx.clone(),
        ));
    }

    pub fn poll_quick_scan_progress(&mut self) {
        let mut processed = 0usize;
        while let Ok(progress) = self.quick_scan_progress_rx.try_recv() {
            processed += 1;
            let key = Self::repo_instance_key(&progress.repo_url, &progress.local_path);
            match progress.event {
                api::ProgressEvent::Stage { label, percent } => {
                    let uses_hash_counter = Self::stage_label_uses_hash_counter(&label);
                    let state = self
                        .quick_scan_progress_by_instance
                        .entry(key)
                        .or_insert_with(|| QuickScanProgressState::new(std::time::Instant::now()));
                    state.stage_label = Some(label);
                    state.stage_percent = Some(percent);
                    if !uses_hash_counter {
                        state.hash_counter = None;
                        state.hash_part_counter = None;
                    }
                    self.needs_repaint = true;
                }
                api::ProgressEvent::RecheckHashProgress {
                    checked_files,
                    total_files,
                    checked_parts,
                    total_parts,
                    ..
                } => {
                    let state = self
                        .quick_scan_progress_by_instance
                        .entry(key)
                        .or_insert_with(|| QuickScanProgressState::new(std::time::Instant::now()));
                    state.hash_counter = Some((checked_files, total_files));
                    state.hash_part_counter = Some((checked_parts, total_parts));
                    let now = std::time::Instant::now();
                    let should_repaint = checked_files == total_files
                        || checked_parts == total_parts
                        || state
                            .last_repaint
                            .is_none_or(|last| now.duration_since(last).as_millis() >= 250);
                    if should_repaint {
                        state.last_repaint = Some(now);
                        self.needs_repaint = true;
                    }
                }
                api::ProgressEvent::Failed(_)
                | api::ProgressEvent::Finished
                | api::ProgressEvent::Cancelled => {
                    self.quick_scan_progress_by_instance.remove(&key);
                    self.needs_repaint = true;
                }
                _ => {}
            }

            if processed >= 512 {
                self.needs_repaint = true;
                break;
            }
        }
    }

    fn drain_quick_scan_results(&mut self) {
        while let Ok(result) = self.quick_scan_rx.try_recv() {
            self.clear_quick_scan_instance_active(&result.repo_url, &result.local_path);
            if self.repository_sync_active() {
                let deferred_repo_url = result.repo_url;
                self.pending_quick_scan_urls
                    .insert(deferred_repo_url.clone());
                self.pending_quick_scan_prevalidated_urls
                    .remove(&deferred_repo_url);
                debug!("Deferring quick scan result processing while sync is active");
                continue;
            }

            let local_path_key = Self::repo_instance_path_key(&result.local_path);
            let Some(idx) = self.repo_index_by_url_and_path(&result.repo_url, &local_path_key)
            else {
                warn!(
                    "Quick scan result received for unknown repository url {} (folder {:?})",
                    result.repo_url, result.local_path
                );
                continue;
            };
            let repo_path = self.repository_view_state.repositories[idx].path.clone();

            // If a scan is skipped or cannot match its path, keep the repository Unknown rather than Synced.
            if result.skipped {
                info!(
                    "Quick scan skipped for repo {} (status remains unknown)",
                    self.repository_view_state.repositories[idx].name
                );
                self.quick_scan_pending.remove(&result.repo_url);
                self.needs_repaint = true;
                continue;
            }

            let has_updates = result.mods.iter().any(|m| m.needs_update);
            if self
                .fs_watch_scan_urls
                .remove(&Self::normalize_repo_url(&result.repo_url))
            {
                self.note_fs_watch_scan_outcome(!has_updates);
            }
            if !has_updates {
                info!(
                    "Quick scan clean for repo {}",
                    self.repository_view_state.repositories[idx].name
                );
                self.quick_scan_pending.remove(&result.repo_url);
                let repo_address = self.repository_view_state.repositories[idx].address.clone();
                self.clear_pending_update_cache_for_url(&repo_address, &repo_path);
                if self.update_ready_repo == Some(idx) {
                    self.update_ready_repo = None;
                    self.clear_mod_diff_cache();
                }
                if self
                    .completed_repository_check_banner
                    .as_ref()
                    .is_some_and(|banner| banner.repo_index == idx)
                {
                    self.completed_repository_check_banner = None;
                }
                self.set_repo_state_for_address(&repo_address, &repo_path, RepoState::Synced);
                self.clear_cached_pending_update(idx);
                self.needs_repaint = true;
                continue;
            }

            info!(
                "Quick scan pending update for repo {} (mods={})",
                self.repository_view_state.repositories[idx].name,
                result.mods.iter().filter(|m| m.needs_update).count()
            );
            let repo_address = self.repository_view_state.repositories[idx].address.clone();
            self.clear_queued_quick_scan_for_url(&repo_address);
            self.cache_pending_updates_for_url(&repo_address, &repo_path, result.mods.clone());
            self.set_repo_state_for_address(&repo_address, &repo_path, RepoState::PendingUpdate);
            self.quick_scan_pending.remove(&result.repo_url);

            if self.update_ready_repo.is_none() {
                self.update_ready_repo = Some(idx);
            }

            if self.repository_view_state.selected_repository == Some(idx) {
                self.set_mod_diff_cache(result.mods.clone());
                self.update_ready_repo = Some(idx);
                if self.update_modal_open {
                    self.offer_listed_removals(idx);
                }
            }

            self.needs_repaint = true;
        }
    }

    pub fn poll_quick_scan_results(&mut self) {
        self.drain_quick_scan_results();

        let quick_scan_finished = match self.quick_scan_worker.as_ref() {
            Some(handle) => handle.is_finished(),
            None => false,
        };
        if quick_scan_finished {
            info!("Quick scan worker finished");
            crate::ui::app::runtime::client_workers::reap_worker(
                &mut self.quick_scan_worker,
                "Quick scan worker failed.",
            );
            // Drain results sent between the first poll pass and worker thread exit.
            self.drain_quick_scan_results();
            if !self.active_quick_scan_instance_keys.is_empty() {
                self.active_quick_scan_instance_keys.clear();
                self.quick_scan_progress_by_instance.clear();
                self.needs_repaint = true;
            }
            self.flush_deferred_quick_scans();
        }
    }

    pub(crate) fn fs_watch_paths_from_repositories(repositories: &[Repository]) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut paths = Vec::new();
        for repo in repositories {
            let folder = repo.path.trim();
            if folder.is_empty() {
                continue;
            }
            if seen.insert(Self::repo_instance_path_key(folder)) {
                paths.push(folder.to_string());
            }
        }
        paths.sort_by_key(|path| Self::repo_instance_path_key(path));
        paths
    }

    fn fs_watch_signature_for(paths: &[String]) -> String {
        paths
            .iter()
            .map(|path| Self::repo_instance_path_key(path))
            .collect::<Vec<_>>()
            .join("\u{1f}")
    }

    pub fn start_fs_watcher(&mut self) {
        if !self.client_db_admission.allows()
            || self.pending_game_space_switch.is_some()
            || self.database_updates_blocked()
        {
            return;
        }
        if self.fs_watch_worker.is_some() {
            debug!("Filesystem watcher is already running");
            return;
        }

        let watch_paths =
            Self::fs_watch_paths_from_repositories(&self.repository_view_state.repositories);
        self.fs_watch_index_dirty = false;
        self.fs_watch_observed_repositories_revision = self.repositories_revision;

        if watch_paths.is_empty() {
            self.fs_watch_signature = None;
            info!("Filesystem watcher not started: no repository folders configured");
            return;
        }

        info!(
            "Starting filesystem watcher for {} paths",
            watch_paths.len()
        );
        self.fs_watch_signature = Some(Self::fs_watch_signature_for(&watch_paths));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.fs_watch_stop = Some(stop.clone());
        self.fs_watch_idle_exit.store(false, Ordering::Relaxed);
        self.fs_watch_idle_retry_at = Some(Instant::now() + FS_WATCH_IDLE_RETRY_INTERVAL);
        self.fs_watch_worker = Some(api::spawn_repo_fs_watcher(
            watch_paths,
            self.fs_watch_suppressed_until_ms.clone(),
            self.fs_watch_tx.clone(),
            self.repaint_ctx.clone(),
            stop,
            self.fs_watch_idle_exit.clone(),
        ));
    }

    /// Retry an idle watcher only after its index/repository state changes or the retry interval, avoiding a runtime and database probe on every frame.
    fn fs_watcher_respawn_after_exit(
        idle_exit: bool,
        index_dirty: bool,
        repositories_changed: bool,
        retry_due: bool,
    ) -> bool {
        !idle_exit || index_dirty || repositories_changed || retry_due
    }

    pub(in crate::ui::app) fn mark_fs_watch_index_dirty(&mut self) {
        self.fs_watch_index_dirty = true;
        self.reset_fs_watch_clean_backoff();
    }

    /// Respawn once after queued or active sync work ends, rather than once per repository in a bulk run.
    pub(in crate::ui::app) fn refresh_fs_watcher_if_stale(&mut self) {
        if !self.client_db_admission.allows()
            || self.pending_game_space_switch.is_some()
            || self.settings_view_state.debug_mode
            || self.database_updates_blocked()
        {
            return;
        }
        let worker_exited = self
            .fs_watch_worker
            .as_ref()
            .is_some_and(|handle| handle.is_finished());
        let repositories_changed =
            self.fs_watch_observed_repositories_revision != self.repositories_revision;
        if !self.fs_watch_index_dirty && !worker_exited && !repositories_changed {
            return;
        }
        if worker_exited
            && !Self::fs_watcher_respawn_after_exit(
                self.fs_watch_idle_exit.load(Ordering::Relaxed),
                self.fs_watch_index_dirty,
                repositories_changed,
                self.fs_watch_idle_retry_at
                    .is_none_or(|retry_at| Instant::now() >= retry_at),
            )
        {
            return;
        }

        let watch_paths =
            Self::fs_watch_paths_from_repositories(&self.repository_view_state.repositories);
        let signature =
            (!watch_paths.is_empty()).then(|| Self::fs_watch_signature_for(&watch_paths));
        if !self.fs_watch_index_dirty && !worker_exited && signature == self.fs_watch_signature {
            self.fs_watch_observed_repositories_revision = self.repositories_revision;
            return;
        }

        if self.repository_sync_active()
            || self.is_direct_download_running()
            || !self.repository_space_sync_queue.is_empty()
            || !self.repository_visual_folder_sync_queue.is_empty()
            || !self.startup_recheck_queue.is_empty()
        {
            return;
        }

        info!("Restarting filesystem watcher after repository changes");
        self.stop_fs_watcher();
        self.start_fs_watcher();
    }

    /// Stop and forget the watcher so a space switch can start one for the new folders.
    pub fn stop_fs_watcher(&mut self) {
        if let Some(stop) = self.fs_watch_stop.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if self.fs_watch_worker.take().is_some() {
            info!("Filesystem watcher stop requested");
        }
    }

    /// Watch configured repository folders, but gate automatic quick scans on the global setting and per-repository override.
    fn fs_watch_repo_urls_with_quick_scan_enabled(&self, repo_urls: Vec<String>) -> Vec<String> {
        repo_urls
            .into_iter()
            .filter(|repo_url| {
                let normalized = Self::normalize_repo_url(repo_url);
                self.repository_view_state
                    .repositories
                    .iter()
                    .find(|repo| Self::normalize_repo_url(&repo.address) == normalized)
                    .is_some_and(|repo| self.repo_auto_quick_scan_on_launch(repo))
            })
            .collect()
    }

    /// After clean watcher scans, back off from 5 seconds up to one minute; changes are delayed until the window closes, never dropped.
    pub(crate) fn fs_watch_clean_backoff(clean_streak: u32) -> Option<Duration> {
        let doublings = clean_streak.checked_sub(2)?;
        Some(
            FS_WATCH_CLEAN_BACKOFF_BASE
                .saturating_mul(1u32 << doublings.min(4))
                .min(FS_WATCH_CLEAN_BACKOFF_MAX),
        )
    }

    fn note_fs_watch_scan_outcome(&mut self, clean: bool) {
        if !clean {
            self.fs_watch_clean_scan_streak = 0;
            self.fs_watch_backoff_until = None;
            return;
        }
        self.fs_watch_clean_scan_streak = self.fs_watch_clean_scan_streak.saturating_add(1);
        if let Some(backoff) = Self::fs_watch_clean_backoff(self.fs_watch_clean_scan_streak) {
            info!(
                "Filesystem watcher scans found nothing {} times in a row; holding further watcher scans for {:?}",
                self.fs_watch_clean_scan_streak, backoff
            );
            self.fs_watch_backoff_until = Some(Instant::now() + backoff);
        }
    }

    /// Known external changes are not watcher-originated changes; wait for a later event.
    pub(in crate::ui::app) fn reset_fs_watch_clean_backoff(&mut self) {
        self.fs_watch_clean_scan_streak = 0;
        self.fs_watch_backoff_until = None;
    }

    fn release_expired_fs_watch_backoff(&mut self) {
        let Some(until) = self.fs_watch_backoff_until else {
            return;
        };
        if Instant::now() < until {
            return;
        }
        self.fs_watch_backoff_until = None;
        if self.fs_watch_backoff_urls.is_empty() {
            return;
        }
        let repo_urls: Vec<String> = self.fs_watch_backoff_urls.drain().collect();
        debug!(
            "Filesystem watcher backoff expired; scanning {} held repositories",
            repo_urls.len()
        );
        self.dispatch_fs_watch_quick_scan(repo_urls);
    }

    fn dispatch_fs_watch_quick_scan(&mut self, repo_urls: Vec<String>) {
        if self.repository_sync_active() || self.is_direct_download_running() {
            if self.current_sync_mode == Some(SyncMode::Download)
                || self.is_direct_download_running()
            {
                debug!(
                    "Ignoring filesystem-triggered quick scan for {} repositories during download",
                    repo_urls.len()
                );
                return;
            }
            debug!(
                "Deferring filesystem-triggered quick scan for {} repositories during sync",
                repo_urls.len()
            );
            for url in repo_urls {
                self.deferred_fs_scan.insert(url);
            }
            return;
        }

        debug!(
            "Filesystem watcher queued quick scan for {} repositories",
            repo_urls.len()
        );
        self.queue_quick_scan_for_urls_from_fs(repo_urls);
    }

    pub fn poll_fs_watch_results(&mut self) {
        if self.database_updates_blocked() {
            return;
        }
        self.release_expired_fs_watch_backoff();
        while let Ok(event) = self.fs_watch_rx.try_recv() {
            if event.repo_urls.is_empty() {
                continue;
            }
            self.fs_changed_since_prepare.extend(
                event
                    .repo_urls
                    .iter()
                    .map(|repo_url| Self::normalize_repo_url(repo_url)),
            );

            // Filter watcher events by the automatic quick-scan setting before scheduling scans.
            let repo_urls = self.fs_watch_repo_urls_with_quick_scan_enabled(event.repo_urls);
            if repo_urls.is_empty() {
                continue;
            }

            // Skip repositories being purged or force-redownloaded: their file deletions trigger watcher events, and a concurrent scan can race the purge transaction.
            let repo_urls: Vec<String> = repo_urls
                .into_iter()
                .filter(|repo_url| {
                    let normalized = Self::normalize_repo_url(repo_url);
                    if self.pending_repository_db_wipes.contains(&normalized) {
                        debug!(
                            "Ignoring filesystem-triggered quick scan for {} during repository purge/redownload",
                            normalized
                        );
                        false
                    } else {
                        true
                    }
                })
                .collect();
            if repo_urls.is_empty() {
                continue;
            }

            if self
                .fs_watch_backoff_until
                .is_some_and(|until| Instant::now() < until)
            {
                debug!(
                    "Holding filesystem-triggered quick scan for {} repositories during clean-scan backoff",
                    repo_urls.len()
                );
                self.fs_watch_backoff_urls.extend(
                    repo_urls
                        .into_iter()
                        .map(|url| Self::normalize_repo_url(&url)),
                );
                continue;
            }

            self.dispatch_fs_watch_quick_scan(repo_urls);
        }
    }

    pub fn process_startup_rechecks(&mut self) {
        if !self.client_db_admission.allows()
            || self.database_updates_blocked()
            || self.hash_evidence_retry_in_flight
            || self.has_pending_hash_save()
            || self.repository_check_or_sync_active()
            || self.is_direct_download_running()
            || self.pending_download_retry.is_some()
            || self.pending_link_target_sync.is_some()
            || self.retained_files_cleanup_in_flight
            || self.pending_retained_file_removal.is_some()
        {
            return;
        }
        while let Some((address, path, mode)) = self.startup_recheck_queue.pop_front() {
            let repo_index = self
                .repository_view_state
                .repositories
                .iter()
                .position(|repo| repo.address == address && sanitize_user_path(&repo.path) == path);
            let Some(idx) = repo_index else {
                warn!("Startup recheck target repository no longer exists");
                continue;
            };
            if mode == SyncMode::RecheckOnly
                && !self.repo_auto_recheck_on_launch(&self.repository_view_state.repositories[idx])
            {
                continue;
            }
            // Skip the redundant recheck after a download because it would erase the visible summary.
            if self.download_finished && self.download_finished_repo == Some(idx) {
                info!(
                    "Skipping startup {:?} for repository {}: download just completed",
                    mode, self.repository_view_state.repositories[idx].name
                );
                continue;
            }
            self.dispatching_background_sync = true;
            self.start_core_sync(idx, mode);
            self.dispatching_background_sync = false;
            if self.syncing_repository.is_some() {
                info!(
                    "Started startup {:?} for repository {}",
                    mode, self.repository_view_state.repositories[idx].name
                );
                break;
            }
        }
    }

    /// Remove repositories from the unanswered startup-probe set after the user rechecks, updates, or removes them.
    pub(in crate::ui::app) fn forget_startup_probe_unknown(
        &mut self,
        repo_url: &str,
        local_path: &str,
    ) {
        let repo_url = Self::normalize_repo_url(repo_url);
        let local_path = Self::repo_instance_path_key(local_path);
        let before = self.startup_probe_unknown.len();
        self.startup_probe_unknown.retain(|repository| {
            repository.repo_url != repo_url || repository.local_path != local_path
        });
        self.startup_probe_retry_force_remote_recheck
            .retain(|repository| {
                repository.repo_url != repo_url || repository.local_path != local_path
            });
        if before > 0 && self.startup_probe_unknown.is_empty() {
            self.startup_probe_retry_armed_at = None;
            self.startup_probe_retries_completed = 0;
        }
    }

    fn collect_startup_probe_retry_refreshes(
        still_tracked: &HashSet<api::StartupRepositoryInstance>,
        remote_changed: Vec<api::StartupRepositoryInstance>,
        pending_updates: Vec<api::StartupRepositoryInstance>,
        still_unknown: &[api::StartupRepositoryInstance],
        force_remote_recheck: &mut HashSet<api::StartupRepositoryInstance>,
    ) -> (Vec<api::StartupRepositoryInstance>, usize, usize) {
        let still_unknown_set: HashSet<&api::StartupRepositoryInstance> =
            still_unknown.iter().collect();
        let mut refresh = Vec::new();
        let mut seen = HashSet::new();
        for repository in remote_changed {
            if still_tracked.contains(&repository) && seen.insert(repository.clone()) {
                refresh.push(repository);
            }
        }
        let mut pending = 0usize;
        for repository in pending_updates {
            if still_tracked.contains(&repository) {
                pending += 1;
                if seen.insert(repository.clone()) {
                    refresh.push(repository);
                }
            }
        }
        force_remote_recheck.retain(|repository| still_tracked.contains(repository));
        let mut answered_forced: Vec<api::StartupRepositoryInstance> = force_remote_recheck
            .iter()
            .filter(|repository| !still_unknown_set.contains(repository))
            .cloned()
            .collect();
        answered_forced.sort_by(|left, right| {
            left.repo_url
                .cmp(&right.repo_url)
                .then_with(|| left.local_path.cmp(&right.local_path))
        });
        let mut forced = 0usize;
        for repository in answered_forced {
            force_remote_recheck.remove(&repository);
            if seen.insert(repository.clone()) {
                refresh.push(repository);
                forced += 1;
            }
        }
        (refresh, pending, forced)
    }

    fn startup_probe_retry_candidates(&self) -> Vec<api::StartupRepositoryInstance> {
        self.startup_probe_unknown
            .iter()
            .filter(|instance| {
                self.repository_view_state.repositories.iter().any(|repo| {
                    Self::normalize_repo_url(&repo.address) == instance.repo_url
                        && Self::repo_instance_path_key(&repo.path) == instance.local_path
                        && (self.repo_auto_quick_scan_on_launch(repo)
                            || self.repo_auto_recheck_on_launch(repo))
                })
            })
            .cloned()
            .collect()
    }

    pub(in crate::ui::app) fn service_startup_probe_retry(&mut self, ctx: &egui::Context) {
        if self.pending_game_space_switch.is_some() {
            return;
        }
        let mut result = None;
        let mut disconnected = false;
        if let Some(rx) = self.startup_probe_retry_rx.as_ref() {
            match rx.try_recv() {
                Ok(payload) => result = Some(payload),
                Err(StdTryRecvError::Empty) => {}
                Err(StdTryRecvError::Disconnected) => disconnected = true,
            }
        }
        if let Some(payload) = result {
            self.startup_probe_retry_rx = None;
            let still_tracked: HashSet<api::StartupRepositoryInstance> =
                self.startup_probe_unknown.iter().cloned().collect();
            let (refresh, pending, forced) = Self::collect_startup_probe_retry_refreshes(
                &still_tracked,
                payload.remote_changed_repositories,
                payload.pending_update_repositories,
                &payload.still_unknown_repositories,
                &mut self.startup_probe_retry_force_remote_recheck,
            );
            if !refresh.is_empty() {
                info!(
                    "Startup probe retry queued remote refresh for {} repositories (pending={} app_update={})",
                    refresh.len(),
                    pending,
                    forced
                );
                self.queue_startup_remote_refreshes(refresh);
            }
            self.startup_probe_unknown = payload
                .still_unknown_repositories
                .into_iter()
                .filter(|repository| still_tracked.contains(repository))
                .collect();
            self.startup_probe_retries_completed =
                self.startup_probe_retries_completed.saturating_add(1);
            self.startup_probe_retry_armed_at = Some(Instant::now());
            if self.startup_probe_unknown.is_empty() {
                self.startup_probe_retry_armed_at = None;
                self.startup_probe_retries_completed = 0;
                self.startup_probe_retry_force_remote_recheck.clear();
            }
            self.needs_repaint = true;
        } else if disconnected {
            warn!("Startup probe retry worker disconnected before delivering results");
            self.startup_probe_retry_rx = None;
        }
        if self
            .startup_probe_retry_worker
            .as_ref()
            .is_some_and(|worker| worker.is_finished())
        {
            self.startup_probe_retry_worker = None;
        }

        if !self.client_db_admission.allows()
            || self.startup_probe_unknown.is_empty()
            || self.startup_probe_retry_worker.is_some()
        {
            return;
        }
        if !self.startup_tasks_started || !self.startup_sync_settled() {
            return;
        }
        if self.startup_probe_retry_armed_at.is_none() {
            self.startup_probe_retry_armed_at = Some(Instant::now());
        }
        let armed_at = self
            .startup_probe_retry_armed_at
            .unwrap_or_else(Instant::now);
        let delay = api::startup_probe_retry_delay(self.startup_probe_retries_completed);
        let elapsed = armed_at.elapsed();
        if elapsed < delay {
            ctx.request_repaint_after(delay.saturating_sub(elapsed));
            return;
        }
        if api::startup_probe_retry_is_blocked(
            self.repository_check_or_sync_active(),
            self.is_direct_download_running(),
            self.quick_scan_worker.is_some() || !self.pending_quick_scan_urls.is_empty(),
            !self.startup_recheck_queue.is_empty(),
        ) {
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }
        let candidates = self.startup_probe_retry_candidates();
        self.startup_probe_unknown.clone_from(&candidates);
        self.startup_probe_retry_force_remote_recheck
            .retain(|repository| candidates.contains(repository));
        if candidates.is_empty() {
            self.startup_probe_retry_armed_at = None;
            self.startup_probe_retries_completed = 0;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.startup_probe_retry_rx = Some(rx);
        let repaint_ctx = self.repaint_ctx.clone();
        let admission = self.client_db_admission.clone();
        self.startup_probe_retry_worker = Some(std::thread::spawn(move || {
            if !crate::ui::app::admit_database_section(&admission) {
                return;
            }
            let plan = api::plan_startup_probe_retry(candidates);
            if tx.send(plan).is_ok() {
                Self::request_background_repaint(repaint_ctx.as_ref());
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_at(path: &str) -> Repository {
        Repository {
            path: path.to_string(),
            ..Repository::default()
        }
    }

    #[test]
    fn clean_scan_backoff_starts_after_second_clean_scan_and_caps() {
        assert_eq!(Foxy::fs_watch_clean_backoff(0), None);
        assert_eq!(Foxy::fs_watch_clean_backoff(1), None);
        assert_eq!(
            Foxy::fs_watch_clean_backoff(2),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            Foxy::fs_watch_clean_backoff(3),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            Foxy::fs_watch_clean_backoff(5),
            Some(Duration::from_secs(40))
        );
        assert_eq!(
            Foxy::fs_watch_clean_backoff(6),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            Foxy::fs_watch_clean_backoff(40),
            Some(Duration::from_secs(60))
        );
    }

    #[test]
    fn idle_watcher_exit_is_not_respawned_until_dirty_or_retry_due() {
        assert!(!Foxy::fs_watcher_respawn_after_exit(
            true, false, false, false
        ));
        assert!(Foxy::fs_watcher_respawn_after_exit(
            true, true, false, false
        ));
        assert!(Foxy::fs_watcher_respawn_after_exit(
            true, false, true, false
        ));
        assert!(Foxy::fs_watcher_respawn_after_exit(
            true, false, false, true
        ));
        assert!(Foxy::fs_watcher_respawn_after_exit(
            false, false, false, false
        ));
    }

    #[test]
    fn fs_watch_paths_skip_unconfigured_folders() {
        let repositories = vec![repo_at("  "), repo_at("C:/mods"), repo_at("")];
        assert_eq!(
            Foxy::fs_watch_paths_from_repositories(&repositories),
            vec!["C:/mods".to_string()]
        );
    }

    #[test]
    fn fs_watch_paths_collapse_equivalent_folders() {
        let repositories = vec![
            repo_at("C:/mods"),
            repo_at("C:\\mods\\"),
            repo_at("C:/other"),
        ];
        assert_eq!(
            Foxy::fs_watch_paths_from_repositories(&repositories),
            vec!["C:/mods".to_string(), "C:/other".to_string()]
        );
    }

    #[test]
    fn fs_watch_paths_are_order_independent() {
        let one = Foxy::fs_watch_paths_from_repositories(&[repo_at("C:/b"), repo_at("C:/a")]);
        let two = Foxy::fs_watch_paths_from_repositories(&[repo_at("C:/a"), repo_at("C:/b")]);
        assert_eq!(one, two);
    }

    #[test]
    fn fs_watch_signature_tracks_added_folder() {
        let before = Foxy::fs_watch_paths_from_repositories(&[repo_at("C:/a")]);
        let after = Foxy::fs_watch_paths_from_repositories(&[repo_at("C:/a"), repo_at("C:/b")]);
        assert_ne!(
            Foxy::fs_watch_signature_for(&before),
            Foxy::fs_watch_signature_for(&after)
        );
    }

    #[test]
    fn startup_probe_retry_rechecks_answered_repositories_after_app_update() {
        let instance = |name: &str| api::StartupRepositoryInstance {
            repo_url: format!("https://repo.example.invalid/{name}/"),
            local_path: format!("r:/mods/{name}"),
        };
        let answered_unchanged = instance("alpha");
        let answered_changed = instance("beta");
        let still_offline = instance("gamma");
        let still_tracked = HashSet::from([
            answered_unchanged.clone(),
            answered_changed.clone(),
            still_offline.clone(),
        ]);
        let mut force_remote_recheck = still_tracked.clone();

        let (refresh, pending, forced) = Foxy::collect_startup_probe_retry_refreshes(
            &still_tracked,
            vec![answered_changed.clone()],
            Vec::new(),
            std::slice::from_ref(&still_offline),
            &mut force_remote_recheck,
        );

        assert_eq!(refresh, vec![answered_changed, answered_unchanged]);
        assert_eq!(pending, 0);
        assert_eq!(forced, 1);
        assert_eq!(force_remote_recheck, HashSet::from([still_offline]));
    }

    #[test]
    fn deferred_quick_scan_batch_preserves_flags_merges_fs_scans_and_holds_wiped_repos() {
        let sibling_a = "https://repo.example.invalid/sibling_a/".to_string();
        let sibling_b = "https://repo.example.invalid/sibling_b/".to_string();
        let fs_repo = "https://repo.example.invalid/fs_repo/".to_string();
        let mut deferred_fs_scan = HashSet::from([fs_repo.clone()]);
        let mut fs_watch_scan_urls = HashSet::new();
        let mut pending_quick_scan_urls = HashSet::from([sibling_a.clone(), sibling_b.clone()]);
        let mut prevalidated = HashSet::from([sibling_a.clone(), fs_repo.clone()]);
        let mut force_fresh = HashSet::from([sibling_a.clone()]);
        let wipes = HashSet::from([sibling_b.clone()]);

        let (urls, prevalidated_out, force_fresh_out) = Foxy::take_ready_deferred_quick_scan_batch(
            &mut deferred_fs_scan,
            &mut fs_watch_scan_urls,
            &mut pending_quick_scan_urls,
            &mut prevalidated,
            &mut force_fresh,
            &wipes,
        )
        .expect("ready batch");

        let url_set: HashSet<String> = urls.into_iter().collect();
        assert_eq!(url_set, HashSet::from([sibling_a.clone(), fs_repo.clone()]));
        assert_eq!(pending_quick_scan_urls, HashSet::from([sibling_b]));
        assert!(deferred_fs_scan.is_empty());
        assert_eq!(fs_watch_scan_urls, HashSet::from([fs_repo.clone()]));
        assert_eq!(prevalidated_out, HashSet::from([sibling_a.clone()]));
        assert_eq!(force_fresh_out, HashSet::from([sibling_a, fs_repo]));
    }

    #[test]
    fn process_startup_rechecks_waits_for_startup_planning_workers() {
        let mut app = Foxy::new_headless(&eframe::egui::Context::default());
        app.repository_view_state.repositories = vec![Repository {
            name: "RepoAlpha".to_string(),
            address: "https://repo.example.invalid/RepoAlpha/".to_string(),
            path: "R:/Mods/RepoAlpha".to_string(),
            ..Repository::default()
        }];
        app.startup_recheck_queue.push_back((
            "https://repo.example.invalid/RepoAlpha/".to_string(),
            "R:/Mods/RepoAlpha".to_string(),
            SyncMode::RemoteRefreshOnly,
        ));

        let (release, worker) = {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let handle = std::thread::spawn(move || {
                let _ = rx.recv();
            });
            (tx, handle)
        };
        app.startup_quick_scan_filter_worker = Some(worker);

        app.process_startup_rechecks();
        assert_eq!(app.startup_recheck_queue.len(), 1);
        assert!(app.syncing_repository.is_none());
        assert!(app.backend_worker.is_none());

        drop(release);
        if let Some(worker) = app.startup_quick_scan_filter_worker.take() {
            worker.join().expect("parked filter worker");
        }
    }

    #[test]
    fn poll_quick_scan_results_drains_results_sent_right_before_worker_exit() {
        let mut app = Foxy::new_headless(&eframe::egui::Context::default());
        app.repository_view_state.repositories = vec![Repository {
            name: "RepoAlpha".to_string(),
            address: "https://repo.example.invalid/RepoAlpha/".to_string(),
            path: "R:/Mods/RepoAlpha".to_string(),
            ..Repository::default()
        }];
        let tx = app.quick_scan_tx.clone();
        let worker = std::thread::spawn(move || {
            let _ = tx.send(api::QuickScanResult {
                repo_url: "https://repo.example.invalid/RepoAlpha/".to_string(),
                local_path: "R:/Mods/RepoAlpha".to_string(),
                mods: Vec::new(),
                skipped: false,
            });
        });
        while !worker.is_finished() {
            std::thread::yield_now();
        }
        app.quick_scan_worker = Some(worker);

        app.poll_quick_scan_results();
        assert!(app.quick_scan_worker.is_none());
        assert_eq!(
            app.repo_state_for_repository(&app.repository_view_state.repositories[0]),
            RepoState::Synced
        );
    }
}
