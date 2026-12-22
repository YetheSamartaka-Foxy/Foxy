use super::enums::{
    AppUpdateMode, HashIoProfilePreference, MemoryPressurePreference, ProxyMode,
    StorageTypePreference, UiRendererPreference, WorkPriorityPreference,
};
use super::repository::{ActiveUpdateSession, UpdateSummaryNotice};
use super::scheduling::ScheduledJob;
use crate::core::app_mode::AppMode;
use crate::ui::fonts::FontSizes;
use crate::ui::palette::PaletteColors;
use crate::ui::theme::Theme;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Instant;

/// Last verified install state of one repository TS3 plugin.
#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct Ts3PluginStatusRecord {
    pub plugin_path: String,
    pub addon_name: String,
    /// BLAKE3 hash of the `.ts3_plugin` package the state was checked against.
    pub package_hash: String,
    pub is_installed: bool,
    pub is_up_to_date: bool,
}

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize)]
pub struct SettingsViewState {
    #[serde(default)]
    pub app_mode: AppMode,
    pub debug_mode: bool,
    pub show_debug_windows: bool,
    #[serde(default)]
    pub show_activity_log: bool,
    #[serde(default)]
    pub show_memory_diagnostics_icon: bool,
    #[serde(default)]
    pub show_fps_counter: bool,
    /// Debug-level log records plus per-operation profile and resource
    /// samples in the log files. Off by default; costs disk and a little CPU.
    #[serde(default)]
    pub extended_diagnostics_logging: bool,
    #[serde(default = "default_include_arma3_logs_in_export")]
    pub include_arma3_logs_in_export: bool,
    /// Offer to save user-triggered rechecks and updates as benchmarks.
    #[serde(default)]
    pub benchmarks_enabled: bool,
    /// Extended diagnostics were switched on by enabling benchmarks, not by
    /// the user, so disabling benchmarks switches them off again.
    #[serde(default)]
    pub extended_diagnostics_by_benchmarks: bool,
    /// Globally hide the repository banner image in the repository and space views.
    #[serde(default)]
    pub hide_repository_image: bool,
    /// Stop the animated progress visuals and egui's own transitions.
    #[serde(default)]
    pub reduce_motion: bool,
    pub close_after_launch: bool,
    #[serde(default)]
    pub hide_to_tray_after_launch: bool,
    #[serde(default = "default_auto_recheck_on_launch")]
    pub auto_recheck_on_launch: bool,
    #[serde(default = "default_auto_quick_scan_on_launch")]
    pub auto_quick_scan_on_launch: bool,
    /// Discard saved check results when the installed Foxy version changes.
    #[serde(default = "default_recheck_repositories_after_app_update")]
    pub recheck_repositories_after_app_update: bool,
    #[serde(default)]
    pub auto_backup_on_update: bool,
    /// Refresh repository metadata periodically while Foxy is idle.
    #[serde(default = "default_periodic_remote_check_enabled")]
    pub periodic_remote_check_enabled: bool,
    /// Minutes between idle repository metadata refreshes.
    #[serde(default = "default_periodic_remote_check_interval_minutes")]
    pub periodic_remote_check_interval_minutes: u32,
    #[serde(default = "default_auto_recheck_on_launch")]
    pub retry_failed_downloads: bool,
    #[serde(default = "default_apply_repo_json_client_parameters")]
    pub apply_repo_json_client_parameters: bool,
    #[serde(default = "default_apply_repo_json_dlc_content")]
    pub apply_repo_json_dlc_content: bool,
    #[serde(default = "default_warn_editor_external_addons")]
    pub warn_editor_external_addons: bool,
    #[serde(default = "default_enable_editor_mission_list")]
    pub enable_editor_mission_list: bool,
    #[serde(default = "default_enable_server_list")]
    pub enable_server_list: bool,
    #[serde(default = "default_check_server_addons_before_join")]
    pub check_server_addons_before_join: bool,
    #[serde(default = "default_check_ts3_running_before_join")]
    pub check_ts3_running_before_join: bool,
    #[serde(default = "default_check_steam_running_before_launch")]
    pub check_steam_running_before_launch: bool,
    #[serde(default = "default_backup_keep_latest_per_addon")]
    pub backup_keep_latest_per_addon: u32,
    #[serde(default = "default_backup_max_age_days")]
    pub backup_max_age_days: Option<u32>,
    pub current_tab: String,
    pub arma3_directory: String,
    #[serde(default)]
    pub twwh3_directory: String,
    #[serde(default)]
    pub reforger_directory: String,
    #[serde(default)]
    pub generic_directory: String,
    #[serde(default)]
    pub generic_executable: String,
    #[serde(default)]
    pub generic_steam_app_id: String,
    #[serde(default)]
    pub generic_launch_template: String,
    #[serde(default)]
    pub generic_mods_manifest: String,
    #[serde(default)]
    pub arma3_profiles_directory: String,
    #[serde(default)]
    pub profile_backups: crate::core::profile_backups::BackupPolicy,
    #[serde(default)]
    pub steam_directory: String,
    #[serde(default)]
    pub teamspeak3_directory: String,
    pub temp_directory: String,
    #[serde(default)]
    pub backup_directory: String,
    #[serde(default = "default_download_speed_limit_mbps")]
    pub download_speed_limit_mbps: Option<u32>,
    /// Maximum share of total CPU time Foxy's work may use; `None` means unlimited and older settings use the default.
    #[serde(default = "default_cpu_usage_limit_percent")]
    pub cpu_usage_limit_percent: Option<u8>,
    /// Worker-thread limit for hashing, scanning, and checking; `None` uses all reported processors.
    #[serde(default)]
    pub cpu_thread_limit: Option<u32>,
    /// Clamp `cpu_thread_limit` to the processors reported by the system.
    #[serde(default = "default_cpu_thread_limit_safe")]
    pub cpu_thread_limit_safe: bool,
    #[serde(default)]
    pub work_priority: WorkPriorityPreference,
    /// Run work threads in Windows background mode, which lowers their disk
    /// and memory priority.
    #[serde(default)]
    pub low_disk_priority: bool,
    #[serde(default)]
    pub storage_type_override: StorageTypePreference,
    #[serde(default)]
    pub memory_pressure_override: MemoryPressurePreference,
    /// Frames per second while progress animates; `None` is Auto.
    #[serde(default)]
    pub progress_frame_rate: Option<u32>,
    #[serde(default)]
    pub proxy_mode: ProxyMode,
    /// Manual proxy address, without credentials.
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub proxy_username: String,
    /// Stored as plain text in `app_settings.json`; never logged or printed.
    #[serde(default)]
    pub proxy_password: String,
    /// Comma-separated hosts, domains, or IP ranges reached without the proxy.
    #[serde(default)]
    pub proxy_bypass: String,
    #[serde(default)]
    pub hash_io_profile: HashIoProfilePreference,
    /// After reset, reuse files proven unchanged by verified hashes; integrity rechecks always read them.
    #[serde(default = "default_trust_verified_hashes")]
    pub trust_verified_hashes: bool,
    #[serde(default)]
    pub ui_renderer: UiRendererPreference,
    #[serde(default = "default_locale")]
    pub locale: String,
    #[serde(default)]
    pub locale_preference_migrated: bool,
    #[serde(default)]
    pub additional_folders: Vec<String>,
    #[serde(default)]
    pub additional_folder_aliases: HashMap<String, String>,
    #[serde(default)]
    pub cleanup_folders: Vec<(String, bool)>,
    #[serde(default)]
    pub font_sizes: FontSizes,
    /// UI scale percent relative to native platform scale, clamped to `5..=500`.
    #[serde(default = "default_ui_scale_percent")]
    pub ui_scale_percent: u16,
    /// Apply a pending scale only after the user clicks Apply; do not persist the draft.
    #[serde(skip)]
    pub ui_scale_percent_draft: u16,
    #[serde(default)]
    pub update_view_font_hierarchy_migrated: bool,
    #[serde(default)]
    pub palette_colors: PaletteColors,
    /// User-created theme snapshots persisted with the rest of the settings.
    #[serde(default)]
    pub saved_themes: Vec<Theme>,
    /// Selected saved theme in the customization view. Not persisted.
    #[serde(skip)]
    pub selected_saved_theme: Option<usize>,
    /// Name editor for creating or updating a saved theme. Not persisted.
    #[serde(skip)]
    pub saved_theme_name_draft: String,
    /// Whether the add-theme modal is open. Not persisted.
    #[serde(skip)]
    pub show_add_theme_modal: bool,
    /// Name editor used by the add-theme modal. Not persisted.
    #[serde(skip)]
    pub new_theme_name_draft: String,
    /// Requests initial keyboard focus for the add-theme name field.
    #[serde(skip)]
    pub focus_new_theme_name: bool,
    #[serde(default)]
    pub update_summary_notices: Vec<UpdateSummaryNotice>,
    #[serde(default)]
    pub active_update_sessions: Vec<ActiveUpdateSession>,
    /// Whether to check for updates from a custom server or GitHub Releases.
    #[serde(default)]
    pub app_update_mode: AppUpdateMode,
    /// Base URL of the update source (e.g. "http://myserver.com/foxy/")
    #[serde(default)]
    pub app_update_url: String,
    /// GitHub repository slug (e.g. "owner/repo"). Used when mode == GitHub.
    #[serde(default = "default_app_update_github_repo")]
    pub app_update_github_repo: String,
    /// True when the update source mode was explicitly changed by the user.
    #[serde(default)]
    pub app_update_mode_user_override: bool,
    /// True when the update source URL is explicitly set by the user in Settings.
    #[serde(default)]
    pub app_update_url_user_override: bool,
    /// Whether to auto-check for app updates on launch.
    #[serde(default = "default_app_update_auto_check")]
    pub app_update_auto_check: bool,
    /// Interval in minutes between auto-checks (0 = only on launch).
    #[serde(default = "default_app_update_check_interval")]
    pub app_update_check_interval_minutes: u32,
    /// Maps plugin file path to BLAKE3 hash of the last installed version.
    #[serde(default)]
    pub ts3_installed_plugin_hashes: HashMap<String, String>,
    /// Result of the last verified TS3 plugin check, so the game space settings
    /// tab can render a known state before the background recheck lands.
    #[serde(default)]
    pub ts3_plugin_statuses: Vec<Ts3PluginStatusRecord>,
    /// Whether the Swifty migration wizard has been offered to the user.
    #[serde(default)]
    pub swifty_migration_offered: bool,
    /// Hide the notice only while findings match exactly; changed paths, drives, or filesystems raise it again.
    #[serde(default)]
    pub storage_notice_acknowledged: String,
    /// Scheduled jobs run opt-in recheck/download pipelines and optional post-actions only while Foxy is open.
    #[serde(default)]
    pub scheduled_jobs: Vec<ScheduledJob>,
    #[serde(skip)]
    pub additional_folders_filter: String,
    #[serde(skip)]
    pub cleanup_folders_filter: String,
    #[serde(skip)]
    pub language_filter: String,
}

