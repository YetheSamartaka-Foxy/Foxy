use foxy_supervisor::control::Operation;

use super::{
    ActiveDeploymentEffect, PreparedServerDeploy, ServerDeployFailure, ServerDeployOutcome,
    ServerDeployPlan, ServerDeployProgress, ServerDeployStep,
};
use crate::core::server::owner::{Attachment, permit};
use crate::core::server::{
    ContentStageControl, DeploymentCompositionRequest, DeploymentOperationOutcome,
    RuntimeOperationOutcome, ServerInstanceId, ServerStore, ServerStoreError,
};

/// Runs one reviewed deployment through the game-space owner. Every step keeps its own review and
/// revision guards; this only orders them.
pub(crate) fn deploy_server(
    store: &ServerStore,
    owner: &Attachment,
    plan: ServerDeployPlan,
    start: bool,
    progress: &ServerDeployProgress,
    control: &ContentStageControl,
) -> Result<ServerDeployOutcome, ServerDeployFailure> {
    control.defer_terminal();
    let result = run(store, owner, plan, start, progress, control);
    control.finish_operation(
        &result
            .as_ref()
            .map(|_| ())
            .map_err(|failure| failure.error.clone()),
    );
    result
}

fn run(
    store: &ServerStore,
    owner: &Attachment,
    plan: ServerDeployPlan,
    start: bool,
    progress: &ServerDeployProgress,
    control: &ContentStageControl,
) -> Result<ServerDeployOutcome, ServerDeployFailure> {
    let unchanged = |error| ServerDeployFailure {
        step: progress.step(),
        error,
        active_deployment: ActiveDeploymentEffect::Unchanged,
    };
    let id = plan.instance_id.clone();
    let activation_generation = plan.activation_generation;
    let prepared = {
        // The owner needs this authority for the activation, so it is released before submission.
        let _permit = permit(store.context())
            .map_err(|error| {
                unchanged(if error.kind() == std::io::ErrorKind::WouldBlock {
                    ServerStoreError::Invalid(
                        "Another server metadata operation is running. Wait for it to finish and retry."
                            .into(),
                    )
                } else {
                    ServerStoreError::Ownership
                })
            })?
            .ok_or_else(|| unchanged(ServerStoreError::Ownership))?;
        store
            .prepare_server_deploy(plan, progress, control)
            .map_err(unchanged)?
    };
    progress.enter(ServerDeployStep::Activation);
    let activation = activate(
        store,
        owner,
        &id,
        &prepared,
        activation_generation,
        progress,
        control,
    )?;
    let mut outcome = ServerDeployOutcome {
        instance_id: id,
        prepared,
        activation,
        start: None,
        start_error: None,
    };
    if start {
        progress.enter(ServerDeployStep::Start);
        match start_server(store, owner, &outcome.instance_id, control) {
            Ok(started) => outcome.start = Some(Box::new(started)),
            Err(error) => outcome.start_error = Some(error.to_string()),
        }
    }
    Ok(outcome)
}

fn activate(
    store: &ServerStore,
    owner: &Attachment,
    id: &ServerInstanceId,
    prepared: &PreparedServerDeploy,
    activation_generation: u64,
    progress: &ServerDeployProgress,
    control: &ContentStageControl,
) -> Result<DeploymentOperationOutcome, ServerDeployFailure> {
    let failure = |error, active_deployment| ServerDeployFailure {
        step: progress.step(),
        error,
        active_deployment,
    };
    let review = store
        .plan_deployment_activation(
            id,
            &prepared.preparation_id,
            prepared.selection_generation,
            activation_generation,
            control,
        )
        .map_err(|error| failure(error, ActiveDeploymentEffect::Unchanged))?;
    control
        .checkpoint()
        .map_err(|error| failure(error, ActiveDeploymentEffect::Unchanged))?;
    let outcome = owner
        .run_deployment(
            Operation::ActivateDeployment {
                instance_id: id.as_str().into(),
                preparation_id: review.preparation_id,
                expected_selection_generation: review.expected_selection_generation,
                expected_activation_generation: review.expected_activation_generation,
                review_fingerprint: review.fingerprint,
            },
            control,
        )
        .map_err(|error| {
            failure(
                if error.kind() == std::io::ErrorKind::Interrupted {
                    ServerStoreError::DeploymentCancelled
                } else {
                    ServerStoreError::Invalid(error.to_string())
                },
                ActiveDeploymentEffect::Unconfirmed,
            )
        })?;
    if outcome.journal_pending || outcome.intent_pending || !outcome.runtime_verified {
        return Err(failure(
            ServerStoreError::Invalid(format!(
                "The owner reported the deployment as {}.",
                outcome.status
            )),
            ActiveDeploymentEffect::Unconfirmed,
        ));
    }
    Ok(outcome)
}

