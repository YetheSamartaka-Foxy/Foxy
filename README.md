# Foxy

Foxy is a modern repository updater (Intended primarily for Arma 3 from the start) built from the ground up for speed, reliability, and automation.
It ships as a single binary with both a full desktop UI and a scriptable CLI, runs on Windows and Linux (with early experimental macOS support), and is designed to replace legacy updaters without leaving anyone behind.

**[Install Foxy](https://yethesamartaka-foxy.github.io/Foxy/)** · [Direct download](https://yethesamartaka-foxy.github.io/Foxy/download/) · [All install options](#installation)

Install with one command (run it again to update):

```powershell
# Windows, in PowerShell
irm https://yethesamartaka-foxy.github.io/Foxy/install.ps1 | iex
```

```sh
# Linux and macOS, in a terminal
curl -fsSL https://yethesamartaka-foxy.github.io/Foxy/install.sh | sh
```

The command checks the download and keeps saved repositories, settings, and databases. Every other way to install or remove Foxy is in [Installation](#installation) and the [User Guide](wiki/User-Guide.md#installing-foxy).

## Screenshots

![Foxy repository dashboard with repository spaces, servers, editor missions, and launch controls](images/image1.png)

![Foxy repository update screen showing per-addon download progress and transfer performance graphs](images/image2.png)

![Foxy repository settings screen showing profile controls and external addon management](images/image3.png)

## Why Foxy

- **Fast, reliable synchronization** - Foxy keeps mod repositories up to date with remote refresh, quick checks, rechecks, filesystem drift detection, and tree-hash verification. FoxyMode uses BLAKE3 for fast local hashing while preserving MD5 compatibility for legacy Swifty repositories. Hashing adapts to SSDs and HDDs, and after a database rebuild, files Foxy already verified and that have not changed are restored from a verified-hash record instead of being read again.
- **Safe storage handling** - Foxy checks the drives behind its paths (FAT32/exFAT limits, network shares, RAM disks, read-only volumes, Windows path length) and free space before writing, probes a repository before a force redownload deletes anything, scopes repository deletion to its address and local folder, and lets only one operational Foxy process own a configuration directory, including all its game spaces, at a time.
- **Checks that say what they did** - Quick local checks stay offline and use lightweight drift detection. Refresh checks server metadata and local drift, and full integrity checks read selected files and can diagnose them against cached metadata when offline. Periodic idle metadata checks default to 30 minutes and never start downloads.
- **Completion estimates for the whole update** - Learn from successful updates of each installation to estimate preparation, transfer and patching, verification, saving, and queued repository updates. Unknown work and pauses stay explicit, and the separate transfer estimate never claims the update is finished before verification and saving.
- **Bandwidth-saving updates** - Delta patching downloads only changed file parts, validates the result, and automatically falls back to a full-file download if patching cannot be completed safely. Temporary failures retry automatically, and interrupted transfers resume from the bytes already received.
- **Publication diagnostics** - The server CLI stamps repository and space manifests with its version and source commit and keeps a publish history. Foxy logs the stamp alongside the checksums it uses when fetching addon manifests.
- **Resource and network controls** - A CPU usage limit, CPU thread count, work and disk priority, storage type and memory pressure overrides, a progress frame rate, and system, direct, or manual proxy settings keep Foxy out of a running game's way and working on restricted networks. They live in Application settings, and all but the frame rate are also available through `foxy settings set`.
- **Repository and profile management** - Manage multiple repositories, repository spaces, visual folders for grouping/coloring/collapsing repositories, launch profiles, optional addons, external addons, backups, drag-and-drop ordering, and bulk sync operations with selective include/exclude filtering. Create a blank local repository to combine installed mods from disk, Steam Workshop, and other repositories without a server.
- **Arma 3 integrations** - Detect Steam and the Arma 3 installation automatically, manage Arma 3 profiles (detect, rename, clone, delete), and keep three versions of automatic daily profile backups with restore and ZIP export. Recognize Steam Workshop addons, validate TeamSpeak 3 and Steam before launch, and support server quick-join flows with repo-provided launch parameters, DLC metadata, and an offer to match the Creator DLCs the server runs.
- **Daily workflow tools** - Repository filtering, addon file search, editor mission scanning, mission open/duplicate/delete actions, dependency cleanup, scheduled rechecks, automatic downloads, and optional post-job close or shutdown actions are available from the app.
- **Clear update visibility** - Download screens show per-addon progress, update summaries, toast notifications, transfer history graphs, adaptive speed limits, and grouped download/disk/hash performance metrics. Work in progress stays visible and alive: checks draw a sparkling map of triangles for the data being hashed, progress bars fill the same blinking triangles with flowing, bubbling mana, and the sidebar shows a round cluster of triangles per repository. **Reduce motion** turns the animations off.
- **Game spaces** - Each supported game gets its own workspace with separate settings, repositories, stores, benchmarks, and database, switchable at runtime and remembered across launches. Arma 3 is the reference module; Total War: WARHAMMER III (`.pack` repositories and the `used_mods.txt` manifest) and Arma Reforger (`-addons`/`-addonsDir` launch and server join) ship alongside it, and a Generic game module covers other games with a user-supplied executable, arguments, and mods manifest, and can download and delta-update the game build itself from a repository.
- **Steam Workshop management** - Import Workshop items by id, URL, collection, or share code, set the load order, freeze mods against Steam updates, compare setups with a state checksum, and exchange `.foxyshare` bundles, from the game space settings or the CLI.
- **Safer launches and setup changes** - Launch and Join wait for active updates to settle, report a successful command handoff without claiming the game connected, and restore prepared files after a failed handoff. Extra-file activation reviews edited destinations and ordered overlaps, with a CLI dry run that lists the required choices before writing. Space switches prepare the destination before leaving the current workspace, config-pack imports recover as a complete setup, and removing a game space lets you preserve its private frozen mods and extra files.
- **Reviewed file and backup operations** - Direct downloads preview existing-file collisions and require `--overwrite --yes` to replace them. Backup restore prefers matching repository origins, while cleanup previews its deletion set and asks separately before deleting the final recovery copy.
- **Addon Workshop pages** - Right-click required, optional, or external addons to open their Steam Workshop or Arma Reforger Workshop page in your browser.
- **Benchmarks** - Save a recheck, update, or redownload as a benchmark with stage timings, transfer and disk charts, CPU and memory use, power source, and speed-of-light ratios, then compare two runs side by side or export one as a ZIP for support.
- **Migration and direct-download workflows** - Guided Swifty migration preserves repositories and spaces, while direct-download mode can fetch repository, addon, or file URLs without a full database sync.
- **One binary, two interfaces** - The same `Foxy` executable provides the desktop UI and a scriptable CLI with `--json`, `--dry-run`, `--yes`, `--quiet`, and `--no-progress` support for automation and accessible output.
- **Cross-platform app delivery** - Native Windows and Linux builds include platform-appropriate installers, a one-command install you can run again to update, and decentralized in-app updates from self-hosted manifests or GitHub Releases, with early experimental macOS builds. The Windows build is also confirmed to work on Linux under Proton and Wine.
- **Customizable, accessible UI** - Themes support import/export, presets, scaling, and toast feedback. Keyboard navigation, locale-aware formatting, scalable fonts, clear status messages, non-color-only indicators, and a Reduce motion setting are built in.
- **Broad localization** - Built-in localization bundles cover `en`, `ar`, `bg`, `bn`, `cs`, `da`, `de`, `el`, `es`, `et`, `fa`, `fi`, `fr`, `he`, `hi`, `hr`, `hu`, `id`, `it`, `ja`, `ko`, `lt`, `lv`, `nb`, `nl`, `pl`, `pt`, `pt-BR`, `ro`, `ru`, `sk`, `sl`, `sr`, `sv`, `th`, `tl`, `tr`, `uk`, `ur`, `vi`, and `zh`.

Current workspace status:
- Main app crate: `Foxy` (Rust `1.96`, edition `2024`)
- Companion crate: `foxy-server-backend-cli` (repository generation + app updater manifest tooling)
- UI stack: `egui` / `eframe`
- Core/data stack: `Turso` (pure-Rust, async, SQLite-compatible engine)

## Documentation

- [User Guide](wiki/User-Guide.md) - installing Foxy, game spaces, repositories, syncing, launching, Steam Workshop, benchmarks, settings, troubleshooting, and the CLI.
- [Server Admin Guide](wiki/Server-Admin-Guide.md) - generating and hosting Arma 3, Arma Reforger, and custom game repositories and repository spaces with `foxy-server-backend-cli`, server launch lines and keys, and self-hosted app updates.
- The in-app Help page (**F1**) covers the same ground in every bundled language, with search across topic titles and text.

## Future roadmap

These are planned directions for Foxy. They are not listed in any particular order, and priorities may change.

- Desktop UI for the Reforger GUID addon store, extra-file, and config-pack tools that are currently CLI-only
- Game-space-level profiles that carry a config folder and extra-file selection, for games that do not use repositories
- Authentication support
- Server mode - reuse Foxy's launch and addon management systems to set up, update, and manage dedicated servers
- Further game modules on top of the existing game-space framework

## Installation

The install page is [https://yethesamartaka-foxy.github.io/Foxy/](https://yethesamartaka-foxy.github.io/Foxy/). Static direct-download links for the newest installer are at [download/](https://yethesamartaka-foxy.github.io/Foxy/download/) (auto-detect), [download/windows/](https://yethesamartaka-foxy.github.io/Foxy/download/windows/), [download/linux/](https://yethesamartaka-foxy.github.io/Foxy/download/linux/), [download/linux-arm64/](https://yethesamartaka-foxy.github.io/Foxy/download/linux-arm64/), and [download/macos/](https://yethesamartaka-foxy.github.io/Foxy/download/macos/). The [User Guide](wiki/User-Guide.md#installing-foxy) has the same steps with the folders Foxy uses.

The one-command install downloads the newest [release](https://github.com/YetheSamartaka-Foxy/Foxy/releases/latest), checks its SHA-256, and installs it. Running it again updates that copy. Saved repositories, settings, and databases stay in Foxy's config folder. Downloaded mods stay in the folders you chose. A current-user install needs no administrator permission.

`FOXY_INSTALL_REPO` (`owner/name`) installs from a different GitHub repository. Set it only for a repository you trust, because the command installs what that repository publishes.

### Windows 10 and 11

In PowerShell:

```powershell
irm https://yethesamartaka-foxy.github.io/Foxy/install.ps1 | iex
```

That puts Foxy in the Start menu and in Settings > Apps, under `%LOCALAPPDATA%\Programs\Foxy`. A running Foxy is closed and then started again.

When Foxy is already installed for all users, the same command updates that copy and Windows asks for administrator permission. When both a current-user copy and an all-users copy exist, the command updates the current-user copy and leaves the all-users copy as it is.

To download it by hand, run `Foxy-<version>-setup.exe` from the release page. The setup can install for you or for every user of the PC. **Delete all existing Foxy user data** starts unchecked and asks before it removes settings and databases. Mod folders are kept either way. Silent installs always keep that data.

The Windows setup is the x64 installer. It also runs on ARM PCs. It requires 64-bit Windows.

**A server or virtual machine with no graphics driver** (Device Manager shows only the Microsoft Basic Display Adapter, Microsoft Basic Render Driver, Remote Display Adapter, or Hyper-V Video) cannot open Foxy's window: Windows offers OpenGL 1.1 there, and Foxy needs OpenGL 2.0 or WGPU on a real GPU. The install command detects that and places Mesa's software OpenGL (`opengl32.dll` and `libgallium_wgl.dll`) next to `Foxy.exe`. Foxy then draws the window on the CPU with llvmpipe, using at most 4 threads. Progress on screen updates about 4 times a second so the server keeps its cores. Set `LP_NUM_THREADS` before starting Foxy to choose another count. Delete those two DLL files to use a graphics driver later. `Mesa-NOTICE.txt` beside them has the license. Run the command again if the window still does not open.

### Linux (x86_64 and ARM64)

In a terminal:

```sh
curl -fsSL https://yethesamartaka-foxy.github.io/Foxy/install.sh | sh
```

That installs Foxy for the current user in `~/.local/opt/foxy`, adds a `foxy` command, and adds Foxy to the applications menu. It needs no root. The command uses `Foxy-<version>-linux-x86_64-installer.sh` or `Foxy-<version>-linux-aarch64-installer.sh` for this computer. When a release has no installer for this processor, it stops and leaves the computer unchanged.

When the only existing install is the system copy in `/opt/foxy`, the command updates that copy and asks for administrator permission. A system install may prompt through `sudo`. In-app updates of a system install may prompt through `pkexec` when the install prefix is not writable.

By hand:

```sh
chmod +x Foxy-<version>-linux-x86_64-installer.sh
./Foxy-<version>-linux-x86_64-installer.sh --prefix="$HOME/.local/opt/foxy"
sudo ./Foxy-<version>-linux-x86_64-installer.sh
```

The first is a current-user install. The second is a system install in `/opt/foxy`. Use one of them. On ARM64, use the `linux-aarch64` installer when the release includes it.

Remove the current-user copy with:

```sh
curl -fsSL https://yethesamartaka-foxy.github.io/Foxy/install.sh | sh -s -- --uninstall
```

Remove a system install with `sudo ./Foxy-<version>-linux-<arch>-installer.sh --uninstall --prefix=/opt/foxy`. Settings stay in `~/.config/Foxy` (`$XDG_CONFIG_HOME/Foxy` when that path is absolute).

### macOS 11 or newer (Apple Silicon and Intel)

In Terminal:

```sh
curl -fsSL https://yethesamartaka-foxy.github.io/Foxy/install.sh | sh
```

That puts `Foxy.app` in `~/Applications` when the release includes a disk image for this Mac. Published releases include `Foxy-<version>-macos-arm64.dmg` for Apple Silicon. The same `--uninstall` command used on Linux removes that app. Settings stay in `~/Library/Application Support/Foxy`.

To download it by hand, open the disk image from the release page and drag Foxy to Applications.

macOS may say it could not verify Foxy. Open System Settings, go to Privacy & Security, and allow Foxy. This macOS build is experimental. Steam Workshop needs `libsteam_api.dylib` next to the Foxy executable inside the app.

### Update or remove

- **Installed with the command?** Run the same command again. On Windows, remove Foxy in Settings > Apps. On Linux and macOS, run the command with `--uninstall`, as shown above.
- **Downloaded by hand?** Run the newest setup, Linux installer, or disk image. Foxy's in-app update uses those same Windows and Linux installers and keeps saved data.
- **To also remove settings**, delete `%APPDATA%\Foxy` on Windows, `~/.config/Foxy` on Linux, or `~/Library/Application Support/Foxy` on macOS. Mod folders you chose are separate and stay where they are.

### Linux, Proton, and Wine

The Windows build of **Foxy is confirmed to work on Linux under both Proton and Wine**. You can also use the native Linux build with the installers above.

For the Windows build, run the Windows installer and Foxy in your chosen Proton or Wine environment. To open the desktop UI from a Wine terminal, run this from Foxy's installation folder:

```bash
wine Foxy.exe ui
```

Windows Foxy can detect and start native Linux Steam, find Arma 3 across its Steam libraries, and launch the game through Steam's selected Proton runtime with your enabled mods and server settings. Native, Flatpak, and Snap Steam installations are supported.

Configure Arma 3 to use Proton in Steam and start it from Steam once before launching it through Foxy. Use **Auto-detect** for the Steam and Arma 3 directories; Foxy translates mod, profile, and editor mission paths for the game's Proton prefix and skips the Arma launcher. See the [Linux launch setup](wiki/User-Guide.md#linux-proton-and-wine).

### Build from source

Requirements:
- Rust `1.96+` (edition 2024)
- Windows MSVC target: Visual Studio C++ build tools
- Windows icon rebuilds only: `windres` (MinGW resource compiler) with `BUILD_ICON=1`. Normal builds link the committed `app_icon.o`.

Main app:
```bash
cargo build --release
```

Foxy's application version comes from the first `# MAJOR.MINOR.PATCH` release heading in `CHANGELOG.md`. The desktop UI, CLI, update checks, and installer builds use that version; `Cargo.toml` retains separate package metadata.

Whole workspace (including the server backend CLI and testkit):
```bash
cargo build --workspace --release
```

Keep the Steamworks library beside the application when copying a build: `steam_api64.dll` on Windows, `libsteam_api.so` on Linux, or `libsteam_api.dylib` on macOS. `build.rs` stages it beside the executable, and the Windows and Linux installers include it.

Pre-release build (release-optimized, version label and logs carry source commit):
```bash
cargo prerelease
```

Pre-release installer (version comes from the changelog and the short commit hash is filled in automatically; output lands in `dist/`, needs Inno Setup 6.7 or later with `iscc` in `PATH`):
```bash
scripts\build-windows-prerelease-installer.bat
```

Build installers:
```bash
# Windows
scripts\build-windows-installer.bat

# Linux
./scripts/build-linux-installer.sh
TARGET=aarch64-unknown-linux-gnu ./scripts/build-linux-installer.sh

# macOS Apple Silicon, local experimental build
./scripts/build-macos-installer.sh
```

The experimental macOS DMG script currently copies only the executable into the app bundle. The installed `Foxy.app/Contents/MacOS/` directory also needs the built `libsteam_api.dylib` beside `Foxy` before the app can start.

Native Windows-to-macOS installer builds are not supported by this repo. The macOS dmg path needs macOS SDK/linker support and `hdiutil`. From Windows, use an SSH-accessible Mac and copy the dmg back:
```powershell
pwsh scripts\build-macos-installer.ps1 -RemoteHost user@mac-host -RemoteRepoPath /Users/user/Foxy
```

Linux cross-build from Windows (Docker/Podman):
```bash
cargo install cross
cross build --release --target x86_64-unknown-linux-gnu
```

Native Linux dependencies (Ubuntu/Debian example):
```bash
sudo apt-get install -y pkg-config libssl-dev libgtk-3-dev \
  libx11-dev libxi-dev libxrandr-dev libxinerama-dev libxcursor-dev \
  libxkbcommon-dev libwayland-dev libudev-dev libasound2-dev \
  libgl1-mesa-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
cargo build --release
```

## CLI Usage

Behavior:
- Desktop launch (or no-arg non-terminal launch) opens UI
- Terminal no-arg launch prints CLI help in release builds
- Debug builds open UI on no-arg launch for faster iteration
- `foxy ui` (or `foxy ui --debug-mode`) explicitly launches UI from terminal
- `foxy ui --debug-modal <app-update|db-schema-wipe|storage-check>` opens a startup modal with placeholder data for inspection (repeatable); the modal's real actions stay disabled
- Commands work on the active game space; `foxy game use <id>` switches it for later CLI runs and the next UI start

### Global flags

| Flag | Description |
|------|-------------|
| `--config-dir <path>` | Override config root directory |
| `--json` | Emit machine-readable JSON output |
| `--toon` | Emit machine-readable TOON output; implies `--json` behavior |
| `--quiet` | Reduce informational output |
| `--no-progress` | Disable live progress output |
| `--yes` | Confirm destructive operations |
| `--dry-run` | Preview behavior without writing changes, for commands that support it |
| `--wipe-db` | Wipe and rebuild the entire local database after a schema upgrade; requires `--yes` |

### Commands

| Command | Description |
|---------|-------------|
| `ui` | Launch desktop UI |
| `version` | Print Foxy version, build kind, and source commit (`--version` prints the same label) |
| `settings show\|set\|reset` | Inspect/modify settings |
| `settings set --retry-failed-downloads <true\|false>` | Control automatic retries of temporary desktop update failures (enabled by default) |
| `settings set --periodic-remote-check-enabled <true\|false>`, `--periodic-remote-check-interval-minutes <5-1440>` | Control idle repository metadata checks (enabled every 30 minutes by default) |
| `settings set --cpu-usage-limit <10-100>`, `--cpu-usage-unlimited`, `--cpu-threads <N>`, `--cpu-threads-auto`, `--cpu-safe-limits <true\|false>` | Limit how much processor time and how many threads Foxy's work uses |
| `settings set --work-priority <normal\|below-normal\|lowest>`, `--low-disk-priority <true\|false>` | Lower Foxy's processor and disk priority on Windows |
| `settings set --storage-type <auto\|ssd\|hdd\|removable>`, `--memory-pressure <auto\|normal\|constrained\|severe>` | Override drive detection or the measured memory level |
| `settings set --proxy-mode <system\|none\|manual>`, `--proxy-url`, `--proxy-username`, `--proxy-password`, `--proxy-bypass` | Choose how Foxy reaches the network |
| `repo list\|add\|remove\|clone\|sync\|wipe-db\|force-redownload` | Repository operations. Downloads list any destinations requiring `--approve-linked-targets` or `--approve-storage-change`. |
| `sync` | Alias of `repo sync` |
| `addon list\|set\|recalc-hashes\|force-redownload` | Addon operations |
| `profile list\|select\|add\|delete` | Profile operations |
| `space list\|sync` | Repository space operations |
| `game list\|use\|create\|remove\|launch` | Game space operations; removing a space with private payloads requires `--preserve-payloads` or `--discard-payloads`; `game reforger ...` manages Arma Reforger addons by GUID |
| `workshop list\|add\|import\|remove\|unsubscribe\|set\|order\|freeze\|unfreeze\|pins\|export\|share\|checksum\|bundle\|resolve` | Steam Workshop items of the active game space; remove unregisters locally, unsubscribe is a separate Steam action |
| `config export\|import` | Export or import a `.foxypack` config pack |
| `config extra-file list\|add\|remove\|set\|activate` | Managed extra files |
| `server inspect-addons` | Inspect the addons an Arma 3 server reports |
| `direct-download` | Download by URL without full sync; replacing existing files requires `--overwrite --yes` |
| `launch` | Build or execute the game launch command for a repository and profile; `--allow-live-fallback` and `--allow-incomplete-preparation` consent to a degraded launch once |
| `agent-gui ...` | Drive a running UI started with `ui --agent-gui` (developer tooling) |

Exit codes: `0` success, `2` validation error, `3` not found, `4` operation failed, `5` partial success, `6` busy (another Foxy process owns the configuration directory or the game space database).

Examples:
```bash
foxy version --json
foxy repo list --json
foxy repo sync --repo-url https://repo.example.invalid:8080/MainRepo/ --mode quick-check
foxy sync --repo-name "MainRepo" --mode remote-refresh
foxy direct-download --address https://repo.example.invalid:8080/file.zip --dest ./downloads --limit-mbps 25
foxy launch --repo-name "MainRepo" --server "ServerAlpha" --execute
foxy game create "Warhammer" --game twwh3
foxy workshop share --json
foxy config export ./my-setup.foxypack
```

## Configuration Data

Foxy stores app-global data at the config root and everything that belongs to one game under `games/<space_id>/`:

| File/Dir | Purpose |
|----------|---------|
| `app_settings.json` | App-global settings (language, renderer, resource limits, proxy, paths, backups, app updates) |
| `games.json` | Game space registry and the active game space |
| `window_state.json` | Window geometry/state |
| `logs/` | Application logs |
| `backups/` | Backup storage |
| `games/<space_id>/game_settings.json` | Settings of that game space (game paths, launch checks, scheduled jobs) |
| `games/<space_id>/profile_backups/` | Arma 3 player profile backups, three versions per profile |
| `games/<space_id>/repositories.json` | Repository definitions and learned update timings per installation |
| `games/<space_id>/local-repositories/<id>/` | Default folder assigned to a blank local repository when no folder is chosen |
| `games/<space_id>/repository_spaces.json` | Repository space definitions |
| `games/<space_id>/repository_visual_folders.json` | Sidebar folders |
| `games/<space_id>/workshop.json`, `extra_files.json`, `reforger_addons.json` | Steam Workshop, extra-file, and Reforger addon stores |
| `games/<space_id>/extra_file_activations.json` | Last activated extra-file destinations, used to review later edits |
| `games/<space_id>/storage_targets.json` | Recorded storage devices of update targets, used to review a changed device |
| `games/<space_id>/database.db` | Turso (SQLite-compatible) database state |
| `games/<space_id>/benchmarks/` | Saved benchmark records and their log slices |
| `games/<space_id>/paused_repositories.json` | Download pauses remembered per repository installation |
| `games/<space_id>/empty_publications.json` | Accepted empty publications and retained-file removal scope |
| `games/<space_id>/interrupted_updates/` | Notices for updates that still need verification after interruption |
| `games/<space_id>/images/` | Cached images |

A legacy flat layout from Foxy 1.1 or earlier is migrated into an Arma 3 game space on first start, and the previous files are kept as `.pre-gamespaces.bak` copies. See `examples/json/appdata/` for sample files.

Default locations:
- Windows: `%APPDATA%\Foxy`
- Linux: `~/.config/Foxy`

Overrides:
- Environment variable: `FOXY_CONFIG_DIR`
- CLI flag: `--config-dir`

## Swifty Compatibility

Foxy supports legacy Swifty repositories and can validate against MD5-based remote checksums where required. For server-side generation/migration, use `foxy-server-backend-cli`.

Generation modes:

| Mode | Flag | Output |
|------|------|--------|
| Foxy mode (default) | `--mode foxy` | BLAKE3 + `foxy_addon.json` / `foxy_addons.json` |
| Swifty mode | `--mode swifty` | MD5 + `mod.srf` |
| Hybrid mode | `--mode hybrid` | Both artifact sets side by side |

## Foxy Server Backend CLI

Build:
```bash
cd foxy-server-backend-cli
cargo build --release
```

Repository generation:
```bash
foxy-server-backend-cli new config.json
foxy-server-backend-cli create config.json ./output
foxy-server-backend-cli create config.json ./output --mode swifty
foxy-server-backend-cli create config.json ./output --mode foxy
foxy-server-backend-cli create config.json ./output --mode hybrid
foxy-server-backend-cli create config.json ./output --app-update-url https://example.com/foxy-app-updater.json
```

For Arma 3, `create` finishes by printing the server `-mod=` line for the generated repository,
and writes the same single line to `<output>/server_mod_line.txt`, so a wrapper
script can read it later:

```bash
foxy-server-backend-cli create config.json ./output --mod-line-prefix mods
# Server mod line:
# -mod=ws;mods/@cba_a3;mods/@ace;
```

Creator DLC codes from `dlcContent` come first, then the enabled required mods.
Mods marked `"enabled": false` or `"clientSide": true` are excluded from the generated server line (while still packaged and hashed into the repository output for clients); add `--mod-line-include-optional` to append enabled optional mods as well.

Nested mod paths in `config.json` (such as `folder/@mod` or `@ace/optionals/@ace_noactionmenu`) publish flattened as standalone top-level `@mod` folders using their source directory casing. An explicit `modName` pointing at the same source folder overrides a wildcard match (for example `"core/@*"` plus `{ "modName": "core/@mod_02", "enabled": false }`), while other duplicate published names fail during `validate`, `create`, and `create-space`. Published `repo.json` and `foxy_addons.json` manifests themselves should always use top-level folder names rather than subpaths. Add `--prune-unused-optionals`
to omit the root `optionals` directory from the published `@ace` copy. The
source mod is untouched. When the output still holds an `optionals` directory
from an earlier run, the command lists it and asks for `--yes` before removing
it; a fresh or already-pruned output needs no `--yes`. Put the nested path in
`requiredMods` to include it in the default server line; entries in
`optionalMods` need `--mod-line-include-optional`. `"enabled": false` keeps a mod unchecked on first client load without replacing choices existing clients already saved.

To keep a server launch script in step with the generated repository, list it in
`modLineFiles`:

```json
{
  "repoName": "My Repository",
  "basePath": ".",
  "modLineFiles": ["../server/start-server.cmd", "/opt/arma3/start.sh"],
  "requiredMods": [{ "modName": "@cba_a3", "enabled": true }]
}
```

After a successful generation, every listed file keeps its content except for the
value of the launch parameters Foxy produces: `-mod=` for Arma 3, `-addonsDir`
and `-addons` for Arma Reforger. Quoting is preserved, so
`start.exe "-mod=@old;" -config=server.cfg` becomes
`start.exe "-mod=mods/@cba_a3;" -config=server.cfg` and nothing else on the line
moves. Every occurrence in a file is updated; `--mod=`, `-modules=`, and
`-addons` inside `-addonsDir` are left alone. Relative paths resolve from the
config file's own directory.

A listed file that does not exist, is not UTF-8 text, or has no such parameter to
replace fails the run before any hashing starts, so a typo never leaves a server
silently running the old mod set. `validate` performs the same check, `--dry-run`
lists the files as `update-mod-line` actions without touching them, and the
rewrite runs only once the repository output is published (including with
`--atomic`). Pass `--no-mod-line-files` to `create` or `create-space` to skip
checking and rewriting `modLineFiles` for a run (for example when testing a
build locally). In a space, two repositories may not list the same file.

A config with `"game": "reforger"` (`new --game reforger` writes one) hashes the
addon directories the same way, including the `.pak` entries inside them, and
prints an Arma Reforger server line instead: `-addonsDir <prefix or .> -addons
<id,...>`, where each id is the mod's `.gproj` GUID (project ID, `ServerData.json`
id, then folder name as fallbacks). Reforger configs warn about `dlcContent` and
`clientSide`: Creator DLC metadata is ignored, and the client offers no client-side
marking, but mods with `clientSide: true` are still excluded from the generated
server line. The generated `repo.json` carries `"game": "reforger"`.

A config with `"game": "generic"` (`new --game generic` writes one) publishes a
custom game for Generic game spaces. `gameBuild` (`{ "folder", "executable" }`)
names the folder holding the game build, such as a game folder or a single
executable; clients show it as the game instead of an addon and launch its
executable directly. It prints no server line and writes no `server_mod_line.txt`.
Its template sets `"chunking": "content"`, which splits files that are not PBO or PAK
archives at content-defined boundaries (256 KiB to 4 MiB parts) instead of every
5 MB, allowing unchanged regions of a rebuilt executable or data archive to keep
their part checksums so clients can download only changed parts. Any config
may set `chunking`; the default `fixed` output is unchanged.

For local Reforger addons, keep each addon's `addon.gproj`, `.pak` files and
resource database together; an Arma 3-style `addons/` subfolder is not required.
Foxy loads enabled addons with `-addons` and `-addonsDir`. An addon can be loaded
without appearing in Reforger's Workshop manager or its top-right counter;
confirm loading in the game's `console.log` under `Loaded addons` and check its
features in a scenario.

A local-addon dedicated server uses a world `.ent` path:

```text
ArmaReforgerServer.exe -server "worlds/MP/Coop_CombatOps_Arland.ent" -addonsDir "R:\Mods\MainRepo" -addons ABCDEF1234567890 -profile "R:\Mods\ServerProfile" -maxFPS 60
```

Replace the sample addon GUID and paths, and confirm the world path in your
installed game version. This local-server mode ignores JSON server config;
`-config` cannot be combined with `-addons`. For a server using JSON settings
and Workshop `game.mods`, launch with `-config` instead. Publishing addons through
Foxy does not provide a documented way to combine these two server modes.
See the [Reforger admin instructions](wiki/Server-Admin-Guide.md#arma-reforger-repositories)
for generation, regeneration, launch parameters and troubleshooting.

`--collect-keys` copies every `.bikey` found in the generated mods into a single
flat folder (`<output>/keys` by default) so a wrapper script can push it to a
server in one step:

```bash
foxy-server-backend-cli create config.json ./output   --collect-keys   --keys-output ./server/keys   --additional-keys ./a3-keys
```

`--keys-output` chooses the destination and `--additional-keys` adds a key file or
a directory of keys (repeatable) for things Foxy does not generate, such as
`a3.bikey` and the Creator DLC keys. Both imply `--collect-keys`. Keys are flattened
by file name: byte-identical duplicates are skipped, and a name clash between two
different keys keeps the first one and is reported. Output-managed keys folders
(`<output>/keys` and `<output>/<folder>/keys`) automatically remove stale `.bikey`
files from removed mods; an external `--keys-output` folder outside `<output>`
keeps existing files untouched.

### Repository spaces in one command

`create-space` generates every repository of a repository space plus the
`repository_space.json` that links them. The space config only points at the
per-repository config files `create` already uses:

```bash
foxy-server-backend-cli new-space space.json
foxy-server-backend-cli create-space space.json ./www --layout pool
```

```json
{
  "name": "My Repository Space",
  "baseUrl": "https://example.com/repos/",
  "appUpdateUrl": "",
  "iconImagePath": "icon.png",
  "repoImagePath": "space.png",
  "repositories": [
    { "config": "modern/config.json", "folder": "modern", "required": true },
    { "config": "ww2/config.json", "folder": "ww2", "required": false }
  ]
}
```

Each repository lands in `<output>/<folder>/` and is published as
`<baseUrl>/<folder>/` unless the entry sets its own `address`; `folder` defaults
to the config file name and `name` to the repository's `repoName`. `config`
paths resolve from the space config file; each repository's `basePath` keeps the
`create` semantics and resolves from the working directory.

`--layout` decides how the mod folders are stored:

| Layout | What happens | When to use |
|--------|--------------|-------------|
| `copy` (default) | Every repository gets a full copy of every mod, exactly like running `create` per repository. | No symlink support on the server or web host. |
| `pool` (recommended) | Each distinct mod is copied once into `<output>/pool` (`--pool-dir` to move it) and every repository holds a relative symlink to it. Mods shared between repositories take disk space once and the output tree can be moved as a whole. | Everywhere symlinks work: Linux hosts, or Windows with Developer Mode / an elevated shell. |
| `link` | Every repository symlinks straight to the source mod folder; nothing is copied. Requires `--yes`: the per-mod manifests are written into the source folders, and any later change there silently breaks the published checksums until `create-space` runs again. | Only when the sources are already the served copy and never edited in place. |

For pool output, `--clean --dry-run` lists orphaned generated pool folders and
symlinks that would be removed. Run `--clean` to remove them after a successful
regeneration (`--yes` is not required for pool cleanup, though still accepted).
Cleanup does not remove unrelated directories. A pool
outside the output directory needs an inventory from a previous `create-space`
run before cleanup is allowed. `--prune-unused-optionals` also works with
`copy` and `pool` layouts, but cannot be used with `link`, which publishes the
source directory itself. Each Arma 3 or Reforger repository gets its own
`server_mod_line.txt`, and the `modLineFiles` of its own config are rewritten with
that repository's line. Generic game repositories have no server line and cannot
use `modLineFiles`.

The web server must follow symlinks for `pool` and `link` (nginx does by
default; Apache needs `Options FollowSymLinks`). A mod name that appears in
several repositories must hash identically in all of them, because the desktop
app downloads every repository of a space into one shared folder; `create-space`
refuses otherwise. `--mode`, `--threads`, `--app-update-url`, the `-mod=` line
options and key collection work as for `create`, applied to every repository
(`--collect-keys` gathers the keys of the whole space into `<output>/keys`,
`--per-repo-keys` writes each repository's own keys plus `--additional-keys` into
`<output>/<folder>/keys` so a server can symlink one repository's keys folder
directly; with it, `--additional-keys` no longer implies `--collect-keys`, so add
`--collect-keys` for the combined folder too, and `-mod=` lines are printed per
repository folder).

### Server CLI checks and deployment

`create` and `create-space` accept `--dry-run` to list planned copies, manifest
writes, links, pruning, key collection, and pool cleanup without writing output.
Add `--json` for one machine-readable result on stdout; progress and human
messages go to stderr. Generation results include checksums or server lines,
and error results include a message.

```bash
foxy-server-backend-cli validate config.json --output ./www/repo
foxy-server-backend-cli validate space.json --space --output ./www
foxy-server-backend-cli audit-keys config.json --strict
foxy-server-backend-cli create-space space.json ./www --layout pool --dry-run --clean
foxy-server-backend-cli create-space space.json ./www --layout pool --incremental --report
foxy-server-backend-cli create-space space.json ./www --only modern
foxy-server-backend-cli verify ./www
foxy-server-backend-cli diff ./old-www ./www --json
```

`--incremental` reuses a mod's previous checksums when its source files have
the same paths, sizes, and modification times and its published files still
have the expected sizes and modification times. Use `verify` to rehash output
when a full content check is needed. `--report` compares mod checksums before
and after generation and estimates download bytes as the sizes of added and
changed mods.

`--atomic --yes` builds in a sibling directory, then replaces the entire old
output after a successful build. If publication fails, it attempts to restore
the old output. It cannot be combined with incremental generation or a custom pool or
keys destination. `create-space --only <folder>` updates selected repositories
and keeps the full space manifest; it refuses shared mods that are also used
by unselected repositories and cannot rebuild the combined keys folder.

`audit-keys` checks key-name conflicts, whether each PBO has a nearby
`.bisign` file, and whether the named `.bikey` is available. Use repeatable
`--additional-keys <path>` for keys stored outside the mod sources. It does
not cryptographically validate signatures.
For Arma Reforger, `export-reforger-config <config> <output>` writes a
`game.mods` JSON fragment using IDs found in each mod's `.gproj` or
`ServerData.json`:

```bash
foxy-server-backend-cli export-reforger-config reforger_config.json reforger_mods.json
```

App update manifest flow, initializing at 1.2.1 and then publishing 1.2.2:
```bash
foxy-server-backend-cli setup-app-updater \
  --version 1.2.1 \
  --windows-installer ./installers/Foxy-1.2.1-setup.exe \
  --linux-installer ./installers/Foxy-1.2.1-linux-x86_64-installer.sh \
  --linux-aarch64-installer ./installers/Foxy-1.2.1-linux-aarch64-installer.sh \
  --changelog ./CHANGELOG.md \
  --output ./server-root

foxy-server-backend-cli new-app-update \
  --version 1.2.2 \
  --windows-installer ./installers/Foxy-1.2.2-setup.exe \
  --linux-installer ./installers/Foxy-1.2.2-linux-x86_64-installer.sh \
  --linux-aarch64-installer ./installers/Foxy-1.2.2-linux-aarch64-installer.sh \
  --changelog ./CHANGELOG.md \
  --output ./server-root
```

## Validation

Format changed Rust code without rewriting unrelated files; see [testing conventions](conventions/TESTING_CONVENTIONS.md) for the existing formatting baseline and targeted checks. Then validate the workspace:

```bash
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace
```

Agent instructions, skills, and role definitions use the standalone Rust checker `cargo agent-check`. The [skill catalog](skills/README.md) documents Codex and Claude Code discovery, shared workflows, and bounded subagent roles. Standalone helpers have their own validation commands in [tools instructions](tools/AGENTS.md).

## Contributing

1. Keep diffs small and reviewable.
2. Match existing style and architecture.
3. Run format/lint/tests before opening PRs.
4. Update `src/ui/locales/en.json` for user-facing text changes; translate other locale files only when explicitly requested.
5. Prefer incremental, reversible changes over broad refactors.

## Known issues

### NVIDIA overlay on startup

NVIDIA GeForce Experience / NVIDIA App may display its in-game overlay every time Foxy launches. This happens because NVIDIA classifies any DirectX 12 or Vulkan application as a potential game, and there is no supported NVIDIA API for an application to opt out.

Foxy is a desktop application, not a game, so the overlay is safe to exclude without losing any functionality:

- Open NVIDIA App, go to Settings, find the in-game overlay or Games and Apps section, and add Foxy to the excluded applications list.
- Or disable the NVIDIA in-game overlay globally if you do not use features like instant replay, screenshots, or recording.

Other overlays (Discord, Steam, Bandicam, OBS, Xbox Game Bar) can be excluded similarly. See the in-app Help view, Third-party overlays tab, for per-tool steps.

## Notes

- `CHANGELOG.md` tracks user-facing changes.
- `AGENTS.md` contains coding and review conventions for this repository.
- `LICENSE` contains the project license shown in the app's About view.

## Authors

- [YetheSamartaka](https://github.com/YetheSamartaka)
- [Sognus](https://github.com/Sognus)

## Acknowledgements

Huge thanks to the Task Force Roddenberry community for giving Foxy the opportunity to grow through real-world use, feedback, and testing.

- [Task Force Roddenberry](https://www.tfrod.cz/)

## DeepWiki
You can use DeepWiki to better understand this repo.

[![DeepWiki](https://img.shields.io/badge/DeepWiki-YetheSamartaka--Foxy%2FFoxy-blue.svg?logo=data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACwAAAAyCAYAAAAnWDnqAAAAAXNSR0IArs4c6QAAA05JREFUaEPtmUtyEzEQhtWTQyQLHNak2AB7ZnyXZMEjXMGeK/AIi+QuHrMnbChYY7MIh8g01fJoopFb0uhhEqqcbWTp06/uv1saEDv4O3n3dV60RfP947Mm9/SQc0ICFQgzfc4CYZoTPAswgSJCCUJUnAAoRHOAUOcATwbmVLWdGoH//PB8mnKqScAhsD0kYP3j/Yt5LPQe2KvcXmGvRHcDnpxfL2zOYJ1mFwrryWTz0advv1Ut4CJgf5uhDuDj5eUcAUoahrdY/56ebRWeraTjMt/00Sh3UDtjgHtQNHwcRGOC98BJEAEymycmYcWwOprTgcB6VZ5JK5TAJ+fXGLBm3FDAmn6oPPjR4rKCAoJCal2eAiQp2x0vxTPB3ALO2CRkwmDy5WohzBDwSEFKRwPbknEggCPB/imwrycgxX2NzoMCHhPkDwqYMr9tRcP5qNrMZHkVnOjRMWwLCcr8ohBVb1OMjxLwGCvjTikrsBOiA6fNyCrm8V1rP93iVPpwaE+gO0SsWmPiXB+jikdf6SizrT5qKasx5j8ABbHpFTx+vFXp9EnYQmLx02h1QTTrl6eDqxLnGjporxl3NL3agEvXdT0WmEost648sQOYAeJS9Q7bfUVoMGnjo4AZdUMQku50McDcMWcBPvr0SzbTAFDfvJqwLzgxwATnCgnp4wDl6Aa+Ax283gghmj+vj7feE2KBBRMW3FzOpLOADl0Isb5587h/U4gGvkt5v60Z1VLG8BhYjbzRwyQZemwAd6cCR5/XFWLYZRIMpX39AR0tjaGGiGzLVyhse5C9RKC6ai42ppWPKiBagOvaYk8lO7DajerabOZP46Lby5wKjw1HCRx7p9sVMOWGzb/vA1hwiWc6jm3MvQDTogQkiqIhJV0nBQBTU+3okKCFDy9WwferkHjtxib7t3xIUQtHxnIwtx4mpg26/HfwVNVDb4oI9RHmx5WGelRVlrtiw43zboCLaxv46AZeB3IlTkwouebTr1y2NjSpHz68WNFjHvupy3q8TFn3Hos2IAk4Ju5dCo8B3wP7VPr/FGaKiG+T+v+TQqIrOqMTL1VdWV1DdmcbO8KXBz6esmYWYKPwDL5b5FA1a0hwapHiom0r/cKaoqr+27/XcrS5UwSMbQAAAABJRU5ErkJggg==)](https://deepwiki.com/YetheSamartaka-Foxy/Foxy)

## Trademarks

Foxy is an independent community tool. It is not affiliated with, endorsed by, or authorized by Bohemia Interactive a.s. or Valve Corporation.

Bohemia Interactive, ARMA, and all associated logos and designs are trademarks or registered trademarks of Bohemia Interactive a.s. Foxy shows the unmodified official Arma 3 and Arma Reforger logos only to identify which game a game space manages, within the scope of Bohemia Interactive's Game Content Usage Rules. Steam and the Steam logo are trademarks of Valve Corporation; Foxy refers to Steam and the Steam Workshop by name only and does not use the Steam logo. All other game names are the property of their respective owners. See `src/ui/icons/games/README.md` for the artwork sources.

## License

Foxy is public source-available software under the [Foxy Community Source License 1.1.0](LICENSE). It is not an OSI open-source license. You may read the source, run Foxy for noncommercial purposes, make private noncommercial changes, and create contribution-focused forks, but commercial use and independent public distributions require separate permission while the official project is actively maintained.

For a practical summary of what is allowed, see [LICENSING.md](LICENSING.md).
