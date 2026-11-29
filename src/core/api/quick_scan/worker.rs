use super::super::logging::request_background_repaint;
use super::super::sync_pipeline::summary::{PipelineSummary, StageEntry};
use super::super::*;
use super::diff::quick_local_change_diff_with_preflight;
use super::local_path_preflight::{
    format_local_path_mismatch_message, log_local_path_availability,
    summarize_local_path_availability, suspect_local_path_mismatch,
};
use super::pending_updates::{
    apply_download_target_estimates_to_pending_updates,
    apply_patch_plan_estimates_to_pending_updates, persist_pending_updates,
    refresh_patch_plan_metadata_for_pending_updates,
};
use super::persistent_cache::{load_persistent_addon_hash_cache, save_persistent_addon_hash_cache};
use super::readiness::{
    StartupQuickScanEligibility, launch_quick_scan_repo_startup_eligibility,
    launch_quick_scan_repo_startup_eligibility_with_preflight, repo_has_cached_pending_update,
};
use super::shared_cache::QuickScanSharedCache;
use crate::core::db::{DbValue, params};
use crate::core::models::repository::{REPOSITORY_COLUMNS, repository_from_row};
use crate::core::utils::fetch_json::fetch_json_fresh;

#[cfg(test)]
mod removal_tests;

const STARTUP_REMOTE_CHECK_TIMEOUT: Duration = Duration::from_secs(10);
/// Whole-stage budget for the startup remote probe.
///
/// A backstop for a probe that outlives its own per-request timeout, not a
/// shorter deadline than it: cutting the stage before
/// [`STARTUP_REMOTE_CHECK_TIMEOUT`] would abandon repositories whose server is
/// merely slow, and a slow server that is about to answer "changed" is exactly
/// the answer startup must not lose. Past this budget the outstanding
/// repositories are reported as unknown remote freshness, which is what
/// `conventions/SYNC_ALGO_CONVENTION.md` prescribes for a `repo.json` probe
/// timeout: fall back to the local quick scan and say so in the logs.
const STARTUP_REMOTE_PROBE_BUDGET: Duration =
    Duration::from_secs(STARTUP_REMOTE_CHECK_TIMEOUT.as_secs() + 2);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct StartupRepositoryInstance {
    pub repo_url: String,
    pub local_path: String,
}

fn normalize_startup_repositories(
    repositories: Vec<StartupRepositoryInstance>,
) -> Vec<StartupRepositoryInstance> {
    let mut seen = HashSet::new();
    repositories
        .into_iter()
        .filter_map(|repository| {
            if repository.repo_url.trim().is_empty() || repository.local_path.trim().is_empty() {
                return None;
            }
            let normalized = StartupRepositoryInstance {
                repo_url: crate::core::models::repository::normalize_repository_url(
                    &repository.repo_url,
                ),
                local_path: normalize_instance_path(&repository.local_path),
            };
            seen.insert(normalized.clone()).then_some(normalized)
        })
        .collect()
}

#[derive(Debug, Default)]
pub struct StartupQuickScanPlan {
    pub eligible_repositories: Vec<StartupRepositoryInstance>,
    pub prevalidated_repositories: Vec<StartupRepositoryInstance>,
    pub remote_changed_repositories: Vec<StartupRepositoryInstance>,
    /// Unchanged `repo.json`, but a saved pending update still has to be
    /// confirmed with the server. Routed like [`Self::remote_changed_repositories`].
    pub pending_update_repositories: Vec<StartupRepositoryInstance>,
    /// Probe got no answer. The local quick scan still runs when the repository
    /// is eligible; a later retry probes these again.
    pub remote_unknown_repositories: Vec<StartupRepositoryInstance>,
    /// Probed repositories whose remote checksum matched and that quick scan
    /// cannot scan locally yet. Idle on ordinary launches, but still routed to
    /// a remote recheck after an app update deletes the previous cache.
    pub unchanged_ineligible_repositories: Vec<StartupRepositoryInstance>,
    /// True when eligibility planning ran to completion.
    pub completed: bool,
}

/// What one later probe of repositories that did not answer at launch decided.
#[derive(Debug, Default)]
pub struct StartupProbeRetryPlan {
    pub remote_changed_repositories: Vec<StartupRepositoryInstance>,
    pub pending_update_repositories: Vec<StartupRepositoryInstance>,
    pub still_unknown_repositories: Vec<StartupRepositoryInstance>,
}

/// First retry after the startup checks settle, then the same cadence as a
/// failed app-update check.
pub const STARTUP_PROBE_RETRY_INITIAL: Duration = Duration::from_secs(60);
pub const STARTUP_PROBE_RETRY_INTERVAL: Duration = Duration::from_secs(15 * 60);

pub fn startup_probe_retry_delay(retries_completed: u32) -> Duration {
    if retries_completed == 0 {
        STARTUP_PROBE_RETRY_INITIAL
    } else {
        STARTUP_PROBE_RETRY_INTERVAL
    }
}

