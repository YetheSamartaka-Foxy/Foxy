#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod build_info;
mod cli;
mod ui;

use crate::ui::app::agent_driver::AgentGuiLaunchConfig;
use std::process::Command;
use std::sync::Once;
use std::{backtrace::Backtrace, fs};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// `mi_option_page_commit_on_demand` in the bundled mimalloc 3.3 header.
const MI_OPTION_PAGE_COMMIT_ON_DEMAND: std::ffi::c_int = 40;

unsafe extern "C" {
    fn mi_option_set(option: std::ffi::c_int, value: std::ffi::c_long);
    #[cfg(test)]
    fn mi_option_get(option: std::ffi::c_int) -> std::ffi::c_long;
}

/// Commit pages on demand so hashing threads do not reserve unused memory; explicit allocator environment settings win.
fn configure_allocator() {
    if std::env::var_os("MIMALLOC_PAGE_COMMIT_ON_DEMAND").is_none() {
        unsafe { mi_option_set(MI_OPTION_PAGE_COMMIT_ON_DEMAND, 1) };
    }
}

#[cfg(target_os = "windows")]
fn attach_console() {
    use std::fs::File;

    use winapi::um::consoleapi::AllocConsole;
    use winapi::um::wincon::ATTACH_PARENT_PROCESS;
    use winapi::um::wincon::AttachConsole;

    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            AllocConsole();
        }

        if let Err(e) = File::create("CONOUT$") {
            eprintln!("WARNING: Failed to redirect console output: {}", e);
        }
    }
}

#[cfg(target_os = "windows")]
fn escape_powershell_single_quoted(value: &str) -> String {
    value.replace('\'', "''")
}

#[cfg(target_os = "windows")]
fn register_start_menu_shortcut() {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let exe_path = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            log::warn!("Failed to resolve current executable path: {err}");
            return;
        }
    };

    let working_dir = exe_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    let shortcut_path = match std::env::var("APPDATA") {
        Ok(appdata) => std::path::PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Foxy.lnk"),
        Err(err) => {
            log::warn!("APPDATA environment variable is not available: {err}");
            return;
        }
    };

    let exe_path_str = exe_path.to_string_lossy();
    let working_dir_str = working_dir.to_string_lossy();
    let shortcut_path_str = shortcut_path.to_string_lossy();

    let script = format!(
        "$wsh = New-Object -ComObject WScript.Shell; \
         $lnk = $wsh.CreateShortcut('{shortcut}'); \
         $lnk.TargetPath = '{target}'; \
         $lnk.WorkingDirectory = '{working_dir}'; \
         $lnk.IconLocation = '{target},0'; \
         $lnk.Description = 'Foxy - Arma 3 mod updater'; \
         $lnk.Save();",
        shortcut = escape_powershell_single_quoted(&shortcut_path_str),
        target = escape_powershell_single_quoted(&exe_path_str),
        working_dir = escape_powershell_single_quoted(&working_dir_str),
    );

    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    match status {
        Ok(exit_status) if exit_status.success() => {
            log::info!("Start Menu shortcut registration complete.");
        }
        Ok(exit_status) => {
            log::warn!(
                "Start Menu shortcut registration failed with exit code: {:?}",
                exit_status.code()
            );
        }
        Err(err) => {
            log::warn!("Failed to run PowerShell for Start Menu registration: {err}");
        }
    }
}

#[cfg(target_os = "linux")]
const FOXY_DESKTOP_ENTRY_MARKER: &str = "X-Foxy-Generated=true";

#[cfg(target_os = "linux")]
fn desktop_entry_escape_path(path: &std::path::Path, quote: bool) -> String {
    let raw = path.to_string_lossy();
    let escaped = raw
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    if quote {
        format!("\"{}\"", escaped)
    } else {
        escaped
    }
}

