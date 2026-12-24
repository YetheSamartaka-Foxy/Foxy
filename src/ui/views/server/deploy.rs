use super::chrome::{Tone, display_directory};
use super::workspace::server_live_status;
use crate::core::server::{
    ActiveDeploymentEffect, ServerAddonRole, ServerDeployArea, ServerDeployChange,
    ServerDeployFailure, ServerDeployIssue, ServerDeployPlan, ServerDeployState, ServerDeployStep,
    ServerLoadoutAction,
};
use crate::ui::app::Foxy;
use crate::ui::app::server::deploy::{ServerDeployResult, can_start, can_stop};
use crate::ui::app::server::{ServerPage, ServerTaskAction};
use crate::ui::i18n::{tr, tr_fmt};
use eframe::egui::{self, Response, Ui};

impl Foxy {
    pub(super) fn render_server_deploy(&mut self, ui: &mut Ui) -> Option<Response> {
        if !crate::core::game::registry()
            .active()
            .server_capabilities()
            .deployment_activation
        {
            return None;
        }
        let id = self.server_view.selected.clone()?;
        let busy = self.server_view.controls_busy();
        let dirty = self.server_view.dirty();
        let has_plan = self.server_view.deploy.plan.is_some();
        ui.heading(tr("Deploy server"));
        self.server_note(ui, tr("Foxy copies the saved settings, missions and addons into a private server folder and makes that copy active. Your dedicated server installation and addon folders are not changed."));
        ui.add_space(4.0);
        if dirty {
            self.server_callout(
                ui,
                Tone::Warning,
                &tr("Only saved settings are deployed. Save or discard your changes first."),
                |_| {},
            );
        }
        let mut review = None;
        if !has_plan {
            let button = self.add_sized_primary_button(
                ui,
                egui::Vec2::ZERO,
                egui::Button::new(tr("Review deployment")),
                !busy && !dirty,
            );
            Self::focus_outline(ui, &button);
            if button.clicked() {
                self.review_server_deployment();
            }
            return Some(button);
        }
        let plan = self.server_view.deploy.plan.take()?;
        if plan.instance_id != id {
            return None;
        }
        self.render_server_deploy_review(ui, &plan);
        let runtime_stopped = self
            .observed_server_status(&id)
            .is_none_or(|status| can_start(status) || !can_stop(status));
        let mut deploy = false;
        ui.add_space(6.0);
        if plan.ready {
            let detached = self
                .mode_ownership
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot.lifetime == crate::core::server::owner::OwnerLifetime::Detached
                });
            ui.add_enabled_ui(!busy && !dirty, |ui| {
                let start = ui.checkbox(
                    &mut self.server_view.deploy.start_after,
                    tr("Start the server after deploying"),
                );
                Self::focus_outline(ui, &start);
            });
            if self.server_view.deploy.start_after {
                self.server_note(ui, owner_lifetime_note(detached));
            }
            ui.add_space(4.0);
        }
        let mut again = false;
        ui.horizontal_wrapped(|ui| {
            if plan.ready {
                let label = if self.server_view.deploy.start_after {
                    "Deploy and start"
                } else {
                    "Deploy"
                };
                let button = self.add_sized_primary_button(
                    ui,
                    egui::Vec2::ZERO,
                    egui::Button::new(tr(label)),
                    !busy && !dirty && runtime_stopped,
                );
                Self::focus_outline(ui, &button);
                deploy = button.clicked();
                review = Some(button);
            }
            let button = ui.add_enabled(!busy && !dirty, egui::Button::new(tr("Review again")));
            Self::focus_outline(ui, &button);
            again = button.clicked();
            review.get_or_insert(button);
        });
        if deploy {
            let progress = crate::core::server::ServerDeployProgress::default();
            self.server_view.deploy.progress = progress.clone();
            self.start_server_task(ServerTaskAction::ApplyServerDeploy {
                plan,
                start: self.server_view.deploy.start_after,
                progress,
            });
        } else if again {
            self.review_server_deployment();
        } else {
            self.server_view.deploy.plan = Some(plan);
        }
        review
    }

    pub(super) fn server_deployment_badge(&self) -> Option<(String, Tone)> {
        let status = self.server_view.deploy.status.as_ref()?;
        let (label, tone) = if status.recovery_required {
            ("Deployment needs recovery", Tone::Danger)
        } else {
            match status.state {
                ServerDeployState::NotDeployed => ("Not deployed", Tone::Neutral),
                ServerDeployState::ChangesPending => ("Changes not deployed", Tone::Warning),
                ServerDeployState::Current => ("Deployed", Tone::Success),
            }
        };
        Some((tr(label), tone))
    }

    fn render_server_deploy_review(&mut self, ui: &mut Ui, plan: &ServerDeployPlan) {
        for issue in &plan.blockers {
            let mut open = false;
            let page = area_page(issue.area);
            self.server_callout(ui, Tone::Danger, &issue_text(issue), |ui| {
                let button = ui.button(area_action(issue.area));
                Self::focus_outline(ui, &button);
                open = button.clicked();
            });
            if open {
                self.server_view.page = page;
            }
        }
        for issue in &plan.notices {
            self.server_callout(ui, Tone::Warning, &issue_text(issue), |_| {});
        }
        ui.strong(tr("What will be deployed"));
        ui.add_space(2.0);
        let changes = if plan.changes.is_empty() {
            tr(
                "Nothing changed since the active deployment. Deploying again makes a new verified copy.",
            )
        } else {
            plan.changes
                .iter()
                .map(|change| tr(change_label(*change)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut rows = vec![(tr("Changes"), changes)];
        if let Some(installation) = &plan.installation {
            let directory = display_directory(&installation.directory);
            rows.push((
                tr("Server installation"),
                match installation.tested_version {
                    Some(version) => tr_fmt(
                        "{directory} (tested version {version})",
                        &[("directory", directory), ("version", version.into())],
                    ),
                    None => directory,
                },
            ));
        }
        if let Some(scenario) = &plan.scenario {
            rows.push((tr("Scenario"), scenario.clone()));
        }
        if !plan.missions.is_empty() {
            rows.push((tr("Missions"), plan.missions.join(", ")));
        }
        rows.push((tr("Addons"), addon_summary(plan)));
        if plan.files > 0 {
            rows.push((
                tr("Files to copy"),
                self.i18n.tr_plural_fmt(
                    "{size} in {count} files, copied {copies} times ({total})",
                    plan.files,
                    &[
                        ("size", Self::format_bytes_short(plan.bytes)),
                        (
                            "copies",
                            crate::core::server::DEPLOY_CONTENT_COPIES.to_string(),
                        ),
                        ("total", Self::format_bytes_short(plan.copy_bytes)),
                    ],
                ),
            ));
        }
        self.server_facts(ui, "deploy-review", &rows);
        if plan.loadout == ServerLoadoutAction::Confirm {
            self.server_note(ui, tr("The saved addon selection is confirmed again because the server changed after it was saved."));
        }
        for profile in &plan.addons {
            egui::CollapsingHeader::new(self.i18n.tr_plural_fmt(
                "{profile} ({role}): {count} addons",
                profile.addons.len() as u64,
                &[
                    ("profile", profile.name.clone()),
                    ("role", tr(role_label(profile.role))),
                ],
            ))
            .id_salt(("server-deploy-profile", &profile.name))
            .show(ui, |ui| {
                for addon in &profile.addons {
                    ui.label(addon);
                }
            });
        }
        let details = [
            (
                tr("Configuration revision"),
                plan.configuration_revision.clone(),
            ),
            (tr("Draft revision"), plan.instance_revision.to_string()),
            (
                tr("Activation generation"),
                plan.activation_generation.to_string(),
            ),
            (tr("Fingerprint"), plan.fingerprint.clone()),
        ];
        egui::CollapsingHeader::new(tr("Technical details"))
            .id_salt("server-deploy-details")
            .show(ui, |ui| self.server_facts(ui, "deploy-details", &details));
    }

    pub(super) fn render_server_deploy_result(&mut self, ui: &mut Ui) {
        let Some(result) = &self.server_view.deploy.result else {
            return;
        };
        let (tone, message) = deploy_result_message(result);
        let recovery = matches!(result.as_ref(), Err(failure)
            if failure.active_deployment == ActiveDeploymentEffect::Unconfirmed);
        let mut dismiss = false;
        let mut open = false;
        let response = self.server_callout(ui, tone, &message, |ui| {
            if recovery {
                open = ui.button(tr("Review deployment recovery")).clicked();
            }
            dismiss = ui.small_button(tr("Dismiss")).clicked();
        });
        server_live_status(ui, &response, &message);
        if open {
            self.server_view.page = ServerPage::Activation;
        }
        if dismiss {
            self.server_view.deploy.result = None;
        }
    }
}

pub(super) fn owner_lifetime_note(detached: bool) -> String {
    tr(if detached {
        "The server keeps running after you close Foxy."
    } else {
        "The server stops when you close Foxy. Foxy asks it to shut down, waits five seconds, then ends it, which can lose unsaved progress. To keep it running, detach the owner in Operations."
    })
}

fn deploy_result_message(result: &ServerDeployResult) -> (Tone, String) {
    match result {
        Ok(outcome) => match (&outcome.start, &outcome.start_error) {
            (_, Some(error)) => (
                Tone::Warning,
                tr_fmt(
                    "The deployment is active, but the server did not start: {error}",
                    &[("error", tr(error))],
                ),
            ),
            (Some(start), None) if !start.completed => (
                Tone::Warning,
                tr_fmt(
                    "The deployment is active, but the server did not start: {error}",
                    &[(
                        "error",
                        tr(start
                            .message
                            .as_deref()
                            .unwrap_or("The start was not confirmed.")),
                    )],
                ),
            ),
            (Some(_), None) => (
                Tone::Success,
                tr("Deployed. The server was started with the new deployment."),
            ),
            (None, None) => (
                Tone::Success,
                tr("Deployed. The next start uses the new deployment."),
            ),
        },
        Err(failure) => failure_message(failure),
    }
}

fn failure_message(failure: &ServerDeployFailure) -> (Tone, String) {
    let effect = tr(match failure.active_deployment {
        ActiveDeploymentEffect::Unchanged => "The active deployment was not changed.",
        ActiveDeploymentEffect::Unconfirmed => {
            "The result of the activation was not confirmed. Check its recovery before you deploy again."
        }
    });
    let step = tr(step_label(failure.step));
    if failure.cancelled() {
        return (
            Tone::Warning,
            tr_fmt(
                "Deployment cancelled while {step}. {effect}",
                &[("step", step), ("effect", effect)],
            ),
        );
    }
    let error = if failure.error == crate::core::server::ServerStoreError::StaleRevision {
        tr("Something changed after the review. Review the deployment again.")
    } else {
        tr(&failure.error.to_string())
    };
    (
        Tone::Danger,
        tr_fmt(
            "Deployment stopped while {step}: {error} {effect}",
            &[("step", step), ("error", error), ("effect", effect)],
        ),
    )
}

fn step_label(step: ServerDeployStep) -> &'static str {
    match step {
        ServerDeployStep::Review => "reviewing the deployment",
        ServerDeployStep::Loadout => "saving the server addons",
        ServerDeployStep::Configuration => "saving the server configuration",
        ServerDeployStep::Content => "copying addon files",
        ServerDeployStep::Record => "recording the deployment",
        ServerDeployStep::Preparation => "preparing the server files",
        ServerDeployStep::Activation => "activating the deployment",
        ServerDeployStep::Start => "starting the server",
    }
}

fn change_label(change: ServerDeployChange) -> &'static str {
    match change {
        ServerDeployChange::FirstDeployment => "First deployment",
        ServerDeployChange::Settings => "Server settings",
        ServerDeployChange::Installation => "Server installation",
        ServerDeployChange::Addons => "Addon selection",
        ServerDeployChange::AddonFiles => "Addon files",
    }
}

