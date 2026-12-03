use super::{
    AppState, CommandError, CommandSuccess, WriteTargetApprovals, ensure_backend_ready,
    ensure_remote_reachable_before_destructive, find_repository_index, progress_output_muted,
    run_repository_sync,
};
use crate::cli::args::{
    CliArgs, RepoAddArgs, RepoCloneArgs, RepoCommand, RepoForceRedownloadArgs, RepoRemoveArgs,
    RepoSyncArgs, RepoSyncMode, RepoWipeDbArgs,
};
use crate::cli::exit_codes;
use crate::core::api::SyncMode;
use crate::core::tasks::purge_repository::purge_repository_db_only_by_url_and_path;
use crate::ui::app::Foxy;
use crate::ui::types::{
    Repository, RepositoryServer, apply_repo_client_parameters,
    apply_repo_dlc_content_from_repo_json, apply_repo_game_build, repo_json_dlc_compat_content,
    repo_json_dlc_content_value, repo_json_game_build, sanitize_repository_paths,
    sanitize_user_path,
};
use reqwest::blocking::get;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

/// Normalize a local download folder for identity comparison, mirroring the GUI
/// `Foxy::normalize_repo_path_identity`: ignore separator style, trailing
/// slashes and (on Windows) case. A blank folder has no download location yet
/// and never collides.
fn normalize_folder_identity(path: &str) -> String {
    let mut normalized = path.trim().replace('\\', "/");
    while normalized.ends_with('/') {
        normalized.pop();
    }
    if cfg!(windows) {
        normalized = normalized.to_ascii_lowercase();
    }
    normalized
}

pub fn run_repo_command(
    cli: &CliArgs,
    command: RepoCommand,
) -> Result<CommandSuccess, CommandError> {
    match command {
        RepoCommand::List => cmd_repo_list(),
        RepoCommand::Add(args) => cmd_repo_add(cli, args),
        RepoCommand::Remove(args) => cmd_repo_remove(cli, args),
        RepoCommand::Clone(args) => cmd_repo_clone(cli, args),
        RepoCommand::Sync(args) => cmd_repo_sync(cli, args),
        RepoCommand::WipeDb(args) => cmd_repo_wipe_db(cli, args),
        RepoCommand::ForceRedownload(args) => cmd_repo_force_redownload(cli, args),
    }
}

fn cmd_repo_list() -> Result<CommandSuccess, CommandError> {
    let state = AppState::load()?;
    Ok(CommandSuccess {
        action: "repo.list".to_string(),
        message: serde_json::to_string_pretty(&state.repositories)
            .unwrap_or_else(|_| "[]".to_string()),
        data: json!(state.repositories),
        exit_code: exit_codes::SUCCESS,
    })
}

fn cmd_repo_add(cli: &CliArgs, args: RepoAddArgs) -> Result<CommandSuccess, CommandError> {
    let mut state = AppState::load()?;
    let normalized_address = Foxy::normalize_repository_address_input(&args.address);
    if normalized_address.trim().is_empty() {
        return Err(CommandError::validation("repo.add", "Address is required"));
    }
    let normalized_with_trailing = Foxy::normalize_repo_url(&normalized_address);

    let mut repo = Repository {
        name: args
            .name
            .unwrap_or_else(|| default_repository_name_from_address(&normalized_address)),
        address: normalized_address,
        ..Repository::default()
    };
    if let Some(path) = args.path {
        repo.path = sanitize_user_path(&path.display().to_string());
    }
    sanitize_repository_paths(&mut repo);

    // Sharing of core database / pending-update state is bound to the local
    // download folder, not the remote URL: the same URL added to a different
    // folder is an independent install. Only reject an add that would collide
    // with an existing repository on both URL *and* folder (a blank folder has
    // no download location yet and never collides). CLI adds are standalone, so
    // there is no repository space to compare.
    let folder_key = normalize_folder_identity(&repo.path);
    if !folder_key.is_empty()
        && state.repositories.iter().any(|existing| {
            existing.repository_space_id.is_none()
                && Foxy::normalize_repo_url(&existing.address)
                    .eq_ignore_ascii_case(&normalized_with_trailing)
                && normalize_folder_identity(&existing.path) == folder_key
        })
    {
        return Err(CommandError::validation(
            "repo.add",
            "A repository with this URL already exists in the same folder",
        ));
    }
    let metadata_warning = populate_repo_from_remote_metadata(
        &mut repo,
        state.settings.apply_repo_json_client_parameters,
        state.settings.apply_repo_json_dlc_content,
    )
    .err();

    if cli.dry_run {
        return Ok(CommandSuccess {
            action: "repo.add".to_string(),
            message: "Dry-run: repository add previewed".to_string(),
            data: json!({"repository": repo, "metadata_warning": metadata_warning, "dry_run": true}),
            exit_code: exit_codes::SUCCESS,
        });
    }

    state.repositories.push(repo.clone());
    state.save_repositories()?;
    Ok(CommandSuccess {
        action: "repo.add".to_string(),
        message: format!("Repository {} added", repo.name),
        data: json!({"repository": repo, "metadata_warning": metadata_warning}),
        exit_code: exit_codes::SUCCESS,
    })
}

