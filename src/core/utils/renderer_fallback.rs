use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use super::app_paths;

pub const WGPU_CRASH_MARKER_FILE: &str = "wgpu_crash.flag";
pub const RENDERER_FALLBACK_NOTICE_FILE: &str = "renderer_fallback_notice.flag";
/// Require several presented frames and a short live window before treating a graphics launch as stable.
pub const LAUNCH_STABLE_FRAMES: u32 = 4;
pub const LAUNCH_STABLE_DURATION: Duration = Duration::from_secs(10);
const LAUNCH_STABILITY_POLL_INTERVAL: Duration = Duration::from_millis(500);

const ACTIVE_GRAPHICS_INACTIVE: u8 = 0;
const ACTIVE_GRAPHICS_WGPU_FULL: u8 = 1;
const ACTIVE_GRAPHICS_WGPU_SAFE_BACKEND: u8 = 2;
const ACTIVE_GRAPHICS_GLOW: u8 = 3;

static ACTIVE_UI_GRAPHICS: AtomicU8 = AtomicU8::new(ACTIVE_GRAPHICS_INACTIVE);

pub fn wgpu_crash_marker_path() -> PathBuf {
    app_paths::foxy_data_dir().join(WGPU_CRASH_MARKER_FILE)
}

pub fn renderer_fallback_notice_path() -> PathBuf {
    app_paths::foxy_data_dir().join(RENDERER_FALLBACK_NOTICE_FILE)
}

pub const GRAPHICS_BACKEND_FILE: &str = "graphics_backend.txt";

pub fn graphics_backend_path() -> PathBuf {
    app_paths::foxy_data_dir().join(GRAPHICS_BACKEND_FILE)
}

/// Backend used by the last launch that reached a window. Reuse it to avoid
/// loading every driver stack; unknown or failed records use the full list.
pub fn remembered_graphics_backend() -> Option<String> {
    parse_graphics_backend_record(&std::fs::read_to_string(graphics_backend_path()).ok()?)
}

fn parse_graphics_backend_record(raw: &str) -> Option<String> {
    let value = raw
        .trim_start_matches('\u{feff}')
        .trim()
        .to_ascii_lowercase();
    (!value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric())).then_some(value)
}

pub fn remember_graphics_backend(backend: &str) {
    let backend = backend.trim().to_ascii_lowercase();
    if backend.is_empty() || remembered_graphics_backend().as_deref() == Some(backend.as_str()) {
        return;
    }
    let path = graphics_backend_path();
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        log::warn!(
            "Failed to create graphics backend record directory: {}",
            err
        );
        return;
    }
    if let Err(err) = std::fs::write(&path, format!("{backend}\n")) {
        log::warn!("Failed to record the graphics backend: {}", err);
    }
}

pub fn forget_graphics_backend() {
    let path = graphics_backend_path();
    if path.exists()
        && let Err(err) = std::fs::remove_file(&path)
    {
        log::warn!("Failed to clear the graphics backend record: {}", err);
    }
}

pub const UI_LAUNCH_ATTEMPT_FILE: &str = "ui_launch_attempt.flag";

pub fn ui_launch_attempt_path() -> PathBuf {
    app_paths::foxy_data_dir().join(UI_LAUNCH_ATTEMPT_FILE)
}

/// Select the fallback rung from the prior launch marker; driver crashes leave
/// no log, so an uncleared marker advances the next launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsLaunchStage {
    Full,

    SafeBackend,

    Glow,
}

impl GraphicsLaunchStage {
    fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::SafeBackend => "safe-backend",
            Self::Glow => "glow",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "full" => Some(Self::Full),
            "safe-backend" => Some(Self::SafeBackend),
            "glow" => Some(Self::Glow),
            _ => None,
        }
    }
}

/// Stay on Glow after a Glow startup failure so diagnostics persist instead of cycling back into failed wgpu drivers.
pub fn next_launch_stage(previous: Option<GraphicsLaunchStage>) -> GraphicsLaunchStage {
    match previous {
        None => GraphicsLaunchStage::Full,
        Some(GraphicsLaunchStage::Full) => GraphicsLaunchStage::SafeBackend,
        Some(GraphicsLaunchStage::SafeBackend | GraphicsLaunchStage::Glow) => {
            GraphicsLaunchStage::Glow
        }
    }
}

