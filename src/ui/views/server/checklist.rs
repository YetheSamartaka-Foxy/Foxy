use super::chrome::Tone;
use super::workspace::server_live_status;
use crate::core::server::{ServerDefinition, ServerDeployState, ServerInstance};
use crate::ui::app::Foxy;
use crate::ui::app::server::deploy::{
    ServerDeployViewState, ServerPrimaryAction, can_start, can_stop, primary_action,
};
use crate::ui::app::server::{ServerPage, ServerTaskAction};
use crate::ui::i18n::{tr, tr_fmt};
use eframe::egui::{self, Ui};

const SAVE_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepState {
    Done,
    Todo,
    Optional,
    Attention,
}

impl StepState {
    fn label(self) -> &'static str {
        match self {
            Self::Done => "Done",
            Self::Todo => "To do",
            Self::Optional => "Optional",
            Self::Attention => "Needs attention",
        }
    }

    fn tone(self) -> Tone {
        match self {
            Self::Done => Tone::Success,
            Self::Todo => Tone::Info,
            Self::Optional => Tone::Neutral,
            Self::Attention => Tone::Warning,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepAction {
    Open(ServerPage),
    ReviewDeployment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SetupStep {
    title: &'static str,
    detail: &'static str,
    state: StepState,
    action: &'static str,
    opens: StepAction,
}

/// Everything needed before the first start. Unknown deployment facts stay unclaimed.
fn setup_steps(instance: &ServerInstance, deploy: &ServerDeployViewState) -> Vec<SetupStep> {
    let deployment = deploy.status.as_ref();
    let mut steps = Vec::with_capacity(4);
    let linked = instance.installation_id.is_some();
    let untested =
        linked && deployment.is_some_and(|deployment| deployment.engine_tested == Some(false));
    steps.push(SetupStep {
        title: "Dedicated server",
        detail: match (linked, untested) {
            (false, _) => "Link an existing server folder or install one from Steam.",
            (true, true) => {
                "Foxy hasn't been tested with this dedicated server build, so it can't be deployed yet."
            }
            (true, false) => "A dedicated server installation is linked.",
        },
        state: match (linked, untested) {
            (false, _) => StepState::Todo,
            (true, true) => StepState::Attention,
            (true, false) => StepState::Done,
        },
        action: if linked {
            "Change installation"
        } else {
            "Link installation"
        },
        opens: StepAction::Open(ServerPage::Installation),
    });
    steps.push(match &instance.definition {
        ServerDefinition::Arma3(settings) => {
            let chosen = settings.mission_cycle.iter().any(|mission| mission.enabled);
            SetupStep {
                title: "Missions",
                detail: if chosen {
                    "The mission cycle has at least one enabled mission."
                } else {
                    "Add at least one mission to the cycle."
                },
                state: if chosen {
                    StepState::Done
                } else {
                    StepState::Todo
                },
                action: "Choose missions",
                opens: StepAction::Open(ServerPage::Content),
            }
        }
        ServerDefinition::Reforger(settings) => {
            let chosen = settings.scenario_id.is_some();
            SetupStep {
                title: "Scenario",
                detail: if chosen {
                    "A scenario is selected."
                } else {
                    "Choose the scenario this server runs."
                },
                state: if chosen {
                    StepState::Done
                } else {
                    StepState::Todo
                },
                action: "Choose scenario",
                opens: StepAction::Open(ServerPage::Setup),
            }
        }
    });
    let addons = deployment.is_some_and(|deployment| deployment.addon_profiles > 0)
        || matches!(&instance.definition, ServerDefinition::Reforger(settings) if !settings.addons.is_empty());
    steps.push(SetupStep {
        title: "Addons",
        detail: if addons {
            "Addons are selected for this server."
        } else {
            "Skip this for a server without addons."
        },
        state: if addons {
            StepState::Done
        } else {
            StepState::Optional
        },
        action: "Choose addons",
        opens: StepAction::Open(ServerPage::Addons),
    });
    let (detail, state) = match deployment {
        None if deploy.status_failed => (
            "Foxy couldn't read the deployment state. Review the deployment to see the problem.",
            StepState::Attention,
        ),
        None => ("Checking the active deployment...", StepState::Todo),
        Some(deployment) if deployment.recovery_required => (
            "The last activation did not finish. Review its recovery.",
            StepState::Attention,
        ),
        Some(deployment) => match deployment.state {
            ServerDeployState::NotDeployed => (
                "Copy the saved settings and content into a server folder that can start.",
                StepState::Todo,
            ),
            ServerDeployState::ChangesPending => (
                "Saved changes are not deployed. The next start still uses the previous deployment.",
                StepState::Attention,
            ),
            ServerDeployState::Current => ("The saved settings are deployed.", StepState::Done),
        },
    };
    let recovery = deployment.is_some_and(|deployment| deployment.recovery_required);
    steps.push(SetupStep {
        title: "Deployment",
        detail,
        state,
        action: if recovery {
            "Review deployment recovery"
        } else {
            "Review deployment"
        },
        opens: if recovery {
            StepAction::Open(ServerPage::Activation)
        } else {
            StepAction::ReviewDeployment
        },
    });
    steps
}

fn next_step(steps: &[SetupStep]) -> Option<usize> {
    steps
        .iter()
        .position(|step| matches!(step.state, StepState::Todo | StepState::Attention))
}

impl Foxy {
    pub(super) fn server_setup_incomplete(&self) -> bool {
        self.server_view.editor.as_ref().is_some_and(|editor| {
            next_step(&setup_steps(&editor.baseline, &self.server_view.deploy)).is_some()
        })
    }

    fn server_setup_only_needs_deployment(&self) -> bool {
        self.server_view.editor.as_ref().is_some_and(|editor| {
            let steps = setup_steps(&editor.baseline, &self.server_view.deploy);
            next_step(&steps) == steps.len().checked_sub(1)
        })
    }

    pub(super) fn render_server_checklist(&mut self, ui: &mut Ui) -> Option<egui::Response> {
        let editor = self.server_view.editor.as_ref()?;
        let steps = setup_steps(&editor.baseline, &self.server_view.deploy);
        let done = steps
            .iter()
            .filter(|step| step.state == StepState::Done)
            .count();
        let next = next_step(&steps);
        ui.horizontal_wrapped(|ui| {
            ui.set_row_height(ui.spacing().interact_size.y);
            ui.heading(tr("Get this server ready"));
            let progress = tr_fmt(
                "{done} of {total} steps done",
                &[
                    ("done", done.to_string()),
                    ("total", steps.len().to_string()),
                ],
            );
            let label = self.server_note(ui, progress.clone());
            server_live_status(ui, &label, &progress);
        });
        ui.add_space(4.0);
        let enabled = !self.server_view.controls_busy() && !self.server_view.dirty();
        let mut opened = None;
        let mut anchor = None;
        for (index, step) in steps.iter().enumerate() {
            if index > 0 {
                ui.separator();
            }
            ui.push_id(("server-setup-step", step.title), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.set_row_height(ui.spacing().interact_size.y);
                    ui.strong(tr_fmt(
                        "{number}. {step}",
                        &[
                            ("number", (index + 1).to_string()),
                            ("step", tr(step.title)),
                        ],
                    ));
                    self.server_status_pill(ui, &tr(step.state.label()), step.state.tone());
                    let label = egui::Button::new(tr(step.action));
                    let can_open = enabled || !matches!(step.opens, StepAction::ReviewDeployment);
                    let button = if next == Some(index) {
                        self.add_sized_primary_button(ui, egui::Vec2::ZERO, label, can_open)
                    } else {
                        ui.add_enabled(can_open, label)
                    };
                    Self::focus_outline(ui, &button);
                    if button.clicked() {
                        opened = Some(step.opens);
                    }
                    if next == Some(index) {
                        anchor = Some(button);
                    }
                });
                self.server_note(ui, tr(step.detail));
            });
        }
        match opened {
            Some(StepAction::Open(page)) => self.server_view.page = page,
            Some(StepAction::ReviewDeployment) => self.review_server_deployment(),
            None => {}
        }
        anchor
    }

    /// Keeps the next action for a selected server reachable from every page.
    /// Returns the button that may receive restored focus, never one that stops a server.
    pub(super) fn render_server_header_actions(&mut self, ui: &mut Ui) -> Option<egui::Response> {
        let id = self.server_view.selected.clone()?;
        let capabilities = crate::core::game::registry().active().server_capabilities();
        let busy = self.server_view.controls_busy() || self.pending_game_space_switch.is_some();
        let dirty = self.server_view.dirty();
        let runtime = self.observed_server_status(&id).cloned();
        let running = capabilities.lifecycle && runtime.as_ref().is_some_and(can_stop);
        let action = if dirty || !capabilities.deployment_activation {
            ServerPrimaryAction::Wait
        } else {
            primary_action(runtime.as_ref(), &self.server_view.deploy)
        };
        if !dirty && !running && action == ServerPrimaryAction::Wait {
            return None;
        }
        let mut anchor = None;
        if dirty {
            self.render_server_draft_actions(ui, busy);
        }
        if running {
            self.render_server_stop_button(ui, &id, busy);
        }
        match action {
            ServerPrimaryAction::Wait | ServerPrimaryAction::Stop => {}
            ServerPrimaryAction::Recover => {
                let button = self.add_sized_primary_button(
                    ui,
                    egui::Vec2::ZERO,
                    egui::Button::new(tr("Review deployment recovery")),
                    !busy,
                );
                Self::focus_outline(ui, &button);
                if button.clicked() {
                    self.server_view.page = ServerPage::Activation;
                }
                anchor = Some(button);
            }
            ServerPrimaryAction::Deploy => {
                if self.server_view.page != ServerPage::Deployment {
                    let label = egui::Button::new(tr("Review deployment"));
                    let button = if self.server_setup_only_needs_deployment() {
                        self.add_sized_primary_button(ui, egui::Vec2::ZERO, label, !busy)
                    } else {
                        ui.add_enabled(!busy, label)
                    };
                    Self::focus_outline(ui, &button);
                    if button.clicked() {
                        self.review_server_deployment();
                    }
                    anchor = Some(button);
                }
                if self.server_deployment_startable() && capabilities.lifecycle {
                    self.render_server_start_button(ui, &id, busy, false);
                }
            }
            ServerPrimaryAction::Start => {
                if capabilities.lifecycle {
                    anchor = Some(self.render_server_start_button(ui, &id, busy, true));
                }
            }
        }
        anchor
    }

    fn render_server_draft_actions(&mut self, ui: &mut Ui, busy: bool) {
        let valid = self
            .server_view
            .editor
            .as_ref()
            .is_some_and(|editor| !editor.invalid_input);
        let save = self.add_sized_primary_button(
            ui,
            egui::Vec2::ZERO,
            egui::Button::new(tr("Save changes")),
            !busy && valid,
        );
        Self::focus_outline(ui, &save);
        let save = save.on_hover_text(ui.ctx().format_shortcut(&SAVE_SHORTCUT));
        let shortcut = self.server_view.dialog.is_none()
            && ui.input_mut(|input| input.consume_shortcut(&SAVE_SHORTCUT));
        if save.clicked() {
            self.save_server_draft();
        } else if shortcut && save.enabled() {
            self.server_view.refocus_field = ui.memory(|memory| memory.focused());
            self.save_server_draft();
        }
        let discard = ui.add_enabled(!busy, egui::Button::new(tr("Discard changes")));
        Self::focus_outline(ui, &discard);
        if discard.clicked() {
            self.discard_server_draft();
        }
        if valid {
            return;
        }
        ui.colored_label(
            self.color_error(),
            tr("Some fields in Setup need correction."),
        );
        if self.server_view.page != ServerPage::Setup && ui.button(tr("Open setup")).clicked() {
            self.server_view.page = ServerPage::Setup;
        }
    }

    fn server_deployment_startable(&self) -> bool {
        self.server_view
            .deploy
            .status
            .as_ref()
            .is_some_and(|status| status.activation_generation > 0 && !status.recovery_required)
    }

    /// Reviews and starts the active deployment in one step.
    pub(super) fn render_server_start_button(
        &mut self,
        ui: &mut Ui,
        id: &crate::core::server::ServerInstanceId,
        busy: bool,
        primary: bool,
    ) -> egui::Response {
        let ready = self.observed_server_status(id).is_some_and(can_start)
            && self.server_deployment_startable();
        let pending = self
            .server_view
            .deploy
            .status
            .as_ref()
            .is_some_and(|status| status.state == ServerDeployState::ChangesPending);
        let label = egui::Button::new(tr(if pending {
            "Start previous deployment"
        } else {
            "Start server"
        }));
        let enabled = ready && !busy && !self.server_view.dirty();
        let button = if primary {
            self.add_sized_primary_button(ui, egui::Vec2::ZERO, label, enabled)
        } else {
            ui.add_enabled(enabled, label)
        };
        Self::focus_outline(ui, &button);
        let detached = self
            .mode_ownership
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot.lifetime == crate::core::server::owner::OwnerLifetime::Detached
            });
        let button = button.on_hover_text(super::deploy::owner_lifetime_note(detached));
        if button.clicked() {
            self.start_server_task(ServerTaskAction::StartServer(id.clone()));
        }
        button
    }

    pub(super) fn render_server_stop_button(
        &mut self,
        ui: &mut Ui,
        id: &crate::core::server::ServerInstanceId,
        busy: bool,
    ) {
        let Some(run_generation) = self
            .observed_server_status(id)
            .map(|status| status.run_generation)
        else {
            return;
        };
        let stop = ui.add_enabled(!busy, egui::Button::new(tr("Stop server")));
        Self::focus_outline(ui, &stop);
        if stop
            .on_hover_text(tr(
                "Asks the server to shut down and waits up to 30 seconds.",
            ))
            .clicked()
        {
            self.start_server_task(ServerTaskAction::StopInstance {
                id: id.clone(),
                expected_run_generation: run_generation,
                force: false,
                timeout_ms: crate::ui::app::server::deploy::STOP_TIMEOUT_MS,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::server::{
        Arma3Mission, InstallationId, ServerCatalog, ServerDefinitionKind, ServerDeployStatus,
    };

    fn deployment(state: ServerDeployState) -> ServerDeployViewState {
        ServerDeployViewState {
            status: Some(ServerDeployStatus {
                instance_id: crate::core::server::ServerInstanceId::new(),
                instance_revision: 1,
                state,
                activation_generation: u64::from(state != ServerDeployState::NotDeployed),
                changes: vec![],
                addon_profiles: 0,
                engine_tested: Some(true),
                recovery_required: false,
                integrity_verified: false,
            }),
            status_requested: true,
            ..Default::default()
        }
    }

    fn states(instance: &ServerInstance, deploy: &ServerDeployViewState) -> Vec<StepState> {
        setup_steps(instance, deploy)
            .iter()
            .map(|step| step.state)
            .collect()
    }

    fn draft(kind: ServerDefinitionKind) -> ServerInstance {
        ServerInstance::draft("alpha", kind, "Fixture").unwrap()
    }

    #[test]
    fn a_new_server_lists_every_required_step() {
        for (kind, page) in [
            (ServerDefinitionKind::Arma3, ServerPage::Content),
            (ServerDefinitionKind::Reforger, ServerPage::Setup),
        ] {
            let instance = draft(kind);
            let deploy = deployment(ServerDeployState::NotDeployed);
            assert_eq!(
                states(&instance, &deploy),
                [
                    StepState::Todo,
                    StepState::Todo,
                    StepState::Optional,
                    StepState::Todo
                ]
            );
            assert_eq!(
                setup_steps(&instance, &deploy)[1].opens,
                StepAction::Open(page)
            );
        }
    }

    #[test]
    fn a_ready_server_reports_done_and_flags_undeployed_changes() {
        let mut instance = draft(ServerDefinitionKind::Arma3);
        instance.installation_id = Some(InstallationId::new());
        if let ServerDefinition::Arma3(settings) = &mut instance.definition {
            settings.mission_cycle.push(Arma3Mission {
                enabled: true,
                source: None,
                params: Default::default(),
                template: "Mission.Altis".into(),
                difficulty: crate::core::server::Arma3Difficulty::Regular,
            });
        }
        let mut deploy = deployment(ServerDeployState::Current);
        deploy.status.as_mut().unwrap().addon_profiles = 1;
        assert_eq!(states(&instance, &deploy), [StepState::Done; 4]);

        let status = deploy.status.as_mut().unwrap();
        status.state = ServerDeployState::ChangesPending;
        assert_eq!(
            states(&instance, &deploy).last(),
            Some(&StepState::Attention)
        );

        let status = deploy.status.as_mut().unwrap();
        status.engine_tested = Some(false);
        status.recovery_required = true;
        let steps = setup_steps(&instance, &deploy);
        assert_eq!(steps[0].state, StepState::Attention);
        assert_eq!(steps[3].opens, StepAction::Open(ServerPage::Activation));
    }

    #[test]
    fn an_unknown_deployment_is_never_shown_as_done() {
        let instance = draft(ServerDefinitionKind::Reforger);
        let mut deploy = ServerDeployViewState::default();
        assert_eq!(states(&instance, &deploy)[3], StepState::Todo);
        deploy.status_failed = true;
        let steps = setup_steps(&instance, &deploy);
        assert_eq!(steps[3].state, StepState::Attention);
        assert_eq!(steps[3].opens, StepAction::ReviewDeployment);
    }

    fn header_buttons(app: &mut Foxy, ctx: &egui::Context) -> Vec<(String, bool)> {
        use egui::accesskit::Role;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.render_server_header_actions(ui);
            });
        });
        output.textures_delta.clear();
        let mut buttons = output
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Button)
            .map(|(_, node)| (node.label().unwrap().to_owned(), !node.is_disabled()))
            .collect::<Vec<_>>();
        buttons.sort();
        buttons
    }

    #[test]
    fn the_next_action_stays_reachable_from_every_page() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = Foxy::new_headless(&ctx);
        let instance = draft(ServerDefinitionKind::Arma3);
        let id = instance.id.clone();
        app.server_view.catalog = Some(ServerCatalog {
            instances: vec![instance],
            ..serde_json::from_str(include_str!(
                "../../../../examples/json/appdata/games/arma3/server/servers.json"
            ))
            .unwrap()
        });
        app.server_view.loaded = true;
        assert!(app.server_view.select(&id));
        let buttons = |expected: &[(&str, bool)]| {
            expected
                .iter()
                .map(|(label, enabled)| ((*label).to_owned(), *enabled))
                .collect::<Vec<_>>()
        };

        assert!(header_buttons(&mut app, &ctx).is_empty());
        for page in [
            ServerPage::Overview,
            ServerPage::Setup,
            ServerPage::Addons,
            ServerPage::Operations,
            ServerPage::Recovery,
            ServerPage::Tools,
        ] {
            app.server_view.page = page;
            app.server_view.deploy = deployment(ServerDeployState::NotDeployed);
            assert_eq!(
                header_buttons(&mut app, &ctx),
                buttons(&[("Review deployment", true)]),
                "{page:?}"
            );
            // Without an observed owner the runtime is unknown, so Start stays disabled.
            app.server_view.deploy = deployment(ServerDeployState::ChangesPending);
            assert_eq!(
                header_buttons(&mut app, &ctx),
                buttons(&[
                    ("Review deployment", true),
                    ("Start previous deployment", false)
                ]),
                "{page:?}"
            );
            app.server_view.deploy = deployment(ServerDeployState::Current);
            assert_eq!(
                header_buttons(&mut app, &ctx),
                buttons(&[("Start server", false)]),
                "{page:?}"
            );
        }

        app.server_view.editor.as_mut().unwrap().draft.display_name = "Renamed".into();
        assert_eq!(
            header_buttons(&mut app, &ctx),
            buttons(&[("Discard changes", true), ("Save changes", true)])
        );
        app.server_view.editor.as_mut().unwrap().invalid_input = true;
        assert_eq!(
            header_buttons(&mut app, &ctx),
            buttons(&[
                ("Discard changes", true),
                ("Open setup", true),
                ("Save changes", false)
            ])
        );
    }
}