fn cmd_repo_remove(cli: &CliArgs, args: RepoRemoveArgs) -> Result<CommandSuccess, CommandError> {
    if !cli.yes {
        return Err(CommandError::validation(
            "repo.remove",
            "This operation is destructive. Re-run with --yes",
        ));
    }

    let mut state = AppState::load()?;
    let idx = find_repository_index(&state.repositories, &args.selector)?;
    let removed = state.repositories.remove(idx);

    if cli.dry_run {
        return Ok(CommandSuccess {
            action: "repo.remove".to_string(),
            message: "Dry-run: repository remove previewed".to_string(),
            data: json!({"removed": removed, "dry_run": true}),
            exit_code: exit_codes::SUCCESS,
        });
    }

    state.save_repositories()?;
    Ok(CommandSuccess {
        action: "repo.remove".to_string(),
        message: format!("Repository {} removed", removed.name),
        data: json!({"removed": removed}),
        exit_code: exit_codes::SUCCESS,
    })
}

fn cmd_repo_clone(cli: &CliArgs, args: RepoCloneArgs) -> Result<CommandSuccess, CommandError> {
    let mut state = AppState::load()?;
    let idx = find_repository_index(&state.repositories, &args.selector)?;
    let suffix = args.suffix.trim();
    if suffix.is_empty() {
        return Err(CommandError::validation(
            "repo.clone",
            "Suffix must be non-empty",
        ));
    }

    let mut cloned = state.repositories[idx].clone();
    let base = cloned.name.trim().to_string();
    let mut candidate = format!("{} {}", base, suffix);
    let mut n = 2usize;
    while state
        .repositories
        .iter()
        .any(|repo| repo.name.eq_ignore_ascii_case(&candidate))
    {
        candidate = format!("{} {} {}", base, suffix, n);
        n += 1;
    }
    cloned.name = candidate;
    let insert_idx = idx + 1;

    if cli.dry_run {
        return Ok(CommandSuccess {
            action: "repo.clone".to_string(),
            message: "Dry-run: repository clone previewed".to_string(),
            data: json!({"source": state.repositories[idx], "cloned": cloned, "insert_index": insert_idx, "dry_run": true}),
            exit_code: exit_codes::SUCCESS,
        });
    }

    state.repositories.insert(insert_idx, cloned.clone());
    state.save_repositories()?;
    Ok(CommandSuccess {
        action: "repo.clone".to_string(),
        message: format!("Repository cloned as {}", cloned.name),
        data: json!({"cloned": cloned, "insert_index": insert_idx}),
        exit_code: exit_codes::SUCCESS,
    })
}

