use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use foxy_supervisor::leases::InstallationLocks;
use foxy_supervisor::session::SessionIdentity;

use super::{
    PreparedServerDeploy, ServerDeployArea, ServerDeployChange, ServerDeployPlan,
    ServerDeployProgress, ServerDeployState, ServerDeployStep, ServerLoadoutAction,
};
use crate::core::server::activation::ActivationRequest;
use crate::core::server::content_sources::AddonSupply;
use crate::core::server::content_staging::{
    StageRepositoryAddon, StageRepositorySnapshot, StageSource,
};
use crate::core::server::deployment_records::tests::{Fixture, claim, fixture, release};
use crate::core::server::{
    ContentPlanRequest, ContentStageControl, ContentStagePhase, DraftChange, ServerAddonBinding,
    ServerAddonRole, ServerDefinition, ServerInstance, ServerStoreError,
};

const CLAIM_TEST: &str = "FOXY_GUIDED_DEPLOYMENT_CLAIM_TEST";

fn run_isolated(name: &str) -> bool {
    if std::env::var(CLAIM_TEST).as_deref() == Ok(name) {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("core::server::guided_deployment::tests::{name}"),
            "--nocapture",
        ])
        .env(CLAIM_TEST, name)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    found
}

fn space_files(f: &Fixture) -> BTreeMap<PathBuf, Vec<u8>> {
    files(&f.store.context().space_dir())
}

fn instance(f: &Fixture) -> ServerInstance {
    f.store.show(&f.id).unwrap()
}

fn review(f: &Fixture) -> ServerDeployPlan {
    f.store
        .plan_server_deploy(&f.id, &ContentStageControl::default())
        .unwrap()
}

fn codes(plan: &ServerDeployPlan) -> Vec<&'static str> {
    plan.blockers.iter().map(|issue| issue.code).collect()
}

fn save_addons(f: &Fixture, bindings: Vec<ServerAddonBinding>) {
    let catalog = f.store.load().unwrap();
    let request = ContentPlanRequest {
        instance_id: f.id.clone(),
        expected_instance_revision: instance(f).revision,
        expected_catalog_revision: catalog.revision,
        content_sources_fingerprint: f.store.content_sources().unwrap().fingerprint,
        bindings,
    };
    let before = f.store.content_bindings(&f.id).unwrap().fingerprint;
    let plan = f
        .store
        .plan_content_bindings(request, before.as_deref())
        .unwrap();
    claim(f);
    f.store.apply_content_bindings(plan).unwrap();
    release(f);
}

fn required() -> Vec<ServerAddonBinding> {
    vec![ServerAddonBinding {
        source_id: "RepoAlpha".into(),
        role: ServerAddonRole::Required,
        order: 0,
    }]
}

fn save_draft(f: &Fixture, edit: impl FnOnce(&mut ServerInstance)) {
    let mut instance = instance(f);
    let expected_revision = instance.revision;
    edit(&mut instance);
    let plan = f
        .store
        .plan(DraftChange::Replace {
            instance,
            expected_revision,
        })
        .unwrap();
    claim(f);
    f.store.apply(plan).unwrap();
    release(f);
}

fn rename_public_server(instance: &mut ServerInstance, name: &str) {
    match &mut instance.definition {
        ServerDefinition::Arma3(settings) => settings.hostname = name.into(),
        ServerDefinition::Reforger(settings) => settings.name = name.into(),
    }
}

/// Synthetic servers have no accepted engine, so tests run the steps behind the blocker gate.
fn deploy(
    f: &Fixture,
    plan: ServerDeployPlan,
    progress: &ServerDeployProgress,
    control: &ContentStageControl,
) -> Result<PreparedServerDeploy, ServerStoreError> {
    claim(f);
    let result = f.store.run_deploy_steps(plan, progress, control);
    release(f);
    result
}