/// A retry must not run beside work the user is already waiting on.
pub fn startup_probe_retry_is_blocked(
    sync_running: bool,
    download_running: bool,
    quick_scan_running: bool,
    startup_recheck_queued: bool,
) -> bool {
    sync_running || download_running || quick_scan_running || startup_recheck_queued
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StartupRepositoryRoute {
    RemoteRefresh { pending_update: bool },
    QuickScan { prevalidated: bool },
    Idle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StartupRepositoryFacts {
    pub freshness: RemoteFreshness,
    /// False when this instance was not probed, for example because it has no
    /// database row. That is not [`RemoteFreshness::Unknown`].
    pub probed: bool,
    pub has_pending_update: bool,
    pub eligibility: StartupQuickScanEligibility,
}

pub(crate) fn route_startup_repository(facts: StartupRepositoryFacts) -> StartupRepositoryRoute {
    if !facts.probed {
        return match facts.eligibility {
            StartupQuickScanEligibility::Ineligible => StartupRepositoryRoute::Idle,
            StartupQuickScanEligibility::NeedsBootstrap => StartupRepositoryRoute::QuickScan {
                prevalidated: false,
            },
            StartupQuickScanEligibility::Prevalidated => {
                StartupRepositoryRoute::QuickScan { prevalidated: true }
            }
        };
    }
    match facts.freshness {
        RemoteFreshness::Changed => StartupRepositoryRoute::RemoteRefresh {
            pending_update: false,
        },
        RemoteFreshness::Unchanged if facts.has_pending_update => {
            StartupRepositoryRoute::RemoteRefresh {
                pending_update: true,
            }
        }
        RemoteFreshness::Unknown => match facts.eligibility {
            StartupQuickScanEligibility::Ineligible => StartupRepositoryRoute::Idle,
            StartupQuickScanEligibility::NeedsBootstrap
            | StartupQuickScanEligibility::Prevalidated => StartupRepositoryRoute::QuickScan {
                prevalidated: false,
            },
        },
        RemoteFreshness::Unchanged => match facts.eligibility {
            StartupQuickScanEligibility::Ineligible => StartupRepositoryRoute::Idle,
            StartupQuickScanEligibility::NeedsBootstrap => StartupRepositoryRoute::QuickScan {
                prevalidated: false,
            },
            StartupQuickScanEligibility::Prevalidated => {
                StartupRepositoryRoute::QuickScan { prevalidated: true }
            }
        },
    }
}

pub(crate) fn startup_repository_is_unknown(facts: StartupRepositoryFacts) -> bool {
    facts.probed && facts.freshness == RemoteFreshness::Unknown
}

pub(crate) fn partition_startup_repositories(
    repositories: &[StartupRepositoryInstance],
    facts: &[StartupRepositoryFacts],
) -> StartupQuickScanPlan {
    let mut plan = StartupQuickScanPlan {
        completed: true,
        ..StartupQuickScanPlan::default()
    };
    for (repository, repository_facts) in repositories.iter().zip(facts.iter().copied()) {
        if startup_repository_is_unknown(repository_facts) {
            plan.remote_unknown_repositories.push(repository.clone());
        }
        match route_startup_repository(repository_facts) {
            StartupRepositoryRoute::RemoteRefresh {
                pending_update: true,
            } => {
                plan.pending_update_repositories.push(repository.clone());
            }
            StartupRepositoryRoute::RemoteRefresh {
                pending_update: false,
            } => {
                plan.remote_changed_repositories.push(repository.clone());
            }
            StartupRepositoryRoute::QuickScan { prevalidated } => {
                plan.eligible_repositories.push(repository.clone());
                if prevalidated {
                    plan.prevalidated_repositories.push(repository.clone());
                }
            }
            StartupRepositoryRoute::Idle => {
                if repository_facts.probed
                    && repository_facts.freshness == RemoteFreshness::Unchanged
                {
                    plan.unchanged_ineligible_repositories
                        .push(repository.clone());
                }
            }
        }
    }
    plan
}

/// Startup routing after the previous app version's check cache was deleted.
///
/// Repositories the probe could compare go through a remote recheck so the
/// new build writes its own update cache, including ones quick scan cannot
/// inspect locally yet. A probe that got no answer stays on the local quick
/// scan, the same fallback as an ordinary startup.
pub fn route_startup_after_app_update(
    eligible: Vec<StartupRepositoryInstance>,
    prevalidated: Vec<StartupRepositoryInstance>,
    remote_changed: Vec<StartupRepositoryInstance>,
    pending_updates: Vec<StartupRepositoryInstance>,
    unchanged_ineligible: Vec<StartupRepositoryInstance>,
    remote_unknown: &[StartupRepositoryInstance],
) -> AppUpdateStartupRoute {
    let unknown: HashSet<StartupRepositoryInstance> = remote_unknown.iter().cloned().collect();
    let mut remote_refresh = Vec::new();
    let mut seen = HashSet::new();
    for repository in remote_changed
        .into_iter()
        .chain(pending_updates)
        .chain(unchanged_ineligible)
    {
        if seen.insert(repository.clone()) {
            remote_refresh.push(repository);
        }
    }
    let mut quick_scan = Vec::new();
    for repository in eligible {
        if unknown.contains(&repository) {
            quick_scan.push(repository);
        } else if seen.insert(repository.clone()) {
            remote_refresh.push(repository);
        }
    }
    let prevalidated = prevalidated
        .into_iter()
        .filter(|repository| quick_scan.iter().any(|local| local == repository))
        .collect();
    AppUpdateStartupRoute {
        remote_refresh,
        quick_scan,
        prevalidated,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUpdateStartupRoute {
    pub remote_refresh: Vec<StartupRepositoryInstance>,
    pub quick_scan: Vec<StartupRepositoryInstance>,
    pub prevalidated: Vec<StartupRepositoryInstance>,
}

pub async fn recalculate_hashes_for_addon_by_name(
    repository_url: &str,
    addon_name: &str,
) -> Result<bool> {
    ensure_logger();
    // DATABASE_URL is set once at startup in main.rs to avoid unsafe env::set_var
    // race conditions in multi-threaded context.

    let addon_name = addon_name.trim();
    if addon_name.is_empty() {
        warn!("Addon hash recalculation ignored: addon name is empty");
        return Ok(false);
    }

    let normalized_repo_url =
        crate::core::models::repository::normalize_repository_url(repository_url);

    crate::core::tasks::db_schema_version::ensure_database_ready_for_updates()
        .await
        .map_err(anyhow::Error::msg)?;
    let context = create_context_with_recheck_level(RecheckLevel::DEFAULT).await;
    let tree = Tree::load(context.clone(), &normalized_repo_url).await?;
    if tree.repositories.is_empty() {
        warn!(
            "Addon hash recalculation skipped: repository {} not found in local database",
            normalized_repo_url
        );
        return Ok(false);
    }

    let target_mod_indices: Vec<usize> = tree
        .mods
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| {
            if m.name.eq_ignore_ascii_case(addon_name) {
                Some(idx)
            } else {
                None
            }
        })
        .collect();

    if target_mod_indices.is_empty() {
        warn!(
            "Addon hash recalculation skipped: addon {} not found for repository {}",
            addon_name, normalized_repo_url
        );
        return Ok(false);
    }

    let mut target_file_ids: HashSet<u64> = HashSet::new();
    for mod_idx in target_mod_indices {
        if let Some(mod_node) = tree.mod_nodes.get(mod_idx) {
            for file_idx in &mod_node.files {
                if let Some(file) = tree.files.get(*file_idx) {
                    target_file_ids.insert(file.id);
                }
            }
        }
    }

    if target_file_ids.is_empty() {
        warn!(
            "Addon hash recalculation skipped: addon {} has no files in repository {}",
            addon_name, normalized_repo_url
        );
        return Ok(false);
    }

    info!(
        "Recalculating hashes for addon {} in repository {} (files={})",
        addon_name,
        normalized_repo_url,
        target_file_ids.len()
    );
    calculate_hashes_for_files(context, &normalized_repo_url, &target_file_ids, None, false).await;
    Ok(true)
}

/// Returns repository instances that already have a database row.
pub fn filter_repo_instances_with_db_entry(
    repositories: Vec<StartupRepositoryInstance>,
) -> HashSet<StartupRepositoryInstance> {
    if repositories.is_empty() {
        return HashSet::new();
    }

    let mut candidates: Vec<(StartupRepositoryInstance, (String, String))> = Vec::new();
    let mut urls_seen = HashSet::new();
    let mut normalized_urls: Vec<String> = Vec::new();
    for repository in repositories {
        if repository.repo_url.trim().is_empty() {
            continue;
        }
        let normalized_url =
            crate::core::models::repository::normalize_repository_url(&repository.repo_url);
        let identity = (
            normalized_url.clone(),
            normalize_instance_path(&repository.local_path),
        );
        if urls_seen.insert(normalized_url.clone()) {
            normalized_urls.push(normalized_url);
        }
        candidates.push((repository, identity));
    }
    if normalized_urls.is_empty() {
        return HashSet::new();
    }

    let Some(rt) = background_runtime() else {
        warn!("Shared background runtime unavailable for startup recheck DB-entry filter");
        return HashSet::new();
    };

    rt.block_on(async move {
        ensure_logger();
        if let Err(message) =
            crate::core::tasks::db_schema_version::ensure_database_ready_for_updates().await
        {
            warn!("Startup recheck DB-entry filter skipped: {}", message);
            return HashSet::new();
        }
        let context = crate::core::tasks::create_context::shared_background_context().await;
        let placeholders = vec!["?"; normalized_urls.len()].join(", ");
        let sql = format!(
            "SELECT remote_url, local_path FROM repositories WHERE remote_url IN ({placeholders})"
        );
        let values: Vec<DbValue> = normalized_urls.into_iter().map(DbValue::from).collect();
        let known_instances: HashSet<(String, String)> =
            match context.db().query_all(&sql, values).await {
                Ok(rows) => rows
                    .iter()
                    .filter_map(|row| {
                        Some((
                            row.get_string("remote_url").ok()?,
                            normalize_instance_path(&row.get_string("local_path").ok()?),
                        ))
                    })
                    .collect(),
                Err(err) => {
                    warn!(
                        "Failed to query repositories for startup recheck DB-entry filter: {}",
                        err
                    );
                    return HashSet::new();
                }
            };
        candidates
            .into_iter()
            .filter(|(_, identity)| known_instances.contains(identity))
            .map(|(repository, _)| repository)
            .collect()
    })
}

pub fn plan_startup_quick_scan_repos(
    repositories: Vec<StartupRepositoryInstance>,
) -> StartupQuickScanPlan {
    if repositories.is_empty() {
        return StartupQuickScanPlan::default();
    }

    // Repository identity is `(remote_url, local_path)`. Only collapse exact
    // duplicates; the same URL installed in another folder is independent.
    let normalized_unique = normalize_startup_repositories(repositories);
    if normalized_unique.is_empty() {
        return StartupQuickScanPlan::default();
    }

    let Some(rt) = background_runtime() else {
        warn!("Shared background runtime unavailable for startup quick scan filtering");
        return StartupQuickScanPlan::default();
    };

    rt.block_on(async move {
        ensure_logger();
        // DATABASE_URL is set once at startup in main.rs to avoid unsafe env::set_var
        // race conditions in multi-threaded context.

        if let Err(message) =
            crate::core::tasks::db_schema_version::ensure_database_ready_for_updates().await
        {
            warn!("Startup quick scan skipped: {}", message);
            return StartupQuickScanPlan {
                completed: true,
                ..Default::default()
            };
        }
        let context = crate::core::tasks::create_context::shared_background_context().await;

        // Keep local eligibility independent from network latency.
        let remote_probe = startup_remote_changed_repositories(context.clone(), &normalized_unique);
        let local_eligibility = async {
            let mut join_set: JoinSet<(StartupRepositoryInstance, StartupQuickScanEligibility)> =
                JoinSet::new();
            for repository in normalized_unique.iter().cloned() {
                // The manifest cache locates the accepted empty-publication record, so an
                // enabled addon the server publishes empty stays eligible after Refresh.
                let context = Arc::new(
                    (*context)
                        .clone()
                        .with_target_local_path(repository.local_path.clone())
                        .with_manifest_cache(
                            crate::core::utils::manifest_cache::ManifestCache::in_space(
                                &crate::core::game::spaces::active_game_space_dir(),
                            ),
                        ),
                );
                join_set.spawn(async move {
                    let eligibility =
                        launch_quick_scan_repo_startup_eligibility(context, &repository.repo_url)
                            .await;
                    (repository, eligibility)
                });
            }

            let mut eligible_set = HashSet::new();
            let mut prevalidated_set = HashSet::new();
            while let Some(joined) = join_set.join_next().await {
                if let Ok((repository, eligibility)) = joined {
                    match eligibility {
                        StartupQuickScanEligibility::Ineligible => {}
                        StartupQuickScanEligibility::NeedsBootstrap => {
                            eligible_set.insert(repository);
                        }
                        StartupQuickScanEligibility::Prevalidated => {
                            prevalidated_set.insert(repository.clone());
                            eligible_set.insert(repository);
                        }
                    }
                }
            }
            (eligible_set, prevalidated_set)
        };
        let (probe, (eligible_set, prevalidated_set)) =
            tokio::join!(remote_probe, local_eligibility);
        let pending = repositories_with_pending_updates(&context, &normalized_unique).await;
        let facts: Vec<StartupRepositoryFacts> = normalized_unique
            .iter()
            .map(|repository| {
                let probed = probe.changed.contains(repository)
                    || probe.unchanged.contains(repository)
                    || probe.unknown.contains(repository);
                let freshness = if probe.changed.contains(repository) {
                    RemoteFreshness::Changed
                } else if probe.unknown.contains(repository) {
                    RemoteFreshness::Unknown
                } else {
                    RemoteFreshness::Unchanged
                };
                let eligibility = if !eligible_set.contains(repository) {
                    StartupQuickScanEligibility::Ineligible
                } else if prevalidated_set.contains(repository) {
                    StartupQuickScanEligibility::Prevalidated
                } else {
                    StartupQuickScanEligibility::NeedsBootstrap
                };
                StartupRepositoryFacts {
                    freshness,
                    probed,
                    has_pending_update: pending.contains(repository),
                    eligibility,
                }
            })
            .collect();
        for (repository, repository_facts) in normalized_unique.iter().zip(facts.iter().copied()) {
            if matches!(
                route_startup_repository(repository_facts),
                StartupRepositoryRoute::RemoteRefresh {
                    pending_update: true
                }
            ) {
                info!(
                    "Startup route PendingUpdate for repo={}",
                    repository.repo_url
                );
            }
        }
        let plan = partition_startup_repositories(&normalized_unique, &facts);
        log_startup_probe(
            "startup_probe",
            &probe,
            plan.pending_update_repositories.len(),
        );
        plan
    })
}

/// What one `repo.json` probe learned about a repository's remote freshness.
///
/// `Unknown` is not `Unchanged`. A server that is down, slow, or serving a
/// checksum this repository cannot be compared against tells us nothing, and
/// reporting that as "up to date" is how a real remote update goes unnoticed
/// until the user rechecks by hand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RemoteFreshness {
    Changed,
    Unchanged,
    Unknown,
}

/// Decide freshness from the remote `repo.json` checksum and what the database
/// already knows about this repository instance.
///
/// The stored remote checksum is the authoritative comparison: it is the value
/// this same field held the last time the repository was refreshed, so it is
/// always the remote's own algorithm and a difference means the published
/// repository moved. The local rollup is only a fallback for an instance that
/// has never completed a refresh, and it is comparable only when both sides
/// are the same width - a FoxyMode repository stores a BLAKE3 rollup locally
/// while `repo.json` may publish a SHA-1, and comparing those can only ever
/// produce a false "changed".
pub(crate) fn remote_freshness(
    remote_checksum: &str,
    stored_remote_checksum: &str,
    local_checksum: &str,
) -> RemoteFreshness {
    let remote = remote_checksum.trim();
    if remote.is_empty() {
        return RemoteFreshness::Unknown;
    }
    let stored_remote = stored_remote_checksum.trim();
    if !stored_remote.is_empty() {
        return if remote.eq_ignore_ascii_case(stored_remote) {
            RemoteFreshness::Unchanged
        } else {
            RemoteFreshness::Changed
        };
    }
    let local = local_checksum.trim();
    if local.is_empty() {
        return RemoteFreshness::Changed;
    }
    if remote.len() != local.len() {
        return RemoteFreshness::Unknown;
    }
    if remote.eq_ignore_ascii_case(local) {
        RemoteFreshness::Unchanged
    } else {
        RemoteFreshness::Changed
    }
}

struct StartupRemoteProbe {
    changed: HashSet<StartupRepositoryInstance>,
    unchanged: HashSet<StartupRepositoryInstance>,
    unknown: HashSet<StartupRepositoryInstance>,
    probed: usize,
    answered: usize,
    elapsed: Duration,
    first_answer: Option<Duration>,
    last_answer: Option<Duration>,
    recorded: bool,
}

async fn startup_remote_changed_repositories(
    context: Arc<FoxyContext>,
    repositories: &[StartupRepositoryInstance],
) -> StartupRemoteProbe {
    let empty = || StartupRemoteProbe {
        changed: HashSet::new(),
        unchanged: HashSet::new(),
        unknown: HashSet::new(),
        probed: 0,
        answered: 0,
        elapsed: Duration::ZERO,
        first_answer: None,
        last_answer: None,
        recorded: false,
    };
    if repositories.is_empty() {
        return empty();
    }
    let started = Instant::now();

    let normalized_urls = repositories
        .iter()
        .map(|repository| repository.repo_url.clone())
        .collect::<Vec<_>>();
    let placeholders = vec!["?"; normalized_urls.len()].join(", ");
    let sql = format!(
        "SELECT remote_url, local_path, local_checksum, remote_checksum \
         FROM repositories WHERE remote_url IN ({placeholders})"
    );
    let values: Vec<DbValue> = normalized_urls.into_iter().map(DbValue::from).collect();
    let rows: Vec<(String, String, String, String)> =
        match context.db().query_all(&sql, values).await {
            Ok(rows) => rows
                .iter()
                .filter_map(|row| {
                    Some((
                        row.get_string("remote_url").ok()?,
                        row.get_string("local_path").ok()?,
                        row.get_string("local_checksum").ok()?,
                        row.get_string("remote_checksum").ok()?,
                    ))
                })
                .collect(),
            Err(err) => {
                warn!(
                    "Failed to load repositories for startup remote checksum probe: {}",
                    err
                );
                return empty();
            }
        };

    let mut join_set: JoinSet<(StartupRepositoryInstance, RemoteFreshness)> = JoinSet::new();
    let mut outstanding: HashSet<StartupRepositoryInstance> = HashSet::new();
    for repository in repositories {
        let Some((_, _, local_checksum, stored_remote_checksum)) =
            rows.iter().find(|(repo_url, local_path, _, _)| {
                repo_url == &repository.repo_url
                    && normalize_instance_path(local_path) == repository.local_path
            })
        else {
            continue;
        };
        let repository = repository.clone();
        outstanding.insert(repository.clone());
        let repo_url = repository.repo_url.clone();
        let local_checksum = local_checksum.clone();
        let stored_remote_checksum = stored_remote_checksum.clone();
        let context = context.clone();
        join_set.spawn(async move {
            let repo_json_url = format!("{}repo.json", repo_url);
            let remote_result = tokio::time::timeout(
                STARTUP_REMOTE_CHECK_TIMEOUT,
                fetch_json_fresh(context, &repo_json_url),
            )
            .await;
            let remote_checksum = match remote_result {
                Ok(Ok(data)) => data
                    .get("checksum")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                Ok(Err(err)) => {
                    debug!(
                        "Startup remote checksum probe could not reach {}: {}",
                        repo_url, err
                    );
                    return (repository, RemoteFreshness::Unknown);
                }
                Err(_) => {
                    debug!(
                        "Startup remote checksum probe timed out for {} after {:?}",
                        repo_url, STARTUP_REMOTE_CHECK_TIMEOUT
                    );
                    return (repository, RemoteFreshness::Unknown);
                }
            };
            let freshness = remote_freshness(
                &remote_checksum,
                &stored_remote_checksum,
                &local_checksum,
            );
            match freshness {
                RemoteFreshness::Changed => info!(
                    "Startup remote checksum changed for repo={} stored_remote={} remote={}",
                    repo_url, stored_remote_checksum, remote_checksum
                ),
                RemoteFreshness::Unknown => debug!(
                    "Startup remote freshness unknown for repo={}: remote checksum is not comparable with local state",
                    repo_url
                ),
                RemoteFreshness::Unchanged => {}
            }
            (repository, freshness)
        });
    }

    let probed = join_set.len();
    let mut probe = empty();
    let mut answered = 0usize;
    // When the first and the last branch answered: a slow host shows up as
    // the gap between the two, not as a slow probe overall.
    let mut first_answer: Option<Duration> = None;
    let mut last_answer: Option<Duration> = None;
    let deadline = tokio::time::Instant::now() + STARTUP_REMOTE_PROBE_BUDGET;
    loop {
        match tokio::time::timeout_at(deadline, join_set.join_next()).await {
            Ok(None) => break,
            Ok(Some(Ok((repository, freshness)))) => {
                answered += 1;
                outstanding.remove(&repository);
                first_answer.get_or_insert(started.elapsed());
                last_answer = Some(started.elapsed());
                match freshness {
                    RemoteFreshness::Changed => {
                        probe.changed.insert(repository);
                    }
                    RemoteFreshness::Unchanged => {
                        probe.unchanged.insert(repository);
                    }
                    RemoteFreshness::Unknown => {
                        probe.unknown.insert(repository);
                    }
                }
            }
            Ok(Some(Err(err))) => {
                answered += 1;
                warn!("Startup remote checksum probe task failed: {}", err);
            }
            Err(_) => {
                warn!(
                    "Startup remote checksum probe budget of {:?} elapsed with {} of {} repositories unanswered; their remote freshness is unknown and the local quick scan decides",
                    STARTUP_REMOTE_PROBE_BUDGET,
                    probed.saturating_sub(answered),
                    probed
                );
                break;
            }
        }
    }
    // Everything the budget cut off, or whose task failed, is unknown too.
    let unanswered = outstanding.len();
    if unanswered > 0 || !probe.unknown.is_empty() {
        warn!(
            "Startup remote freshness is unknown for {} of {} repositories ({} unreachable or not comparable, {} unanswered); the local quick scan decides for those",
            probe.unknown.len() + unanswered,
            probed,
            probe.unknown.len(),
            unanswered
        );
    }
    probe.unknown.extend(outstanding);
    probe.probed = probed;
    probe.answered = answered;
    probe.elapsed = started.elapsed();
    probe.first_answer = first_answer;
    probe.last_answer = last_answer;
    probe.recorded = true;
    probe
}

fn log_startup_probe(op: &str, probe: &StartupRemoteProbe, pending: usize) {
    if !probe.recorded {
        return;
    }
    let unknown = probe.unknown.len();
    if op == "startup_probe_retry" {
        info!(
            "Startup probe retry: repos={} answered={} changed={} pending={} still_unknown={}",
            probe.probed,
            probe.answered,
            probe.changed.len(),
            pending,
            unknown
        );
    }
    let mut fields = vec![
        ("repos", probe.probed.to_string()),
        ("answered", probe.answered.to_string()),
        ("changed", probe.changed.len().to_string()),
        ("unknown", unknown.to_string()),
        ("pending", pending.to_string()),
    ];
    if op == "startup_probe_retry" {
        fields.push(("still_unknown", unknown.to_string()));
    }
    fields.push((
        "first_answer_s",
        probe
            .first_answer
            .map_or_else(|| "na".to_string(), |d| format!("{:.3}", d.as_secs_f64())),
    ));
    fields.push((
        "last_answer_s",
        probe
            .last_answer
            .map_or_else(|| "na".to_string(), |d| format!("{:.3}", d.as_secs_f64())),
    ));
    fields.push((
        "outcome",
        if unknown == 0 { "complete" } else { "partial" }.to_string(),
    ));
    fields.push((
        "op_id",
        super::super::logging::startup_operation_id().to_string(),
    ));
    info!(
        "{}",
        crate::core::utils::speed_of_light::sol_line(
            op,
            0,
            probe.elapsed,
            &crate::core::utils::speed_of_light::SolLight::SelfBaseline,
            &fields,
        )
    );
}

async fn repositories_with_pending_updates(
    context: &FoxyContext,
    repositories: &[StartupRepositoryInstance],
) -> HashSet<StartupRepositoryInstance> {
    if repositories.is_empty() {
        return HashSet::new();
    }
    let wanted: HashSet<StartupRepositoryInstance> = repositories.iter().cloned().collect();
    let mut urls = Vec::new();
    let mut seen_urls = HashSet::new();
    for repository in repositories {
        if seen_urls.insert(repository.repo_url.clone()) {
            urls.push(repository.repo_url.clone());
        }
    }
    let placeholders = vec!["?"; urls.len()].join(", ");
    let sql = format!(
        "SELECT repository_url, local_path FROM pending_updates WHERE repository_url IN ({placeholders})"
    );
    let values: Vec<DbValue> = urls.into_iter().map(DbValue::from).collect();
    match context.db().query_all(&sql, values).await {
        Ok(rows) => rows
            .iter()
            .filter_map(|row| {
                let repo_url = crate::core::models::repository::normalize_repository_url(
                    &row.get_string("repository_url").ok()?,
                );
                let local_path = normalize_instance_path(&row.get_string("local_path").ok()?);
                let instance = StartupRepositoryInstance {
                    repo_url,
                    local_path,
                };
                wanted.contains(&instance).then_some(instance)
            })
            .collect(),
        Err(err) => {
            warn!(
                "Failed to load pending updates for startup routing: {}",
                err
            );
            HashSet::new()
        }
    }
}

/// Probe repositories that did not answer at launch, and route the answers the
/// same way startup does. Unchanged repositories with no saved pending update
/// are left as the launch quick scan already decided them.
pub fn plan_startup_probe_retry(
    repositories: Vec<StartupRepositoryInstance>,
) -> StartupProbeRetryPlan {
    if repositories.is_empty() {
        return StartupProbeRetryPlan::default();
    }
    let Some(rt) = background_runtime() else {
        warn!("Shared background runtime unavailable for startup probe retry");
        return StartupProbeRetryPlan {
            still_unknown_repositories: repositories,
            ..StartupProbeRetryPlan::default()
        };
    };
    rt.block_on(async move {
        ensure_logger();
        if let Err(message) =
            crate::core::tasks::db_schema_version::ensure_database_ready_for_updates().await
        {
            warn!("Startup probe retry skipped: {}", message);
            return StartupProbeRetryPlan {
                still_unknown_repositories: repositories,
                ..StartupProbeRetryPlan::default()
            };
        }
        let context = crate::core::tasks::create_context::shared_background_context().await;
        let normalized = normalize_startup_repositories(repositories);
        let probe = startup_remote_changed_repositories(context.clone(), &normalized).await;
        let pending = repositories_with_pending_updates(&context, &normalized).await;
        let mut retry = StartupProbeRetryPlan::default();
        for repository in &normalized {
            let probed = probe.changed.contains(repository)
                || probe.unchanged.contains(repository)
                || probe.unknown.contains(repository);
            let freshness = if probe.changed.contains(repository) {
                RemoteFreshness::Changed
            } else if probe.unknown.contains(repository) {
                RemoteFreshness::Unknown
            } else {
                RemoteFreshness::Unchanged
            };
            let facts = StartupRepositoryFacts {
                freshness,
                probed,
                has_pending_update: pending.contains(repository),
                eligibility: StartupQuickScanEligibility::Ineligible,
            };
            if startup_repository_is_unknown(facts) {
                retry.still_unknown_repositories.push(repository.clone());
            }
            match route_startup_repository(facts) {
                StartupRepositoryRoute::RemoteRefresh {
                    pending_update: true,
                } => {
                    retry.pending_update_repositories.push(repository.clone());
                }
                StartupRepositoryRoute::RemoteRefresh {
                    pending_update: false,
                } => {
                    retry.remote_changed_repositories.push(repository.clone());
                }
                StartupRepositoryRoute::QuickScan { .. } | StartupRepositoryRoute::Idle => {}
            }
        }
        log_startup_probe(
            "startup_probe_retry",
            &probe,
            retry.pending_update_repositories.len(),
        );
        retry
    })
}

struct QuickScanWorkerRepoOutcome {
    result: QuickScanResult,
    stage: StageEntry,
}

/// Canonicalize a download folder so quick-scan instance identity matches the
/// repository row, the pending-update key, and the UI's `repository.path`.
fn normalize_instance_path(local_path: &str) -> String {
    crate::core::utils::content_hash::normalize_path(local_path)
}

/// Normalized download folders of every repository instance stored for `repo_url`.
/// Two installs of the same URL (independent, or repository-space entries) each
/// have their own row, so they are scanned independently.
async fn load_repository_instance_paths(context: &FoxyContext, repo_url: &str) -> Vec<String> {
    match context
        .db()
        .query_all(
            "SELECT local_path FROM repositories WHERE remote_url = ?",
            params![repo_url],
        )
        .await
    {
        Ok(rows) => {
            let mut seen = HashSet::new();
            rows.iter()
                .filter_map(|row| row.get_string("local_path").ok())
                .map(|path| normalize_instance_path(&path))
                .filter(|path| seen.insert(path.clone()))
                .collect()
        }
        Err(err) => {
            warn!(
                "Failed to load repository instances for quick scan {}: {}",
                repo_url, err
            );
            Vec::new()
        }
    }
}

async fn run_quick_scan_worker_repo(
    base_context: Arc<FoxyContext>,
    shared_cache: Arc<Mutex<QuickScanSharedCache>>,
    normalized_repo_url: String,
    target_local_path: String,
    already_eligible: bool,
    force_fresh_addon_hash: bool,
    progress_result_tx: Option<StdSender<QuickScanProgressEvent>>,
) -> QuickScanWorkerRepoOutcome {
    let repo_started_at = Instant::now();
    // Scope every DB lookup, tree load, eligibility check and pending-update
    // write to this specific folder instance so two installs of the same URL do
    // not bleed status into each other.
    let context = Arc::new(
        (*base_context)
            .clone()
            .with_target_local_path(target_local_path.clone()),
    );
    let instance_rows: Vec<_> = match context
        .db()
        .query_all(
            &format!("SELECT {REPOSITORY_COLUMNS} FROM repositories WHERE remote_url = ?"),
            params![&normalized_repo_url],
        )
        .await
    {
        Ok(rows) => rows
            .iter()
            .filter_map(|row| repository_from_row(row).ok())
            .collect(),
        Err(_) => Vec::new(),
    };
    let instance_key = normalize_instance_path(&target_local_path);
    let repo_name = instance_rows
        .iter()
        .find(|repo| normalize_instance_path(&repo.local_path) == instance_key)
        .or_else(|| instance_rows.first())
        .map(|repo| repo.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| normalized_repo_url.clone());

    info!(
        "Quick scan worker started: repo={} folder={:?}",
        repo_name, target_local_path
    );

    let has_cached =
        repo_has_cached_pending_update(&context.db(), &normalized_repo_url, &target_local_path)
            .await;
    if force_fresh_addon_hash {
        debug!(
            "Quick scan forcing fresh addon-hash probing for repo={}",
            normalized_repo_url
        );
    }
    let (eligibility, eligibility_preflight) = if already_eligible {
        (StartupQuickScanEligibility::Prevalidated, None)
    } else {
        launch_quick_scan_repo_startup_eligibility_with_preflight(
            context.clone(),
            &normalized_repo_url,
        )
        .await
    };
    let can_produce_result = !matches!(eligibility, StartupQuickScanEligibility::Ineligible);
    // Reuse only positive startup preflights; negative ones are stricter than scan preflights.
    let reusable_preflight = eligibility_preflight.filter(|preflight| preflight.remote_ready);

    let addon_states_before = match shared_cache.lock() {
        Ok(guard) => guard.addon_state_by_path.len(),
        Err(poisoned) => poisoned.into_inner().addon_state_by_path.len(),
    };

    let progress_sender = progress_result_tx.as_ref().map(|_| {
        let (tx, _) = tokio::sync::broadcast::channel::<ProgressEvent>(1024);
        tx
    });
    let progress_forwarder = progress_sender.as_ref().and_then(|sender| {
        let progress_result_tx = progress_result_tx.clone()?;
        let repo_url = normalized_repo_url.clone();
        let local_path = target_local_path.clone();
        let mut rx = sender.subscribe();
        Some(tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        if progress_result_tx
                            .send(QuickScanProgressEvent {
                                repo_url: repo_url.clone(),
                                local_path: local_path.clone(),
                                event,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        }))
    });

    let mut mods = quick_local_change_diff_with_preflight(
        context.clone(),
        &normalized_repo_url,
        None,
        None,
        progress_sender.as_ref(),
        true,
        already_eligible,
        force_fresh_addon_hash,
        Some(&shared_cache),
        reusable_preflight,
        super::diff::PreHashedFiles::None,
    )
    .await;
    drop(progress_sender);
    if let Some(forwarder) = progress_forwarder {
        let _ = forwarder.await;
    }

    let addon_states_after = match shared_cache.lock() {
        Ok(guard) => guard.addon_state_by_path.len(),
        Err(poisoned) => poisoned.into_inner().addon_state_by_path.len(),
    };
    let new_addon_states = addon_states_after.saturating_sub(addon_states_before);
    let mut has_updates = mods.iter().any(|m| m.needs_update);

    let skipped = (!can_produce_result && mods.is_empty()) || context.hash_evidence.is_incomplete();
    if has_updates
        && already_eligible
        && let Ok(tree) = Tree::load(context.clone(), &normalized_repo_url).await
    {
        let availability = summarize_local_path_availability(&tree);
        log_local_path_availability(&repo_name, &availability);
        if suspect_local_path_mismatch(&availability) {
            let message = format_local_path_mismatch_message(&repo_name, &availability);
            warn!("{message}");
            return QuickScanWorkerRepoOutcome {
                result: QuickScanResult {
                    repo_url: normalized_repo_url,
                    local_path: target_local_path,
                    mods: Vec::new(),
                    skipped: true,
                },
                stage: StageEntry::new(&repo_name, repo_started_at.elapsed())
                    .with("skipped", true)
                    .with("reason", "local_path_mismatch")
                    .with("had_cached", has_cached),
            };
        }
    }
    if has_updates {
        let pending_mod_names: HashSet<String> = mods
            .iter()
            .filter(|m| m.needs_update)
            .map(|m| m.name.to_lowercase())
            .collect();
        let refreshed_files = refresh_patch_plan_metadata_for_pending_updates(
            context.clone(),
            &normalized_repo_url,
            Some(&pending_mod_names),
        )
        .await;
        if refreshed_files > 0 {
            if let Some(adjusted_mods) = apply_download_target_estimates_to_pending_updates(
                context.clone(),
                &normalized_repo_url,
                &mods,
            )
            .await
            {
                mods = adjusted_mods;
                has_updates = mods.iter().any(|m| m.needs_update);
            } else if let Some(adjusted_mods) = apply_patch_plan_estimates_to_pending_updates(
                context.clone(),
                &normalized_repo_url,
                &mods,
            )
            .await
            {
                mods = adjusted_mods;
                has_updates = mods.iter().any(|m| m.needs_update);
            }
        }
        info!(
            "Quick scan pending update: repo={} mods_with_updates={} cached={}",
            normalized_repo_url,
            mods.iter().filter(|m| m.needs_update).count(),
            has_cached
        );
        persist_pending_updates(context.clone(), &normalized_repo_url, &mods).await;
    } else if skipped {
        info!(
            "Quick scan skipped: repo={} remote checksum metadata is not ready",
            normalized_repo_url
        );
    } else {
        if has_cached
            && let Err(err) =
                clear_pending_update_for_context(context.clone(), &normalized_repo_url).await
        {
            warn!(
                "Failed to clear cached updates after clean quick scan for {}: {}",
                normalized_repo_url, err
            );
        }
        info!(
            "Quick scan clean: repo={} cached={}",
            normalized_repo_url, has_cached
        );
    }

    let mods_total = mods.len();
    let mods_with_updates = mods.iter().filter(|m| m.needs_update).count();
    let result = QuickScanResult {
        repo_url: normalized_repo_url,
        local_path: target_local_path,
        mods,
        skipped,
    };
    let stage = StageEntry::new(&repo_name, repo_started_at.elapsed())
        .with("has_updates", has_updates)
        .with("mods_with_updates", mods_with_updates)
        .with("mods_total", mods_total)
        .with("had_cached", has_cached)
        .with("new_addon_states", new_addon_states);
    info!(
        "Quick scan worker finished: repo={} elapsed={:.2?}",
        repo_name,
        repo_started_at.elapsed()
    );

    QuickScanWorkerRepoOutcome { result, stage }
}

pub fn spawn_quick_local_scan(
    repo_urls: Vec<String>,
    prevalidated_repo_urls: HashSet<String>,
    force_fresh_addon_hash_repo_urls: HashSet<String>,
    result_tx: StdSender<QuickScanResult>,
    progress_result_tx: Option<StdSender<QuickScanProgressEvent>>,
    repaint_ctx: Option<egui::Context>,
) -> std::thread::JoinHandle<()> {
    let repositories = repo_urls
        .into_iter()
        .map(|repo_url| StartupRepositoryInstance {
            repo_url,
            local_path: String::new(),
        })
        .collect();
    let prevalidated_repositories = prevalidated_repo_urls
        .into_iter()
        .map(|repo_url| StartupRepositoryInstance {
            repo_url,
            local_path: String::new(),
        })
        .collect();
    let force_fresh_addon_hash_repositories = force_fresh_addon_hash_repo_urls
        .into_iter()
        .map(|repo_url| StartupRepositoryInstance {
            repo_url,
            local_path: String::new(),
        })
        .collect();
    spawn_quick_local_scan_instances(
        repositories,
        prevalidated_repositories,
        force_fresh_addon_hash_repositories,
        result_tx,
        progress_result_tx,
        repaint_ctx,
    )
}

pub fn spawn_quick_local_scan_instances(
    repositories: Vec<StartupRepositoryInstance>,
    prevalidated_repositories: HashSet<StartupRepositoryInstance>,
    force_fresh_addon_hash_repositories: HashSet<StartupRepositoryInstance>,
    result_tx: StdSender<QuickScanResult>,
    progress_result_tx: Option<StdSender<QuickScanProgressEvent>>,
    repaint_ctx: Option<egui::Context>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        info!(
            "Quick scan worker spawned for {} repositories (prevalidated={} force_fresh_addon_hash={})",
            repositories.len(),
            prevalidated_repositories.len(),
            force_fresh_addon_hash_repositories.len()
        );
        let Some(rt) = background_runtime() else {
            error!("Shared background runtime unavailable for quick scan");
            return;
        };
        rt.block_on(async move {
            ensure_logger();
            // DATABASE_URL is set once at startup in main.rs to avoid unsafe env::set_var
            // race conditions in multi-threaded context.

            if let Err(message) =
                crate::core::tasks::db_schema_version::ensure_database_ready_for_updates().await
            {
                warn!("Quick scan skipped: {}", message);
                for repository in repositories {
                    let result = QuickScanResult {
                        repo_url: crate::core::models::repository::normalize_repository_url(
                            &repository.repo_url,
                        ),
                        local_path: normalize_instance_path(&repository.local_path),
                        mods: Vec::new(),
                        skipped: true,
                    };
                    if result_tx.send(result).is_ok() {
                        request_background_repaint(repaint_ctx.as_ref());
                    }
                }
                return;
            }
            let context = crate::core::tasks::create_context::shared_background_context().await;
            let shared_cache: Arc<Mutex<QuickScanSharedCache>> =
                Arc::new(Mutex::new(QuickScanSharedCache::default()));
            let persistent_addon_cache = load_persistent_addon_hash_cache();
            if !persistent_addon_cache.is_empty() {
                info!(
                    "Loaded quick-scan addon hash cache entries={}",
                    persistent_addon_cache.len()
                );
                match shared_cache.lock() {
                    Ok(mut guard) => {
                        guard.persistent_addon_hash_by_path = persistent_addon_cache;
                    }
                    Err(poisoned) => {
                        let mut guard = poisoned.into_inner();
                        guard.persistent_addon_hash_by_path = persistent_addon_cache;
                    }
                }
            }
            let worker_started_at = Instant::now();
            let operation_id = next_operation_id("quick-scan");
            let context = Arc::new(
                (*context)
                    .clone()
                    .with_operation_id(operation_id.as_str()),
            );
            let repo_total = repositories.len();
            let mut summary = PipelineSummary::new(
                operation_id.clone(),
                "QuickScan",
                format!("{} repositories", repo_total),
                worker_started_at,
            );

            let mut join_set: JoinSet<QuickScanWorkerRepoOutcome> = JoinSet::new();
            let mut scheduled_repositories = HashSet::new();
            for repository in repositories {
                let normalized_repo_url =
                    crate::core::models::repository::normalize_repository_url(
                        &repository.repo_url,
                    );
                let normalized_repository = StartupRepositoryInstance {
                    repo_url: normalized_repo_url.clone(),
                    local_path: normalize_instance_path(&repository.local_path),
                };
                if !scheduled_repositories.insert(normalized_repository.clone()) {
                    continue;
                }
                let url_wide_target = StartupRepositoryInstance {
                    repo_url: normalized_repo_url.clone(),
                    local_path: String::new(),
                };
                let already_eligible = prevalidated_repositories
                    .contains(&normalized_repository)
                    || prevalidated_repositories.contains(&url_wide_target);
                let force_fresh_addon_hash = force_fresh_addon_hash_repositories
                    .contains(&normalized_repository)
                    || force_fresh_addon_hash_repositories.contains(&url_wide_target);
                // Expand the URL into every folder instance and scan each one
                // independently. A URL with no DB row yet (never synced) still
                // gets a single empty-folder pass so it reports a result.
                let mut instance_paths = if normalized_repository.local_path.is_empty() {
                    load_repository_instance_paths(context.as_ref(), &normalized_repo_url).await
                } else {
                    vec![normalized_repository.local_path]
                };
                if instance_paths.is_empty() {
                    instance_paths.push(String::new());
                }
                for target_local_path in instance_paths {
                    join_set.spawn(run_quick_scan_worker_repo(
                        context.clone(),
                        shared_cache.clone(),
                        normalized_repo_url.clone(),
                        target_local_path,
                        already_eligible,
                        force_fresh_addon_hash,
                        progress_result_tx.clone(),
                    ));
                }
            }

            while let Some(joined) = join_set.join_next().await {
                match joined {
                    Ok(outcome) => {
                        if result_tx.send(outcome.result).is_ok() {
                            request_background_repaint(repaint_ctx.as_ref());
                        }
                        summary.push(outcome.stage);
                    }
                    Err(err) => {
                        warn!("Quick scan worker repo task failed: {}", err);
                    }
                }
            }

            let (should_persist_addon_cache, addon_cache_entries, total_addon_states) = match shared_cache.lock() {
                Ok(guard) => (
                    guard.persistent_dirty,
                    guard.persistent_addon_hash_by_path.clone(),
                    guard.addon_state_by_path.len(),
                ),
                Err(poisoned) => {
                    let guard = poisoned.into_inner();
                    (
                        guard.persistent_dirty,
                        guard.persistent_addon_hash_by_path.clone(),
                        guard.addon_state_by_path.len(),
                    )
                }
            };

            info!(
                "Quick scan cache summary: cached_addon_states={} persistent_entries={} persistent_dirty={}",
                total_addon_states, addon_cache_entries.len(), should_persist_addon_cache
            );
            if should_persist_addon_cache {
                save_persistent_addon_hash_cache(&addon_cache_entries);
                info!(
                    "Saved quick-scan addon hash cache entries={}",
                    addon_cache_entries.len()
                );
            }
            summary.log_table("completed");
            info!(
                "Quick scan worker finished: op={} repositories={} elapsed={:.2?}",
                operation_id,
                repo_total,
                worker_started_at.elapsed()
            );
            info!(
                "Quick scan ready {:.2?} after app start",
                super::super::logging::PROCESS_START.elapsed()
            );
        });
    })
}

