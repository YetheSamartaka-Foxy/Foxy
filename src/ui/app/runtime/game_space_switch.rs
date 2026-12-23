//! Switching drains pending saves, activates the target space, resets space-scoped state, and reloads it as startup would.

use std::time::Duration;

use eframe::egui;
use log::{info, warn};
use serde::de::DeserializeOwned;

use crate::core::api;
use crate::core::game::spaces::{self, GameSpaceEntry};
use crate::ui::app::Foxy;
use crate::ui::types::{
    FoxyView, Repository, RepositorySettingsTab, RepositorySpace, RepositoryViewState,
    RepositoryVisualFolder, SettingsViewState, normalize_loaded_repositories,
};

impl Foxy {
    /// Return the switch rejection reason for both disabled-button help and the rejection toast.
    pub(crate) fn game_space_switch_block_reason(&self) -> Option<&'static str> {
        if self.mode_ownership.busy() {
            return Some("Wait for ownership handoff before switching game spaces.");
        }
        self.client_handoff_block_reason()
    }

    pub(in crate::ui::app) fn client_handoff_block_reason(&self) -> Option<&'static str> {
        if self.server_view.busy() {
            return Some("Wait for the server draft operation before switching game spaces.");
        }
        if self.server_view.dirty() {
            return Some("Save or discard draft changes before switching game spaces.");
        }
        // Debug shadow state belongs to the current space and cannot be reused after switching.
        if self.settings_view_state.debug_mode {
            return Some("Leave debug mode before switching game spaces.");
        }
        if self.profile_backup_work_in_flight() {
            return Some("Wait for profile backup work to finish.");
        }
        if self.startup_recovery_rx.is_some() || self.startup_diagnostics_rx.is_some() {
            return Some("Finish downloads and scans before switching game spaces.");
        }
        if self.hash_evidence_retry_in_flight
            || self.retained_files_cleanup_in_flight
            || self.pending_retained_file_removal.is_some()
        {
            return Some(
                "Finish reviewing or removing retained files before switching game spaces.",
            );
        }
        let busy = self.repository_sync_active()
            || self.pending_link_target_sync.is_some()
            || self.launch_action.is_pending()
            || self.game_space_removal_in_flight()
            || self.backup_manager_work_in_flight()
            || self.pending_installer_path.is_some()
            || self.scheduler_pending_post_action.is_some()
            || self.update_modal_open
            || !self.active_quick_scan_instance_keys.is_empty()
            || self.is_direct_download_running()
            || self
                .addon_backup_worker
                .as_ref()
                .is_some_and(|handle| !handle.is_finished())
            || self.repository_space_import_in_flight
            || self.addon_hash_recalc_in_flight
            || !self.pending_repository_db_wipes.is_empty()
            || !self.pending_addon_deletes.is_empty()
            || !self.pending_addon_force_redownloads.is_empty()
            || self.scheduler_active_run.is_some()
            // Workshop tasks keep writing to the space folder captured at dispatch.
            || self
                .workshop_task_worker
                .as_ref()
                .is_some_and(|handle| !handle.is_finished());
        busy.then_some("Finish downloads and scans before switching game spaces.")
    }

    /// Complete the switch only after queued persistence drains, so writes land in their owning space.
    pub(crate) fn start_game_space_switch(&mut self, entry: &GameSpaceEntry) {
        if self.pending_game_space_switch.is_some() {
            return;
        }
        if spaces::active_game_space().space_id == entry.id {
            return;
        }
        if let Some(reason) = self.game_space_switch_block_reason() {
            self.show_error_toast(self.t(reason));
            return;
        }
        info!("Game space switch requested: {}", entry.id);
        self.pending_game_space_switch = Some(entry.clone());
        self.pending_game_space_switch_save_error = None;
        self.game_space_switch_open_error = None;
        self.game_space_switch_prepare_rx = None;
        self.game_space_switch_prepare_worker = None;
        self.pending_game_space_switch_discard_save = false;
        self.game_space_switch_requested_at = Some(std::time::Instant::now());
        self.needs_repaint = true;
    }

    pub(in crate::ui::app) fn process_pending_game_space_switch(&mut self, ctx: &egui::Context) {
        if self.pending_game_space_switch.is_none() {
            return;
        }
        if self.effective_app_mode() == crate::core::app_mode::AppMode::Server {
            self.maybe_dispatch_persistence_requests(true);
            self.process_server_space_switch(ctx);
            return;
        }
        if self.server_view.busy() || self.server_view.dirty() {
            ctx.request_repaint_after(Duration::from_millis(25));
            return;
        }
        if self.pending_game_space_switch_discard_save {
            if self.settings_save_in_flight_revision.is_some()
                || self.repositories_save_in_flight_revision.is_some()
            {
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
            self.settings_dirty = false;
            self.settings_completed_revision = self.settings_revision;
            self.settings_last_mutated_at = None;
            self.repositories_dirty = false;
            self.repositories_completed_revision = self.repositories_revision;
            self.repositories_last_mutated_at = None;
            self.pending_game_space_switch_save_error = None;
        } else {
            if self.pending_game_space_switch_save_error.is_some() {
                return;
            }
            self.maybe_dispatch_persistence_requests(true);
        }
        if self.has_pending_persistence_writes() {
            ctx.request_repaint_after(Duration::from_millis(16));
            return;
        }
        if self.game_space_switch_open_error.is_some() {
            return;
        }
        if let Some(stop) = &self.fs_watch_stop {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if self
            .fs_watch_worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            ctx.request_repaint_after(Duration::from_millis(16));
            return;
        }
        self.stop_fs_watcher();
        self.begin_client_worker_handoff();
        if !self.client_worker_handoff_ready() {
            ctx.request_repaint_after(Duration::from_millis(16));
            return;
        }
        if let Some(receiver) = self.game_space_switch_prepare_rx.as_ref() {
            match receiver.try_recv() {
                Ok(Ok(reservation)) => {
                    self.game_space_switch_prepare_rx = None;
                    if let Some(worker) = self.game_space_switch_prepare_worker.take() {
                        let _ = worker.join();
                    }
                    self.game_space_switch_open_error = None;
                    if let Some(entry) = self.pending_game_space_switch.clone() {
                        self.finish_game_space_switch(ctx, &entry, reservation);
                    }
                    return;
                }
                Ok(Err(error)) => {
                    self.game_space_switch_prepare_rx = None;
                    if let Some(worker) = self.game_space_switch_prepare_worker.take() {
                        let _ = worker.join();
                    }
                    self.game_space_switch_open_error = Some(error);
                    self.end_client_worker_handoff();
                    self.mark_fs_watch_index_dirty();
                    self.needs_repaint = true;
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.game_space_switch_prepare_rx = None;
                    self.game_space_switch_prepare_worker = None;
                    self.game_space_switch_open_error =
                        Some("The game-space preparation worker stopped unexpectedly.".to_string());
                    self.end_client_worker_handoff();
                    self.mark_fs_watch_index_dirty();
                    self.needs_repaint = true;
                    return;
                }
            }
        }
        if let Some(entry) = self.pending_game_space_switch.clone() {
            self.start_game_space_preparation(ctx, &entry);
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    pub(crate) fn retry_game_space_switch_save(&mut self) {
        if self.pending_game_space_switch.is_none() {
            return;
        }
        self.pending_game_space_switch_save_error = None;
        self.pending_game_space_switch_discard_save = false;
        if self.settings_dirty {
            self.settings_last_mutated_at = Some(std::time::Instant::now());
        }
        if self.repositories_dirty {
            self.repositories_last_mutated_at = Some(std::time::Instant::now());
        }
        self.needs_repaint = true;
    }

    pub(crate) fn retry_game_space_open(&mut self) {
        if self.pending_game_space_switch.is_some() && self.game_space_switch_open_error.is_some() {
            self.game_space_switch_open_error = None;
            self.needs_repaint = true;
        }
    }

    pub(crate) fn discard_game_space_switch_save_and_continue(&mut self) {
        if self.pending_game_space_switch.is_some()
            && self.pending_game_space_switch_save_error.is_some()
        {
            self.pending_game_space_switch_discard_save = true;
            self.needs_repaint = true;
        }
    }

    pub(crate) fn cancel_pending_game_space_switch(&mut self) {
        if self
            .game_space_switch_prepare_worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            return;
        }
        if let Some(worker) = self.game_space_switch_prepare_worker.take() {
            let _ = worker.join();
        }
        self.pending_game_space_switch = None;
        self.game_space_switch_requested_at = None;
        self.pending_game_space_switch_save_error = None;
        self.game_space_switch_open_error = None;
        self.game_space_switch_prepare_rx = None;
        self.game_space_switch_prepare_worker = None;
        self.pending_game_space_switch_discard_save = false;
        self.end_client_worker_handoff();
        self.mark_fs_watch_index_dirty();
        self.needs_repaint = true;
    }

    pub(crate) fn render_pending_game_space_switch(&mut self, ctx: &egui::Context) {
        if let Some(error) = self.game_space_switch_open_error.clone() {
            let name = self
                .pending_game_space_switch
                .as_ref()
                .map(|entry| entry.display_name.clone())
                .unwrap_or_default();
            egui::Modal::new(egui::Id::unique("game_space_switch_open_error")).show(ctx, |ui| {
                ui.heading(self.t("Could not open game space"));
                ui.label(self.t_fmt(
                    "{name} could not be opened. Your current game space is still active.",
                    &[("name", name)],
                ));
                ui.label(error);
                ui.horizontal(|ui| {
                    if ui.button(self.t("Retry opening")).clicked() {
                        self.retry_game_space_open();
                    }
                    if ui.button(self.t("Cancel opening")).clicked() {
                        self.cancel_pending_game_space_switch();
                    }
                });
            });
            return;
        }
        let Some(error) = self.pending_game_space_switch_save_error.clone() else {
            if self.pending_game_space_switch.is_some() {
                egui::Modal::new(egui::Id::unique("game_space_switch_progress")).show(ctx, |ui| {
                    ui.heading(self.t("Switching game space"));
                    let message = if self.game_space_switch_prepare_rx.is_some() {
                        self.t("Preparing the requested game space...")
                    } else {
                        self.t("Saving changes before switching game spaces...")
                    };
                    ui.label(message);
                    if self.game_space_switch_prepare_rx.is_none()
                        && ui.button(self.t("Cancel switching")).clicked()
                    {
                        self.cancel_pending_game_space_switch();
                    }
                });
            }
            return;
        };

        egui::Modal::new(egui::Id::unique("game_space_switch_save_error")).show(ctx, |ui| {
            ui.heading(self.t("Could not save before switching"));
            ui.label(self.t("Your changes are still in the current game space."));
            ui.label(error);
            ui.horizontal(|ui| {
                if ui.button(self.t("Retry save")).clicked() {
                    self.retry_game_space_switch_save();
                }
                if ui.button(self.t("Discard changes and switch")).clicked() {
                    self.discard_game_space_switch_save_and_continue();
                }
                if ui.button(self.t("Cancel switching")).clicked() {
                    self.cancel_pending_game_space_switch();
                }
            });
        });
    }

    pub(crate) fn render_legacy_migration_review(&mut self, ctx: &egui::Context) {
        if self.legacy_migration_review_files.is_empty() {
            return;
        }
        let files = self.legacy_migration_review_files.clone();
        egui::Modal::new(egui::Id::unique("legacy_migration_review")).show(ctx, |ui| {
            ui.heading(self.t("Review preserved configuration files"));
            ui.label(self.t(
                "Foxy found valid legacy and game-space configuration copies and kept both. Review them before deciding which setup to keep; Foxy did not merge them.",
            ));
            for file in &files {
                ui.label(file);
            }
            ui.horizontal(|ui| {
                if ui.button(self.t("Open both folders")).clicked() {
                    let root = crate::core::utils::app_paths::foxy_data_dir();
                    let target = spaces::active_game_space_dir();
                    let opened_root = crate::core::utils::platform::open_with_default_app(&root);
                    let opened_target = crate::core::utils::platform::open_with_default_app(&target);
                    if let Err(error) = opened_root.and(opened_target) {
                        self.show_error_toast(error);
                    }
                }
                if ui.button(self.t("Mark reviewed")).clicked() {
                    match spaces::acknowledge_legacy_migration_review(
                        &spaces::active_game_space_dir(),
                    ) {
                        Ok(()) => self.legacy_migration_review_files.clear(),
                        Err(error) => self.show_error_toast(error),
                    }
                }
            });
        });
    }

    fn start_game_space_preparation(&mut self, ctx: &egui::Context, entry: &GameSpaceEntry) {
        let root = crate::core::utils::app_paths::foxy_data_dir();
        let target_dir = spaces::game_space_dir_for(&entry.id);
        let target_db = target_dir.join("database.db");
        let (tx, rx) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        self.game_space_switch_prepare_rx = Some(rx);
        self.game_space_switch_prepare_worker = Some(std::thread::spawn(move || {
            let result = prepare_game_space_target(&root, &target_dir, &target_db);
            let _ = tx.send(result);
            repaint.request_repaint();
        }));
    }

    fn finish_game_space_switch(
        &mut self,
        ctx: &egui::Context,
        entry: &GameSpaceEntry,
        reservation: crate::core::tasks::db_process_lock::ReservedClaim,
    ) {
        self.hash_evidence_state = None;
        self.hash_evidence_notice_open = false;
        self.backend_progress_rx = None;
        self.clear_progress_event_history();
        if let Err(error) = crate::core::tasks::init_database::close_active_database_sync() {
            self.end_client_worker_handoff();
            self.mark_fs_watch_index_dirty();
            self.game_space_switch_open_error = Some(error);
            self.needs_repaint = true;
            return;
        }

        if crate::core::tasks::db_process_lock::LockOutcome::Acquired != reservation.activate() {
            self.db_lock_conflict = self.claim_active_space_database();
            if self.db_lock_conflict.is_none() {
                self.end_client_worker_handoff();
            }
            self.mark_fs_watch_index_dirty();
            self.game_space_switch_open_error = Some(
                "The target database claim could not be activated. Retry opening the game space."
                    .to_string(),
            );
            self.needs_repaint = true;
            return;
        }

        let opened = match spaces::activate_game_space(&entry.id) {
            Ok(opened) => opened,
            Err(err) => {
                let target_db = spaces::game_space_dir_for(&entry.id).join("database.db");
                if let Err(error) = crate::core::tasks::db_process_lock::release_for(&target_db) {
                    warn!("Could not release the unused target database claim: {error}");
                }
                self.db_lock_conflict = self.claim_active_space_database();
                if self.db_lock_conflict.is_none() {
                    self.end_client_worker_handoff();
                }
                self.mark_fs_watch_index_dirty();
                warn!("Failed to switch game space: {}", err);
                self.game_space_switch_open_error = Some(err);
                self.needs_repaint = true;
                return;
            }
        };
        self.pending_game_space_switch = None;
        info!(
            "Switching to game space {} (game {}) without restart",
            opened.id, opened.game_id
        );

        let switch_started = std::time::Instant::now();
        self.stop_fs_watcher();
        self.reset_space_scoped_state();
        let reset_elapsed = switch_started.elapsed();
        self.reload_active_game_space(ctx);
        if self.db_lock_conflict.is_some() {
            self.game_space_switch_requested_at = None;
            self.needs_repaint = true;
            return;
        }

        self.current_view = self.mode_home_view();
        self.last_view = FoxyView::None;
        // Record the request-to-visible transition separately from draining old-space saves and reloading the target.
        let requested = self.game_space_switch_requested_at.take();
        let total = requested.map_or(switch_started.elapsed(), |at| at.elapsed());
        info!(
            "{}",
            crate::core::utils::speed_of_light::sol_line(
                "space_switch",
                0,
                total,
                &crate::core::utils::speed_of_light::SolLight::SelfBaseline,
                &[
                    ("op_id", api::next_operation_id("space-switch")),
                    ("outcome", "completed".to_string()),
                    (
                        "drain_s",
                        format!(
                            "{:.3}",
                            total.saturating_sub(switch_started.elapsed()).as_secs_f64()
                        ),
                    ),
                    ("reset_s", format!("{:.3}", reset_elapsed.as_secs_f64())),
                    (
                        "reload_s",
                        format!(
                            "{:.3}",
                            switch_started
                                .elapsed()
                                .saturating_sub(reset_elapsed)
                                .as_secs_f64()
                        ),
                    ),
                    (
                        "repositories",
                        self.repository_view_state.repositories.len().to_string(),
                    ),
                    ("timer_scope", "action_wall".to_string()),
                ],
            )
        );
        self.show_success_toast(self.t_fmt(
            "Game space {name} is now active.",
            &[("name", opened.display_name.clone())],
        ));
        self.needs_repaint = true;
    }

    pub(in crate::ui::app) fn reload_active_game_space(&mut self, ctx: &egui::Context) {
        self.db_lock_conflict = self.claim_active_space_database();
        if self.db_lock_conflict.is_some() {
            return;
        }
        self.end_client_worker_handoff();
        crate::core::tasks::init_database::check_and_wipe_database();
        self.load_settings();
        self.legacy_migration_review_files =
            spaces::pending_legacy_migration_review(&spaces::active_game_space_dir())
                .unwrap_or_default();
        // Debug mode is launch-flag-only and blocks switching while active.
        self.settings_view_state.debug_mode = self.launch_debug_mode;
        self.sanitize_settings_debug_artifacts();
        self.sync_debug_runtime_state();
        self.i18n.set_language(&self.settings_view_state.locale);
        let _ = crate::core::tasks::db_schema_version::evaluate_and_bootstrap();
        self.pending_db_schema_wipe = None;
        self.refresh_database_repair_requirement();
        self.discard_stale_repository_check_cache();
        self.load_repositories();
        if self.load_repository_spaces() {
            self.reconcile_repository_space_paths();
        }
        self.load_repository_visual_folders();
        info!(
            "Game space state loaded: repositories={} repository_spaces={}",
            self.repository_view_state.repositories.len(),
            self.repository_spaces.len()
        );
        self.detect_arma3_profiles_now();
        self.request_repository_images(ctx);

        self.start_database_startup_tasks();
        self.start_startup_ts3_plugin_scan();
        self.storage_compat_notice = None;
        self.startup_diagnostics_rx = Some(crate::core::api::spawn_storage_compat_check(
            self.startup_storage_paths(),
            self.storage_check_repositories(),
        ));
    }

    pub(in crate::ui::app) fn detect_arma3_profiles_now(&mut self) {
        let custom_profiles_dir = self.settings_view_state.arma3_profiles_directory.trim();
        let custom_profiles_dir = if custom_profiles_dir.is_empty() {
            None
        } else {
            Some(std::path::Path::new(custom_profiles_dir))
        };
        self.detected_arma3_profiles =
            crate::core::arma3_profiles::detect_all_profiles(custom_profiles_dir);
        self.detected_active_arma3_profile =
            crate::core::arma3_profiles::detect_active_profile(&self.detected_arma3_profiles);
    }

    pub(in crate::ui::app) fn request_repository_images(&mut self, ctx: &egui::Context) {
        let repos = self.repository_view_state.repositories.clone();
        for repo in repos {
            if !repo.icon_image_checksum.is_empty() {
                self.download_and_load_image(
                    ctx,
                    &repo.address,
                    &repo.icon_image_path,
                    &repo.icon_image_checksum,
                    true,
                );
            }
            if !repo.repo_image_checksum.is_empty() {
                self.download_and_load_image(
                    ctx,
                    &repo.address,
                    &repo.repo_image_path,
                    &repo.repo_image_checksum,
                    false,
                );
            }
        }
        let spaces = self.repository_spaces.clone();
        for space in spaces {
            if !space.icon_image_checksum.is_empty() {
                self.download_and_load_image(
                    ctx,
                    &space.source_base_url,
                    &space.icon_image_path,
                    &space.icon_image_checksum,
                    true,
                );
            }
            if !space.repo_image_checksum.is_empty() {
                self.download_and_load_image(
                    ctx,
                    &space.source_base_url,
                    &space.repo_image_path,
                    &space.repo_image_checksum,
                    false,
                );
            }
        }
    }

    /// Reset every space-scoped field to its startup default; app-global state survives the handoff.
    pub(in crate::ui::app) fn reset_space_scoped_state(&mut self) {
        self.interrupted_update_instances.clear();
        self.profile_backup_state.reset_for_space();
        self.startup_recovery_rx = None;
        self.server_view = Default::default();
        self.mode_navigation = Default::default();
        // Refresh the mount table before hash I/O tuning because the target may use a newly attached drive.
        crate::core::tasks::calculate_hashes::invalidate_storage_class_cache();

        self.workshop_view_state = crate::ui::views::workshop::WorkshopViewState::default();
        self.addon_workshop_lookups.clear();

        self.repository_view_state = RepositoryViewState::default();
        self.repository_list_cache = Default::default();
        self.bump_repository_list_data_version();
        self.drag_source_repo_index = None;
        self.drag_drop_target_index = None;
        self.drag_drop_target_visual_folder_id = None;
        self.repository_spaces.clear();
        self.bump_repository_spaces_version();
        self.repository_visual_folders.clear();
        self.bump_repository_visual_folders_version();
        self.selected_repository_space_id = None;
        self.selected_repository_visual_folder_id = None;
        self.game_space_overview = Default::default();
        self.repository_space_detail_filter.clear();
        self.repository_space_detail_filter_space_id = None;
        self.repository_space_selector_state = None;
        self.repository_space_settings_state = None;
        self.paused_repository_instances.clear();
        self.pending_game_space_switch_save_error = None;
        self.pending_game_space_switch_discard_save = false;
        self.game_space_switch_open_error = None;
        self.game_space_switch_prepare_rx = None;
        self.game_space_switch_prepare_worker = None;
        self.show_unreadable_config_replacement = false;
        self.pending_repository_space_bulk_action = None;
        self.repository_space_bulk_progress = None;
        self.repository_space_import_in_flight = false;
        self.repository_space_freshness_rx = None;
        self.repository_space_last_refresh = None;
        self.periodic_remote_check_last_run = None;
        self.dispatching_background_sync = false;
        self.repository_space_remote_changes.clear();
        self.repository_selection = None;
        self.selected_repository_for_settings = None;
        self.current_repository_settings_tab = RepositorySettingsTab::Configuration;

        self.show_delete_confirmation = false;
        self.delete_repository_delete_files = false;
        self.show_force_redownload_confirmation = false;
        self.show_wipe_db_confirmation = false;
        self.wipe_db_include_benchmarks = false;
        self.db_schema_wipe_recheck_all = true;
        self.recheck_all_after_database_wipe = false;
        self.database_wipe_in_flight = false;
        self.show_db_schema_wipe_prompt = false;
        self.pending_database_launch = None;
        self.benchmark_armed = None;
        self.benchmark_capture = None;
        self.benchmark_prompt = None;
        self.benchmarks_view = Default::default();
        while self.benchmark_channels.save_rx.try_recv().is_ok() {}
        self.show_wipe_repo_db_confirmation = false;
        self.show_add_repository_modal = false;
        self.add_repository_input_address.clear();
        self.add_repository_input_name.clear();
        self.add_repository_input_path.clear();
        self.add_repository_input_error = None;
        self.pending_repository_duplicate_add = None;
        self.pending_mission_duplicate = None;
        self.pending_mission_delete = None;
        self.pending_mission_remove_dependencies = None;
        self.pending_mission_editor_launch_warning = None;
        self.pending_addon_destructive_confirmation = None;
        self.pending_settings_folder_removal = None;
        self.pending_repository_context_confirmation = None;
        self.pending_repository_space_delete_id = None;
        self.pending_repository_visual_folder_edit = None;
        self.pending_repository_visual_folder_delete = None;
        self.pending_settings_reset_confirmation = false;
        self.new_profile_name.clear();
        self.show_add_profile_window = false;
        self.show_rename_profile_window = false;
        self.pending_profile_confirm_action = None;

        self.invalidate_addon_inventory_cache();
        self.cached_missions = None;
        self.mission_scan_rx = None;
        self.mission_scan_in_flight = None;
        self.mission_row_galleys = Default::default();
        self.repository_list_galleys = Default::default();
        self.update_detail_file_galleys = Default::default();
        self.bulk_action_entry_galleys = Default::default();
        self.space_selector_entry_galleys = Default::default();
        self.space_selector_candidate_galleys = Default::default();
        self.space_detail_candidate_galleys = Default::default();
        self.server_row_galleys = Default::default();
        self.repository_addon_size_load_pending = false;
        self.repository_addon_size_bytes_by_repo_and_addon.clear();
        self.addons_filter.clear();
        self.addons_search_files = false;
        self.addons_bulk_filtered_only = false;
        self.optional_addons_filter.clear();
        self.external_addons_filter.clear();
        self.external_addons_origin_filter = "All".to_string();
        self.external_addons_group_by_origin = false;
        self.optional_addons_search_files = false;
        self.external_addons_search_files = false;
        self.optional_addons_bulk_filtered_only = false;
        self.external_addons_bulk_filtered_only = false;
        self.addon_state_filter.clear();
        self.addon_favorites_only_filter = false;
        self.addon_client_side_only_filter = false;
        self.editor_mission_search.clear();
        self.editor_mission_folder.clear();
        self.editor_mission_show_folders = false;
        self.editor_mission_terrain_filter.clear();

        self.server_query_generation.advance();
        self.server_statuses.clear();
        self.server_refresh_indicator_until.clear();
        self.pending_server_queries.clear();
        self.reap_server_query_workers();
        while self.server_updates.try_recv().is_ok() {}
        self.pending_join_preflight = None;
        self.pending_join_preflight_query = None;
        self.pending_join_status_query = None;

        self.scheduling_editor = None;

        self.direct_download_url_input.clear();
        self.direct_download_destination_input.clear();
        self.pending_direct_download_collisions = None;
        self.direct_download_error = None;
        self.direct_download_update_view = false;

        self.fs_watch_suppressed_until_ms
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.fs_watch_signature = None;
        self.fs_watch_index_dirty = false;
        self.fs_watch_observed_repositories_revision = 0;
        self.fs_watch_idle_exit
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.fs_watch_idle_retry_at = None;
        self.fs_changed_since_prepare.clear();
        self.fs_watch_clean_scan_streak = 0;
        self.fs_watch_backoff_until = None;
        self.fs_watch_backoff_urls.clear();
        self.fs_watch_scan_urls.clear();

        self.pending_image_jobs.clear();
        self.cached_icons.clear();
        self.cached_repo_images.clear();
        self.tracked_icon_texture_bytes.clear();
        self.tracked_repo_image_texture_bytes.clear();
        self.pending_repo_metadata_jobs.clear();
        self.pending_repo_metadata_refresh.clear();

        // Keep worker handles until handoff joins them; clearing result keys does not release a worker-held database.
        while self.quick_scan_rx.try_recv().is_ok() {}
        while self.quick_scan_progress_rx.try_recv().is_ok() {}
        self.startup_quick_scan_filter_rx = None;
        self.startup_probe_unknown.clear();
        self.startup_probe_retry_armed_at = None;
        self.startup_probe_retries_completed = 0;
        self.startup_probe_retry_rx = None;
        self.deferred_fs_scan.clear();
        self.pending_quick_scan_urls.clear();
        self.pending_quick_scan_prevalidated_urls.clear();
        self.pending_quick_scan_force_fresh_addon_hash_urls.clear();
        self.quick_scan_pending.clear();
        self.active_quick_scan_instance_keys.clear();
        self.quick_scan_progress_by_instance.clear();
        self.repo_db_reset_pending_recheck.clear();
        self.pending_repository_db_wipes.clear();
        self.pending_repository_force_redownloads.clear();
        self.pending_repository_db_wipe_started_at.clear();
        self.pending_addon_deletes.clear();
        self.pending_addon_force_redownloads.clear();
        self.pending_cached_update_loads.clear();
        self.addon_hash_recalc_in_flight = false;
        self.addon_hash_recalc_queue.clear();
        self.startup_recheck_queue.clear();
        self.startup_remote_recheck_after_app_update = false;
        self.startup_probe_retry_force_remote_recheck.clear();
        self.repository_space_sync_queue.clear();
        self.repository_visual_folder_sync_queue.clear();
        self.startup_pending_restore_rx = None;
        self.startup_repository_layout_logged = false;

        self.startup_sync = None;
        self.startup_quick_scan_requested = 0;
        self.prelaunch_process_checks = Default::default();
        self.launch_action = Default::default();
        self.configuration_recovery_error = None;
        self.download_transfer_attempt = 0;
        self.settings_save_error = None;
        self.legacy_migration_review_files.clear();

        self.backend_progress_rx = None;
        self.sync_started_at = None;
        self.frame_cost_at_sync_start = None;
        self.syncing_repository = None;
        self.scheduler_active_run = None;
        self.scheduler_held_jobs.clear();
        self.addon_selection_baseline.clear();
        self.pending_addon_selection_checks.clear();
        self.scheduler_pending_post_action = None;
        self.scheduler_deferred_post_actions.clear();
        self.pending_update_cache.clear();
        self.clear_mod_diff_cache();
        self.progress_events.clear();
        self.hash_evidence_state = None;
        self.hash_evidence_retry_in_flight = false;
        self.hash_evidence_notice_open = false;
        self.hash_evidence_notice_seen = (0, 0, false);
        self.hash_stall_acknowledged.clear();
        self.update_modal_open = false;
        self.local_drift_addons.clear();
        self.backup_local_drift_requested = false;
        self.empty_publication_status = None;
        self.retained_files_cleanup_in_flight = false;
        self.pending_retained_file_removal = None;
        self.enrolled_link_targets.clear();
        self.cleanup_plan_files.clear();
        self.cleanup_plan_repo = None;
        self.cleanup_plan_addons.clear();
        self.skipped_cleanup_addons.clear();
        self.pending_link_target_sync = None;
        self.pending_link_target_previews = None;
        self.link_target_preview_bypass_once = false;
        self.update_ready_repo = None;
        self.current_sync_mode = None;
        self.active_sync_selection = None;
        self.active_sync_modifiers = None;
        self.proxy_change_prompt = None;
        self.pending_integrity_recheck_prompt = None;
        self.integrity_recheck_after_settlement = None;
        self.download_progress = None;
        self.download_finished = false;
        self.download_finished_repo = None;
        self.download_summary = None;
        self.download_disk_space_shortfall = None;
        self.update_modal_disk_space_probe = None;
        self.open_update_after_sync = false;
        self.mod_download_progress.clear();
        self.mod_download_attempts.clear();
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
        self.completion_estimate = Default::default();
        self.download_pause_tx = None;
        self.download_paused = false;
        self.pending_update_launch = None;
        self.scheduling_job_change_prompt = None;
        self.pending_download_retry = None;
        self.download_retry_attempts.clear();
        self.sync_retryable_failure = false;
        self.sync_is_bulk = false;
        self.sync_visual_folder_id = None;
        self.cancel_tx = None;
        self.recheck_stage_label = None;
        self.recheck_stage_percent = None;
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
        self.completed_repository_db_wipe_banner = None;
        self.update_modal_sorted_mod_indices.clear();
        self.update_modal_mod_name_lowers.clear();
        self.update_modal_sort_generation = 0;
        self.update_modal_sorted_generation = 0;
        self.update_modal_sort_last_progress_invalidation = None;
        self.last_incomplete_config_sync_toast_at = None;

        self.repo_states.clear();
        self.repo_states_version = self.repo_states_version.wrapping_add(1);
        self.repo_foxy_modes.clear();

        self.detected_arma3_profiles.clear();
        self.detected_active_arma3_profile = None;
        self.pending_arma3_profile_action = None;
        self.ts3_plugin_update_prompt = None;
        self.ts3_plugin_cache = None;
        self.ts3_plugin_scan_rx = None;
        self.ts3_plugin_scanning = false;
        self.ts3_running_cache = None;
        self.ts3_plugin_scan_prompt_on_update = false;
        self.ts3_plugin_scan_requeued = false;
        self.editor_launch_cooldown_until = None;

        self.addon_backup_status = None;
        self.addon_backup_notice = None;
        self.addon_backup_restore_state = None;

        self.stored_settings = None;
        self.stored_repositories = None;
        self.swifty_migration_state = Default::default();
        self.game_space_settings_view_state = Default::default();
    }
}

fn prepare_game_space_target(
    root: &std::path::Path,
    target_dir: &std::path::Path,
    target_db: &std::path::Path,
) -> Result<crate::core::tasks::db_process_lock::ReservedClaim, String> {
    if let Ok(metadata) = std::fs::symlink_metadata(target_dir)
        && metadata.file_type().is_symlink()
    {
        return Err("The target game-space directory is a symbolic link.".to_string());
    }
    std::fs::create_dir_all(target_dir)
        .map_err(|error| format!("Could not prepare the target game-space folder: {error}"))?;
    let reservation = crate::core::tasks::db_process_lock::reserve(target_db).map_err(
        |outcome| match outcome {
            crate::core::tasks::db_process_lock::LockOutcome::Busy { holder_pid } => format!(
                "The target database is in use by another Foxy process{}.",
                holder_pid
                    .map(|pid| format!(" (PID {pid})"))
                    .unwrap_or_default()
            ),
            crate::core::tasks::db_process_lock::LockOutcome::Unavailable(error) => {
                format!("Could not claim the target database: {error}")
            }
            crate::core::tasks::db_process_lock::LockOutcome::Acquired => {
                "Could not reserve the target database.".to_string()
            }
        },
    )?;
    crate::core::game::launch_preparation::recover(target_dir)?;
    crate::core::game::foxypack::recover_pending_import(target_dir)?;

    validate_space_configuration(root, target_dir)?;
    Ok(reservation)
}

fn validate_space_configuration(
    root: &std::path::Path,
    target_dir: &std::path::Path,
) -> Result<(), String> {
    let app_settings = root.join(crate::core::game::spaces::APP_SETTINGS_FILE);
    let game_settings = target_dir.join(crate::core::game::spaces::GAME_SETTINGS_FILE);
    let defaults = serde_json::to_value(SettingsViewState::default())
        .map_err(|error| format!("Could not prepare default settings: {error}"))?;
    let settings =
        crate::core::game::spaces::read_merged_settings_value(&app_settings, &game_settings)
            .map_err(|error| format!("Could not read target settings: {error}"))?
            .unwrap_or_else(|| defaults.clone());
    serde_json::from_value::<SettingsViewState>(
        crate::core::game::spaces::merge_value_over_defaults(defaults, settings),
    )
    .map_err(|error| format!("Target settings are not readable: {error}"))?;

    let mut repositories: Vec<Repository> =
        read_optional_json(&target_dir.join("repositories.json"), "repositories.json")?;
    normalize_loaded_repositories(&mut repositories);
    let mut repository_spaces: Vec<RepositorySpace> = read_optional_json(
        &target_dir.join("repository_spaces.json"),
        "repository_spaces.json",
    )?;
    crate::ui::types::sanitize_repository_spaces_paths(&mut repository_spaces);
    let _: Vec<RepositoryVisualFolder> = read_optional_json(
        &target_dir.join("repository_visual_folders.json"),
        "repository_visual_folders.json",
    )?;
    Ok(())
}

fn read_optional_json<T: DeserializeOwned + Default>(
    path: &std::path::Path,
    label: &str,
) -> Result<T, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("Target {label} is not readable: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(format!("Could not read target {label}: {error}")),
    }
}

