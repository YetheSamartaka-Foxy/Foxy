use super::presentation::{
    CONTENT_MAX_WIDTH, HeroBadge, InstallStep, STATUS_MAX_WIDTH, STATUS_TOP_SPACE, centered_column,
};
use super::*;
use crate::ui::app::transfer_progress;

impl Foxy {
    pub(super) fn render_download_install_status(&mut self, ui: &mut Ui) {
        let status = match &self.app_update_status {
            UpdateCheckStatus::Downloading { .. }
            | UpdateCheckStatus::Verifying
            | UpdateCheckStatus::ReadyToInstall { .. }
            | UpdateCheckStatus::Failed(_) => self.app_update_status.clone(),
            _ => return,
        };
        ui.add_space(STATUS_TOP_SPACE);
        centered_column(ui, STATUS_MAX_WIDTH, |ui| match status {
            UpdateCheckStatus::Downloading {
                progress,
                bytes_done,
                bytes_total,
            } => self.render_installer_download_card(ui, progress, bytes_done, bytes_total),
            UpdateCheckStatus::Verifying => self.render_installer_verify_card(ui),
            UpdateCheckStatus::ReadyToInstall { installer_path } => {
                if self.render_installer_ready_card(ui) {
                    self.pending_installer_path = Some(installer_path);
                    self.pending_installer_error = None;
                }
            }
            UpdateCheckStatus::Failed(message) => self.render_update_failure(ui, &message),
            _ => {}
        });
    }

    fn render_installer_download_card(
        &self,
        ui: &mut Ui,
        progress: f32,
        bytes_done: u64,
        bytes_total: u64,
    ) {
        self.render_update_card(ui, true, |ui| {
            self.render_update_hero(
                ui,
                HeroBadge::Activity(ActivityGlyph::Download),
                &self.t("Downloading installer..."),
                |ui| {
                    self.render_hero_detail(
                        ui,
                        format!("{} / {} MB", format_mb(bytes_done), format_mb(bytes_total)),
                    );
                },
            );
            ui.add_space(18.0);
            self.render_install_steps(ui, InstallStep::Download);
            ui.add_space(14.0);
            let height = Self::installer_bar_height(ui);
            ui.add(
                ActivityBar::new(transfer_progress(progress, BarMotion::Forward))
                    .motion(BarMotion::Forward)
                    .fill(self.color_success())
                    .track(self.color_widget_bg())
                    .height(height)
                    .text(format!("{}%", (progress * 100.0) as usize)),
            );
        });
    }

    fn render_installer_verify_card(&self, ui: &mut Ui) {
        self.render_update_card(ui, true, |ui| {
            self.render_update_hero(
                ui,
                HeroBadge::Activity(ActivityGlyph::Shield),
                &self.t("Verifying installer integrity..."),
                |_| {},
            );
            ui.add_space(18.0);
            self.render_install_steps(ui, InstallStep::Verify);
            ui.add_space(14.0);
            let height = Self::installer_bar_height(ui);
            ui.add(
                ActivityBar::new(None)
                    .motion(BarMotion::Forward)
                    .fill(self.color_success())
                    .track(self.color_widget_bg())
                    .height(height),
            );
        });
    }

    fn render_installer_ready_card(&self, ui: &mut Ui) -> bool {
        self.render_update_card(ui, false, |ui| {
            self.render_update_hero(
                ui,
                HeroBadge::Done,
                &self.t("Installer downloaded and verified."),
                |ui| {
                    self.render_hero_detail(
                        ui,
                        self.t(
                            "Foxy will close and the installer will run. After installation, Foxy will restart automatically.",
                        ),
                    );
                },
            );
            ui.add_space(18.0);
            self.render_install_steps(ui, InstallStep::Install);
            ui.add_space(18.0);
            let width = ui.available_width();
            self.add_update_action_button(ui, self.t("Install and Restart"), width)
                .clicked()
        })
    }

    fn render_update_failure(&mut self, ui: &mut Ui, message: &str) {
        self.render_danger_callout(ui, format!("{}: {}", self.t("Error"), message));
        ui.add_space(12.0);
        let mut retry = false;
        ui.horizontal(|ui| {
            let retry_btn = ui.add(Button::new(self.t("Retry")));
            Self::focus_outline(ui, &retry_btn);
            if retry_btn.hovered() {
                ui.ctx()
                    .output_mut(|o| o.cursor_icon = CursorIcon::PointingHand);
            }
            retry = retry_btn.clicked();
            self.render_export_logs_button(ui);
        });
        if retry {
            self.start_update_check();
        }
    }

    fn installer_bar_height(ui: &Ui) -> f32 {
        (ui.text_style_height(&egui::TextStyle::Button) + 10.0).max(24.0)
    }

