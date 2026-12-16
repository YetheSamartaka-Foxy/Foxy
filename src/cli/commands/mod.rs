mod addon;
mod agent_gui;
mod config;
mod direct_download;
mod game;
mod launch;
mod profile;
mod repo;
mod server;
mod settings;
mod space;
mod steam_helper;
mod workshop;

use crate::cli::args::{CliArgs, CliCommand};
use crate::cli::exit_codes;
use crate::core::api::{self, ModDiffSummary, ProgressEvent, SyncMode};
use crate::ui::app::Foxy;
use crate::ui::i18n::{migrate_locale_preference, sanitize_locale_preference};
use crate::ui::types::{
    Repository, RepositorySpace, SettingsViewState, normalize_loaded_repositories,
    sanitize_repository_paths, sanitize_repository_spaces_paths, sanitize_settings_paths,
    sanitize_user_path,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::broadcast::error::TryRecvError as BroadcastTryRecvError;
use tokio::sync::{broadcast, watch};

use self::addon::run_addon_command;
use self::agent_gui::run_agent_gui_command;
use self::config::run_config_command;
use self::direct_download::cmd_direct_download;
use self::game::run_game_command;
use self::launch::cmd_launch;
use self::profile::run_profile_command;
use self::repo::run_repo_command;
use self::server::run_server_command;
use self::settings::run_settings_command;
use self::space::run_space_command;
use self::steam_helper::run_steam_helper_command;
use self::workshop::run_workshop_command;

#[derive(Clone, Debug)]
pub struct CommandSuccess {
    pub action: String,
    pub message: String,
    pub data: Value,
    pub exit_code: i32,
}

#[derive(Clone, Debug)]
pub struct CommandError {
    pub action: String,
    pub message: String,
    pub code: i32,
}

impl CommandError {
    fn validation(action: &str, message: impl Into<String>) -> Self {
        Self {
            action: action.to_string(),
            message: message.into(),
            code: exit_codes::VALIDATION_ERROR,
        }
    }

    fn not_found(action: &str, message: impl Into<String>) -> Self {
        Self {
            action: action.to_string(),
            message: message.into(),
            code: exit_codes::NOT_FOUND,
        }
    }

    fn operation(action: &str, message: impl Into<String>) -> Self {
        Self {
            action: action.to_string(),
            message: message.into(),
            code: exit_codes::OPERATION_FAILED,
        }
    }

    fn partial(action: &str, message: impl Into<String>) -> Self {
        Self {
            action: action.to_string(),
            message: message.into(),
            code: exit_codes::PARTIAL_SUCCESS,
        }
    }
}

struct AppState {
    settings: SettingsViewState,
    repositories: Vec<Repository>,
    spaces: Vec<RepositorySpace>,
}

impl AppState {
    fn load() -> Result<Self, CommandError> {
        let merged = crate::core::game::spaces::read_merged_settings_value(
            &Foxy::get_app_settings_path(),
            &Foxy::get_game_settings_path(),
        )
        .map_err(|e| CommandError::operation("settings.load", e))?;
        let mut settings: SettingsViewState = match merged {
            Some(value) => {
                let defaults = serde_json::to_value(SettingsViewState::default()).map_err(|e| {
                    CommandError::operation(
                        "settings.load",
                        format!("Failed to serialize default settings: {}", e),
                    )
                })?;
                let value = crate::core::game::spaces::merge_value_over_defaults(defaults, value);
                serde_json::from_value(value).map_err(|e| {
                    CommandError::operation(
                        "settings.load",
                        format!("Failed to parse settings: {}", e),
                    )
                })?
            }
            None => SettingsViewState::default(),
        };
        sanitize_settings(&mut settings);
        crate::core::api::set_extended_diagnostics(settings.extended_diagnostics_logging);
        crate::core::utils::runtime_settings::apply_runtime_settings(&settings);

        let mut repositories: Vec<Repository> =
            read_json_or_default(&Foxy::get_repositories_path())
                .map_err(|e| CommandError::operation("repo.load", e))?;
        normalize_loaded_repositories(&mut repositories);

        let spaces: Vec<RepositorySpace> =
            read_json_or_default(&Foxy::get_repository_spaces_path())
                .map_err(|e| CommandError::operation("space.load", e))?;
        let mut spaces = spaces;
        sanitize_repository_spaces_paths(&mut spaces);

        Ok(Self {
            settings,
            repositories,
            spaces,
        })
    }

    fn save_settings(&self) -> Result<(), CommandError> {
        let mut settings = self.settings.clone();
        sanitize_settings(&mut settings);
        let value = serde_json::to_value(&settings).map_err(|e| {
            CommandError::operation(
                "settings.save",
                format!("Failed to serialize settings: {}", e),
            )
        })?;
        crate::core::game::spaces::write_split_settings(
            &value,
            &Foxy::get_app_settings_path(),
            &Foxy::get_game_settings_path(),
        )
        .map_err(|e| CommandError::operation("settings.save", e))
    }

    fn save_repositories(&self) -> Result<(), CommandError> {
        let repositories = repositories_for_save(&self.repositories);
        write_json_pretty(&Foxy::get_repositories_path(), &repositories)
            .map_err(|e| CommandError::operation("repo.save", e))
    }

    fn save_spaces(&self) -> Result<(), CommandError> {
        let mut spaces = self.spaces.clone();
        sanitize_repository_spaces_paths(&mut spaces);
        write_json_pretty(&Foxy::get_repository_spaces_path(), &spaces)
            .map_err(|e| CommandError::operation("space.save", e))
    }
}

fn extra_file_launch_choices(
    action: &str,
    settings: &SettingsViewState,
    keep: &[String],
    reapply: &[String],
    approve_layers: bool,
    yes: bool,
) -> Result<Vec<crate::core::game::launch_preparation::ExtraFileConflictChoice>, CommandError> {
    let module = crate::core::game::registry().active();
    let conflicts = crate::core::game::extra_files::destination_conflicts(
        &crate::core::game::spaces::active_game_space_dir(),
        module.install_dir_from_settings(settings),
    )
    .map_err(|error| CommandError::operation(action, error))?;
    let keep_ids = config::resolve_extra_file_choices(action, &conflicts, keep, reapply)?;
    if (!reapply.is_empty() || approve_layers) && !yes {
        return Err(CommandError::validation(
            action,
            "Replacing changed extra files or approving layers also requires --yes",
        ));
    }
    Ok(conflicts
        .into_iter()
        .map(
            |entry| crate::core::game::launch_preparation::ExtraFileConflictChoice {
                keep_current: keep_ids.contains(&entry.entry_id),
                entry_id: entry.entry_id,
            },
        )
        .collect())
}

fn progress_output_muted(cli: &CliArgs) -> bool {
    cli.quiet || cli.json || cli.no_progress
}

fn approved_extra_file_layers(
    action: &str,
    settings: &SettingsViewState,
    approved: bool,
) -> Result<Option<String>, CommandError> {
    if !approved {
        return Ok(None);
    }
    let module = crate::core::game::registry().active();
    let layers = crate::core::game::extra_files::layer_conflicts(
        &crate::core::game::spaces::active_game_space_dir(),
        module.install_dir_from_settings(settings),
    )
    .map_err(|error| CommandError::operation(action, error))?;
    Ok(Some(
        crate::core::game::extra_files::layer_review_signature(&layers),
    ))
}

pub fn apply_config_override(config_dir: Option<&PathBuf>) -> Result<(), CommandError> {
    if let Some(path) = config_dir {
        let raw = sanitize_user_path(&path.display().to_string());
        if raw.trim().is_empty() {
            return Err(CommandError::validation(
                "config",
                "--config-dir must be non-empty",
            ));
        }
        unsafe {
            std::env::set_var("FOXY_CONFIG_DIR", raw);
        }
    }
    Ok(())
}

fn ensure_backend_ready() {
    crate::core::tasks::init_database::check_and_wipe_database();
}

/// Gate for commands that delete local data and then re-download it: refuse
/// to touch the disk while the repository cannot serve its manifest.
fn ensure_remote_reachable_before_destructive(
    action: &str,
    repository_url: &str,
) -> Result<(), CommandError> {
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|e| CommandError::operation(action, format!("Runtime error: {}", e)))?;
    runtime
        .block_on(async {
            let client = crate::core::tasks::create_web_client::create_web_client().await;
            crate::core::tasks::remote_reachability::ensure_remote_repository_reachable(
                &client,
                repository_url,
            )
            .await
        })
        .map_err(|err| {
            CommandError::operation(action, format!("{}. Local files were not removed", err))
        })
}