pub fn cmd_repo_sync(cli: &CliArgs, args: RepoSyncArgs) -> Result<CommandSuccess, CommandError> {
    let state = AppState::load()?;
    let idx = find_repository_index(&state.repositories, &args.selector)?;
    let repo = state.repositories[idx].clone();
    let summary = run_repository_sync(
        &repo,
        &state.settings,
        repo_sync_mode_to_backend(args.mode),
        progress_output_muted(cli),
        cli.dry_run,
        false,
        WriteTargetApprovals {
            linked: args.approve_linked_targets,
            storage_change: args.approve_storage_change,
        },
    )?;
    if !cli.dry_run {
        refresh_game_build(idx)?;
    }

    Ok(CommandSuccess {
        action: "repo.sync".to_string(),
        message: format!("Repository sync completed for {}", repo.name),
        data: summary,
        exit_code: exit_codes::SUCCESS,
    })
}

fn cmd_repo_wipe_db(cli: &CliArgs, args: RepoWipeDbArgs) -> Result<CommandSuccess, CommandError> {
    if !cli.yes {
        return Err(CommandError::validation(
            "repo.wipe-db",
            "This operation is destructive. Re-run with --yes",
        ));
    }

    let state = AppState::load()?;
    let idx = find_repository_index(&state.repositories, &args.selector)?;
    let repo = state.repositories[idx].clone();
    let normalized = Foxy::normalize_repo_url(&repo.address);

    if cli.dry_run {
        return Ok(CommandSuccess {
            action: "repo.wipe-db".to_string(),
            message: "Dry-run: repo wipe-db previewed".to_string(),
            data: json!({"repository": repo.name, "repository_url": normalized, "dry_run": true, "keep_hash_record": args.keep_hash_record}),
            exit_code: exit_codes::SUCCESS,
        });
    }

    ensure_backend_ready();
    let runtime = Runtime::new()
        .map_err(|e| CommandError::operation("repo.wipe-db", format!("Runtime error: {}", e)))?;
    runtime
        .block_on(purge_repository_db_only_by_url_and_path(
            &normalized,
            &repo.path,
        ))
        .map_err(|e| CommandError::operation("repo.wipe-db", format!("Failed: {}", e)))?;
    if !args.keep_hash_record {
        crate::core::tasks::calculate_hashes::forget_verified_hashes_under(&repo.path);
    }

    Ok(CommandSuccess {
        action: "repo.wipe-db".to_string(),
        message: format!("Repository DB wiped for {}", repo.name),
        data: json!({"repository": repo.name, "repository_url": normalized, "keep_hash_record": args.keep_hash_record}),
        exit_code: exit_codes::SUCCESS,
    })
}

fn cmd_repo_force_redownload(
    cli: &CliArgs,
    args: RepoForceRedownloadArgs,
) -> Result<CommandSuccess, CommandError> {
    if !cli.yes {
        return Err(CommandError::validation(
            "repo.force-redownload",
            "This operation is destructive. Re-run with --yes",
        ));
    }

    let state = AppState::load()?;
    let idx = find_repository_index(&state.repositories, &args.selector)?;
    let repo = state.repositories[idx].clone();
    let normalized = Foxy::normalize_repo_url(&repo.address);
    let repo_path = if repo.path.trim().is_empty() {
        None
    } else {
        Some(repo.path.clone())
    };

    if cli.dry_run {
        return Ok(CommandSuccess {
            action: "repo.force-redownload".to_string(),
            message: "Dry-run: force-redownload previewed".to_string(),
            data: json!({"repository": repo.name, "repository_url": normalized, "repository_path": repo_path, "dry_run": true}),
            exit_code: exit_codes::SUCCESS,
        });
    }

    ensure_remote_reachable_before_destructive("repo.force-redownload", &normalized)?;

    // The forced sync purges only this folder's files and rows; a purge by
    // address here would also wipe another folder's copy of the repository.
    let summary = run_repository_sync(
        &repo,
        &state.settings,
        SyncMode::Download,
        progress_output_muted(cli),
        false,
        true,
        WriteTargetApprovals {
            linked: args.approve_linked_targets,
            storage_change: args.approve_storage_change,
        },
    )?;

    Ok(CommandSuccess {
        action: "repo.force-redownload".to_string(),
        message: format!("Force-redownload completed for {}", repo.name),
        data: summary,
        exit_code: exit_codes::SUCCESS,
    })
}