fn activate(f: &Fixture, prepared: &PreparedServerDeploy, activation_generation: u64) {
    let installation = f._root.path().join("synthetic-installation");
    fs::create_dir_all(&installation).unwrap();
    let locks =
        InstallationLocks::capture_in(&installation, &f._root.path().join("lease-registry"))
            .unwrap();
    let plan = f
        .store
        .plan_activation(
            ActivationRequest {
                runtime: None,
                instance_id: f.id.clone(),
                preparation_id: prepared.preparation_id.clone(),
                expected_selection_generation: prepared.selection_generation,
                expected_activation_generation: activation_generation,
                owner: SessionIdentity {
                    owner_id: "owner_a".into(),
                    owner_generation: 1,
                    game_space_id: f.store.context().space_id().into(),
                    instance_id: f.id.as_str().into(),
                    operation_id: "op_1".into(),
                    run_generation: 1,
                },
                installation_key: locks.coordination_key().unwrap(),
            },
            &ContentStageControl::default(),
        )
        .unwrap();
    let root = f.store.record_root(&f.id).join("activation");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("active.json"),
        serde_json::to_vec(&plan.journal.next).unwrap(),
    )
    .unwrap();
}

#[test]
fn progress_steps_round_trip_through_their_shared_value() {
    let progress = ServerDeployProgress::default();
    assert_eq!(progress.step(), ServerDeployStep::Review);
    for step in ServerDeployStep::ALL {
        progress.enter(step);
        assert_eq!(progress.step(), step);
    }
}

#[test]
fn a_new_server_review_is_read_only_and_names_every_missing_part() {
    for space in ["alpha", "beta"] {
        let f = fixture(space);
        let before = space_files(&f);
        let plan = review(&f);
        assert_eq!(space_files(&f), before);
        assert_eq!(plan.loadout, ServerLoadoutAction::CreateEmpty);
        assert_eq!(plan.changes, vec![ServerDeployChange::FirstDeployment]);
        assert!(!plan.ready);
        let expected: &[&str] = if space == "alpha" {
            &["installation_missing", "mission_missing"]
        } else {
            &["installation_missing"]
        };
        assert_eq!(codes(&plan), expected);
        assert_eq!(plan.blockers[0].area, ServerDeployArea::Installation);
        assert_eq!(review(&f).fingerprint, plan.fingerprint);
        assert!(matches!(
            f.store.prepare_server_deploy(
                plan,
                &ServerDeployProgress::default(),
                &ContentStageControl::default(),
            ),
            Err(ServerStoreError::Invalid(_))
        ));
        assert_eq!(space_files(&f), before);
    }
}

#[test]
fn a_reforger_server_without_a_scenario_is_blocked() {
    if run_isolated("a_reforger_server_without_a_scenario_is_blocked") {
        return;
    }
    let f = fixture("beta");
    save_draft(&f, |instance| {
        if let ServerDefinition::Reforger(settings) = &mut instance.definition {
            settings.scenario_id = None;
        }
    });
    let plan = review(&f);
    assert_eq!(codes(&plan), ["installation_missing", "scenario_missing"]);
}

#[test]
fn one_deployment_confirms_a_stale_loadout_and_reuses_unchanged_steps() {
    if run_isolated("one_deployment_confirms_a_stale_loadout_and_reuses_unchanged_steps") {
        return;
    }
    for space in ["alpha", "beta"] {
        let f = fixture(space);
        save_addons(&f, required());
        save_draft(&f, |instance| rename_public_server(instance, "Renamed"));
        assert!(!f.store.content_bindings(&f.id).unwrap().review_current);

        let plan = review(&f);
        assert_eq!(codes(&plan), ["installation_missing"]);
        assert_eq!(plan.loadout, ServerLoadoutAction::Confirm);
        assert!(plan.commits_configuration);
        assert_eq!(plan.addons[0].name, "RepoAlpha");
        assert_eq!(plan.addons[0].addons, ["@mod_01"]);
        assert_eq!((plan.files, plan.bytes, plan.copy_bytes), (2, 10, 30));

        let progress = ServerDeployProgress::default();
        let control = ContentStageControl::default();
        let first = deploy(&f, plan, &progress, &control).unwrap();
        assert_eq!(progress.step(), ServerDeployStep::Preparation);
        let selected = f.store.deployment_records(&f.id).unwrap();
        assert_eq!(selected.selected.as_deref(), Some(&*first.record_id));
        let record = f
            .store
            .read_record(&f.id, &first.record_id, &control)
            .unwrap();
        assert_eq!(record.instance_revision, instance(&f).revision);
        assert!(f.store.content_bindings(&f.id).unwrap().review_current);

        let again = review(&f);
        assert_eq!(again.loadout, ServerLoadoutAction::Keep);
        assert!(!again.commits_configuration);
        let second = deploy(&f, again, &progress, &control).unwrap();
        assert_eq!(second.record_id, first.record_id);
        assert_eq!(second.preparation_id, first.preparation_id);
        assert_eq!(second.selection_generation, first.selection_generation);
    }
}

