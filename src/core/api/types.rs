use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: String,
    pub source: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileDiffSummary {
    pub name: String,
    pub needs_update: bool,
    pub total_bytes: u64,
    pub changed_parts: usize,
    #[serde(default)]
    pub change_kind: FileDiffKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileDiffKind {
    Added,
    #[default]
    Modified,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModDiffSummary {
    pub name: String,
    pub needs_update: bool,
    pub total_bytes: u64,
    pub files: Vec<FileDiffSummary>,
}

#[derive(Clone, Debug)]
pub struct QuickScanResult {
    pub repo_url: String,
    /// Download folder of the scanned repository instance, normalized for
    /// identity comparison. The same `repo_url` can be installed in several
    /// folders; results are routed back to the matching instance by
    /// `(repo_url, local_path)`. Empty when the repository has no folder yet.
    pub local_path: String,
    pub mods: Vec<ModDiffSummary>,
    /// When `true` the scan was skipped because it cannot safely produce a
    /// clean/update decision yet (e.g. metadata not ready or local paths do not
    /// match the expected remote tree).
    /// Consumers should treat this as "status unknown" rather than "clean".
    pub skipped: bool,
}

#[derive(Clone, Debug)]
pub struct QuickScanProgressEvent {
    pub repo_url: String,
    pub local_path: String,
    pub event: ProgressEvent,
}

#[derive(Clone, Debug)]
pub struct FsChangeEvent {
    pub repo_urls: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum ProgressEvent {
    UpdatePhase(crate::core::utils::update_estimate::UpdatePhase),
    HashEvidence {
        state: Arc<crate::core::tasks::calculate_hashes::HashEvidenceState>,
    },
    VerificationBasis {
        full: bool,
        remote_fresh: bool,
    },
    LocalDrift {
        addons: Vec<String>,
    },
    CleanupPlan {
        files: Vec<String>,
    },
    EmptyPublication {
        repository_empty: bool,
        addons: Vec<String>,
    },
    Stage {
        label: String,
        percent: f32,
    },
    RecheckHashProgress {
        checked_files: usize,
        total_files: usize,
        checked_parts: usize,
        total_parts: usize,
        /// Estimated bytes covered so far; 0 of 0 when the sender does not
        /// track bytes, and consumers then fall back to parts.
        checked_bytes: u64,
        total_bytes: u64,
    },
    DownloadMod {
        mod_name: String,
        attempt: usize,
        files_done: usize,
        files_total: usize,
        bytes_done: u64,
        bytes_total: u64,
        percent: f32,
    },
    DownloadPlan {
        files_total: usize,
        planned_bytes: u64,
        full_bytes: u64,
        patch_files: usize,
    },
    DownloadTelemetry {
        elapsed_ms: u64,
        download_bps: f64,
        disk_write_bps: f64,
        cpu_percent: f64,
        memory_bytes: u64,
    },
    HashTelemetry {
        elapsed_ms: u64,
        files_per_sec: f64,
    },
    HashSummary {
        cumulative_hash_ms: u64,
        after_download_hash_ms: u64,
    },
    /// Emitted once the auto hash benchmark has measured the disk: how many
    /// bytes the run still has to read and the sampled rate, so the UI can
    /// show a size and an ETA instead of a bare stage label.
    HashEstimate {
        remaining_bytes: u64,
        bytes_per_sec: u64,
    },
    Diff {
        mods: Vec<ModDiffSummary>,
    },
    SiblingPropagation {
        repo_urls: Vec<String>,
    },
    RepositoryFoxyMode {
        is_foxy: bool,
        app_update_url: Option<String>,
    },
    /// The destination volume cannot take the planned download; always
    /// followed by `Failed` carrying the same shortfall as text.
    DiskSpaceShortfall(crate::core::utils::disk_space::DiskSpaceShortfall),
    RetryableDownloadFailure,
    SharedVersionWarning {
        repositories: Vec<String>,
    },
    /// Something the update resolved on its own that the user should know about.
    UpdateNotice(UpdateNotice),
    Finished,
    Failed(String),
    Cancelled,
}

/// Outcomes a finished update reports without stopping the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateNotice {
    /// Files an interrupted update could not settle were downloaded again.
    InterruptedUpdateRedownloaded {
        files: usize,
    },
    StaleSharedMetadata {
        repositories: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncMode {
    RemoteRefreshOnly,
    QuickCheckOnly,
    RecheckOnly,
    RecheckIntegrity,
    Download,
}

#[derive(Clone)]
pub struct RepositorySyncOptions {
    pub operation_id: String,
    /// Build and persist the final download queue, but stop before backup or transfer.
    pub prepare_download_plan: bool,
    pub repository_space_shared_path: Option<String>,
    pub repository_space_source: Option<String>,
    pub repository_space_members: Vec<(String, String)>,
    pub auto_backup_directory: Option<String>,
    pub backup_local_drift: bool,
    pub enrolled_link_targets: Vec<LinkedTargetPreview>,
    pub interactive_hash_checks: bool,
    pub rollback_temp_directory: Option<String>,
    pub download_speed_limit_mbps: Option<u32>,
    pub recent_local_path_reset: bool,
    /// The filesystem watcher saw the repository folder change after the last
    /// prepared download queue, so a `Download` must rebuild the queue instead
    /// of reusing it.
    pub discard_prepared_queue: bool,
    pub force_redownload: bool,
    /// Keep the ordinary mismatch scope but download each queued file in full.
    /// Used by the agent test harness for patch-versus-full controls.
    pub force_full_downloads: bool,
    pub allow_suspect_full_redownload: bool,
    pub download_pause_rx: watch::Receiver<bool>,
    pub cancel_rx: watch::Receiver<bool>,
    pub hash_algorithm_preference: crate::ui::types::HashAlgorithmPreference,
    pub hash_io_profile: crate::ui::types::HashIoProfilePreference,
    /// Restore files the verified-hash record proves unchanged when the database
    /// holds no state for them, instead of reading them again.
    pub trust_verified_hashes: bool,
    /// The caller's durable addon selection, written to `addons.enabled` before
    /// the pipeline reads it. Distinct from the run's enabled overrides, which
    /// can be a transient one-shot scope (a standalone addon download narrows
    /// them to a single addon) that must never become the stored state.
    pub persisted_addon_selection: Option<Vec<(String, bool)>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_diff_summary_defaults_missing_change_kind_to_modified() {
        let summary: FileDiffSummary = serde_json::from_str(
            r#"{"name":"addons/main.pbo","needs_update":true,"total_bytes":12,"changed_parts":1}"#,
        )
        .unwrap();

        assert_eq!(summary.change_kind, FileDiffKind::Modified);
    }
}