/// Plans and starts the active deployment in one operation. Saved changes are not deployed.
pub(crate) fn start_server(
    store: &ServerStore,
    owner: &Attachment,
    id: &ServerInstanceId,
    control: &ContentStageControl,
) -> Result<RuntimeOperationOutcome, ServerStoreError> {
    let plan = store.plan_instance_start(id, control)?;
    owner
        .run_instance(
            Operation::StartInstance {
                instance_id: plan.instance_id.as_str().into(),
                expected_activation_generation: plan.activation_generation,
                review_fingerprint: plan.fingerprint,
            },
            control,
        )
        .map_err(|error| ServerStoreError::Invalid(error.to_string()))
}

/// Reviews the active deployment and restarts the exact observed run with it.
pub(crate) fn restart_server(
    store: &ServerStore,
    owner: &Attachment,
    id: &ServerInstanceId,
    expected_run_generation: u64,
    timeout_ms: u32,
    control: &ContentStageControl,
) -> Result<RuntimeOperationOutcome, ServerStoreError> {
    let plan = store.plan_instance_start(id, control)?;
    owner
        .run_instance(
            Operation::RestartInstance {
                instance_id: plan.instance_id.as_str().into(),
                expected_run_generation,
                expected_activation_generation: plan.activation_generation,
                review_fingerprint: plan.fingerprint,
                force: false,
                timeout_ms,
            },
            control,
        )
        .map_err(|error| ServerStoreError::Invalid(error.to_string()))
}

impl ServerStore {
    pub(super) fn prepare_server_deploy(
        &self,
        plan: ServerDeployPlan,
        progress: &ServerDeployProgress,
        control: &ContentStageControl,
    ) -> Result<PreparedServerDeploy, ServerStoreError> {
        progress.enter(ServerDeployStep::Review);
        if !plan.ready || !plan.blockers.is_empty() {
            return Err(ServerStoreError::Invalid(
                "Resolve the listed problems before you deploy this server.".into(),
            ));
        }
        self.run_deploy_steps(plan, progress, control)
    }

    pub(super) fn run_deploy_steps(
        &self,
        plan: ServerDeployPlan,
        progress: &ServerDeployProgress,
        control: &ContentStageControl,
    ) -> Result<PreparedServerDeploy, ServerStoreError> {
        let id = plan.instance_id.clone();
        let current = self.review_server_deploy(&id, control)?;
        if plan.context != *self.context() || current.fingerprint != plan.fingerprint {
            return Err(ServerStoreError::StaleRevision);
        }

        progress.enter(ServerDeployStep::Loadout);
        control.checkpoint()?;
        let bindings_fingerprint = match current.bindings {
            Some(bindings) => self.apply_content_bindings(bindings)?.fingerprint,
            None => current.saved_bindings_fingerprint,
        }
        .ok_or(ServerStoreError::Corrupt)?;

        progress.enter(ServerDeployStep::Configuration);
        control.checkpoint()?;
        let configuration_generation = if current.commits_configuration {
            let commit = self.plan_configuration_commit(&id)?;
            if commit.revision_id != current.configuration_revision
                || commit.expected_generation != current.configuration_generation
            {
                return Err(ServerStoreError::StaleRevision);
            }
            self.apply_configuration_commit(commit)?.generation
        } else {
            current.configuration_generation
        };

        progress.enter(ServerDeployStep::Content);
        let inventory = current.inventory.ok_or(ServerStoreError::Corrupt)?;
        let stage_id = match current.downloaded_stage {
            Some(stage_id) => stage_id,
            None => {
                let stage = self.plan_content_stage(&id, &bindings_fingerprint, control)?;
                if !inventory.matches(&stage.manifest.entries) {
                    return Err(ServerStoreError::StaleRevision);
                }
                self.apply_content_stage(stage, control)?.stage_id
            }
        };

        progress.enter(ServerDeployStep::Record);
        let record = self.plan_deployment_record(
            DeploymentCompositionRequest {
                instance_id: id.clone(),
                stage_id: Some(stage_id),
                expected_revision: Some(current.instance_revision),
                expected_configuration_generation: Some(configuration_generation),
            },
            Some(current.selection_generation),
            control,
        )?;
        let commit = self.apply_deployment_record(record, control)?;

        progress.enter(ServerDeployStep::Preparation);
        let preparation =
            self.plan_deployment_preparation(&id, commit.state.generation, control)?;
        let report = self.apply_deployment_preparation(preparation, control)?;
        control.checkpoint()?;
        Ok(PreparedServerDeploy {
            record_id: report.manifest.record_id,
            preparation_id: report.preparation_id,
            selection_generation: commit.state.generation,
        })
    }
}