fn default_repository_name_from_address(address: &str) -> String {
    let trimmed = address.trim_end_matches('/');
    let candidate = trimmed.rsplit('/').next().unwrap_or_default().trim();
    if candidate.is_empty() {
        "New Repository".to_string()
    } else {
        candidate.to_string()
    }
}

/// `foxy launch` starts a custom game from the build `repo.json` names, so a
/// sync picks up a `gameBuild` the server added or changed since `repo add`.
fn refresh_game_build(idx: usize) -> Result<(), CommandError> {
    let mut state = AppState::load()?;
    let Some(repo) = state.repositories.get_mut(idx) else {
        return Ok(());
    };
    let repo_url = format!("{}/repo.json", repo.address.trim_end_matches('/'));
    let json = match get(&repo_url).and_then(|response| response.error_for_status()) {
        Ok(response) => match response.json::<Value>() {
            Ok(json) => json,
            Err(err) => {
                log::warn!(
                    "Could not read repo.json to refresh the game build: {}",
                    err
                );
                return Ok(());
            }
        },
        Err(err) => {
            log::warn!(
                "Could not fetch repo.json to refresh the game build: {}",
                err
            );
            return Ok(());
        }
    };
    let game_build = repo_json_game_build(&json);
    if repo.game_build == game_build {
        return Ok(());
    }
    apply_repo_game_build(repo, game_build);
    state.save_repositories()
}

fn apply_remote_addon_manifest(
    repo: &mut Repository,
    addon_manifest: &Value,
    client_side_supported: bool,
) {
    let mut remote_client_side_addons = Vec::new();
    let parse_list = |key: &str, default_enabled: bool, client_side: &mut Vec<String>| {
        addon_manifest
            .get(key)
            .and_then(Value::as_array)
            .map(|mods| {
                mods.iter()
                    .filter_map(|m| {
                        let name = m.get("modName").and_then(Value::as_str)?;
                        let enabled = m
                            .get("enabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(default_enabled);
                        if m.get("clientSide")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            client_side.push(name.to_string());
                        }
                        Some((name.to_string(), enabled))
                    })
                    .collect::<Vec<_>>()
            })
    };

    if let Some(addons) = parse_list("requiredMods", true, &mut remote_client_side_addons) {
        repo.addons = addons;
    }
    if let Some(optional_addons) = parse_list("optionalMods", false, &mut remote_client_side_addons)
    {
        repo.optional_addons = optional_addons;
    }
    repo.remote_client_side_addons = if client_side_supported {
        remote_client_side_addons
    } else {
        Vec::new()
    };
}

