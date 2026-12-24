use foxy_supervisor::leases::InstallationLocks;

use super::{
    CONTENT_COPIES, ServerDeployAddonProfile, ServerDeployArea, ServerDeployChange,
    ServerDeployInstallation, ServerDeployIssue, ServerDeployPlan, ServerLoadoutAction,
};
use crate::core::server::deployment_activation::arma_engine_version;
use crate::core::server::{
    ContentPlanRequest, ContentStageControl, ContentStagePhase, ServerDefinition,
    ServerInstallation, ServerInstance, ServerInstanceId, ServerPlatform, ServerStore,
    ServerStoreError, configuration, deployment_composition, engine_layout,
};

pub(super) use crate::core::server::deployment_activation::activation_error;

#[derive(Default)]
struct Issues(Vec<ServerDeployIssue>);

impl Issues {
    fn add(&mut self, code: &'static str, area: ServerDeployArea, message: &'static str) {
        self.detailed(code, area, message, None);
    }

    fn detailed(
        &mut self,
        code: &'static str,
        area: ServerDeployArea,
        message: &'static str,
        detail: Option<String>,
    ) {
        let issue = ServerDeployIssue {
            code,
            area,
            message,
            detail,
        };
        if !self.0.contains(&issue) {
            self.0.push(issue);
        }
    }

    fn blocks(&self, area: ServerDeployArea) -> bool {
        self.0.iter().any(|issue| issue.area == area)
    }
}

impl ServerStore {
    /// Reviews everything one deployment would do. Addon files are listed, not hashed.
    pub fn plan_server_deploy(
        &self,
        id: &ServerInstanceId,
        control: &ContentStageControl,
    ) -> Result<ServerDeployPlan, ServerStoreError> {
        let result = self.review_server_deploy(id, control);
        control.finish(&result);
        result
    }