#[cfg(test)]
mod tests {
    use super::{
        RemoteFreshness, StartupQuickScanEligibility, StartupRepositoryFacts,
        StartupRepositoryInstance, StartupRepositoryRoute, normalize_startup_repositories,
        partition_startup_repositories, remote_freshness, route_startup_after_app_update,
        route_startup_repository, startup_probe_retry_delay, startup_probe_retry_is_blocked,
        startup_repository_is_unknown,
    };
    use std::time::Duration;

    fn facts(
        freshness: RemoteFreshness,
        pending: bool,
        eligibility: StartupQuickScanEligibility,
    ) -> StartupRepositoryFacts {
        StartupRepositoryFacts {
            freshness,
            probed: true,
            has_pending_update: pending,
            eligibility,
        }
    }

    fn instance(name: &str) -> StartupRepositoryInstance {
        StartupRepositoryInstance {
            repo_url: format!("https://repo.example.invalid/{name}/"),
            local_path: format!("R:/Mods/{name}"),
        }
    }

    #[test]
    fn startup_repositories_deduplicate_only_matching_url_and_path() {
        let repositories = normalize_startup_repositories(vec![
            StartupRepositoryInstance {
                repo_url: "https://example.test/repo".to_string(),
                local_path: "C:/mods/one".to_string(),
            },
            StartupRepositoryInstance {
                repo_url: "https://example.test/repo/".to_string(),
                local_path: "C:/mods/two/".to_string(),
            },
            StartupRepositoryInstance {
                repo_url: "https://example.test/repo/".to_string(),
                local_path: "C:/mods/one/".to_string(),
            },
        ]);

        assert_eq!(repositories.len(), 2);
        assert_eq!(repositories[0].local_path, "c:/mods/one");
        assert_eq!(repositories[1].local_path, "c:/mods/two");
    }