    fn render_update_status_card(
        &self,
        ui: &mut Ui,
        badge: HeroBadge,
        title: &str,
        detail: Option<String>,
        running: bool,
    ) {
        ui.add_space(STATUS_TOP_SPACE);
        centered_column(ui, STATUS_MAX_WIDTH, |ui| {
            self.render_update_card(ui, running, |ui| {
                self.render_update_hero(ui, badge, title, |ui| {
                    if let Some(detail) = detail {
                        self.render_hero_detail(ui, detail);
                    }
                });
            });
        });
    }

    pub(super) fn render_reference_view_header(&mut self, ui: &mut Ui, title: &str) {
        ui.horizontal(|ui| {
            ui.heading(title);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close_fill = self.color_main_bg();
                let close_btn = ui
                    .add_sized(
                        Vec2::new(30.0, 30.0),
                        Button::new(RichText::new("X").color(self.color_text_on(close_fill)))
                            .fill(close_fill),
                    )
                    .accessible_name(self.t("Close"));
                if close_btn.hovered() {
                    ui.ctx()
                        .output_mut(|o| o.cursor_icon = CursorIcon::PointingHand);
                }
                if close_btn.clicked() {
                    self.close_reference_view();
                }
            });
        });
        ui.separator();
    }

    pub fn render_app_update_view(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let margin = Margin {
            left: 15,
            right: 15,
            top: 10,
            bottom: 10,
        };

        Frame::NONE.inner_margin(margin).show(ui, |ui| {
            ui.vertical(|ui| {
                self.render_reference_view_header(ui, &self.t("App Update"));

                match &self.app_update_status {
                    UpdateCheckStatus::Idle | UpdateCheckStatus::Checking => {
                        self.render_update_status_card(
                            ui,
                            HeroBadge::Activity(ActivityGlyph::Radar),
                            &self.t("Checking for updates..."),
                            None,
                            true,
                        );
                    }
                    UpdateCheckStatus::UpToDate(_) => {
                        self.render_update_status_card(
                            ui,
                            HeroBadge::Done,
                            &self.t("You are running the latest version."),
                            Some(format!(
                                "{}: v{}",
                                self.t("Current version"),
                                crate::build_info::update_check_version()
                            )),
                            false,
                        );
                    }
                    UpdateCheckStatus::Available(info) => {
                        let info = info.clone();
                        self.render_update_available(ui, &info);
                    }
                    _ => {
                        self.render_download_install_status(ui);
                    }
                }
            });
        });
    }

    pub(super) fn render_update_available(
        &mut self,
        ui: &mut Ui,
        info: &app_update::AppUpdateInfo,
    ) {
        let current = crate::build_info::update_check_version();
        let latest = info.manifest.latest.as_str();
        let platform_key = app_update::current_platform_key();
        let latest_entry = info.manifest.versions.iter().find(|v| v.version == latest);

        ui.add_space(12.0);
        let download_clicked = centered_column(ui, CONTENT_MAX_WIDTH, |ui| {
            self.render_update_card(ui, false, |ui| {
                self.render_update_hero(
                    ui,
                    HeroBadge::Upgrade,
                    &self.t("Foxy update available"),
                    |ui| {
                        self.render_version_transition(ui, current, latest);
                        let entry = latest_entry?;
                        ui.add_space(14.0);
                        let Some(platform) = entry.platforms.get(platform_key) else {
                            ui.label(
                                RichText::new(format!(
                                    "{} {}",
                                    self.t("No installer available for"),
                                    platform_key
                                ))
                                .color(self.color_text_error()),
                            );
                            return None;
                        };
                        let label = format!(
                            "{} ({} MB)",
                            self.t("Download Update"),
                            format_mb(platform.installer_size)
                        );
                        let width = ui.available_width().min(380.0);
                        self.add_update_action_button(ui, label, width)
                            .clicked()
                            .then_some(entry)
                    },
                )
            })
        });

        ui.add_space(18.0);
        centered_column(ui, CONTENT_MAX_WIDTH, |ui| {
            let size = egui::TextStyle::Body.resolve(ui.style()).size * 1.2;
            ui.label(RichText::new(self.t("Changelog")).size(size).strong());
        });
        ui.add_space(8.0);

        ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                centered_column(ui, CONTENT_MAX_WIDTH, |ui| {
                    if self.app_update_changelogs.is_empty()
                        && !self.app_update_changelogs_requested
                    {
                        self.request_changelogs(&info.source_base_url, &info.manifest.versions);
                        self.render_changelog_loading(ui);
                    } else if self.app_update_changelogs.is_empty()
                        && !self.app_update_changelog_loading.is_empty()
                    {
                        self.render_changelog_loading(ui);
                    } else if self.app_update_changelogs.is_empty() {
                        ui.label(
                            RichText::new(self.t("Changelog not available."))
                                .color(self.color_text_dim()),
                        );
                    } else {
                        self.render_changelogs_list(ui, current, latest);
                    }
                });
            });

        if let Some(entry) = download_clicked {
            self.start_installer_download(entry);
        }
    }

    fn render_changelog_loading(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add(crate::ui::app::PacedSpinner::new());
            ui.label(RichText::new(self.t("Loading changelog...")).color(self.color_text_dim()));
        });
    }
}