#[cfg(target_os = "linux")]
fn register_linux_desktop_entry() {
    let desktop_dir = dirs::data_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".local/share"))
        .join("applications");

    let desktop_path = desktop_dir.join("foxy.desktop");

    let exe_path = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return,
    };
    let existing = std::fs::read_to_string(&desktop_path).ok();
    if existing
        .as_deref()
        .is_some_and(|content| !content.contains(FOXY_DESKTOP_ENTRY_MARKER))
    {
        return;
    }

    let icon_path = exe_path
        .parent()
        .map(|parent| parent.join("foxy.png"))
        .filter(|path| path.is_file());
    let icon_line = icon_path
        .as_ref()
        .map(|path| format!("Icon={}\n", desktop_entry_escape_path(path, false)))
        .unwrap_or_default();

    let content = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Foxy\n\
         Comment=Arma 3 Mod Updater\n\
         Exec={}\n\
         {}\
         Terminal=false\n\
         Categories=Game;Utility;\n\
         Keywords=arma;mod;updater;\n\
         StartupNotify=true\n\
         StartupWMClass=Foxy\n\
         {}\n",
        desktop_entry_escape_path(&exe_path, true),
        icon_line,
        FOXY_DESKTOP_ENTRY_MARKER
    );

    if existing.as_deref() == Some(content.as_str()) {
        return;
    }

    if let Err(err) = std::fs::create_dir_all(&desktop_dir) {
        log::warn!("Failed to create applications directory: {}", err);
        return;
    }

    if let Err(err) = std::fs::write(&desktop_path, content) {
        log::warn!("Failed to write desktop entry: {}", err);
        return;
    }

    log::info!("Desktop entry registered: {}", desktop_path.display());

    let _ = Command::new("update-desktop-database")
        .arg(&desktop_dir)
        .status();
}

mod core;

#[allow(dead_code)]
fn wipe_db() {
    core::tasks::init_database::wipe_database_sync();
}

fn install_panic_hook() {
    static INIT: Once = Once::new();

    INIT.call_once(|| {
        std::panic::set_hook(Box::new(|panic_info| {
            let location = panic_info
                .location()
                .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
                .unwrap_or_else(|| "<unknown>".to_string());
            let message = if let Some(msg) = panic_info.payload().downcast_ref::<&str>() {
                (*msg).to_string()
            } else if let Some(msg) = panic_info.payload().downcast_ref::<String>() {
                msg.clone()
            } else {
                "non-string panic payload".to_string()
            };
            let backtrace = Backtrace::force_capture();

            eprintln!("Foxy panic at {location}: {message}\n{backtrace}");
            log::error!("Foxy panic at {}: {}\n{}", location, message, backtrace);
            if location.contains("egui-wgpu") || message.contains("egui-wgpu") {
                mark_wgpu_panic_for_next_launch(&message);
            }
        }));
    });
}

/// Native faults bypass panic hooks; record the exception before continuing Windows' default crash handling.
#[cfg(target_os = "windows")]
fn install_native_crash_handler() {
    use winapi::um::errhandlingapi::SetUnhandledExceptionFilter;
    use winapi::um::winnt::EXCEPTION_POINTERS;

    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

    unsafe extern "system" fn filter(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows hands the filter a valid pointer whose record is
        // valid for the call; both are only read.
        let record = unsafe { info.as_ref().and_then(|info| info.ExceptionRecord.as_ref()) };
        let Some(record) = record else {
            return EXCEPTION_CONTINUE_SEARCH;
        };
        let module = native_crash_module_name(record.ExceptionAddress as usize)
            .unwrap_or_else(|| "<unknown module>".to_string());
        let message = format!(
            "Foxy native crash: exception 0x{:08X} at address 0x{:X} in {}",
            record.ExceptionCode, record.ExceptionAddress as usize, module
        );
        eprintln!("{message}");
        log::error!("{message}");
        if core::utils::renderer_fallback::record_native_graphics_crash_if_wgpu(&module) {
            log::error!(
                "Armed graphics renderer fallback for the next launch after native crash in {}",
                module
            );
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    unsafe {
        SetUnhandledExceptionFilter(Some(filter));
    }
}

/// Omit the module directory so crash diagnostics cannot expose installation paths.
#[cfg(target_os = "windows")]
fn native_crash_module_name(address: usize) -> Option<String> {
    use winapi::shared::minwindef::HMODULE;
    use winapi::um::libloaderapi::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };

    let mut module: HMODULE = std::ptr::null_mut();
    let mut buffer = [0u16; 1024];
    let len = unsafe {
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        ) == 0
        {
            return None;
        }
        GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) as usize
    };
    if len == 0 || len >= buffer.len() {
        return None;
    }
    let path = String::from_utf16_lossy(&buffer[..len]);
    path.rsplit(['\\', '/']).next().map(str::to_string)
}