    #[test]
    fn startup_repositories_ignore_incomplete_instances() {
        let repositories = normalize_startup_repositories(vec![
            StartupRepositoryInstance {
                repo_url: String::new(),
                local_path: "C:/mods/one".to_string(),
            },
            StartupRepositoryInstance {
                repo_url: "https://example.test/repo/".to_string(),
                local_path: String::new(),
            },
        ]);

        assert!(repositories.is_empty());
    }

    #[test]
    fn stored_remote_checksum_decides_freshness_regardless_of_local_algorithm() {
        // FoxyMode: BLAKE3 locally, SHA-1 published. The stored remote value is
        // the only comparable one, and it must still produce a verdict.
        let local = "b".repeat(64);
        assert_eq!(
            remote_freshness("aaaa", "aaaa", &local),
            RemoteFreshness::Unchanged
        );
        assert_eq!(
            remote_freshness("bbbb", "aaaa", &local),
            RemoteFreshness::Changed
        );
        assert_eq!(
            remote_freshness("AAAA", "aaaa", &local),
            RemoteFreshness::Unchanged
        );
    }

    #[test]
    fn without_a_stored_remote_checksum_only_same_width_local_values_compare() {
        assert_eq!(
            remote_freshness("abc", "", "abc"),
            RemoteFreshness::Unchanged
        );
        assert_eq!(remote_freshness("abc", "", "abd"), RemoteFreshness::Changed);
        assert_eq!(
            remote_freshness(&"a".repeat(40), "", &"b".repeat(64)),
            RemoteFreshness::Unknown
        );
    }

