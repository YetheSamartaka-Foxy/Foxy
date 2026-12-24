use super::{ServerPage, ServerTaskAction};
use crate::core::server::{
    DraftChange, InstanceRuntimePhase, InstanceRuntimeStatus, ServerDeployFailure,
    ServerDeployOutcome, ServerDeployPlan, ServerDeployProgress, ServerDeployState,
    ServerDeployStatus,
};
use crate::ui::app::Foxy;

pub(crate) type ServerDeployResult = Result<ServerDeployOutcome, ServerDeployFailure>;

pub(crate) const STOP_TIMEOUT_MS: u32 = 30_000;

#[derive(Default)]
pub(crate) struct ServerDeployViewState {
    pub plan: Option<Box<ServerDeployPlan>>,
    pub result: Option<Box<ServerDeployResult>>,
    pub status: Option<ServerDeployStatus>,
    pub status_requested: bool,
    pub status_failed: bool,
    pub start_after: bool,
    pub progress: ServerDeployProgress,
}

impl ServerDeployViewState {
    pub fn invalidate(&mut self) {
        self.plan = None;
        self.status = None;
        self.status_requested = false;
        self.status_failed = false;
    }
}

/// The one action the workspace should offer next for a server without unsaved edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ServerPrimaryAction {
    Wait,
    Deploy,
    Start,
    Stop,
    Recover,
}

pub(crate) fn primary_action(
    runtime: Option<&InstanceRuntimeStatus>,
    deployment: &ServerDeployViewState,
) -> ServerPrimaryAction {
    if let Some(runtime) = runtime
        && can_stop(runtime)
    {
        return ServerPrimaryAction::Stop;
    }
    let Some(status) = &deployment.status else {
        // A review names the problem that made the comparison unreadable.
        return if deployment.status_failed {
            ServerPrimaryAction::Deploy
        } else {
            ServerPrimaryAction::Wait
        };
    };
    if status.recovery_required {
        return ServerPrimaryAction::Recover;
    }
    match status.state {
        ServerDeployState::NotDeployed | ServerDeployState::ChangesPending => {
            ServerPrimaryAction::Deploy
        }
        ServerDeployState::Current => ServerPrimaryAction::Start,
    }
}

pub(crate) fn can_stop(status: &InstanceRuntimeStatus) -> bool {
    !matches!(
        status.phase,
        InstanceRuntimePhase::NotOwned | InstanceRuntimePhase::Exited
    )
}

pub(crate) fn can_start(status: &InstanceRuntimeStatus) -> bool {
    status.phase == InstanceRuntimePhase::NotOwned
        || (status.phase == InstanceRuntimePhase::Exited && status.cleanup_verified)
}

impl Foxy {
    /// Loads the saved-versus-active comparison once per selection or saved change.
    pub(crate) fn poll_server_deploy_status(&mut self) {
        if self.server_view.deploy.status_requested
            || self.server_view.busy()
            || self.server_view.dirty()
            || !crate::core::game::registry()
                .active()
                .server_capabilities()
                .deployment_activation
        {
            return;
        }
        let Some(id) = self.server_view.selected.clone() else {
            return;
        };
        self.server_view.deploy.status_requested = true;
        self.start_server_task(ServerTaskAction::LoadDeployStatus(id));
    }

    pub(crate) fn review_server_deployment(&mut self) {
        let Some(id) = self.server_view.selected.clone() else {
            return;
        };
        self.server_view.page = ServerPage::Deployment;
        if !self.server_view.dirty() {
            self.start_server_task(ServerTaskAction::PlanServerDeploy(id));
        }
    }

    pub(crate) fn save_server_draft(&mut self) {
        let change = self
            .server_view
            .editor
            .as_ref()
            .filter(|editor| editor.dirty() && !editor.invalid_input)
            .map(|editor| DraftChange::Replace {
                instance: editor.draft.clone(),
                expected_revision: editor.baseline.revision,
            });
        if change.is_some() {
            self.start_server_draft_task(change);
        }
    }

    pub(crate) fn discard_server_draft(&mut self) {
        self.clear_server_edit_buffers();
        self.server_view.discard();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::server::{ServerDeployChange, ServerInstanceId};

    fn runtime(phase: InstanceRuntimePhase, cleanup_verified: bool) -> InstanceRuntimeStatus {
        let scope = foxy_supervisor::control::Scope {
            context_key: "a".repeat(64),
            space_id: "alpha".into(),
            instance_id: "space_catalog".into(),
            owner_id: "owner_a".into(),
            generation: 1,
        };
        InstanceRuntimeStatus {
            phase,
            cleanup_verified,
            ..InstanceRuntimeStatus::not_owned(ServerInstanceId::new(), &scope)
        }
    }

    fn deployment(state: ServerDeployState) -> ServerDeployStatus {
        ServerDeployStatus {
            instance_id: ServerInstanceId::new(),
            instance_revision: 1,
            state,
            activation_generation: 1,
            changes: vec![ServerDeployChange::Settings],
            addon_profiles: 0,
            engine_tested: Some(true),
            recovery_required: false,
            integrity_verified: false,
        }
    }

    fn view(status: Option<ServerDeployStatus>) -> ServerDeployViewState {
        ServerDeployViewState {
            status,
            ..Default::default()
        }
    }

    #[test]
    fn a_running_server_always_offers_stop_before_deployment() {
        for phase in [
            InstanceRuntimePhase::Starting,
            InstanceRuntimePhase::Running,
            InstanceRuntimePhase::StopRequested,
            InstanceRuntimePhase::CleanupUncertain,
        ] {
            let status = runtime(phase, false);
            assert!(can_stop(&status) && !can_start(&status), "{phase:?}");
            assert_eq!(
                primary_action(
                    Some(&status),
                    &view(Some(deployment(ServerDeployState::ChangesPending)))
                ),
                ServerPrimaryAction::Stop
            );
        }
    }

    #[test]
    fn a_stopped_server_offers_the_step_its_deployment_needs() {
        let stopped = runtime(InstanceRuntimePhase::NotOwned, false);
        let action = |status| primary_action(Some(&stopped), &view(status));
        assert_eq!(action(None), ServerPrimaryAction::Wait);
        let unreadable = ServerDeployViewState {
            status_failed: true,
            ..Default::default()
        };
        assert_eq!(
            primary_action(Some(&stopped), &unreadable),
            ServerPrimaryAction::Deploy
        );
        assert_eq!(
            action(Some(deployment(ServerDeployState::NotDeployed))),
            ServerPrimaryAction::Deploy
        );
        assert_eq!(
            action(Some(deployment(ServerDeployState::ChangesPending))),
            ServerPrimaryAction::Deploy
        );
        let current = deployment(ServerDeployState::Current);
        assert_eq!(action(Some(current.clone())), ServerPrimaryAction::Start);
        let interrupted = ServerDeployStatus {
            recovery_required: true,
            ..current
        };
        assert_eq!(action(Some(interrupted)), ServerPrimaryAction::Recover);
    }

    #[test]
    fn an_exited_server_starts_only_after_verified_cleanup() {
        assert!(can_start(&runtime(InstanceRuntimePhase::Exited, true)));
        assert!(!can_start(&runtime(InstanceRuntimePhase::Exited, false)));
    }
}