fn default_locale() -> String {
    "system".to_string()
}

fn default_download_speed_limit_mbps() -> Option<u32> {
    None
}

fn default_cpu_usage_limit_percent() -> Option<u8> {
    Some(crate::core::utils::cpu_governor::DEFAULT_CPU_USAGE_LIMIT_PERCENT)
}

fn default_cpu_thread_limit_safe() -> bool {
    true
}

fn default_backup_keep_latest_per_addon() -> u32 {
    5
}

/// Default global UI scale percentage (100% = native platform scale).
pub const DEFAULT_UI_SCALE_PERCENT: u16 = 100;
/// Smallest selectable UI scale percentage.
pub const MIN_UI_SCALE_PERCENT: u16 = 25;
/// Largest selectable UI scale percentage.
pub const MAX_UI_SCALE_PERCENT: u16 = 500;

fn default_ui_scale_percent() -> u16 {
    DEFAULT_UI_SCALE_PERCENT
}

fn default_auto_recheck_on_launch() -> bool {
    true
}

fn default_include_arma3_logs_in_export() -> bool {
    true
}

fn default_periodic_remote_check_enabled() -> bool {
    true
}

fn default_periodic_remote_check_interval_minutes() -> u32 {
    30
}

fn default_trust_verified_hashes() -> bool {
    true
}