    #[test]
    fn nothing_local_means_changed_and_nothing_remote_means_unknown() {
        assert_eq!(remote_freshness("abc", "", ""), RemoteFreshness::Changed);
        assert_eq!(remote_freshness("", "abc", "abc"), RemoteFreshness::Unknown);
        assert_eq!(remote_freshness("   ", "", ""), RemoteFreshness::Unknown);
    }

    #[test]
    fn an_interrupted_refresh_keeps_the_probe_on_changed() {
        assert_eq!(
            remote_freshness("NEWREPO", "OLDREPO", "LOCAL"),
            RemoteFreshness::Changed
        );
    }

    #[test]
    fn startup_plan_routes_an_unchanged_pending_update_to_a_remote_refresh() {
        let repositories = vec![instance("pending"), instance("clean"), instance("offline")];
        let plan = partition_startup_repositories(
            &repositories,
            &[
                facts(
                    RemoteFreshness::Unchanged,
                    true,
                    StartupQuickScanEligibility::Prevalidated,
                ),
                facts(
                    RemoteFreshness::Unchanged,
                    false,
                    StartupQuickScanEligibility::Prevalidated,
                ),
                facts(
                    RemoteFreshness::Unknown,
                    true,
                    StartupQuickScanEligibility::Prevalidated,
                ),
            ],
        );
        assert_eq!(
            plan.pending_update_repositories,
            vec![repositories[0].clone()]
        );
        assert!(plan.remote_changed_repositories.is_empty());
        assert_eq!(
            plan.eligible_repositories,
            vec![repositories[1].clone(), repositories[2].clone()]
        );
        assert_eq!(
            plan.prevalidated_repositories,
            vec![repositories[1].clone()]
        );
        assert_eq!(
            plan.remote_unknown_repositories,
            vec![repositories[2].clone()]
        );
        assert!(!plan.eligible_repositories.contains(&repositories[0]));
    }