fn populate_repo_from_remote_metadata(
    repo: &mut Repository,
    apply_client_parameters: bool,
    apply_dlc_content: bool,
) -> Result<(), String> {
    let base_url = repo.address.trim_end_matches('/');
    let repo_url = format!("{base_url}/repo.json");
    let response = get(&repo_url).map_err(|e| format!("Failed to fetch {}: {}", repo_url, e))?;
    if !response.status().is_success() {
        return Err(format!(
            "Metadata endpoint returned HTTP {}",
            response.status()
        ));
    }
    let json = response
        .json::<Value>()
        .map_err(|e| format!("Failed to parse metadata: {}", e))?;

    let mut addon_manifest = json.clone();
    if json
        .get("foxyMode")
        .and_then(Value::as_str)
        .is_some_and(|mode| !mode.trim().is_empty())
    {
        let foxy_addons_url = format!("{base_url}/foxy_addons.json");
        match get(&foxy_addons_url).and_then(reqwest::blocking::Response::error_for_status) {
            Ok(addons_response) => match addons_response.json::<Value>() {
                Ok(foxy_addons) => addon_manifest = foxy_addons,
                Err(err) => log::warn!(
                    "Failed to parse foxy_addons.json for {} ({}); using repo.json: {}",
                    repo.name,
                    foxy_addons_url,
                    err
                ),
            },
            Err(err) => log::warn!(
                "Failed to fetch foxy_addons.json for {} ({}); using repo.json: {}",
                repo.name,
                foxy_addons_url,
                err
            ),
        }
    }

    let client_side_supported = crate::core::game::registry()
        .active()
        .capabilities()
        .client_side_addons;
    apply_remote_addon_manifest(repo, &addon_manifest, client_side_supported);
    if let Some(servers) = json.get("servers").and_then(Value::as_array) {
        repo.servers = servers
            .iter()
            .filter_map(|server| {
                let name = server.get("name").and_then(Value::as_str)?;
                let address = server.get("address").and_then(Value::as_str)?;
                let port = server.get("port").and_then(Value::as_str)?;
                let password = server
                    .get("password")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let battle_eye = server
                    .get("battleEye")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Some(RepositoryServer {
                    name: name.to_string(),
                    address: address.to_string(),
                    port: port.to_string(),
                    password,
                    battle_eye,
                })
            })
            .collect();
    }

    if let Some(value) = json.get("iconImagePath").and_then(Value::as_str) {
        repo.icon_image_path = value.to_string();
    }
    if let Some(value) = json.get("iconImageChecksum").and_then(Value::as_str) {
        repo.icon_image_checksum = value.to_string();
    }
    if let Some(value) = json.get("repoImagePath").and_then(Value::as_str) {
        repo.repo_image_path = value.to_string();
    }
    if let Some(value) = json.get("repoImageChecksum").and_then(Value::as_str) {
        repo.repo_image_checksum = value.to_string();
    }
    repo.app_update_url = json
        .get("appUpdateUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_default()
        .to_string();
    if let Some(value) = json.get("repoName").and_then(Value::as_str) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            repo.name = trimmed.to_string();
        }
    }
    if apply_client_parameters
        && let Some(value) = json.get("clientParameters").and_then(Value::as_str)
    {
        apply_repo_client_parameters(repo, value);
    }
    if apply_dlc_content && let Some(value) = repo_json_dlc_content_value(&json) {
        apply_repo_dlc_content_from_repo_json(repo, value);
    }
    apply_repo_game_build(repo, repo_json_game_build(&json));
    repo.dlc_compat_content = repo_json_dlc_compat_content(&json);

    Ok(())
}

fn repo_sync_mode_to_backend(mode: RepoSyncMode) -> SyncMode {
    match mode {
        RepoSyncMode::RemoteRefresh => SyncMode::RemoteRefreshOnly,
        RepoSyncMode::QuickCheck => SyncMode::QuickCheckOnly,
        RepoSyncMode::Recheck => SyncMode::RecheckOnly,
        RepoSyncMode::RecheckIntegrity => SyncMode::RecheckIntegrity,
        RepoSyncMode::Download => SyncMode::Download,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_remote_addon_manifest_reads_enabled_and_client_side_flags() {
        let mut repo = Repository::default();
        let manifest = json!({
            "requiredMods": [
                {"modName": "@ace", "enabled": true},
                {"modName": "@disabled_mod", "enabled": false},
                {"modName": "@client_req", "clientSide": true}
            ],
            "optionalMods": [
                {"modName": "@opt_disabled", "enabled": false, "clientSide": true},
                {"modName": "@opt_enabled", "enabled": true}
            ]
        });

        apply_remote_addon_manifest(&mut repo, &manifest, true);

        assert_eq!(
            repo.addons,
            vec![
                ("@ace".to_string(), true),
                ("@disabled_mod".to_string(), false),
                ("@client_req".to_string(), true),
            ]
        );
        assert_eq!(
            repo.optional_addons,
            vec![
                ("@opt_disabled".to_string(), false),
                ("@opt_enabled".to_string(), true),
            ]
        );
        assert_eq!(
            repo.remote_client_side_addons,
            vec!["@client_req".to_string(), "@opt_disabled".to_string()]
        );
    }
}