fn extra_file_launch_preview(
    action: &str,
    settings: &SettingsViewState,
) -> Result<serde_json::Value, CommandError> {
    let space = crate::core::game::spaces::active_game_space_dir();
    let module = crate::core::game::registry().active();
    let game_dir = module.install_dir_from_settings(settings);
    let conflicts = crate::core::game::extra_files::destination_conflicts(&space, game_dir)
        .map_err(|error| CommandError::operation(action, error))?;
    let layers = crate::core::game::extra_files::layer_conflicts(&space, game_dir)
        .map_err(|error| CommandError::operation(action, error))?;
    let review = crate::core::game::extra_files::layer_review_needed(&space, &layers)
        .map_err(|error| CommandError::operation(action, error))?;
    Ok(json!({
        "destination_conflicts": conflicts,
        "layers": layers,
        "layer_review_needed": review,
    }))
}

pub fn run_command(cli: &CliArgs, command: CliCommand) -> Result<CommandSuccess, CommandError> {
    if super::command_uses_database(Some(&command), false) {
        crate::core::game::spaces::ensure_game_spaces_layout()
            .map_err(|error| CommandError::validation("configuration", error))?;
    }
    let started = Instant::now();
    let result = match command {
        CliCommand::Version => Ok(CommandSuccess {
            action: "version".to_string(),
            message: crate::build_info::version_label(),
            data: json!({
                "version": crate::build_info::VERSION,
                "build_kind": crate::build_info::build_kind(),
                "commit": crate::build_info::GIT_HASH,
                "official": crate::build_info::is_official_build(),
            }),
            exit_code: exit_codes::SUCCESS,
        }),
        CliCommand::ContentAcquisitionWorker => {
            ensure_backend_ready();
            crate::core::server::content_acquisition::worker::run().map_err(|error| {
                CommandError::operation("content-acquisition-worker", error.to_string())
            })?;
            Ok(CommandSuccess {
                action: "content-acquisition-worker".into(),
                message: "Acquisition worker finished".into(),
                data: json!({}),
                exit_code: exit_codes::SUCCESS,
            })
        }
        CliCommand::AgentGui { command } => run_agent_gui_command(cli, command),
        CliCommand::Settings { command } => run_settings_command(cli, *command),
        CliCommand::Repo { command } => run_repo_command(cli, command),
        CliCommand::Sync(args) => repo::cmd_repo_sync(cli, args),
        CliCommand::Addon { command } => run_addon_command(cli, command),
        CliCommand::Profile { command } => run_profile_command(cli, command),
        CliCommand::Space { command } => run_space_command(cli, command),
        CliCommand::Game { command } => run_game_command(cli, command),
        CliCommand::Config { command } => run_config_command(cli, command),
        CliCommand::Workshop { command } => run_workshop_command(cli, command),
        CliCommand::SteamHelper { command } => run_steam_helper_command(command),
        CliCommand::Server { command } => run_server_command(cli, command),
        CliCommand::DirectDownload(args) => cmd_direct_download(cli, args),
        CliCommand::Launch(args) => cmd_launch(cli, args),
        CliCommand::Ui(_) => Err(CommandError::validation("ui", "handled by caller")),
    };

    match &result {
        Ok(success) => log::info!(
            "CLI command finished: action={} elapsed={:.2?} exit_code={}",
            success.action,
            started.elapsed(),
            success.exit_code
        ),
        Err(error) => log::warn!(
            "CLI command failed: action={} elapsed={:.2?} exit_code={}",
            error.action,
            started.elapsed(),
            error.code
        ),
    }

    result
}