    #[test]
    fn startup_plan_routes_an_ineligible_pending_update_to_a_remote_refresh() {
        let repository = instance("ineligible");
        let plan = partition_startup_repositories(
            std::slice::from_ref(&repository),
            &[facts(
                RemoteFreshness::Unchanged,
                true,
                StartupQuickScanEligibility::Ineligible,
            )],
        );
        assert_eq!(plan.pending_update_repositories, vec![repository]);
        assert!(plan.eligible_repositories.is_empty());
    }

    #[test]
    fn startup_plan_keeps_an_unknown_probe_on_the_quick_scan() {
        let route = route_startup_repository(facts(
            RemoteFreshness::Unknown,
            true,
            StartupQuickScanEligibility::NeedsBootstrap,
        ));
        assert_eq!(
            route,
            StartupRepositoryRoute::QuickScan {
                prevalidated: false
            }
        );
        assert!(startup_repository_is_unknown(facts(
            RemoteFreshness::Unknown,
            true,
            StartupQuickScanEligibility::Ineligible,
        )));
    }

    #[test]
    fn startup_probe_retry_routes_like_the_launch_plan() {
        assert_eq!(
            route_startup_repository(facts(
                RemoteFreshness::Changed,
                false,
                StartupQuickScanEligibility::Ineligible,
            )),
            StartupRepositoryRoute::RemoteRefresh {
                pending_update: false
            }
        );
        assert_eq!(
            route_startup_repository(facts(
                RemoteFreshness::Unchanged,
                true,
                StartupQuickScanEligibility::Ineligible,
            )),
            StartupRepositoryRoute::RemoteRefresh {
                pending_update: true
            }
        );
        assert_eq!(
            route_startup_repository(facts(
                RemoteFreshness::Unchanged,
                false,
                StartupQuickScanEligibility::Ineligible,
            )),
            StartupRepositoryRoute::Idle
        );
        let still_unknown = facts(
            RemoteFreshness::Unknown,
            true,
            StartupQuickScanEligibility::Ineligible,
        );
        assert!(startup_repository_is_unknown(still_unknown));
        assert_eq!(
            route_startup_repository(still_unknown),
            StartupRepositoryRoute::Idle
        );
    }