pub fn previous_launch_attempt() -> Option<GraphicsLaunchStage> {
    parse_launch_attempt_record(&std::fs::read_to_string(ui_launch_attempt_path()).ok()?)
}

fn parse_launch_attempt_record(raw: &str) -> Option<GraphicsLaunchStage> {
    raw.trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.trim().strip_prefix("stage="))
        .and_then(|name| GraphicsLaunchStage::from_name(name.trim()))
}

pub fn record_launch_attempt(stage: GraphicsLaunchStage) {
    let path = ui_launch_attempt_path();
    if let Some(parent) = path.parent()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        log::warn!(
            "Failed to create the UI launch attempt marker directory: {}",
            err
        );
        return;
    }
    let contents = format!(
        "stage={}\nPresent while a Foxy UI launch is stabilizing, or written after a native graphics crash.\n",
        stage.name()
    );
    if let Err(err) = std::fs::write(&path, contents) {
        log::warn!("Failed to write the UI launch attempt marker: {}", err);
    }
}

pub fn clear_launch_attempt() {
    if let Err(err) = std::fs::remove_file(ui_launch_attempt_path())
        && err.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("Failed to clear the UI launch attempt marker: {}", err);
    }
}

pub fn set_active_ui_graphics(is_wgpu: bool, stage: GraphicsLaunchStage) {
    let encoded = if !is_wgpu {
        ACTIVE_GRAPHICS_GLOW
    } else {
        match stage {
            GraphicsLaunchStage::Full => ACTIVE_GRAPHICS_WGPU_FULL,
            GraphicsLaunchStage::SafeBackend => ACTIVE_GRAPHICS_WGPU_SAFE_BACKEND,
            GraphicsLaunchStage::Glow => ACTIVE_GRAPHICS_GLOW,
        }
    };
    ACTIVE_UI_GRAPHICS.store(encoded, Ordering::Release);
}

pub fn clear_active_ui_graphics() {
    ACTIVE_UI_GRAPHICS.store(ACTIVE_GRAPHICS_INACTIVE, Ordering::Release);
}

#[cfg(any(target_os = "windows", test))]
pub fn active_wgpu_launch_stage() -> Option<GraphicsLaunchStage> {
    match ACTIVE_UI_GRAPHICS.load(Ordering::Acquire) {
        ACTIVE_GRAPHICS_WGPU_FULL => Some(GraphicsLaunchStage::Full),
        ACTIVE_GRAPHICS_WGPU_SAFE_BACKEND => Some(GraphicsLaunchStage::SafeBackend),
        _ => None,
    }
}

/// Graphics runtimes, GPU drivers, and present-hook overlays that can fault in wgpu presentation.
#[cfg(any(target_os = "windows", test))]
pub fn is_graphics_crash_module(module_name: &str) -> bool {
    let base = module_name
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if base.is_empty() {
        return false;
    }
    const EXACT_MODULES: &[&str] = &[
        "d3d9.dll",
        "d3d10warp.dll",
        "d3d11.dll",
        "d3d12.dll",
        "d3d12core.dll",
        "dcomp.dll",
        "dwmapi.dll",
        "dxgi.dll",
        "libgallium_wgl.dll",
        "opengl32.dll",
        "vulkan-1.dll",
    ];
    if EXACT_MODULES.contains(&base.as_str()) {
        return true;
    }
    const MODULE_PREFIXES: &[&str] = &[
        "amdvlk",
        "amdxc",
        "amdxn",
        "atidxx",
        "atig6",
        "atio6",
        "discordhook",
        "eosovh",
        "gameoverlayrenderer",
        "graphics-hook",
        "ig9icd",
        "ig11icd",
        "igc",
        "igd10",
        "igd12",
        "igdgmm",
        "igvk",
        "igxelpicd",
        "nvapi",
        "nvcuda",
        "nvd3dum",
        "nvgpucomp",
        "nvldumd",
        "nvoglv",
        "nvrtum",
        "nvspcap",
        "nvvk",
        "nvwgf2um",
        "obs-vulkan",
        "owclient",
        "qcdx",
        "qcvk",
        "reshade",
        "rtsshooks",
        "specialk",
        "vk_swiftshader",
        "vklayer_",
    ];
    MODULE_PREFIXES
        .iter()
        .any(|prefix| base.starts_with(prefix))
}