fn default_auto_quick_scan_on_launch() -> bool {
    true
}

fn default_recheck_repositories_after_app_update() -> bool {
    true
}

fn default_apply_repo_json_client_parameters() -> bool {
    true
}

fn default_apply_repo_json_dlc_content() -> bool {
    true
}

fn default_warn_editor_external_addons() -> bool {
    true
}

fn default_enable_editor_mission_list() -> bool {
    true
}

fn default_enable_server_list() -> bool {
    true
}

fn default_check_server_addons_before_join() -> bool {
    true
}

fn default_check_ts3_running_before_join() -> bool {
    true
}

fn default_check_steam_running_before_launch() -> bool {
    true
}

fn default_backup_max_age_days() -> Option<u32> {
    None
}

fn default_app_update_check_interval() -> u32 {
    60
}

fn default_app_update_auto_check() -> bool {
    true
}

fn default_app_update_github_repo() -> String {
    "YetheSamartaka-Foxy/Foxy".to_string()
}

impl Default for SettingsViewState {
    fn default() -> Self {
        Self {
            app_mode: AppMode::Client,
            debug_mode: false,
            show_debug_windows: false,
            show_activity_log: false,
            show_memory_diagnostics_icon: false,
            show_fps_counter: false,
            extended_diagnostics_logging: false,
            include_arma3_logs_in_export: default_include_arma3_logs_in_export(),
            benchmarks_enabled: false,
            extended_diagnostics_by_benchmarks: false,
            hide_repository_image: false,
            reduce_motion: false,
            close_after_launch: true,
            hide_to_tray_after_launch: false,
            auto_recheck_on_launch: default_auto_recheck_on_launch(),
            auto_quick_scan_on_launch: default_auto_quick_scan_on_launch(),
            recheck_repositories_after_app_update: default_recheck_repositories_after_app_update(),
            auto_backup_on_update: false,
            periodic_remote_check_enabled: default_periodic_remote_check_enabled(),
            periodic_remote_check_interval_minutes: default_periodic_remote_check_interval_minutes(
            ),
            retry_failed_downloads: true,
            apply_repo_json_client_parameters: default_apply_repo_json_client_parameters(),
            apply_repo_json_dlc_content: default_apply_repo_json_dlc_content(),
            warn_editor_external_addons: default_warn_editor_external_addons(),
            enable_editor_mission_list: default_enable_editor_mission_list(),
            enable_server_list: default_enable_server_list(),
            check_server_addons_before_join: default_check_server_addons_before_join(),
            check_ts3_running_before_join: default_check_ts3_running_before_join(),
            check_steam_running_before_launch: default_check_steam_running_before_launch(),
            backup_keep_latest_per_addon: default_backup_keep_latest_per_addon(),
            backup_max_age_days: default_backup_max_age_days(),
            current_tab: "Application".to_string(),
            arma3_directory: String::new(),
            twwh3_directory: String::new(),
            reforger_directory: String::new(),
            generic_directory: String::new(),
            generic_executable: String::new(),
            generic_steam_app_id: String::new(),
            generic_launch_template: String::new(),
            generic_mods_manifest: String::new(),
            arma3_profiles_directory: String::new(),
            profile_backups: crate::core::profile_backups::BackupPolicy::default(),
            steam_directory: String::new(),
            teamspeak3_directory: String::new(),
            temp_directory: String::new(),
            backup_directory: String::new(),
            download_speed_limit_mbps: default_download_speed_limit_mbps(),
            cpu_usage_limit_percent: default_cpu_usage_limit_percent(),
            cpu_thread_limit: None,
            cpu_thread_limit_safe: default_cpu_thread_limit_safe(),
            work_priority: WorkPriorityPreference::default(),
            low_disk_priority: false,
            storage_type_override: StorageTypePreference::default(),
            memory_pressure_override: MemoryPressurePreference::default(),
            progress_frame_rate: None,
            proxy_mode: ProxyMode::default(),
            proxy_url: String::new(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            proxy_bypass: String::new(),
            hash_io_profile: HashIoProfilePreference::default(),
            trust_verified_hashes: default_trust_verified_hashes(),
            ui_renderer: UiRendererPreference::default(),
            locale: default_locale(),
            locale_preference_migrated: true,
            additional_folders: Vec::new(),
            additional_folder_aliases: HashMap::new(),
            cleanup_folders: Vec::new(),
            font_sizes: FontSizes::default(),
            ui_scale_percent: default_ui_scale_percent(),
            ui_scale_percent_draft: default_ui_scale_percent(),
            update_view_font_hierarchy_migrated: true,
            palette_colors: PaletteColors::default(),
            saved_themes: Vec::new(),
            selected_saved_theme: None,
            saved_theme_name_draft: String::new(),
            show_add_theme_modal: false,
            new_theme_name_draft: String::new(),
            focus_new_theme_name: false,
            update_summary_notices: Vec::new(),
            active_update_sessions: Vec::new(),
            app_update_mode: AppUpdateMode::GitHub,
            app_update_url: String::new(),
            app_update_github_repo: default_app_update_github_repo(),
            app_update_mode_user_override: false,
            app_update_url_user_override: false,
            app_update_auto_check: default_app_update_auto_check(),
            app_update_check_interval_minutes: default_app_update_check_interval(),
            ts3_installed_plugin_hashes: HashMap::new(),
            ts3_plugin_statuses: Vec::new(),
            swifty_migration_offered: false,
            storage_notice_acknowledged: String::new(),
            scheduled_jobs: Vec::new(),
            additional_folders_filter: String::new(),
            cleanup_folders_filter: String::new(),
            language_filter: String::new(),
        }
    }
}

impl SettingsViewState {
    /// Enabling benchmarks enables extended diagnostics only if needed; disabling reverses only that coupling.
    pub fn set_benchmarks_enabled(&mut self, enabled: bool) -> bool {
        self.benchmarks_enabled = enabled;
        if enabled {
            if self.extended_diagnostics_logging {
                return false;
            }
            self.extended_diagnostics_logging = true;
            self.extended_diagnostics_by_benchmarks = true;
            true
        } else if self.extended_diagnostics_by_benchmarks {
            self.extended_diagnostics_by_benchmarks = false;
            self.extended_diagnostics_logging = false;
            true
        } else {
            false
        }
    }