    #[test]
    fn startup_probe_retry_waits_and_does_not_run_beside_user_work() {
        assert_eq!(startup_probe_retry_delay(0), Duration::from_secs(60));
        assert_eq!(startup_probe_retry_delay(1), Duration::from_secs(15 * 60));
        assert_eq!(startup_probe_retry_delay(4), Duration::from_secs(15 * 60));
        assert!(startup_probe_retry_is_blocked(true, false, false, false));
        assert!(startup_probe_retry_is_blocked(false, true, false, false));
        assert!(startup_probe_retry_is_blocked(false, false, true, false));
        assert!(startup_probe_retry_is_blocked(false, false, false, true));
        assert!(!startup_probe_retry_is_blocked(false, false, false, false));
    }

    #[test]
    fn app_update_sends_compared_repositories_to_a_remote_recheck() {
        let unchanged = instance("unchanged");
        let unknown = instance("unknown");
        let changed = instance("changed");
        let pending = instance("pending");
        let ineligible = instance("ineligible");
        let routed = route_startup_after_app_update(
            vec![unchanged.clone(), unknown.clone()],
            vec![unchanged.clone()],
            vec![changed.clone()],
            vec![pending.clone()],
            vec![ineligible.clone()],
            std::slice::from_ref(&unknown),
        );
        assert_eq!(
            routed.remote_refresh,
            vec![changed, pending, ineligible, unchanged]
        );
        assert_eq!(routed.quick_scan, vec![unknown]);
        assert!(routed.prevalidated.is_empty());
    }

    #[test]
    fn startup_plan_tracks_probed_unchanged_ineligible_repositories_for_app_update_recheck() {
        let probed_ineligible = instance("probed_ineligible");
        let unprobed_ineligible = instance("unprobed_ineligible");
        let plan = partition_startup_repositories(
            &[probed_ineligible.clone(), unprobed_ineligible],
            &[
                facts(
                    RemoteFreshness::Unchanged,
                    false,
                    StartupQuickScanEligibility::Ineligible,
                ),
                StartupRepositoryFacts {
                    freshness: RemoteFreshness::Unchanged,
                    probed: false,
                    has_pending_update: false,
                    eligibility: StartupQuickScanEligibility::Ineligible,
                },
            ],
        );
        assert_eq!(
            plan.unchanged_ineligible_repositories,
            vec![probed_ineligible]
        );
        assert!(plan.eligible_repositories.is_empty());
        assert!(plan.remote_changed_repositories.is_empty());
        assert!(plan.pending_update_repositories.is_empty());
    }
}
