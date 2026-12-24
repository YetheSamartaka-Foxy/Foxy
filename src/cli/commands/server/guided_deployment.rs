use serde_json::json;

use super::instances::{capture, store_error, success};
use super::{CommandError, CommandSuccess};
use crate::cli::args::{CliArgs, ServerContextArgs, ServerDeployRunCommand};
use crate::core::server::{
    ActiveDeploymentEffect, ServerDeployFailure, ServerDeployPlan, ServerDeployProgress,
    ServerDeployState, ServerDeployStatus, ServerInstanceId, ServerStore, ServerStoreError,
    deploy_server, owner,
};

pub(super) fn run(
    cli: &CliArgs,
    context: ServerContextArgs,
    command: ServerDeployRunCommand,
) -> Result<CommandSuccess, CommandError> {
    let action = match &command {
        ServerDeployRunCommand::Status(_) => "server.deploy.run.status",
        ServerDeployRunCommand::Plan(_) => "server.deploy.run.plan",
        ServerDeployRunCommand::Apply(_) => "server.deploy.run.apply",
    };
    let context = capture(context, action)?;
    let (dry_run, yes) = (cli.dry_run, cli.yes);
    super::content_stage::controlled(cli, action, move |control| {
        let fail = |error: ServerStoreError| store_error(action, error);
        let store = ServerStore::new(context.clone()).map_err(fail)?;
        let id = |value: String| {
            ServerInstanceId::try_from(value)
                .map_err(|message| CommandError::validation(action, message))
        };
        match command {
            ServerDeployRunCommand::Status(args) => {
                let status = store.server_deploy_status(&id(args.id)?).map_err(fail)?;
                Ok(success(
                    action,
                    status_message(&status),
                    json!({"status":status,"database_opened":false,"writes_performed":false,"process_started":false}),
                ))
            }
            ServerDeployRunCommand::Plan(args) => {
                let plan = store
                    .plan_server_deploy(&id(args.id)?, &control)
                    .map_err(fail)?;
                Ok(success(
                    action,
                    plan_message(&plan),
                    json!({"plan":plan,"database_opened":false,"writes_performed":false,"process_started":false,"dry_run":dry_run}),
                ))
            }
            ServerDeployRunCommand::Apply(args) => {
                let plan = store
                    .plan_server_deploy(&id(args.id)?, &control)
                    .map_err(fail)?;
                if plan.fingerprint != args.expected_plan_fingerprint {
                    return Err(fail(ServerStoreError::StaleRevision));
                }
                if !plan.ready {
                    return Err(CommandError::validation(action, plan_message(&plan)));
                }
                if dry_run {
                    return Ok(success(
                        action,
                        "Deployment dry run verified the exact reviewed plan. No owner or files were created and nothing was activated.".into(),
                        json!({"plan":plan,"database_opened":false,"writes_performed":false,"process_started":false,"dry_run":true}),
                    ));
                }
                if !yes {
                    return Err(CommandError::validation(
                        action,
                        "Deploying a server requires --yes after reviewing the plan",
                    ));
                }
                let mut foreground = owner::start_or_attach(&context).map_err(|error| {
                    CommandError::operation(
                        action,
                        format!("Cannot attach to the game-space owner: {error}"),
                    )
                })?;
                let result = deploy_server(
                    &store,
                    &foreground.attachment,
                    plan,
                    false,
                    &ServerDeployProgress::default(),
                    &control,
                );
                let stop_result = if foreground.is_owned() {
                    foreground.stop().err()
                } else {
                    None
                };
                let outcome = result.map_err(|failure| failure_error(action, &failure))?;
                if let Some(error) = stop_result {
                    return Err(CommandError::operation(
                        action,
                        format!(
                            "The deployment is active as record {}; foreground owner cleanup failed: {error}. Inspect owner status before retrying.",
                            outcome.prepared.record_id
                        ),
                    ));
                }
                Ok(success(
                    action,
                    format!(
                        "Deployed record {}; activation {}; generation {:?}. No server was started. Use server instance start-plan and start to run it.",
                        outcome.prepared.record_id,
                        outcome.activation.status,
                        outcome.activation.activation_generation
                    ),
                    json!({"outcome":outcome,"database_opened":false,"writes_performed":true,"process_started":false,"dry_run":false}),
                ))
            }
        }
    })
}

fn status_message(status: &ServerDeployStatus) -> String {
    let state = match status.state {
        ServerDeployState::NotDeployed => "The server is not deployed",
        ServerDeployState::ChangesPending => "Saved changes are not deployed",
        ServerDeployState::Current => "The saved settings are deployed",
    };
    format!(
        "{state}; activation generation {}; recovery required {}. File integrity was not checked and no files were written.",
        status.activation_generation, status.recovery_required
    )
}

fn plan_message(plan: &ServerDeployPlan) -> String {
    let issues = |issues: &[crate::core::server::ServerDeployIssue]| {
        issues
            .iter()
            .map(|issue| match &issue.detail {
                Some(detail) => format!("[{}] {} {detail}", issue.code, issue.message),
                None => format!("[{}] {}", issue.code, issue.message),
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut message = if plan.ready {
        format!(
            "Deployment review {}; {} files / {} bytes, {} bytes copied in total. Plan only; no files were written and no process was started.",
            plan.fingerprint, plan.files, plan.bytes, plan.copy_bytes
        )
    } else {
        format!(
            "This server cannot be deployed yet. Resolve these problems:\n{}",
            issues(&plan.blockers)
        )
    };
    if !plan.notices.is_empty() {
        message.push('\n');
        message.push_str(&issues(&plan.notices));
    }
    message
}

fn failure_error(action: &str, failure: &ServerDeployFailure) -> CommandError {
    let mut error = store_error(action, failure.error.clone());
    let effect = match failure.active_deployment {
        ActiveDeploymentEffect::Unchanged => "The active deployment was not changed.",
        ActiveDeploymentEffect::Unconfirmed => {
            "The activation was not confirmed. Inspect server deploy activation status and recovery-plan before submitting another operation."
        }
    };
    error.message = format!(
        "Deployment stopped at step {}: {} {effect}",
        failure.step.as_str(),
        error.message
    );
    if failure.active_deployment == ActiveDeploymentEffect::Unconfirmed {
        error.code = crate::cli::exit_codes::OPERATION_FAILED;
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::exit_codes;
    use crate::core::server::ServerDeployStep;

    #[test]
    fn failures_keep_exit_codes_and_state_the_effect_on_the_active_deployment() {
        let stale = ServerDeployFailure {
            step: ServerDeployStep::Loadout,
            error: ServerStoreError::StaleRevision,
            active_deployment: ActiveDeploymentEffect::Unchanged,
        };
        let error = failure_error("server.deploy.run.apply", &stale);
        assert_eq!(error.code, exit_codes::VALIDATION_ERROR);
        assert!(error.message.contains("step loadout"), "{}", error.message);
        assert!(error.message.contains("was not changed"));

        let unconfirmed = ServerDeployFailure {
            step: ServerDeployStep::Activation,
            error: ServerStoreError::Invalid("owner disconnected".into()),
            active_deployment: ActiveDeploymentEffect::Unconfirmed,
        };
        let error = failure_error("server.deploy.run.apply", &unconfirmed);
        assert_eq!(error.code, exit_codes::OPERATION_FAILED);
        assert!(error.message.contains("recovery-plan"));
    }
}