#[cfg(any(target_os = "windows", test))]
fn should_arm_fallback_for_native_crash(
    active_wgpu_stage: Option<GraphicsLaunchStage>,
    launch_attempt_pending: bool,
    module_name: &str,
) -> Option<GraphicsLaunchStage> {
    let stage = active_wgpu_stage?;
    (launch_attempt_pending || is_graphics_crash_module(module_name)).then_some(stage)
}

#[cfg(target_os = "windows")]
pub fn record_native_graphics_crash_if_wgpu(module_name: &str) -> bool {
    let Some(stage) = should_arm_fallback_for_native_crash(
        active_wgpu_launch_stage(),
        ui_launch_attempt_path().exists(),
        module_name,
    ) else {
        return false;
    };
    forget_graphics_backend();
    record_launch_attempt(stage);
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchStabilityUpdate {
    Wait(Duration),
    Confirmed { backend: Option<String> },
    AlreadyConfirmed,
}

#[derive(Debug)]
pub struct LaunchStabilityTracker {
    rendered_frames: u32,
    first_frame_at: Option<Instant>,
    confirmed: bool,
    pending_graphics_backend: Option<String>,
}

impl LaunchStabilityTracker {
    pub fn new(pending_graphics_backend: Option<String>) -> Self {
        Self {
            rendered_frames: 0,
            first_frame_at: None,
            confirmed: false,
            pending_graphics_backend,
        }
    }

    pub fn set_pending_graphics_backend(&mut self, backend: impl Into<String>) {
        if !self.confirmed {
            self.pending_graphics_backend = Some(backend.into());
        }
    }

    pub fn advance(&mut self, now: Instant) -> LaunchStabilityUpdate {
        if self.confirmed {
            return LaunchStabilityUpdate::AlreadyConfirmed;
        }
        let first_frame_at = *self.first_frame_at.get_or_insert(now);
        self.rendered_frames = self.rendered_frames.saturating_add(1);
        if self.rendered_frames < LAUNCH_STABLE_FRAMES {
            return LaunchStabilityUpdate::Wait(LAUNCH_STABILITY_POLL_INTERVAL);
        }
        let elapsed = now.saturating_duration_since(first_frame_at);
        if elapsed < LAUNCH_STABLE_DURATION {
            return LaunchStabilityUpdate::Wait(LAUNCH_STABLE_DURATION - elapsed);
        }
        self.confirmed = true;
        LaunchStabilityUpdate::Confirmed {
            backend: self.pending_graphics_backend.take(),
        }
    }

    pub fn record_frame(&mut self) -> Option<Duration> {
        match self.advance(Instant::now()) {
            LaunchStabilityUpdate::Wait(delay) => Some(delay),
            LaunchStabilityUpdate::Confirmed { backend } => {
                if let Some(backend) = backend {
                    remember_graphics_backend(&backend);
                }
                clear_launch_attempt();
                None
            }
            LaunchStabilityUpdate::AlreadyConfirmed => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GraphicsLaunchStage, LAUNCH_STABLE_DURATION, LAUNCH_STABLE_FRAMES, LaunchStabilityTracker,
        LaunchStabilityUpdate, is_graphics_crash_module, next_launch_stage,
        parse_graphics_backend_record, parse_launch_attempt_record,
        should_arm_fallback_for_native_crash,
    };
    use std::time::{Duration, Instant};

    #[test]
    fn accepts_a_plain_token_with_any_line_ending_or_bom() {
        for raw in [
            "vulkan",
            "vulkan\n",
            "vulkan\r\n",
            " VULKAN ",
            "\u{feff}vulkan\n",
        ] {
            assert_eq!(
                parse_graphics_backend_record(raw).as_deref(),
                Some("vulkan"),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn rejects_empty_and_non_token_contents() {
        for raw in ["", "   ", "\u{feff}", "dx 12", "vulkan;rm -rf", "../../etc"] {
            assert!(
                parse_graphics_backend_record(raw).is_none(),
                "{raw:?} should be rejected"
            );
        }
    }

    #[test]
    fn launch_ladder_steps_down_once_per_dead_launch_and_stops_at_glow() {
        assert_eq!(next_launch_stage(None), GraphicsLaunchStage::Full);
        assert_eq!(
            next_launch_stage(Some(GraphicsLaunchStage::Full)),
            GraphicsLaunchStage::SafeBackend
        );
        assert_eq!(
            next_launch_stage(Some(GraphicsLaunchStage::SafeBackend)),
            GraphicsLaunchStage::Glow
        );
        assert_eq!(
            next_launch_stage(Some(GraphicsLaunchStage::Glow)),
            GraphicsLaunchStage::Glow
        );
    }

    #[test]
    fn launch_attempt_record_round_trips_and_rejects_garbage() {
        for stage in [
            GraphicsLaunchStage::Full,
            GraphicsLaunchStage::SafeBackend,
            GraphicsLaunchStage::Glow,
        ] {
            let raw = format!(
                "\u{feff}stage={}\r\nsome explanatory text\r\n",
                stage.name()
            );
            assert_eq!(parse_launch_attempt_record(&raw), Some(stage), "{raw:?}");
        }
        for raw in ["", "stage=", "stage=vulkan", "full", "note\nstage = full"] {
            assert!(
                parse_launch_attempt_record(raw).is_none(),
                "{raw:?} should be rejected"
            );
        }
    }

    #[test]
    fn launch_stability_requires_both_frames_and_uptime_before_confirming() {
        let mut tracker = LaunchStabilityTracker::new(Some("vulkan".to_string()));
        let start = Instant::now();

        for idx in 0..(LAUNCH_STABLE_FRAMES - 1) {
            assert!(matches!(
                tracker.advance(start + Duration::from_millis(200 * u64::from(idx))),
                LaunchStabilityUpdate::Wait(_)
            ));
        }

        let before_deadline = start + LAUNCH_STABLE_DURATION - Duration::from_secs(1);
        assert_eq!(
            tracker.advance(before_deadline),
            LaunchStabilityUpdate::Wait(Duration::from_secs(1))
        );

        let at_deadline = start + LAUNCH_STABLE_DURATION;
        assert_eq!(
            tracker.advance(at_deadline),
            LaunchStabilityUpdate::Confirmed {
                backend: Some("vulkan".to_string()),
            }
        );
        assert_eq!(
            tracker.advance(at_deadline + Duration::from_secs(1)),
            LaunchStabilityUpdate::AlreadyConfirmed
        );
    }

    #[test]
    fn launch_stability_does_not_confirm_after_only_two_frames_even_after_long_uptime() {
        let mut tracker = LaunchStabilityTracker::new(Some("vulkan".to_string()));
        let start = Instant::now();
        assert!(matches!(
            tracker.advance(start),
            LaunchStabilityUpdate::Wait(_)
        ));
        assert!(matches!(
            tracker.advance(start + LAUNCH_STABLE_DURATION + Duration::from_secs(5)),
            LaunchStabilityUpdate::Wait(_)
        ));
    }

    #[test]
    fn graphics_crash_module_matches_runtime_drivers_and_overlays() {
        for module in [
            "d3d11.dll",
            "D3D12Core.dll",
            "C:\\Windows\\System32\\dxgi.dll",
            "vulkan-1.dll",
            "nvoglv64.dll",
            "nvwgf2umx.dll",
            "amdvlk64.dll",
            "igvk64.dll",
            "RTSSHooks64.dll",
            "DiscordHook64.dll",
        ] {
            assert!(
                is_graphics_crash_module(module),
                "{module} should be treated as a graphics crash module"
            );
        }

        for module in [
            "",
            "Foxy.exe",
            "ntdll.dll",
            "KERNELBASE.dll",
            "<unknown module>",
        ] {
            assert!(
                !is_graphics_crash_module(module),
                "{module} should not match as a graphics crash module"
            );
        }
    }

    #[test]
    fn native_crash_arms_fallback_during_startup_or_in_graphics_modules_under_wgpu() {
        assert_eq!(
            should_arm_fallback_for_native_crash(
                Some(GraphicsLaunchStage::Full),
                false,
                "d3d11.dll"
            ),
            Some(GraphicsLaunchStage::Full)
        );
        assert_eq!(
            should_arm_fallback_for_native_crash(
                Some(GraphicsLaunchStage::SafeBackend),
                true,
                "<unknown module>"
            ),
            Some(GraphicsLaunchStage::SafeBackend)
        );
        assert_eq!(
            should_arm_fallback_for_native_crash(
                Some(GraphicsLaunchStage::Full),
                false,
                "ntdll.dll"
            ),
            None
        );
        assert_eq!(
            should_arm_fallback_for_native_crash(None, true, "d3d11.dll"),
            None
        );
    }
}