fn mark_wgpu_panic_for_next_launch(message: &str) {
    let marker_path = core::utils::renderer_fallback::wgpu_crash_marker_path();
    let contents = format!(
        "Foxy detected an egui-wgpu panic on the previous run.\n\
         Next UI launch will switch the UI renderer setting to Glow unless FOXY_RENDERER is set.\n\
         Panic: {message}\n"
    );
    if let Some(parent) = marker_path.parent()
        && let Err(err) = fs::create_dir_all(parent)
    {
        eprintln!(
            "WARNING: Failed to create WGPU crash marker directory {}: {}",
            parent.display(),
            err
        );
        return;
    }
    if let Err(err) = fs::write(&marker_path, contents) {
        eprintln!(
            "WARNING: Failed to write WGPU crash marker {}: {}",
            marker_path.display(),
            err
        );
    }
}

fn main() {
    #[cfg(any(windows, target_os = "linux"))]
    {
        let arguments: Vec<String> = std::env::args().collect();
        if let Some(code) = cli::cleanup_witness_entry(&arguments) {
            std::process::exit(code);
        }
    }
    #[cfg(windows)]
    {
        let arguments: Vec<String> = std::env::args().collect();
        if let Some(code) = cli::console_signal_entry(&arguments) {
            std::process::exit(code);
        }
    }
    configure_allocator();
    install_panic_hook();
    #[cfg(target_os = "windows")]
    install_native_crash_handler();

    let raw_args: Vec<String> = std::env::args().collect();
    let launched_from_terminal = is_terminal_invocation();
    let no_args = raw_args.len() <= 1;

    if no_args && (cfg!(debug_assertions) || !launched_from_terminal) {
        launch_ui(false, default_no_arg_agent_gui_config(), Vec::new(), None);
        return;
    }

    #[cfg(target_os = "windows")]
    {
        let likely_cli = raw_args.len() <= 1
            || raw_args
                .get(1)
                .map(|arg| !arg.eq_ignore_ascii_case("ui"))
                .unwrap_or(true);
        let hidden_owner = raw_args
            .iter()
            .any(|arg| arg == "--parent-bound" || arg == "--background")
            && raw_args
                .windows(2)
                .any(|args| args == ["server", "supervise"]);
        if !hidden_owner && ((launched_from_terminal && likely_cli) || cfg!(debug_assertions)) {
            attach_console();
        }
    }

    match cli::run_from_env() {
        cli::CliExecution::RunUi {
            mode_override,
            debug_mode,
            agent_gui,
            debug_modals,
        } => {
            launch_ui(debug_mode, agent_gui, debug_modals, mode_override);
        }
        cli::CliExecution::Exit(code) => {
            std::process::exit(code);
        }
    }
}

fn is_terminal_invocation() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal()
        || std::io::stdout().is_terminal()
        || std::io::stderr().is_terminal()
}

fn default_no_arg_agent_gui_config() -> AgentGuiLaunchConfig {
    AgentGuiLaunchConfig {
        enabled: cfg!(debug_assertions),
        port: 0,
    }
}

