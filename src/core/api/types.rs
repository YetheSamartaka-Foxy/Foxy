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

impl ModDiffSummary {
    /// Nothing to transfer or plan: every pending change is a file to remove.
    pub fn only_removes_files(&self) -> bool {
        let mut pending = self
            .files
            .iter()
            .filter(|file| file.needs_update)
            .peekable();
        pending.peek().is_some() && pending.all(|file| file.change_kind == FileDiffKind::Deleted)
    }
}

#[derive(Clone, Debug)]
pub struct QuickScanResult {
    pub repo_url: String,

    pub local_path: String,
    pub mods: Vec<ModDiffSummary>,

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupPlanAddon {
    pub addon_name: String,
    pub files: Vec<String>,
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
        addons: Vec<CleanupPlanAddon>,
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

    pub prepare_download_plan: bool,
    pub repository_space_shared_path: Option<String>,
    pub repository_space_source: Option<String>,
    pub repository_space_members: Vec<(String, String)>,
    pub auto_backup_directory: Option<String>,
    pub backup_local_drift: bool,
    pub skip_cleanup_addons: HashSet<String>,
    pub enrolled_link_targets: Vec<LinkedTargetPreview>,
    pub interactive_hash_checks: bool,
    pub rollback_temp_directory: Option<String>,
    pub download_speed_limit_mbps: Option<u32>,
    pub recent_local_path_reset: bool,

    pub discard_prepared_queue: bool,
    pub force_redownload: bool,

    pub force_full_downloads: bool,
    pub allow_suspect_full_redownload: bool,
    pub download_pause_rx: watch::Receiver<bool>,
    pub cancel_rx: watch::Receiver<bool>,
    pub hash_algorithm_preference: crate::ui::types::HashAlgorithmPreference,
    pub hash_io_profile: crate::ui::types::HashIoProfilePreference,
    /// Restore files the verified-hash record proves unchanged when the database
    /// holds no state for them, instead of reading them again.
    pub trust_verified_hashes: bool,
    /// Durable addon selection is distinct from transient per-run overrides; never persist the latter.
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

    #[test]
    fn only_removes_files_needs_at_least_one_removal_and_no_transfer() {
        let file = |needs_update, change_kind| FileDiffSummary {
            name: "addons/main.pbo".into(),
            needs_update,
            total_bytes: 0,
            changed_parts: 0,
            change_kind,
        };
        let addon = |files| ModDiffSummary {
            name: "@mod_01".into(),
            needs_update: true,
            total_bytes: 0,
            files,
        };
        let removal = || file(true, FileDiffKind::Deleted);
        assert!(addon(vec![removal(), file(false, FileDiffKind::Modified)]).only_removes_files());
        assert!(!addon(vec![removal(), file(true, FileDiffKind::Modified)]).only_removes_files());
        assert!(!addon(vec![file(false, FileDiffKind::Deleted)]).only_removes_files());
        // An addon that differs without a file list still has something to fetch.
        assert!(!addon(Vec::new()).only_removes_files());
    }
}