    pub(super) fn review_server_deploy(
        &self,
        id: &ServerInstanceId,
        control: &ContentStageControl,
    ) -> Result<ServerDeployPlan, ServerStoreError> {
        let capabilities = self.capabilities();
        if !capabilities.deployment_activation
            || !capabilities.deployment_preparation
            || !capabilities.content_staging
        {
            return Err(ServerStoreError::UnsupportedGame);
        }
        self.validate_record_context()?;
        control.checkpoint()?;
        control.start_phase(ContentStagePhase::Preparing, 0, 0);
        let (catalog, catalog_hash, _) = self.read()?;
        let instance = catalog
            .instances
            .iter()
            .find(|instance| &instance.id == id)
            .ok_or(ServerStoreError::NotFound)?
            .clone();
        let preview = configuration::render(&instance)?;
        let configuration_revision = format!("config_{}", preview.fingerprint);
        let (configurations, configuration_hash) =
            self.read_configuration_state_controlled(id, control)?;
        let (selection, selection_fingerprint) = self.read_record_state(id, control)?;
        let active = self
            .read_activation_state(id, control)
            .map_err(activation_error)?;

        let mut issues = Issues::default();
        let mut notices = Issues::default();
        if self.require_no_server_restore(id).is_err() {
            issues.add(
                "restore_pending",
                ServerDeployArea::Backups,
                "A server restore did not finish. Review its rollback before you deploy.",
            );
        }
        let installation = instance.installation_id.as_ref().and_then(|id| {
            catalog
                .installations
                .iter()
                .find(|installation| &installation.id == id)
        });
        let installation_review =
            self.review_deploy_installation(&instance, installation, &mut issues);

        let sources = self.content_sources()?;
        let saved = self.content_bindings(id)?;
        let mut selected = Vec::new();
        let mut addons = Vec::new();
        for item in saved
            .document
            .iter()
            .flat_map(|document| &document.bindings)
        {
            let profile = sources
                .sources
                .profiles
                .iter()
                .find(|profile| profile.name == item.binding.source_id);
            let folder = profile.and_then(|profile| {
                sources
                    .sources
                    .folders
                    .iter()
                    .find(|folder| folder.id == profile.folder_id)
            });
            let (Some(profile), Some(folder)) = (profile, folder) else {
                issues.detailed(
                    "addon_profile_missing",
                    ServerDeployArea::Addons,
                    "An addon profile used by this server no longer exists. Remove it from the server addons or create it again.",
                    Some(item.binding.source_id.clone()),
                );
                continue;
            };
            let changed = profile != &item.profile || folder != &item.folder;
            if changed {
                notices.detailed(
                    "addon_profile_changed",
                    ServerDeployArea::Addons,
                    "An addon profile changed since this server's addons were saved. The current profile will be deployed.",
                    Some(profile.name.clone()),
                );
            }
            addons.push(ServerDeployAddonProfile {
                name: profile.name.clone(),
                role: item.binding.role,
                order: item.binding.order,
                addons: if profile.addons.is_empty() {
                    folder
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .into_iter()
                        .collect()
                } else {
                    profile.addons.clone()
                },
                changed_since_saved: changed,
            });
            selected.push(item.binding.clone());
        }
        let loadout = if saved.document.is_none() {
            ServerLoadoutAction::CreateEmpty
        } else if saved.review_current {
            ServerLoadoutAction::Keep
        } else {
            ServerLoadoutAction::Confirm
        };
        let mut bindings = None;
        let mut document = None;
        let mut downloaded = None;
        if !issues.blocks(ServerDeployArea::Addons) {
            let request = ContentPlanRequest {
                instance_id: id.clone(),
                expected_instance_revision: instance.revision,
                expected_catalog_revision: catalog.revision,
                content_sources_fingerprint: sources.fingerprint.clone(),
                bindings: selected,
            };
            let preview = if loadout == ServerLoadoutAction::Keep {
                document = saved.document.clone();
                self.plan_content(request)?
            } else {
                let plan = self.plan_content_bindings(request, saved.fingerprint.as_deref())?;
                document = Some(plan.document.clone());
                let preview = plan.preview.clone();
                bindings = Some(plan);
                preview
            };
            for blocker in &preview.blockers {
                if blocker.code == "content_acquisition_required" {
                    downloaded = self.downloaded_stage(id, &instance, &saved, control)?;
                    if downloaded.is_none() {
                        issues.add(
                            blocker.code,
                            ServerDeployArea::Downloads,
                            "Download the addons for this server first. Saving the server or its addons afterwards means downloading again.",
                        );
                    }
                } else if let Some(message) = addon_blocker(blocker.code) {
                    issues.add(blocker.code, ServerDeployArea::Addons, message);
                }
            }
        }

        let missions = self.review_deploy_scenario(&instance, &mut issues, control)?;
        let reforger_addons = self.review_reforger_addons(&instance, &mut issues)?;
        let mut inventory = None;
        let mut downloaded_stage = None;
        if let Some((stage_id, listed)) = downloaded {
            review_artifacts(&instance, &listed.entries, &mut issues);
            downloaded_stage = Some(stage_id);
            inventory = Some(listed);
        } else if let Some(document) = &document
            && !issues.blocks(ServerDeployArea::Addons)
            && !issues.blocks(ServerDeployArea::Downloads)
            && !issues.blocks(ServerDeployArea::ReforgerAddons)
            && !issues.blocks(ServerDeployArea::Missions)
            && !issues.blocks(ServerDeployArea::Scenario)
        {
            match self.stage_source_inventory(
                id,
                document,
                &missions,
                reforger_addons.as_ref(),
                control,
            ) {
                Ok(listed) => {
                    review_artifacts(&instance, &listed.entries, &mut issues);
                    inventory = Some(listed);
                }
                Err(error @ (ServerStoreError::Cancelled | ServerStoreError::StaleRevision)) => {
                    return Err(error);
                }
                Err(error) => issues.detailed(
                    "addon_files_unreadable",
                    ServerDeployArea::Addons,
                    "The selected addon files can't be used for a deployment.",
                    Some(error.to_string()),
                ),
            }
        }

        let mut changes = Vec::new();
        match &active {
            None => changes.push(ServerDeployChange::FirstDeployment),
            Some((state, _)) => {
                let record = self.read_record(id, &state.deployment.record_id, control)?;
                changes = self.deployed_changes(&instance, &record, control)?;
                if let Some(inventory) = &inventory
                    && !changes.contains(&ServerDeployChange::Addons)
                    && !self
                        .read_stage_manifest(id, &record.content_stage_id, control)
                        .is_ok_and(|stage| inventory.matches(&stage.entries))
                {
                    changes.push(ServerDeployChange::AddonFiles);
                }
            }
        }

        let (files, bytes) = inventory
            .as_ref()
            .map_or((0, 0), |inventory| (inventory.files, inventory.bytes));
        let copy_bytes = bytes.saturating_mul(CONTENT_COPIES);
        if copy_bytes > 0
            && fs4::available_space(self.context().space_dir())
                .is_ok_and(|available| available < copy_bytes)
        {
            notices.add(
                "low_disk_space",
                ServerDeployArea::Runtime,
                "The disk that holds Foxy's data may not have room for the new copies of the addon files.",
            );
        }
        if self.read()?.1 != catalog_hash
            || self.content_sources()?.fingerprint != sources.fingerprint
            || self.read_content_bindings(id)?.1 != saved.fingerprint
        {
            return Err(ServerStoreError::StaleRevision);
        }
        control.checkpoint()?;
        let mut plan = ServerDeployPlan {
            context: self.context().clone(),
            inventory,
            bindings,
            downloaded_stage,
            saved_bindings_fingerprint: saved.fingerprint,
            instance_id: id.clone(),
            display_name: instance.display_name.clone(),
            instance_revision: instance.revision,
            catalog_revision: catalog.revision,
            commits_configuration: configurations.active.as_deref()
                != Some(configuration_revision.as_str()),
            configuration_revision,
            configuration_generation: configurations.generation,
            selection_generation: selection.generation,
            activation_generation: active.as_ref().map_or(0, |(state, _)| state.generation),
            changes,
            loadout,
            addons,
            missions: mission_names(&instance.definition),
            scenario: match &instance.definition {
                ServerDefinition::Reforger(settings) => settings.scenario_id.clone(),
                ServerDefinition::Arma3(_) => None,
            },
            installation: installation_review,
            files,
            bytes,
            copy_bytes,
            ready: issues.0.is_empty(),
            blockers: issues.0,
            notices: Vec::new(),
            fingerprint: String::new(),
            writes_performed: false,
            process_started: false,
        };
        // Free space changes between reviews, so notices stay outside the reviewed identity.
        let identity = serde_json::to_vec(&(
            &plan,
            self.context().space_id(),
            catalog_hash.map(|hash| hash.to_hex().to_string()),
            configuration_hash.map(|hash| hash.to_hex().to_string()),
            &sources.fingerprint,
            &plan.saved_bindings_fingerprint,
            &selection_fingerprint,
            active.as_ref().map(|(_, fingerprint)| fingerprint),
            plan.inventory
                .as_ref()
                .map(|inventory| &inventory.fingerprint),
            &reforger_addons,
        ))
        .map_err(|_| ServerStoreError::Corrupt)?;
        plan.fingerprint = blake3::hash(&identity).to_hex().to_string();
        plan.notices = notices.0;
        Ok(plan)
    }