fn read_json_or_default<T>(path: &Path) -> Result<T, String>
where
    T: DeserializeOwned + Default,
{
    match fs::read_to_string(path) {
        Ok(content) => serde_json::from_str::<T>(&content)
            .map_err(|e| format!("Failed to parse {}: {}", path.display(), e)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(err) => Err(format!("Failed to read {}: {}", path.display(), err)),
    }
}

fn write_json_pretty<T>(path: &Path, value: &T) -> Result<(), String>
where
    T: serde::Serialize,
{
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
    }
    let content = serde_json::to_string_pretty(value)
        .map_err(|e| format!("Failed to serialize {}: {}", path.display(), e))?;
    fs::write(path, content).map_err(|e| format!("Failed to write {}: {}", path.display(), e))
}

fn sanitize_settings(settings: &mut SettingsViewState) {
    (settings.locale, settings.locale_preference_migrated) =
        migrate_locale_preference(&settings.locale, settings.locale_preference_migrated);
    if settings.download_speed_limit_mbps == Some(0) {
        settings.download_speed_limit_mbps = Some(1);
    }
    if settings.cpu_thread_limit == Some(0) {
        settings.cpu_thread_limit = Some(1);
    }
    settings.cpu_usage_limit_percent = crate::core::utils::cpu_governor::sanitize_cpu_usage_limit(
        settings.cpu_usage_limit_percent,
    );
    settings.app_update_url = settings.app_update_url.trim().to_string();
    if settings.app_update_url.is_empty() {
        settings.app_update_url_user_override = false;
    }
    for notice in &mut settings.update_summary_notices {
        notice.repository_url = Foxy::normalize_repo_url(&notice.repository_url);
        if notice.pending_ack_count == 0 {
            notice.pending_ack_count = 1;
        }
    }
    settings.additional_folders_filter.clear();
    settings.cleanup_folders_filter.clear();
    settings.font_sizes.clamp_to_limits();
    settings.locale = sanitize_locale_preference(&settings.locale);
    settings.locale_preference_migrated = true;
    sanitize_settings_paths(settings);
}