/// Fields listed here are intentionally app-global or worker endpoints that must outlive a switch. The guard test requires every `Foxy` field to be reset or allowlisted.
#[cfg(test)]
const APP_GLOBAL_FOXY_FIELDS: &[&str] = &[
    "pending_installer_path",
    "pending_installer_error",
    "installer_owner_check",
    "shutdown_after_close",
    "app_icon",
    "app_icon_texture_bytes",
    "tfr_logo",
    "tfr_logo_texture_bytes",
    "default_repo_image",
    "default_repo_image_texture_bytes",
    "game_logo_textures",
    "repaint_ctx",
    "needs_repaint",
    "startup_frame_rendered",
    "startup_tasks_started",
    "ui_launch_stability",
    "startup_first_frame_at",
    // Machine summary is host-wide and built once per launch.
    "startup_diagnostics_rx",
    "close_requested_at",
    "close_worker_wait_started_at",
    "scheduler_last_tick_at",
    "current_view",
    "last_view",
    "main_view_state",
    "current_help_tab",
    "help_search_query",
    "current_about_tab",
    "fps_ema",
    "frame_intervals_ms",
    "frame_cost",
    "last_applied_palette",
    "cached_color32",
    "last_font_image_size",
    "last_font_pixels_per_point",
    "last_saved_window_state",
    "last_logged_display_metrics",
    "tray_manager",
    "hidden_to_tray",
    "ui_toast",
    "pending_renderer_fallback_notice",
    // App-global settings, locale, and debug flags.
    "settings_view_state",
    // Backup acknowledgments are keyed by full source path across spaces.
    "unreadable_config_replacements",
    "i18n",
    "launch_debug_mode",
    // A command-line presentation override applies to the whole UI session.
    "launch_mode_override",
    "show_debug_windows",
    "previous_debug_mode",
    "debug_modal_previews",
    "agent_gui",
    "pending_db_schema_wipe",
    "db_lock_conflict",
    "pending_low_space_notice",
    "storage_compat_notice",
    "game_spaces_view_state",
    "pending_game_space_switch",
    "game_space_switch_requested_at",
    // Worker channel endpoints; the view state they feed is reset above.
    "workshop_task_rx",
    "workshop_task_worker",
    "benchmark_channels",
    "activity_log_cache",
    "activity_log_galleys",
    "activity_log_generation",
    "activity_log_last_poll_at",
    "activity_log_filter_error",
    "activity_log_filter_warn",
    "activity_log_filter_info",
    "activity_log_filter_debug",
    "activity_log_filter_trace",
    "activity_log_search",
    "show_memory_diagnostics_window",
    "memory_diagnostics_history",
    "memory_diagnostics_pinned_baseline",
    "memory_diagnostics_last_sample_at",
    "memory_diagnostics_last_logged_stage_key",
    "memory_diagnostics_process_map",
    "memory_diagnostics_last_process_map_at",
    "backup_manager_records",
    "backup_manager_records_version",
    "backup_manager_loaded",
    "backup_manager_filter",
    "backup_manager_view_cache",
    "backup_manager_notice",
    "backup_manager_confirm_action",
    "backup_cleanup_task_rx",
    "backup_cleanup_task_tx",
    "backup_cleanup_worker",
    "backup_cleanup_in_flight",
    "backup_inventory_refresh_requested",
    "backup_inventory_refresh_in_progress",
    "backup_inventory_request_id",
    "backup_inventory_in_flight_request_id",
    // A direct transfer blocks switching; the remaining values are app-global preferences.
    "show_direct_download_screen",
    "direct_download_use_global_speed_limit",
    "direct_download_override_speed_unlimited",
    "direct_download_override_speed_limit_mbps",
    "direct_download_session",
    "direct_download_progress_rx",
    "direct_download_worker",
    "app_update_status",
    "app_update_event_rx",
    "app_update_download_rx",
    "app_update_changelog_rx",
    "app_update_changelog_tx",
    "app_update_last_check",
    "app_update_changelogs",
    "app_update_changelog_loading",
    "app_update_changelogs_requested",
    "pending_app_update_prompt",
    "app_update_prompt_armed",
    // Persistence queue: drained before the switch completes.
    "persistence_request_tx",
    "persistence_result_rx",
    "settings_dirty",
    "settings_revision",
    "settings_last_mutated_at",
    "settings_save_in_flight_revision",
    "settings_completed_revision",
    "repositories_dirty",
    "repositories_revision",
    "repositories_last_mutated_at",
    "repositories_save_in_flight_revision",
    "repositories_completed_revision",
    // Keep long-lived worker channels across switches; reset only the view state they feed.
    "repository_settings_addon_preload_rx",
    "repository_settings_addon_preload_tx",
    "repository_addon_size_load_rx",
    "repository_addon_size_load_tx",
    "server_updates",
    "updates_sender",
    // Join retired query, preflight, mission-scan, and image-fetch workers before releasing their database.
    "pending_queries",
    "join_preflight_worker",
    "join_preflight_result_rx",
    "join_preflight_result_tx",
    "hash_evidence_retry_tx",
    "hash_evidence_retry_rx",
    "link_target_preview_tx",
    "link_target_preview_rx",
    "retained_file_preview_tx",
    "retained_file_preview_rx",
    "retained_file_removal_tx",
    "retained_file_removal_rx",
    "mission_scan_worker",
    "client_db_admission",
    "mode_ownership",
    "client_worker_handoff_active",
    "image_result_rx",
    "image_result_tx",
    "image_workers",
    "startup_pending_restore_worker",
    "startup_quick_scan_filter_worker",
    "startup_probe_retry_worker",
    "cached_update_load_workers",
    "quick_scan_worker",
    "backend_worker",
    "repository_settings_addon_preload_worker",
    "maintenance_workers",
    "force_redownload_workers",
    "addon_hash_recalc_worker",
    "repo_metadata_workers",
    "repository_space_freshness_worker",
    "repository_addon_size_load_worker",
    "database_wipe_worker",
    "addon_backup_worker",
    "pending_update_clear_workers",
    "overview_worker",
    "ts3_plugin_scan_worker",
    "repository_space_import_worker",
    "benchmark_workers",
    "workshop_task_generation",
    "repo_metadata_result_rx",
    "repo_metadata_result_tx",
    "repository_space_import_result_rx",
    "repository_space_import_result_tx",
    "addon_hash_recalc_result_rx",
    "addon_hash_recalc_result_tx",
    "addon_delete_result_rx",
    "addon_delete_result_tx",
    "addon_force_redownload_result_rx",
    "addon_force_redownload_result_tx",
    "cached_update_load_result_rx",
    "cached_update_load_result_tx",
    "quick_scan_rx",
    "quick_scan_tx",
    "quick_scan_progress_rx",
    "quick_scan_progress_tx",
    "fs_watch_rx",
    "fs_watch_tx",
    "fs_watch_worker",
    "fs_watch_stop",
    "repository_db_wipe_rx",
    "repository_db_wipe_tx",
    "database_wipe_rx",
    "database_wipe_tx",
    "addon_backup_task_rx",
    "addon_backup_task_tx",
];