    /// An explicit user choice releases the benchmark coupling; diagnostics cannot be disabled while benchmarks are enabled.
    pub fn set_extended_diagnostics_logging(&mut self, enabled: bool) -> bool {
        if !enabled && self.benchmarks_enabled {
            return false;
        }
        self.extended_diagnostics_logging = enabled;
        self.extended_diagnostics_by_benchmarks = false;
        true
    }
}

#[derive(Debug, PartialEq, Clone, Serialize, Deserialize, Default)]
pub struct WindowState {
    #[serde(default)]
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub size: Option<[f32; 2]>,
    #[serde(default)]
    pub maximized: bool,
}

pub struct MainViewState {
    pub use_window_decorations: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum ServerOnlineStatus {
    Offline,
    Online { players: u32 },
}

#[derive(Clone, Debug)]
pub struct ServerStatusCache {
    pub last_check: Instant,
    pub status: ServerOnlineStatus,
}

#[cfg(test)]
mod benchmark_diagnostics_tests {
    use super::SettingsViewState;

    #[test]
    fn enabling_benchmarks_turns_on_diagnostics_and_reverts_them() {
        let mut settings = SettingsViewState::default();
        assert!(settings.set_benchmarks_enabled(true));
        assert!(settings.extended_diagnostics_logging);
        assert!(settings.extended_diagnostics_by_benchmarks);
        assert!(settings.set_benchmarks_enabled(false));
        assert!(!settings.extended_diagnostics_logging);
        assert!(!settings.extended_diagnostics_by_benchmarks);
    }