fn repositories_for_save(repositories: &[Repository]) -> Vec<Repository> {
    let mut out = Vec::with_capacity(repositories.len());
    for repo in repositories {
        let mut cloned = repo.clone();
        sanitize_repository_paths(&mut cloned);
        cloned.addons = cloned.addons.into_iter().collect();
        cloned.optional_addons = cloned.optional_addons.into_iter().collect();
        for profile in &mut cloned.profiles {
            profile.addons.retain(|(_, enabled)| !*enabled);
            profile.optional_addons.retain(|(_, enabled)| *enabled);
        }
        out.push(cloned);
    }
    out
}

fn find_repository_index(
    repositories: &[Repository],
    selector: &crate::cli::args::RepoSelectorArgs,
) -> Result<usize, CommandError> {
    if let Some(name) = selector.repo_name.as_deref() {
        let mut matches = repositories
            .iter()
            .enumerate()
            .filter(|(_, repo)| repo.name.eq_ignore_ascii_case(name))
            .map(|(idx, _)| idx);
        let Some(first) = matches.next() else {
            return Err(CommandError::not_found(
                "repo.selector",
                format!("Repository with name {} not found", name),
            ));
        };
        if matches.next().is_some() {
            return Err(CommandError::validation(
                "repo.selector",
                format!("Repository name {} is ambiguous", name),
            ));
        }
        return Ok(first);
    }

    if let Some(url) = selector.repo_url.as_deref() {
        let normalized = Foxy::normalize_repo_url(&Foxy::normalize_repository_address_input(url));
        return repositories
            .iter()
            .enumerate()
            .find(|(_, repo)| {
                Foxy::normalize_repo_url(&repo.address).eq_ignore_ascii_case(&normalized)
            })
            .map(|(idx, _)| idx)
            .ok_or_else(|| {
                CommandError::not_found(
                    "repo.selector",
                    format!("Repository with URL {} not found", url),
                )
            });
    }

    Err(CommandError::validation(
        "repo.selector",
        "Provide --repo-name or --repo-url",
    ))
}