#[cfg(test)]
mod tests {
    use super::{APP_GLOBAL_FOXY_FIELDS, validate_space_configuration};

    const FOXY_STRUCT_SOURCE: &str = include_str!("../mod.rs");
    const SWITCH_SOURCE: &str = include_str!("game_space_switch.rs");

    #[test]
    fn target_preflight_accepts_missing_configs_and_rejects_unreadable_repositories() {
        let root = tempfile::tempdir().expect("root");
        let target = root.path().join("games").join("beta");
        std::fs::create_dir_all(&target).expect("target");
        validate_space_configuration(root.path(), &target).expect("empty target configs");

        std::fs::write(target.join("repositories.json"), "{broken").expect("bad config");
        assert!(validate_space_configuration(root.path(), &target).is_err());
    }

    /// Field names declared on `pub struct Foxy`.
    fn foxy_fields() -> Vec<String> {
        let body = FOXY_STRUCT_SOURCE
            .split_once("pub struct Foxy {")
            .expect("Foxy struct declaration")
            .1
            .split_once("\n}")
            .expect("Foxy struct terminator")
            .0;

        body.lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.starts_with("//") || line.starts_with("#[") {
                    return None;
                }
                let (name, rest) = line.split_once(':')?;
                // A wrapped type line such as `crate::ui::types::Foo,` also
                // contains a colon; a real field is `name: Type`, never `::`.
                if rest.starts_with(':') {
                    return None;
                }
                let name = name.trim().rsplit(' ').next()?;
                name.chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
                    .then(|| name.to_string())
            })
            .filter(|name| !name.is_empty())
            .collect()
    }

    /// Fields assigned or mutated through `self.<field>` inside a function.
    fn fields_touched_by(source: &str, signature: &str) -> Vec<String> {
        let body = source
            .split_once(signature)
            .unwrap_or_else(|| panic!("function {signature} exists"))
            .1;
        let mut touched = Vec::new();
        let mut rest = body;
        while let Some(index) = rest.find("self.") {
            rest = &rest[index + "self.".len()..];
            let name: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            // `self.foo()` is a method call, not a field reset.
            if !name.is_empty() && !rest[name.len()..].starts_with('(') {
                touched.push(name);
            }
        }
        touched
    }

    #[test]
    fn every_foxy_field_is_either_space_scoped_and_reset_or_listed_app_global() {
        let reset = fields_touched_by(SWITCH_SOURCE, "fn reset_space_scoped_state(&mut self) {");
        // Cleared indirectly by the helpers the reset calls
        // (`invalidate_addon_inventory_cache`, `clear_mod_diff_cache`, and the
        // list-version bumps).
        let helper_cleared = [
            "cached_all_addons",
            "addon_inventory_generation",
            "addon_inventory_view_cache",
            "repository_addons_list_cache",
            "repository_optional_addons_list_cache",
            "repository_external_addons_list_cache",
            "repository_addon_size_bytes_by_repo_and_addon",
            "repository_addon_size_load_pending",
            "mod_diff_cache",
            "repository_list_data_version",
            "repository_spaces_version",
            "repository_visual_folders_version",
        ];

        let unaccounted: Vec<String> = foxy_fields()
            .into_iter()
            .filter(|field| {
                !reset.contains(field)
                    && !helper_cleared.contains(&field.as_str())
                    && !APP_GLOBAL_FOXY_FIELDS.contains(&field.as_str())
            })
            .collect();

        assert!(
            unaccounted.is_empty(),
            "these Foxy fields are neither reset by reset_space_scoped_state nor listed in \
             APP_GLOBAL_FOXY_FIELDS; a space-scoped field left out of the reset leaks the \
             previous game space's data into the next one: {unaccounted:?}"
        );
    }

    /// Guards the allowlist against naming fields that no longer exist, which
    /// would silently stop covering a renamed field.
    #[test]
    fn app_global_allowlist_has_no_stale_entries() {
        let fields = foxy_fields();
        let stale: Vec<&&str> = APP_GLOBAL_FOXY_FIELDS
            .iter()
            .filter(|name| !fields.iter().any(|field| field == *name))
            .collect();

        assert!(
            stale.is_empty(),
            "APP_GLOBAL_FOXY_FIELDS names fields that Foxy no longer declares: {stale:?}"
        );
    }
}