    #[test]
    fn diagnostics_enabled_by_the_user_survive_benchmarks() {
        let mut settings = SettingsViewState::default();
        settings.set_extended_diagnostics_logging(true);
        assert!(!settings.set_benchmarks_enabled(true));
        assert!(!settings.extended_diagnostics_by_benchmarks);
        assert!(!settings.set_benchmarks_enabled(false));
        assert!(settings.extended_diagnostics_logging);
    }

    #[test]
    fn diagnostics_cannot_be_disabled_while_benchmarks_are_on() {
        let mut settings = SettingsViewState::default();
        settings.set_benchmarks_enabled(true);
        assert!(!settings.set_extended_diagnostics_logging(false));
        assert!(settings.extended_diagnostics_logging);
        assert!(settings.extended_diagnostics_by_benchmarks);
        assert!(settings.set_benchmarks_enabled(false));
        assert!(!settings.extended_diagnostics_logging);
    }

    #[test]
    fn user_taking_over_the_switch_ends_the_coupling() {
        let mut settings = SettingsViewState::default();
        settings.set_benchmarks_enabled(true);
        assert!(settings.set_extended_diagnostics_logging(true));
        assert!(!settings.set_benchmarks_enabled(false));
        assert!(settings.extended_diagnostics_logging);
    }
}

#[cfg(test)]
mod verified_hash_setting_tests {
    use super::SettingsViewState;