fn effective_repository(repo: &Repository) -> Repository {
    let mut effective = repo.clone();
    if let Some(profile_name) = repo.selected_profile.as_deref()
        && let Some(profile) = repo.profiles.iter().find(|p| p.name == profile_name)
    {
        Foxy::apply_profile_to_repository(&mut effective, profile);
    }
    effective
}

#[derive(Clone, Copy, Default)]
struct WriteTargetApprovals {
    linked: bool,
    storage_change: bool,
}

fn run_repository_sync(
    repo: &Repository,
    settings: &SettingsViewState,
    mode: SyncMode,
    quiet: bool,
    dry_run: bool,
    force_redownload: bool,
    approvals: WriteTargetApprovals,
) -> Result<Value, CommandError> {
    if repo.address.trim().is_empty() {
        return Err(CommandError::validation(
            "repo.sync",
            format!("Repository {} has no address", repo.name),
        ));
    }
    if repo.path.trim().is_empty() {
        return Err(CommandError::validation(
            "repo.sync",
            format!("Repository {} has no local path", repo.name),
        ));
    }

    let effective = effective_repository(repo);
    let selected_mod_states: Vec<(String, bool)> = effective
        .addons
        .iter()
        .chain(effective.optional_addons.iter())
        .map(|(name, enabled)| (name.clone(), *enabled))
        .collect();

    if dry_run {
        return Ok(json!({
            "repository": repo.name,
            "repository_url": repo.address,
            "repository_path": repo.path,
            "mode": format!("{:?}", mode),
            "selected_mod_states": selected_mod_states,
            "dry_run": true
        }));
    }

    ensure_backend_ready();
    let (repository_space_shared_path, repository_space_source, repository_space_members) =
        if let Some(space_id) = repo.repository_space_id.as_ref() {
            let state = AppState::load()?;
            let space = state.spaces.iter().find(|space| &space.id == space_id);
            let shared_path = space.map(|space| space.shared_path.clone());
            let source = space.and_then(crate::ui::types::RepositorySpace::manifest_source);
            let members = state
                .repositories
                .into_iter()
                .filter(|member| member.repository_space_id.as_ref() == Some(space_id))
                .map(|member| (member.address, member.path))
                .collect();
            (shared_path, source, members)
        } else {
            (None, None, Vec::new())
        };
    let enrolled_link_targets = if mode == SyncMode::Download {
        let selected = (!force_redownload && !selected_mod_states.is_empty())
            .then(|| selected_mod_states.clone());
        approved_linked_targets(
            repo,
            repository_space_shared_path.as_deref(),
            selected,
            approvals,
        )?
    } else {
        Vec::new()
    };
    let (tx, mut rx) = broadcast::channel(512);
    let (_pause_tx, pause_rx) = watch::channel(false);
    // Keep the sender alive: a closed cancellation channel cancels the worker before database initialization.
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let options = api::RepositorySyncOptions {
        operation_id: api::next_operation_id("cli-sync"),
        persisted_addon_selection: Some(selected_mod_states.clone()),
        prepare_download_plan: false,
        backup_local_drift: false,
        skip_cleanup_addons: std::collections::HashSet::new(),
        enrolled_link_targets: enrolled_link_targets.clone(),
        interactive_hash_checks: false,
        discard_prepared_queue: false,
        repository_space_shared_path,
        repository_space_source,
        repository_space_members,
        auto_backup_directory: None,
        rollback_temp_directory: Some(if settings.temp_directory.trim().is_empty() {
            crate::core::utils::app_paths::foxy_data_dir()
                .display()
                .to_string()
        } else {
            settings.temp_directory.trim().to_string()
        }),
        download_speed_limit_mbps: settings
            .download_speed_limit_mbps
            .filter(|limit| *limit > 0),
        recent_local_path_reset: false,
        force_redownload,
        force_full_downloads: false,
        allow_suspect_full_redownload: force_redownload,
        download_pause_rx: pause_rx,
        cancel_rx,
        hash_algorithm_preference: repo.hash_algorithm_preference,
        hash_io_profile: settings.hash_io_profile,
        trust_verified_hashes: settings.trust_verified_hashes,
    };
    if mode == SyncMode::Download {
        Foxy::clear_persisted_repository_pause_for_cli(&repo.address, &repo.path)
            .map_err(|error| CommandError::operation("repo.sync", error))?;
    }
    let worker = api::spawn_repository_sync(
        repo.address.clone(),
        repo.path.clone(),
        selected_mod_states,
        tx,
        mode,
        options,
        None,
    );

    let started_at = Instant::now();
    let mut latest_stage: Option<String> = None;
    let mut latest_percent: Option<f32> = None;
    let mut latest_diff: Vec<ModDiffSummary> = Vec::new();
    let mut verification_basis: Option<(bool, bool)> = None;
    let mut verification_checked_at: Option<u64> = None;
    let mut local_drift_addons = Vec::new();
    let mut cleanup_plan_files = Vec::new();
    let mut update_notices = Vec::new();
    let mut empty_publication: Option<(bool, Vec<String>)> = None;
    let mut hash_evidence: Option<
        std::sync::Arc<crate::core::tasks::calculate_hashes::HashEvidenceState>,
    > = None;
    let mut failed: Option<String> = None;
    let mut finished = false;
    let mut last_print = Instant::now();

    loop {
        match rx.try_recv() {
            Ok(event) => match event {
                ProgressEvent::HashEvidence { state } => hash_evidence = Some(state.clone()),
                ProgressEvent::VerificationBasis { full, remote_fresh } => {
                    verification_basis = Some((full, remote_fresh));
                    verification_checked_at = Some(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|duration| duration.as_secs())
                            .unwrap_or_default(),
                    );
                }
                ProgressEvent::LocalDrift { addons } => local_drift_addons = addons.clone(),
                ProgressEvent::CleanupPlan { files, .. } => cleanup_plan_files = files.clone(),
                ProgressEvent::EmptyPublication {
                    repository_empty,
                    addons,
                } => empty_publication = Some((repository_empty, addons.clone())),
                ProgressEvent::Stage { label, percent } => {
                    latest_stage = Some(label.clone());
                    latest_percent = Some(percent);
                    if !quiet && last_print.elapsed() >= Duration::from_millis(300) {
                        println!("{} [{:.0}%]", label, percent * 100.0);
                        last_print = Instant::now();
                    }
                }
                ProgressEvent::Diff { mods } => {
                    latest_diff = mods;
                }
                ProgressEvent::DownloadPlan { .. } => {}
                ProgressEvent::UpdatePhase(_) => {}
                ProgressEvent::DownloadTelemetry { .. } => {}
                ProgressEvent::HashTelemetry { .. } => {}
                ProgressEvent::HashSummary { .. } => {}
                ProgressEvent::HashEstimate { .. } => {}
                ProgressEvent::SiblingPropagation { .. } => {}
                ProgressEvent::DiskSpaceShortfall(_) => {}
                ProgressEvent::DownloadMod {
                    mod_name,
                    attempt: _,
                    files_done,
                    files_total,
                    bytes_done,
                    bytes_total,
                    percent,
                } => {
                    if !quiet && last_print.elapsed() >= Duration::from_millis(300) {
                        println!(
                            "{}: {}/{} files, {}/{} bytes ({:.0}%)",
                            mod_name,
                            files_done,
                            files_total,
                            bytes_done,
                            bytes_total,
                            percent * 100.0
                        );
                        last_print = Instant::now();
                    }
                }
                ProgressEvent::RecheckHashProgress {
                    checked_files,
                    total_files,
                    checked_parts,
                    total_parts,
                    ..
                } => {
                    if !quiet && last_print.elapsed() >= Duration::from_millis(300) {
                        if total_parts > 0 {
                            println!(
                                "Hashing files: {}/{} files, {}/{} parts",
                                checked_files, total_files, checked_parts, total_parts
                            );
                        } else {
                            println!("Hashing files: {}/{}", checked_files, total_files);
                        }
                        last_print = Instant::now();
                    }
                }
                ProgressEvent::RepositoryFoxyMode { .. } => {}
                ProgressEvent::RetryableDownloadFailure => {}
                ProgressEvent::SharedVersionWarning { repositories } => {
                    eprintln!(
                        "Updating shared files may require updates in: {}",
                        repositories.join(", ")
                    );
                }
                ProgressEvent::UpdateNotice(notice) => {
                    update_notices.push(report_update_notice(notice));
                }
                ProgressEvent::Finished => finished = true,
                ProgressEvent::Cancelled => {
                    failed = Some("Cancelled".to_string());
                    finished = true;
                }
                ProgressEvent::Failed(message) => {
                    failed = Some(message);
                    finished = true;
                }
            },
            Err(BroadcastTryRecvError::Empty) => {
                if worker.is_finished() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(BroadcastTryRecvError::Closed) => {
                if worker.is_finished() {
                    break;
                }
            }
            Err(BroadcastTryRecvError::Lagged(_)) => continue,
        }

        if finished && worker.is_finished() {
            break;
        }
    }
    let worker_succeeded = worker.join().is_ok();
    if !finished || !worker_succeeded {
        return Err(CommandError::operation(
            "repo.sync",
            "The sync worker stopped without a successful terminal result. Retry the operation."
                .to_string(),
        ));
    }

    if hash_evidence
        .as_ref()
        .is_some_and(|state| state.is_incomplete())
    {
        let issues = hash_evidence
            .as_ref()
            .map(|state| state.blocking_issues_snapshot())
            .unwrap_or_default();
        let details = issues
            .iter()
            .map(|issue| {
                format!(
                    "{:?}: {}{}",
                    issue.kind,
                    issue.file_path,
                    issue
                        .detail
                        .as_ref()
                        .map(|detail| format!(" ({detail})"))
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        return Err(CommandError::operation(
            "repo.sync",
            format!(
                "Verification was incomplete and is not a saved clean result ({} file issues). {details}. Retry after resolving the reported read or save problem.",
                issues.len()
            ),
        ));
    }

    if let Some(message) = failed {
        return Err(CommandError::operation(
            "repo.sync",
            format!("Repository sync failed: {}", message),
        ));
    }

    Ok(json!({
        "repository": repo.name,
        "repository_url": Foxy::normalize_repo_url(&repo.address),
        "repository_path": repo.path,
        "mode": format!("{:?}", mode),
        "latest_stage": latest_stage,
        "latest_percent": latest_percent,
        "updates_count": latest_diff.iter().filter(|m| m.needs_update).count(),
        "diff": latest_diff,
        "verification_basis": verification_basis.map(|(full, remote_fresh)| json!({
            "full_local_read": full,
            "remote_metadata_fresh": remote_fresh,
            "checked_at_unix_seconds": verification_checked_at
        })),
        "known_local_drift_addons": local_drift_addons,
        "cleanup_plan_files": cleanup_plan_files,
        "empty_publication": empty_publication.map(|(repository_empty, addons)| json!({
            "repository_empty": repository_empty,
            "addons": addons,
            "local_files_retained": true
        })),
        "linked_targets": linked_targets_json(&enrolled_link_targets),
        "notices": update_notices,
        "elapsed_ms": started_at.elapsed().as_millis()
    }))
}

fn report_update_notice(notice: api::UpdateNotice) -> Value {
    match notice {
        api::UpdateNotice::InterruptedUpdateRedownloaded { files } => {
            eprintln!(
                "Foxy downloaded {files} file(s) again while recovering an interrupted update. Any remaining recovery backups were kept."
            );
            json!({ "kind": "interrupted_update_redownloaded", "files": files })
        }
        api::UpdateNotice::StaleSharedMetadata { repositories } => {
            eprintln!(
                "Could not refresh {}. Foxy is checking shared files against their last known versions.",
                repositories.join(", ")
            );
            json!({ "kind": "stale_shared_metadata", "repositories": repositories })
        }
    }
}

fn linked_targets_json(targets: &[api::LinkedTargetPreview]) -> Value {
    Value::Array(
        targets
            .iter()
            .map(|target| {
                json!({
                    "link_path": target.link_path,
                    "target_path": target.target_path,
                    "storage_changed": target.storage_changed,
                    "affected_repositories": target.affected_repositories,
                })
            })
            .collect(),
    )
}

fn approved_linked_targets(
    repo: &Repository,
    shared_root: Option<&str>,
    selected: Option<Vec<(String, bool)>>,
    approvals: WriteTargetApprovals,
) -> Result<Vec<api::LinkedTargetPreview>, CommandError> {
    use api::check_contracts::{
        exclude_accepted_empty_addons, preview_linked_targets_in_space, selected_mod_write_roots,
    };

    let space_dir = crate::core::game::spaces::active_game_space_dir();
    let write_roots = selected
        .map(|mut selected| {
            exclude_accepted_empty_addons(&space_dir, &repo.address, &repo.path, &mut selected)?;
            selected_mod_write_roots(&repo.path, shared_root, &selected)
        })
        .transpose()
        .map_err(|message| CommandError::operation("repo.sync", message))?;
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|e| CommandError::operation("repo.sync", format!("Runtime error: {}", e)))?;
    let previews = runtime
        .block_on(preview_linked_targets_in_space(
            &repo.path,
            shared_root,
            &space_dir,
            write_roots.as_deref(),
        ))
        .map_err(|message| CommandError::operation("repo.sync", message))?;
    require_write_target_approvals(&previews, approvals)?;
    Ok(previews)
}

fn require_write_target_approvals(
    previews: &[api::LinkedTargetPreview],
    approvals: WriteTargetApprovals,
) -> Result<(), CommandError> {
    let missing = previews
        .iter()
        .filter_map(|preview| {
            if preview.storage_changed {
                (!approvals.storage_change)
                    .then(|| format!("{} (--approve-storage-change)", preview.target_path))
            } else {
                (!approvals.linked).then(|| {
                    format!(
                        "{} -> {} (--approve-linked-targets)",
                        preview.link_path, preview.target_path
                    )
                })
            }
        })
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    Err(CommandError::validation(
        "repo.sync",
        format!(
            "Review these update destinations. Rerun with the approval flags shown below.\n{}",
            missing.join("\n")
        ),
    ))
}

#[cfg(test)]
mod write_target_approval_tests {
    use super::*;

    #[test]
    fn linked_and_changed_storage_targets_require_their_own_approval() {
        let link = api::LinkedTargetPreview {
            link_path: "R:/Mods/RepoAlpha/@mod_01".into(),
            target_path: "R:/Mods/Shared/@mod_01".into(),
            affected_repositories: Vec::new(),
            storage_identity: None,
            storage_changed: false,
        };
        let storage = api::LinkedTargetPreview {
            link_path: "R:/Mods/RepoAlpha".into(),
            target_path: "R:/Mods/RepoAlpha".into(),
            storage_changed: true,
            ..link.clone()
        };
        let previews = [link, storage];
        for (approvals, expected, absent) in [
            (
                WriteTargetApprovals {
                    linked: true,
                    storage_change: false,
                },
                "--approve-storage-change",
                "--approve-linked-targets",
            ),
            (
                WriteTargetApprovals {
                    linked: false,
                    storage_change: true,
                },
                "--approve-linked-targets",
                "--approve-storage-change",
            ),
        ] {
            let error = require_write_target_approvals(&previews, approvals).unwrap_err();
            assert!(error.message.contains(expected));
            assert!(!error.message.contains(absent));
        }
        assert!(
            require_write_target_approvals(
                &previews,
                WriteTargetApprovals {
                    linked: true,
                    storage_change: true
                },
            )
            .is_ok()
        );
    }
}