#[test]
fn a_server_without_addons_deploys_an_explicit_empty_loadout() {
    if run_isolated("a_server_without_addons_deploys_an_explicit_empty_loadout") {
        return;
    }
    let f = fixture("beta");
    let plan = review(&f);
    assert_eq!(plan.loadout, ServerLoadoutAction::CreateEmpty);
    let prepared = deploy(
        &f,
        plan,
        &ServerDeployProgress::default(),
        &ContentStageControl::default(),
    )
    .unwrap();
    let saved = f.store.content_bindings(&f.id).unwrap();
    assert!(saved.document.unwrap().bindings.is_empty());
    assert!(prepared.preparation_id.starts_with("prepared_"));
}

#[test]
fn addon_files_changed_after_the_review_stop_the_deployment_before_any_write() {
    if run_isolated("addon_files_changed_after_the_review_stop_the_deployment_before_any_write") {
        return;
    }
    let f = fixture("beta");
    save_addons(&f, required());
    let plan = review(&f);
    let addon = f._root.path().join("source-beta/@mod_01");
    fs::write(addon.join("added.pak"), b"new").unwrap();
    let before = space_files(&f);
    let progress = ServerDeployProgress::default();
    assert_eq!(
        deploy(&f, plan, &progress, &ContentStageControl::default()).unwrap_err(),
        ServerStoreError::StaleRevision
    );
    assert_eq!(progress.step(), ServerDeployStep::Review);
    let mut after = space_files(&f);
    after.retain(|path, _| before.contains_key(path));
    assert_eq!(after, before);
    assert_eq!(f.store.deployment_records(&f.id).unwrap().generation, 0);
}

#[test]
fn cancelling_the_copy_keeps_the_previous_selection() {
    if run_isolated("cancelling_the_copy_keeps_the_previous_selection") {
        return;
    }
    let f = fixture("beta");
    save_addons(&f, required());
    let first = deploy(
        &f,
        review(&f),
        &ServerDeployProgress::default(),
        &ContentStageControl::default(),
    )
    .unwrap();
    save_draft(&f, |instance| rename_public_server(instance, "Renamed"));
    let progress = ServerDeployProgress::default();
    let control = ContentStageControl::default();
    control.cancel_on_phase_for_test(ContentStagePhase::Copying);
    assert_eq!(
        deploy(&f, review(&f), &progress, &control).unwrap_err(),
        ServerStoreError::Cancelled
    );
    assert_eq!(progress.step(), ServerDeployStep::Content);
    assert_eq!(
        f.store.deployment_records(&f.id).unwrap().selected,
        Some(first.record_id)
    );
}

#[test]
fn addon_problems_point_to_the_part_that_fixes_them() {
    if run_isolated("addon_problems_point_to_the_part_that_fixes_them") {
        return;
    }
    let f = fixture("beta");
    save_addons(&f, required());
    let space = f.store.context().space_dir();

    let mut sources = f.store.content_sources().unwrap().sources;
    sources.profiles[0].supply = AddonSupply::Download;
    sources.save(&space).unwrap();
    let plan = review(&f);
    assert_eq!(
        codes(&plan),
        ["installation_missing", "content_acquisition_required"]
    );
    assert_eq!(plan.blockers[1].area, ServerDeployArea::Downloads);
    assert!(plan.addons[0].changed_since_saved);
    assert_eq!(plan.notices[0].code, "addon_profile_changed");

    sources.profiles[0].supply = AddonSupply::AlreadyPresent;
    sources.save(&space).unwrap();
    fs::rename(
        f._root.path().join("source-beta/@mod_01"),
        f._root.path().join("source-beta/@mod_02"),
    )
    .unwrap();
    assert_eq!(
        codes(&review(&f)),
        ["installation_missing", "content_source_missing"]
    );

    sources.profiles.clear();
    sources.save(&space).unwrap();
    let plan = review(&f);
    assert_eq!(
        codes(&plan),
        ["installation_missing", "addon_profile_missing"]
    );
    assert_eq!(plan.blockers[1].detail.as_deref(), Some("RepoAlpha"));
}