fn launch_ui(
    debug_mode: bool,
    agent_gui: AgentGuiLaunchConfig,
    debug_modals: Vec<ui::app::debug_modals::DebugModal>,
    mode_override: Option<core::app_mode::AppMode>,
) {
    let ownership = core::tasks::config_process_lock::acquire_for_config_root();
    let refusal = match ownership {
        core::tasks::db_process_lock::LockOutcome::Acquired => None,
        core::tasks::db_process_lock::LockOutcome::Busy { .. } => Some(ui::i18n::tr(
            "Foxy is already running for this configuration. Close the other instance and try again.",
        )),
        core::tasks::db_process_lock::LockOutcome::Unavailable(_) => Some(ui::i18n::tr(
            "Foxy could not claim this configuration. Restore access and try again.",
        )),
    };
    if let Some(message) = refusal {
        #[cfg(target_os = "windows")]
        {
            let text: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
            let title: Vec<u16> = "Foxy".encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                winapi::um::winuser::MessageBoxW(
                    std::ptr::null_mut(),
                    text.as_ptr(),
                    title.as_ptr(),
                    winapi::um::winuser::MB_OK | winapi::um::winuser::MB_ICONWARNING,
                );
            }
        }
        #[cfg(not(target_os = "windows"))]
        eprintln!("{message}");
        return;
    }
    core::api::ensure_logger_with_terminal();

    // Agent GUI sessions must not repoint real desktop shortcuts to throwaway builds.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let skip_desktop_integration = agent_gui.enabled;

    #[cfg(target_os = "windows")]
    {
        let installed_via_installer = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|p| p.join("unins000.exe").exists()))
            .unwrap_or(false);
        if !installed_via_installer && !skip_desktop_integration {
            register_start_menu_shortcut();
        }
    }

    #[cfg(target_os = "linux")]
    {
        let installed_via_installer = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                exe.parent()
                    .map(|p| p.join(".installed_by_foxy_installer").exists())
            })
            .unwrap_or(false);
        if !installed_via_installer && !skip_desktop_integration {
            register_linux_desktop_entry();
        }
    }

    match core::game::spaces::unreadable_registry_backup() {
        Ok(Some(backup)) => {
            let message = ui::i18n::tr(
                "The game-space registry is unreadable. Foxy preserved a copy. Replace it with a default registry? Existing game-space files and downloaded mods will be kept.",
            );
            #[cfg(target_os = "windows")]
            let confirmed = {
                let text: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
                let title: Vec<u16> = ui::i18n::tr("Game-space registry recovery")
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                unsafe {
                    winapi::um::winuser::MessageBoxW(
                        std::ptr::null_mut(),
                        text.as_ptr(),
                        title.as_ptr(),
                        winapi::um::winuser::MB_YESNO
                            | winapi::um::winuser::MB_DEFBUTTON2
                            | winapi::um::winuser::MB_ICONWARNING,
                    ) == winapi::um::winuser::IDYES
                }
            };
            #[cfg(not(target_os = "windows"))]
            let confirmed = {
                eprintln!("{message}");
                false
            };
            if !confirmed || core::game::spaces::replace_unreadable_registry(&backup).is_err() {
                return;
            }
        }
        Ok(None) => {}
        Err(error) => {
            eprintln!("{error}");
            return;
        }
    }
    if let Err(error) = core::game::spaces::ensure_game_spaces_layout() {
        eprintln!("{error}");
        return;
    }
    ui::window::main(debug_mode, agent_gui, debug_modals, mode_override);
}

#[cfg(test)]
mod allocator_tests {
    use super::*;

    #[test]
    fn page_commit_on_demand_is_set_on_the_bundled_mimalloc_3() {
        // `mi_option_purge_delay` defaults to 1000 ms only in mimalloc 3, so
        // this pins the option numbering the constant relies on.
        assert_eq!(unsafe { mi_option_get(15) }, 1000);
        configure_allocator();
        assert_eq!(unsafe { mi_option_get(MI_OPTION_PAGE_COMMIT_ON_DEMAND) }, 1);
    }
}