    fn review_deploy_installation(
        &self,
        instance: &ServerInstance,
        installation: Option<&ServerInstallation>,
        issues: &mut Issues,
    ) -> Option<ServerDeployInstallation> {
        let Some(installation) = installation else {
            issues.add(
                "installation_missing",
                ServerDeployArea::Installation,
                "Link a dedicated server installation to this server.",
            );
            return None;
        };
        if self.check_installation_root(installation).is_err() || installation.verify().is_err() {
            issues.add(
                "installation_changed",
                ServerDeployArea::Installation,
                "The dedicated server files changed or can't be read. Inspect the installation again and link it.",
            );
        }
        let layout = engine_layout::observe_tested_layout(installation);
        match &layout {
            None => issues.add(
                "engine_build_untested",
                ServerDeployArea::Installation,
                "Foxy hasn't been tested with this dedicated server build, so it can't be deployed yet. Install a tested build or wait for a Foxy update.",
            ),
            Some(layout) => {
                if let ServerDefinition::Arma3(arma) = &instance.definition
                    && let Some(version) = arma_engine_version(layout)
                    && let Err(error) = arma.validate_engine_version(version)
                {
                    issues.detailed(
                        "setting_unsupported",
                        ServerDeployArea::Settings,
                        "A server setting isn't supported by this dedicated server version.",
                        Some(error),
                    );
                }
            }
        }
        if ServerPlatform::current().ok() != Some(installation.platform) {
            issues.add(
                "installation_platform",
                ServerDeployArea::Installation,
                "This dedicated server is built for a different operating system.",
            );
        }
        match InstallationLocks::capture(&installation.directory).and_then(|locks| {
            Ok((
                locks.inspect_maintenance()?.pending.is_some(),
                !locks.inspect_consumers()?.is_empty(),
            ))
        }) {
            Err(_) => issues.add(
                "installation_unverified",
                ServerDeployArea::Recovery,
                "Foxy couldn't check whether this installation is in use.",
            ),
            Ok((pending, in_use)) => {
                if pending {
                    issues.add(
                        "recovery_required",
                        ServerDeployArea::Recovery,
                        "An earlier deployment or update did not finish. Review its recovery first.",
                    );
                }
                if in_use {
                    issues.add(
                        "installation_in_use",
                        ServerDeployArea::Runtime,
                        "A server is using this installation. Stop it, or review recovery if it is no longer running.",
                    );
                }
            }
        }
        Some(ServerDeployInstallation {
            directory: installation.directory.clone(),
            tested_version: layout.map(|layout| layout.tested_runtime_version),
        })
    }