#[test]
fn status_reports_only_intent_that_differs_from_the_active_deployment() {
    if run_isolated("status_reports_only_intent_that_differs_from_the_active_deployment") {
        return;
    }
    let f = fixture("beta");
    save_addons(&f, required());
    let status = f.store.server_deploy_status(&f.id).unwrap();
    assert_eq!(status.state, ServerDeployState::NotDeployed);
    let prepared = deploy(
        &f,
        review(&f),
        &ServerDeployProgress::default(),
        &ContentStageControl::default(),
    )
    .unwrap();
    assert_eq!(
        f.store.server_deploy_status(&f.id).unwrap().state,
        ServerDeployState::NotDeployed
    );
    activate(&f, &prepared, 0);
    let status = f.store.server_deploy_status(&f.id).unwrap();
    assert_eq!(status.state, ServerDeployState::Current);
    assert_eq!(status.activation_generation, 1);
    assert!(review(&f).changes.is_empty());

    save_draft(&f, |_| {});
    assert_eq!(
        f.store.server_deploy_status(&f.id).unwrap().state,
        ServerDeployState::Current
    );
    save_draft(&f, |instance| rename_public_server(instance, "Renamed"));
    let status = f.store.server_deploy_status(&f.id).unwrap();
    assert_eq!(status.state, ServerDeployState::ChangesPending);
    assert_eq!(status.changes, [ServerDeployChange::Settings]);

    save_addons(&f, vec![]);
    assert_eq!(
        f.store.server_deploy_status(&f.id).unwrap().changes,
        [ServerDeployChange::Settings, ServerDeployChange::Addons]
    );

    save_draft(&f, |instance| rename_public_server(instance, "Fixture"));
    save_addons(&f, required());
    assert_eq!(
        f.store.server_deploy_status(&f.id).unwrap().state,
        ServerDeployState::Current
    );
    fs::write(f._root.path().join("source-beta/@mod_01/added.pak"), b"new").unwrap();
    assert_eq!(review(&f).changes, [ServerDeployChange::AddonFiles]);
}

#[test]
fn a_finished_download_is_deployed_without_copying_the_repository_again() {
    if run_isolated("a_finished_download_is_deployed_without_copying_the_repository_again") {
        return;
    }
    let f = fixture("beta");
    let mut sources = f.store.content_sources().unwrap().sources;
    sources.profiles[0].supply = AddonSupply::Download;
    sources.save(&f.store.context().space_dir()).unwrap();
    save_addons(&f, required());
    assert_eq!(
        codes(&review(&f)),
        ["installation_missing", "content_acquisition_required"]
    );

    let downloaded = f
        .store
        .context()
        .space_dir()
        .join("server/instances")
        .join(f.id.as_str())
        .join("acquisition/.acquire-1/repo-0/games/beta/content/@mod_01");
    fs::create_dir_all(&downloaded).unwrap();
    fs::write(downloaded.join("data.pak"), b"downloaded").unwrap();
    let saved = f
        .store
        .content_bindings(&f.id)
        .unwrap()
        .fingerprint
        .unwrap();
    let profile = &sources.profiles[0];
    claim(&f);
    let stage = f
        .store
        .publish_acquired_content_stage(
            &f.id,
            &saved,
            vec![StageRepositorySnapshot {
                profile_name: profile.name.clone(),
                repository_url: profile.remote_url.clone(),
                repository_local_path: profile.local_path.clone(),
                publication_checksum: "a".repeat(64),
                addons: vec![StageRepositoryAddon {
                    name: "@mod_01".into(),
                    checksum: "b".repeat(64),
                }],
            }],
            vec![StageSource {
                profile_name: profile.name.clone(),
                source: downloaded,
                destination: "addons/@mod_01".into(),
            }],
            &ContentStageControl::default(),
        )
        .unwrap();
    release(&f);

    let plan = review(&f);
    assert_eq!(codes(&plan), ["installation_missing"]);
    assert_eq!(plan.downloaded_stage.as_deref(), Some(&*stage.stage_id));
    assert_eq!((plan.files, plan.bytes), (1, 10));
    let prepared = deploy(
        &f,
        plan,
        &ServerDeployProgress::default(),
        &ContentStageControl::default(),
    )
    .unwrap();
    let record = f
        .store
        .read_record(&f.id, &prepared.record_id, &ContentStageControl::default())
        .unwrap();
    assert_eq!(record.content_stage_id, stage.stage_id);

    save_draft(&f, |instance| rename_public_server(instance, "Renamed"));
    assert_eq!(
        codes(&review(&f)),
        ["installation_missing", "content_acquisition_required"]
    );
}
