use crate::ui::app::Foxy;
use crate::ui::i18n::tr;
use eframe::egui::{self, Button, RichText, Ui, Vec2};
use log::info;

use super::render_wrapped_info_row;

impl Foxy {
    pub(super) fn render_application_settings_updates(
        &mut self,
        ui: &mut Ui,
        horizontal_padding: f32,
        changed: &mut bool,
    ) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.add_space(horizontal_padding);
            ui.label(RichText::new(tr("App Updates")).strong());
        });

        ui.horizontal(|ui| {
            ui.add_space(horizontal_padding);
            ui.label(tr("Update source"));
            ui.add_space(8.0);
            let server_selected = ui.radio(
                self.settings_view_state.app_update_mode == crate::ui::types::AppUpdateMode::Server,
                tr("Server"),
            );
            if server_selected.clicked() {
                self.settings_view_state.app_update_mode = crate::ui::types::AppUpdateMode::Server;
                self.settings_view_state.app_update_mode_user_override = true;
                *changed = true;
            }
            let github_selected = ui.radio(
                self.settings_view_state.app_update_mode == crate::ui::types::AppUpdateMode::GitHub,
                tr("GitHub"),
            );
            if github_selected.clicked() {
                self.settings_view_state.app_update_mode = crate::ui::types::AppUpdateMode::GitHub;
                self.settings_view_state.app_update_mode_user_override = true;
                *changed = true;
            }
        });

        match self.settings_view_state.app_update_mode {
            crate::ui::types::AppUpdateMode::Server => {
                ui.horizontal(|ui| {
                    ui.add_space(horizontal_padding);
                    let caption = ui.label(tr("Update source URL"));
                    ui.add_space(horizontal_padding);
                    let url_label_id = caption.id;
                    let _ = url_label_id;
                });
                ui.horizontal(|ui| {
                    ui.add_space(horizontal_padding);
                    let text_edit_width = ui.available_width() - 2.0 * horizontal_padding;
                    let url_response = ui
                        .add_sized(
                            Vec2::new(text_edit_width, 24.0),
                            egui::TextEdit::singleline(&mut self.settings_view_state.app_update_url)
                                .hint_text("http://myserver.com/foxy/"),
                        )
                        .accessible_name(tr("Update source URL"));
                    if url_response.changed() {
                        self.settings_view_state.app_update_url_user_override =
                            !self.settings_view_state.app_update_url.trim().is_empty();
                        *changed = true;
                    }
                    ui.add_space(horizontal_padding);
                });
                render_wrapped_info_row(
                    ui,
                    horizontal_padding,
                    RichText::new(tr(
                        "If this field is empty, Foxy can auto-detect the update source from repository-space metadata first, then repository metadata (appUpdateUrl).",
                    ))
                    .italics()
                        .color(self.color_text_dim()),
                );
            }
            crate::ui::types::AppUpdateMode::GitHub => {
                ui.horizontal(|ui| {
                    ui.add_space(horizontal_padding);
                    ui.label(tr("GitHub repository"));
                });
                ui.horizontal(|ui| {
                    ui.add_space(horizontal_padding);
                    let text_edit_width = ui.available_width() - 2.0 * horizontal_padding;
                    let repo_response = ui
                        .add_sized(
                            Vec2::new(text_edit_width, 24.0),
                            egui::TextEdit::singleline(
                                &mut self.settings_view_state.app_update_github_repo,
                            )
                            .hint_text("owner/repo"),
                        )
                        .accessible_name(tr("GitHub repository"));
                    if repo_response.changed() {
                        *changed = true;
                    }
                    ui.add_space(horizontal_padding);
                });
                render_wrapped_info_row(
                    ui,
                    horizontal_padding,
                    RichText::new(tr(
                        "Enter a public GitHub repository (e.g. owner/repo). Foxy will check GitHub Releases for updates.",
                    ))
                    .italics()
                        .color(self.color_text_dim()),
                );
            }
        };
        let update_source_configured = self.app_update_source_configured();

        ui.horizontal(|ui| {
            ui.add_space(horizontal_padding);
            let auto_check_response = ui.checkbox(
                &mut self.settings_view_state.app_update_auto_check,
                tr("Auto-check for updates on launch"),
            );
            if auto_check_response.changed() {
                *changed = true;
            }
        });

        ui.horizontal(|ui| {
            ui.add_space(horizontal_padding);

            let check_now_btn =
                ui.add_enabled(update_source_configured, Button::new(tr("Check Now")));
            if check_now_btn.hovered() {
                ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
            }
            if check_now_btn.clicked() {
                self.start_update_check();
            }

            ui.add_space(8.0);

            let browse_versions_btn = ui.add_enabled(
                update_source_configured,
                Button::new(tr("Browse All Versions")),
            );
            if browse_versions_btn.hovered() {
                ui.ctx().output_mut(Foxy::set_pointing_cursor_output);
            }
            if browse_versions_btn.clicked() {
                if matches!(
                    self.app_update_status,
                    crate::core::tasks::app_update::UpdateCheckStatus::Idle
                ) {
                    self.start_update_check();
                }
                self.open_reference_view(crate::ui::types::FoxyView::VersionBrowser);
            }

            ui.add_space(horizontal_padding);
        });

        ui.horizontal(|ui| {
            ui.add_space(horizontal_padding);
            match &self.app_update_status {
                crate::core::tasks::app_update::UpdateCheckStatus::Checking => {
                    ui.label(tr("Checking..."));
                    ui.add(crate::ui::app::PacedSpinner::new());
                }
                crate::core::tasks::app_update::UpdateCheckStatus::UpToDate(_) => {
                    ui.label(RichText::new(tr("Up to date")).color(self.color_success()));
                }
                crate::core::tasks::app_update::UpdateCheckStatus::Available(info) => {
                    ui.label(
                        RichText::new(format!(
                            "{}: v{}",
                            tr("Update available"),
                            info.manifest.latest
                        ))
                        .color(self.color_primary_accent()),
                    );
                }
                crate::core::tasks::app_update::UpdateCheckStatus::Failed(msg) => {
                    ui.label(
                        RichText::new(format!("{}: {}", tr("Error"), msg))
                            .color(self.color_text_error()),
                    );
                }
                _ => {}
            }
        });
    }

    pub(super) fn render_application_settings_wipe_db_confirmation(&mut self, ui: &mut Ui) {
        if self.show_wipe_db_confirmation {
            egui::Window::new(tr("Confirm Wipe Database"))
                .frame(self.modal_window_chrome(ui.ctx()))
                .title_frame(self.modal_window_chrome(ui.ctx()))
                .title_bar(true)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(500.0)
                .default_height(250.0)
                .show(ui.ctx(), |ui| {
                    let sync_active = self.repository_check_or_sync_active()
                        || !self.startup_recheck_queue.is_empty();
                    ui.vertical_centered(|ui| {
                        ui.label(tr("Are you sure you want to completely wipe the database?"));
                        ui.label(tr("This will clear all cached repository data."));
                        ui.add_space(8.0);
                        Self::ui_state_checkbox(
                            ui,
                            &mut self.wipe_db_include_benchmarks,
                            tr("Also delete saved benchmarks"),
                        )
                        .on_hover_text(tr("Benchmarks are kept by default; the database only indexes them and the index is rebuilt afterwards."));
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                                |ui| {
                                    let yes_btn = self.add_success_primary_button(
                                        ui,
                                        tr("Yes, Wipe Database"),
                                        !sync_active,
                                    );
                                    if yes_btn.hovered() && !sync_active {
                                        ui.ctx()
                                            .output_mut(Foxy::set_pointing_cursor_output);
                                    }
                                    if yes_btn.clicked() {
                                        if !self.client_db_admission.allows() {
                                            return;
                                        }
                                        self.database_wipe_in_flight = true;
                                        self.show_wipe_db_confirmation = false;
                                        let include_benchmarks = self.wipe_db_include_benchmarks;
                                        self.wipe_db_include_benchmarks = false;
                                        log::warn!(
                                            "Database wipe confirmed (delete_benchmarks={})",
                                            include_benchmarks
                                        );
                                        if include_benchmarks {
                                            match crate::core::benchmarks::store::delete_all() {
                                                Ok(count) => info!("Deleted {count} saved benchmarks with the database wipe"),
                                                Err(err) => log::warn!("Failed to delete saved benchmarks: {err:#}"),
                                            }
                                        }
                                        self.benchmarks_view = Default::default();
                                        let database_wipe_tx = self.database_wipe_tx.clone();
                                        let Some(scope) = self.capture_worker_scope() else {
                                            self.database_wipe_in_flight = false;
                                            return;
                                        };
                                        let space_id = scope.space_id().to_string();
                                        let generation = scope.generation();
                                        let admission = self.client_db_admission.clone();
                                        let handle = std::thread::spawn(move || {
                                            let outcome = if !crate::ui::app::admit_database_section(
                                                &admission,
                                            ) {
                                                Err("Database admission is closed".to_string())
                                            } else {
                                                match tokio::runtime::Runtime::new() {
                                                    Ok(rt) => {
                                                        if let Err(e) = rt.block_on(
                                                            crate::core::tasks::init_database::wipe_database_live(),
                                                        ) {
                                                            log::error!(
                                                                "Failed to wipe database: {}",
                                                                e
                                                            );
                                                            Err(e)
                                                        } else {
                                                            info!("Database wipe completed");
                                                            Ok(())
                                                        }
                                                    }
                                                    Err(e) => {
                                                        log::error!(
                                                            "Failed to create runtime for database wipe: {}",
                                                            e
                                                        );
                                                        Err(e.to_string())
                                                    }
                                                }
                                            };
                                            let _ = database_wipe_tx.send(
                                                crate::ui::app::DatabaseWipeDelivery {
                                                    space_id,
                                                    generation,
                                                    outcome,
                                                },
                                            );
                                        });
                                        self.database_wipe_worker = Some(handle);

                                        self.clear_mod_diff_cache();
                                        self.repo_states.clear();
                                        self.update_ready_repo = None;
                                    }

                                    let no_btn = ui.button(tr("Cancel"));
                                    Self::focus_outline(ui, &no_btn);
                                    if no_btn.hovered() {
                                        ui.ctx()
                                            .output_mut(Foxy::set_pointing_cursor_output);
                                    }
                                    if no_btn.clicked()
                                        || ui.input_mut(|i| {
                                            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                                        })
                                    {
                                        self.show_wipe_db_confirmation = false;
                                        info!("Database wipe canceled");
                                    }
                                },
                            );
                        });
                    });
                });
        }
    }
}
