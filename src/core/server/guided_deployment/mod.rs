mod apply;
mod plan;
mod status;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::Serialize;

use super::content_staging::StageSourceInventory;
use super::{
    ContentBindingsPlan, DeploymentOperationOutcome, RuntimeOperationOutcome, ServerAddonRole,
    ServerContext, ServerInstanceId, ServerStoreError,
};

pub(crate) use apply::{deploy_server, restart_server, start_server};

/// Stage, preparation and native runtime each keep their own verified copy.
pub const CONTENT_COPIES: u64 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum ServerDeployStep {
    #[default]
    Review,
    Loadout,
    Configuration,
    Content,
    Record,
    Preparation,
    Activation,
    Start,
}

impl ServerDeployStep {
    pub const ALL: [Self; 8] = [
        Self::Review,
        Self::Loadout,
        Self::Configuration,
        Self::Content,
        Self::Record,
        Self::Preparation,
        Self::Activation,
        Self::Start,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Loadout => "loadout",
            Self::Configuration => "configuration",
            Self::Content => "content",
            Self::Record => "record",
            Self::Preparation => "preparation",
            Self::Activation => "activation",
            Self::Start => "start",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ServerDeployProgress(Arc<AtomicU8>);

impl ServerDeployProgress {
    pub fn step(&self) -> ServerDeployStep {
        ServerDeployStep::ALL
            .get(usize::from(self.0.load(Ordering::Acquire)))
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn enter(&self, step: ServerDeployStep) {
        self.0.store(step as u8, Ordering::Release);
    }
}

/// Names the part of the workspace that resolves a blocker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerDeployArea {
    Installation,
    Missions,
    Scenario,
    Settings,
    Addons,
    Downloads,
    ReforgerAddons,
    Keys,
    Runtime,
    Recovery,
    Backups,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServerDeployIssue {
    pub code: &'static str,
    pub area: ServerDeployArea,
    pub message: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerDeployChange {
    FirstDeployment,
    Settings,
    Installation,
    Addons,
    AddonFiles,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerLoadoutAction {
    Keep,
    Confirm,
    CreateEmpty,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServerDeployAddonProfile {
    pub name: String,
    pub role: ServerAddonRole,
    pub order: u32,
    pub addons: Vec<String>,
    pub changed_since_saved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServerDeployInstallation {
    pub directory: PathBuf,
    pub tested_version: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerDeployPlan {
    #[serde(skip)]
    context: ServerContext,
    #[serde(skip)]
    inventory: Option<StageSourceInventory>,
    #[serde(skip)]
    bindings: Option<ContentBindingsPlan>,
    pub downloaded_stage: Option<String>,
    #[serde(skip)]
    saved_bindings_fingerprint: Option<String>,
    pub instance_id: ServerInstanceId,
    pub display_name: String,
    pub instance_revision: u64,
    pub catalog_revision: u64,
    pub configuration_revision: String,
    pub configuration_generation: u64,
    pub commits_configuration: bool,
    pub selection_generation: u64,
    pub activation_generation: u64,
    pub changes: Vec<ServerDeployChange>,
    pub loadout: ServerLoadoutAction,
    pub addons: Vec<ServerDeployAddonProfile>,
    pub missions: Vec<String>,
    pub scenario: Option<String>,
    pub installation: Option<ServerDeployInstallation>,
    pub files: u64,
    pub bytes: u64,
    pub copy_bytes: u64,
    pub blockers: Vec<ServerDeployIssue>,
    pub notices: Vec<ServerDeployIssue>,
    pub ready: bool,
    pub fingerprint: String,
    pub writes_performed: bool,
    pub process_started: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct PreparedServerDeploy {
    pub record_id: String,
    pub preparation_id: String,
    pub selection_generation: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerDeployOutcome {
    pub instance_id: ServerInstanceId,
    pub prepared: PreparedServerDeploy,
    pub activation: DeploymentOperationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Box<RuntimeOperationOutcome>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveDeploymentEffect {
    Unchanged,
    /// The owner accepted the activation request but did not confirm how it ended.
    Unconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerDeployFailure {
    pub step: ServerDeployStep,
    pub error: ServerStoreError,
    pub active_deployment: ActiveDeploymentEffect,
}

impl ServerDeployFailure {
    pub fn cancelled(&self) -> bool {
        matches!(
            self.error,
            ServerStoreError::Cancelled
                | ServerStoreError::ReviewCancelled
                | ServerStoreError::RecordCancelled
                | ServerStoreError::PreparationCancelled
                | ServerStoreError::DeploymentCancelled
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerDeployState {
    NotDeployed,
    ChangesPending,
    Current,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ServerDeployStatus {
    pub instance_id: ServerInstanceId,
    pub instance_revision: u64,
    pub state: ServerDeployState,
    pub activation_generation: u64,
    pub changes: Vec<ServerDeployChange>,
    pub addon_profiles: usize,
    pub engine_tested: Option<bool>,
    pub recovery_required: bool,
    pub integrity_verified: bool,
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests;
