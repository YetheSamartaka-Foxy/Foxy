use foxy_supervisor::leases::InstallationLocks;

use super::{ServerDeployChange, ServerDeployState, ServerDeployStatus};
use crate::core::server::deployment_records::DeploymentRecordManifest;
use crate::core::server::{
    ContentBindingsDocument, ContentStageControl, ServerInstance, ServerInstanceId, ServerStore,
    ServerStoreError, engine_layout,
};

impl ServerStore {
    /// Compares saved intent with the active deployment from state documents only. Runtime files
    /// are not read, so this never proves their integrity.
    pub fn server_deploy_status(
        &self,
        id: &ServerInstanceId,
    ) -> Result<ServerDeployStatus, ServerStoreError> {
        if !self.capabilities().deployment_activation {
            return Err(ServerStoreError::UnsupportedGame);
        }
        self.validate_record_context()?;
        let control = ContentStageControl::default();
        let catalog = self.load()?;
        let instance = catalog
            .instances
            .iter()
            .find(|instance| &instance.id == id)
            .ok_or(ServerStoreError::NotFound)?;
        let installation = instance
            .installation_id
            .as_ref()
            .and_then(|id| catalog.installations.iter().find(|item| &item.id == id));
        let active = self
            .read_activation_state(id, &control)
            .map_err(super::plan::activation_error)?;
        let changes = match &active {
            Some((state, _)) => {
                let record = self.read_record(id, &state.deployment.record_id, &control)?;
                self.deployed_changes(instance, &record, &control)?
            }
            None => vec![ServerDeployChange::FirstDeployment],
        };
        let recovery_required = installation.is_some_and(|installation| {
            InstallationLocks::capture(&installation.directory)
                .and_then(|locks| locks.inspect_maintenance())
                .is_ok_and(|maintenance| maintenance.pending.is_some())
        });
        Ok(ServerDeployStatus {
            instance_id: id.clone(),
            instance_revision: instance.revision,
            state: match (&active, changes.is_empty()) {
                (None, _) => ServerDeployState::NotDeployed,
                (Some(_), false) => ServerDeployState::ChangesPending,
                (Some(_), true) => ServerDeployState::Current,
            },
            activation_generation: active.as_ref().map_or(0, |(state, _)| state.generation),
            changes,
            addon_profiles: self
                .read_content_bindings(id)?
                .0
                .map_or(0, |document| document.bindings.len()),
            engine_tested: installation
                .map(|installation| engine_layout::observe_tested_layout(installation).is_some()),
            recovery_required,
            integrity_verified: false,
        })
    }

    pub(super) fn deployed_changes(
        &self,
        instance: &ServerInstance,
        record: &DeploymentRecordManifest,
        control: &ContentStageControl,
    ) -> Result<Vec<ServerDeployChange>, ServerStoreError> {
        let mut changes = Vec::new();
        let (deployed, _, _) = self.read_verified_configuration_controlled(
            &instance.id,
            &record.configuration_revision,
            control,
        )?;
        if deployed.definition != instance.definition
            || deployed.configuration_import != instance.configuration_import
        {
            changes.push(ServerDeployChange::Settings);
        }
        if deployed.installation_id != instance.installation_id {
            changes.push(ServerDeployChange::Installation);
        }
        let (saved, _) = self.read_content_bindings(&instance.id)?;
        if !self.same_loadout(saved.as_ref(), &record.content_bindings)? {
            changes.push(ServerDeployChange::Addons);
        }
        Ok(changes)
    }

    fn same_loadout(
        &self,
        saved: Option<&ContentBindingsDocument>,
        deployed: &ContentBindingsDocument,
    ) -> Result<bool, ServerStoreError> {
        let Some(saved) = saved else {
            return Ok(deployed.bindings.is_empty());
        };
        if saved.bindings.len() != deployed.bindings.len() {
            return Ok(false);
        }
        let sources = self.content_sources()?.sources;
        Ok(saved
            .bindings
            .iter()
            .zip(&deployed.bindings)
            .all(|(saved, deployed)| {
                saved.binding == deployed.binding
                    && sources
                        .profiles
                        .iter()
                        .find(|profile| profile.name == saved.binding.source_id)
                        == Some(&deployed.profile)
                    && sources
                        .folders
                        .iter()
                        .find(|folder| folder.id == deployed.profile.folder_id)
                        == Some(&deployed.folder)
            }))
    }
}