fn role_label(role: ServerAddonRole) -> &'static str {
    match role {
        ServerAddonRole::Required => "Required",
        ServerAddonRole::Optional => "Optional",
        ServerAddonRole::ServerOnly => "Server only",
    }
}

fn addon_summary(plan: &ServerDeployPlan) -> String {
    if plan.addons.is_empty() {
        return tr("No addon profiles");
    }
    plan.addons
        .iter()
        .map(|profile| profile.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn issue_text(issue: &ServerDeployIssue) -> String {
    match &issue.detail {
        Some(detail) => format!("{} {}", tr(issue.message), tr(detail)),
        None => tr(issue.message),
    }
}

fn area_page(area: ServerDeployArea) -> ServerPage {
    match area {
        ServerDeployArea::Installation => ServerPage::Installation,
        ServerDeployArea::Scenario | ServerDeployArea::Settings => ServerPage::Setup,
        ServerDeployArea::Addons | ServerDeployArea::ReforgerAddons => ServerPage::Addons,
        ServerDeployArea::Missions | ServerDeployArea::Downloads | ServerDeployArea::Keys => {
            ServerPage::Content
        }
        ServerDeployArea::Runtime => ServerPage::Operations,
        ServerDeployArea::Recovery => ServerPage::Activation,
        ServerDeployArea::Backups => ServerPage::Recovery,
    }
}

fn area_action(area: ServerDeployArea) -> String {
    tr(match area {
        ServerDeployArea::Installation => "Open installation",
        ServerDeployArea::Scenario | ServerDeployArea::Settings => "Open setup",
        ServerDeployArea::Addons | ServerDeployArea::ReforgerAddons => "Open addons",
        ServerDeployArea::Missions => "Choose missions",
        ServerDeployArea::Downloads | ServerDeployArea::Keys => "Open server content",
        ServerDeployArea::Runtime => "Open operations",
        ServerDeployArea::Recovery => "Review deployment recovery",
        ServerDeployArea::Backups => "Open backups",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::server::ServerStoreError;

    fn failure(
        error: ServerStoreError,
        active_deployment: ActiveDeploymentEffect,
    ) -> ServerDeployResult {
        Err(ServerDeployFailure {
            step: ServerDeployStep::Content,
            error,
            active_deployment,
        })
    }

    #[test]
    fn failures_name_the_step_and_the_effect_on_the_active_deployment() {
        let (tone, message) = deploy_result_message(&failure(
            ServerStoreError::Io,
            ActiveDeploymentEffect::Unchanged,
        ));
        assert_eq!(tone, Tone::Danger);
        assert!(message.contains("copying addon files"), "{message}");
        assert!(
            message.contains("The active deployment was not changed."),
            "{message}"
        );

        let (tone, message) = deploy_result_message(&failure(
            ServerStoreError::DeploymentCancelled,
            ActiveDeploymentEffect::Unconfirmed,
        ));
        assert_eq!(tone, Tone::Warning);
        assert!(message.starts_with("Deployment cancelled"), "{message}");
        assert!(message.contains("was not confirmed"), "{message}");

        let (_, message) = deploy_result_message(&failure(
            ServerStoreError::StaleRevision,
            ActiveDeploymentEffect::Unchanged,
        ));
        assert!(
            message.contains("Review the deployment again."),
            "{message}"
        );
    }

    #[test]
    fn every_blocker_area_opens_a_page_with_its_controls() {
        for (area, page) in [
            (ServerDeployArea::Installation, ServerPage::Installation),
            (ServerDeployArea::Missions, ServerPage::Content),
            (ServerDeployArea::Scenario, ServerPage::Setup),
            (ServerDeployArea::Settings, ServerPage::Setup),
            (ServerDeployArea::Addons, ServerPage::Addons),
            (ServerDeployArea::ReforgerAddons, ServerPage::Addons),
            (ServerDeployArea::Downloads, ServerPage::Content),
            (ServerDeployArea::Keys, ServerPage::Content),
            (ServerDeployArea::Runtime, ServerPage::Operations),
            (ServerDeployArea::Recovery, ServerPage::Activation),
            (ServerDeployArea::Backups, ServerPage::Recovery),
        ] {
            assert_eq!(area_page(area), page, "{area:?}");
        }
    }
}