    #[test]
    fn settings_saved_before_the_option_existed_trust_verified_hashes() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        saved
            .as_object_mut()
            .unwrap()
            .remove("trust_verified_hashes");
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert!(settings.trust_verified_hashes);
    }

    #[test]
    fn settings_saved_before_app_update_recheck_existed_turn_it_on() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        saved
            .as_object_mut()
            .unwrap()
            .remove("recheck_repositories_after_app_update");
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert!(settings.recheck_repositories_after_app_update);
    }
}

#[cfg(test)]
mod cpu_thread_setting_tests {
    use super::SettingsViewState;

    #[test]
    fn settings_saved_before_the_option_existed_use_auto_with_safe_limits() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        let object = saved.as_object_mut().unwrap();
        object.remove("cpu_thread_limit");
        object.remove("cpu_thread_limit_safe");
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert_eq!(settings.cpu_thread_limit, None);
        assert!(settings.cpu_thread_limit_safe);
    }

    #[test]
    fn settings_saved_before_the_cpu_usage_limit_existed_get_the_default() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        saved
            .as_object_mut()
            .unwrap()
            .remove("cpu_usage_limit_percent");
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert_eq!(settings.cpu_usage_limit_percent, Some(90));
    }

    #[test]
    fn a_saved_no_limit_stays_no_limit() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        saved["cpu_usage_limit_percent"] = serde_json::Value::Null;
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert_eq!(settings.cpu_usage_limit_percent, None);
    }
}

#[cfg(test)]
mod resource_setting_tests {
    use super::SettingsViewState;
    use crate::ui::types::{
        MemoryPressurePreference, ProxyMode, StorageTypePreference, WorkPriorityPreference,
    };

    #[test]
    fn settings_saved_before_the_options_existed_keep_current_behavior() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        let object = saved.as_object_mut().unwrap();
        for key in [
            "work_priority",
            "low_disk_priority",
            "storage_type_override",
            "memory_pressure_override",
            "progress_frame_rate",
            "proxy_mode",
            "proxy_url",
            "proxy_username",
            "proxy_password",
            "proxy_bypass",
        ] {
            object.remove(key);
        }
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert_eq!(settings.work_priority, WorkPriorityPreference::Normal);
        assert!(!settings.low_disk_priority);
        assert_eq!(settings.storage_type_override, StorageTypePreference::Auto);
        assert_eq!(
            settings.memory_pressure_override,
            MemoryPressurePreference::Auto
        );
        assert_eq!(settings.progress_frame_rate, None);
        assert_eq!(settings.proxy_mode, ProxyMode::System);
        assert!(settings.proxy_url.is_empty());
    }
}

#[cfg(test)]
mod app_mode_tests {
    use super::{AppMode, SettingsViewState};

    #[test]
    fn old_settings_keep_client_mode() {
        let mut saved = serde_json::to_value(SettingsViewState::default()).unwrap();
        saved.as_object_mut().unwrap().remove("app_mode");
        let settings: SettingsViewState = serde_json::from_value(saved).unwrap();
        assert_eq!(settings.app_mode, AppMode::Client);
    }

    #[test]
    fn app_mode_round_trips_without_changing_the_update_source() {
        for mode in [AppMode::Client, AppMode::Server] {
            let settings = SettingsViewState {
                app_mode: mode,
                ..Default::default()
            };
            let saved = serde_json::to_value(&settings).unwrap();
            let restored: SettingsViewState = serde_json::from_value(saved).unwrap();
            assert_eq!(restored.app_mode, mode);
            assert_eq!(restored.app_update_mode, settings.app_update_mode);
            assert_eq!(
                settings.app_mode.effective(Some(AppMode::Client)),
                AppMode::Client
            );
            assert_eq!(
                serde_json::to_value(settings).unwrap()["app_mode"],
                serde_json::to_value(mode).unwrap()
            );
        }
    }
}