    fn review_deploy_scenario(
        &self,
        instance: &ServerInstance,
        issues: &mut Issues,
        control: &ContentStageControl,
    ) -> Result<Vec<crate::core::server::Arma3MissionSource>, ServerStoreError> {
        match &instance.definition {
            ServerDefinition::Arma3(arma) => {
                if !arma.mission_cycle.iter().any(|mission| mission.enabled) {
                    issues.add(
                        "mission_missing",
                        ServerDeployArea::Missions,
                        "Add at least one enabled mission.",
                    );
                    return Ok(Vec::new());
                }
                match self.selected_library_missions(&instance.id, control) {
                    Ok(missions) => Ok(missions),
                    Err(ServerStoreError::Cancelled) => Err(ServerStoreError::Cancelled),
                    Err(_) => {
                        issues.add(
                            "mission_library_changed",
                            ServerDeployArea::Missions,
                            "A selected library mission is missing or damaged. Import it again and select it.",
                        );
                        Ok(Vec::new())
                    }
                }
            }
            ServerDefinition::Reforger(settings) => {
                if settings.scenario_id.is_none() {
                    issues.add(
                        "scenario_missing",
                        ServerDeployArea::Scenario,
                        "Choose a scenario.",
                    );
                }
                Ok(Vec::new())
            }
        }
    }

    fn review_reforger_addons(
        &self,
        instance: &ServerInstance,
        issues: &mut Issues,
    ) -> Result<Option<crate::core::server::ReforgerAddonLock>, ServerStoreError> {
        let ServerDefinition::Reforger(settings) = &instance.definition else {
            return Ok(None);
        };
        let lock = self.selected_reforger_addon_lock(&instance.id)?;
        match &lock {
            None if !settings.addons.is_empty() => issues.add(
                "reforger_addons_missing",
                ServerDeployArea::ReforgerAddons,
                "Download and review the Reforger addons for this server.",
            ),
            Some(lock)
                if settings.scenario_id.is_some()
                    && self.check_reforger_lock_intent(&instance.id, lock).is_err() =>
            {
                issues.add(
                    "reforger_addons_changed",
                    ServerDeployArea::ReforgerAddons,
                    "The Reforger addon list or scenario changed. Download and review the addons again.",
                );
            }
            _ => {}
        }
        Ok(lock)
    }
}

fn mission_names(definition: &ServerDefinition) -> Vec<String> {
    match definition {
        ServerDefinition::Arma3(arma) => arma
            .mission_cycle
            .iter()
            .filter(|mission| mission.enabled)
            .map(|mission| mission.template.clone())
            .collect(),
        ServerDefinition::Reforger(_) => Vec::new(),
    }
}

fn addon_blocker(code: &str) -> Option<&'static str> {
    Some(match code {
        "content_source_missing" => {
            "An addon folder is missing. Restore it or update the addon profile."
        }
        "content_source_unsafe" => {
            "An addon folder is a link or can't be read. Use an ordinary folder."
        }
        "destination_collision" => {
            "Two selected addon profiles contain the same addon folder name. Remove one of them."
        }
        "content_source_installation_overlap" | "installation_overlap" => {
            "Addon folders must be outside the dedicated server installation."
        }
        "content_source_destination_overlap" => {
            "Addon folders must be outside Foxy's server storage."
        }
        "invalid_addon_basename" => "An addon folder name can't be used on every platform.",
        _ => return None,
    })
}

fn review_artifacts(
    instance: &ServerInstance,
    entries: &[crate::core::server::content_staging::StageEntry],
    issues: &mut Issues,
) {
    let evidence = deployment_composition::inspect_artifacts(&instance.definition, entries);
    let trusted_keys = matches!(&instance.definition, ServerDefinition::Arma3(arma)
        if arma.key_trust.as_ref().is_some_and(|trust|
            trust.instance_id == instance.id && trust.validate().is_ok()));
    for issue in &evidence.issues {
        let (area, message) = match issue.code {
            "mission_missing" => (
                ServerDeployArea::Missions,
                "A selected mission isn't in the mission library or in the selected addons.",
            ),
            "mission_conflicting_bytes" => (
                ServerDeployArea::Missions,
                "Two different files provide the same mission.",
            ),
            "mission_transfer_limit" => (
                ServerDeployArea::Missions,
                "A mission is larger than players can download from this server.",
            ),
            "addon_mission_class_unverified" => (
                ServerDeployArea::Missions,
                "Missions packed inside an addon can't be deployed yet. Import the mission file instead.",
            ),
            "flattened_key_collision" if trusted_keys => continue,
            "flattened_key_collision" => (
                ServerDeployArea::Keys,
                "Different server keys share one file name. Review the trusted keys.",
            ),
            _ => (
                ServerDeployArea::Addons,
                "The selected addons contain too many files to review.",
            ),
        };
        issues.add(issue.code, area, message);
    }
}
