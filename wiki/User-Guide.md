# Foxy User Guide

Welcome to Foxy, a mod updater and launcher built for speed and reliability. Arma 3 is the reference game, and Foxy also supports Total War: WARHAMMER III, Arma Reforger, and any other game through a generic game module. This guide walks you through the application so you can set up repositories, keep your mods up to date, and launch your game with confidence.

The same help is available inside the app: press **F1** or click the question mark in the footer.

Use **Search help** to find topics by their titles and text in the current language. Select a matching topic to read it, and use **Clear** to show all topics again.

---

## Table of Contents

1. [Installing Foxy](#installing-foxy)
2. [Getting Started](#getting-started)
3. [Game Spaces](#game-spaces)
4. [Adding Repositories](#adding-repositories)
5. [Repository Spaces and Folders](#repository-spaces-and-folders)
6. [Syncing and Updating](#syncing-and-updating)
7. [Repository Settings](#repository-settings)
8. [Profiles](#profiles)
9. [Managing Addons](#managing-addons)
10. [Launching the Game](#launching-the-game)
11. [Steam Workshop](#steam-workshop)
12. [Extra Files and Config Packs](#extra-files-and-config-packs)
13. [Editor Missions](#editor-missions)
14. [Application Settings](#application-settings)
15. [Game Space Settings](#game-space-settings)
16. [Scheduling](#scheduling)
17. [Benchmarks](#benchmarks)
18. [Backup Manager](#backup-manager)
19. [Direct Download](#direct-download)
20. [Cleanup](#cleanup)
21. [Customization](#customization)
22. [TS3 Plugins](#ts3-plugins)
23. [Swifty Migration](#swifty-migration)
24. [Keyboard Navigation](#keyboard-navigation)
25. [Troubleshooting](#troubleshooting)
26. [CLI Usage](#cli-usage)

---

## Installing Foxy

Install with one command (run it again to update). The same instructions are on the [install page](https://yethesamartaka-foxy.github.io/Foxy/), or use a static direct-download link for the newest installer: [auto-detect](https://yethesamartaka-foxy.github.io/Foxy/download/), [Windows](https://yethesamartaka-foxy.github.io/Foxy/download/windows/), [Linux (x86_64)](https://yethesamartaka-foxy.github.io/Foxy/download/linux/), [Linux (ARM64)](https://yethesamartaka-foxy.github.io/Foxy/download/linux-arm64/), or [macOS (Apple Silicon)](https://yethesamartaka-foxy.github.io/Foxy/download/macos/).

```powershell
# Windows, in PowerShell
irm https://yethesamartaka-foxy.github.io/Foxy/install.ps1 | iex
```

```sh
# Linux and macOS, in a terminal
curl -fsSL https://yethesamartaka-foxy.github.io/Foxy/install.sh | sh
```

The command downloads the newest release from GitHub, checks its SHA-256, and runs Foxy's installer for this computer. A current-user install needs no administrator permission. Saved repositories, settings, and databases stay in Foxy's config folder. Downloaded mods stay in the folders you chose for each repository.

After Foxy is installed, its own update check can install a newer Windows or Linux release the same way and keeps that saved data.

Set `FOXY_INSTALL_REPO` to `owner/name` only when you mean to install from a different GitHub repository. The command installs whatever that repository publishes.

### Windows 10 and 11

The PowerShell command puts Foxy in the Start menu and in **Settings > Apps**. A new install goes to `%LOCALAPPDATA%\Programs\Foxy`. A running Foxy is closed and then started again.

When Foxy is already installed for all users, the same command updates that copy and Windows asks for administrator permission. When both copies exist, it updates the current-user copy and leaves the all-users copy as it is.

To install by hand, download `Foxy-<version>-setup.exe` from the [latest release](https://github.com/YetheSamartaka-Foxy/Foxy/releases/latest) and run it. The setup can install for the current user or for every user of the PC. **Delete all existing Foxy user data** starts unchecked. Choosing it asks for confirmation before settings and databases are removed. Mod folders are kept either way. A silent install always keeps that data.

The published Windows setup is the x64 installer. It also runs on ARM PCs. It requires 64-bit Windows.

### Windows without a graphics driver

A server or a virtual machine whose display adapter is the **Microsoft Basic Display Adapter** (also Microsoft Basic Render Driver, Remote Display Adapter, or Hyper-V Video) does not provide a graphics driver Foxy can draw with. Windows offers OpenGL 1.1 on that adapter. Foxy's window needs OpenGL 2.0, or WGPU on a real GPU, so the window does not open and Foxy tells you why.

Run the PowerShell install command again. When it finds only those adapters, it downloads Mesa's software OpenGL, checks the SHA-256, and copies `opengl32.dll` and `libgallium_wgl.dll` next to `Foxy.exe`. An all-users install asks for administrator permission for that copy. Foxy then draws every frame on the CPU (llvmpipe) and uses at most 4 processor threads, so a many-core server is not kept busy redrawing the window. While work is on screen, the picture updates about 4 times a second. Set the `LP_NUM_THREADS` environment variable before you start Foxy if you want a different thread count.

The same files stay in place when you update Foxy. Delete `opengl32.dll` and `libgallium_wgl.dll` when the machine has a graphics driver and you want Foxy to use it. `Mesa-NOTICE.txt` in the install folder names the Mesa version and its license. Installing a graphics driver, or turning on GPU acceleration for the virtual machine, is the other way to open the window.

Remove this Foxy in **Settings > Apps > Installed apps**. The uninstaller can delete Foxy's settings and databases if you check that box. It leaves mod folders where they are.

### Linux

The terminal command installs Foxy for the current user:

- Program: `~/.local/opt/foxy`
- Command: `foxy`, from `~/.local/bin` for a current-user install
- Menu entry: `~/.local/share/applications/foxy.desktop`

It needs no root. It selects `Foxy-<version>-linux-x86_64-installer.sh` or `Foxy-<version>-linux-aarch64-installer.sh`. When the release has no installer for this processor, the command stops and leaves the computer unchanged. If `foxy` is not found in the terminal, `~/.local/bin` is missing from `PATH`. The applications menu still opens Foxy, and a new terminal session often picks up the command after you add that directory to `PATH`.

When the only existing install is the system copy in `/opt/foxy`, the command updates that copy and asks for administrator permission.

By hand:

```sh
chmod +x Foxy-<version>-linux-x86_64-installer.sh
./Foxy-<version>-linux-x86_64-installer.sh --prefix="$HOME/.local/opt/foxy"
sudo ./Foxy-<version>-linux-x86_64-installer.sh
```

The first command is a current-user install. The second is a system install in `/opt/foxy` and a `foxy` command on the system path. Use one install. On ARM64, use the `linux-aarch64` installer when the release includes it. A system install may ask for administrator permission through `sudo`. An in-app update of a system install may ask through `pkexec` when the install folder is not writable.

Remove the current-user copy:

```sh
curl -fsSL https://yethesamartaka-foxy.github.io/Foxy/install.sh | sh -s -- --uninstall
```

That removes `~/.local/opt/foxy` and the menu entry and command that point at it. Settings stay in `~/.config/Foxy`, or in `$XDG_CONFIG_HOME/Foxy` when that variable is an absolute path. Quit Foxy first.

Remove a system install with the release's Linux installer:

```sh
sudo ./Foxy-<version>-linux-<arch>-installer.sh --uninstall --prefix=/opt/foxy
```

### macOS

The terminal command installs `~/Applications/Foxy.app` when the release includes a disk image for this Mac. Published releases include `Foxy-<version>-macos-arm64.dmg` for Apple Silicon. macOS 11 or newer is required. The command checks the download, then opens Foxy.

Quit Foxy before updating or removing it. Remove that app with the same `--uninstall` command as on Linux. A copy you dragged to `/Applications` stays there until you move it to the Trash. Settings stay in `~/Library/Application Support/Foxy`.

To install by hand, open the disk image from the latest release and drag Foxy to Applications.

macOS may say it could not verify Foxy, because this build is not notarized. Open **System Settings > Privacy & Security** and allow Foxy. This macOS build is experimental. Steam Workshop needs `libsteam_api.dylib` beside the `Foxy` executable inside `Foxy.app`.

### What an update keeps

Running the command again, running a newer installer, or accepting Foxy's in-app update keeps:

- repositories, repository spaces, and visual folders
- settings, profiles, and databases
- caches and logs in the config folder
- downloaded mods in the folders you chose

The Windows setup's **Delete all existing Foxy user data** task is the explicit way to clear the config folder during a manual install. It starts unchecked and asks before it deletes anything. The one-command install leaves that task off.

### Where the files are

| | Windows | Linux | macOS |
|---|---|---|---|
| Current-user install | `%LOCALAPPDATA%\Programs\Foxy` | `~/.local/opt/foxy` | `~/Applications/Foxy.app` |
| All-users install | `C:\Program Files\Foxy` | `/opt/foxy` | |
| Settings, databases, caches, logs | `%APPDATA%\Foxy` | `~/.config/Foxy` (`$XDG_CONFIG_HOME/Foxy`) | `~/Library/Application Support/Foxy` |

Deleting the settings folder removes Foxy's own data for every game space. Mod folders, the game, and Steam Workshop files stay on disk.

The Windows build of Foxy also runs on Linux under Proton and Wine. Setup for that is in [Linux, Proton, and Wine](#linux-proton-and-wine).

---

## Getting Started

### First launch

When you open Foxy, you see the repository list on the left side of the window and a detail panel on the right. The panel at the top of the sidebar shows the open **game space** (see [Game Spaces](#game-spaces)). The repository list stays empty until you add your first repository.

The footer at the bottom of the window contains:
- An **activity log toggle** (bottom right) that shows what Foxy is doing and recent core messages, which is useful for troubleshooting.
- An **info icon** that opens the About page.
- A **question mark icon** that opens the in-app Help page.
- The **version number**, taken from the latest changelog release when Foxy is built, which opens the changelog when clicked.
- An **update badge** when a newer Foxy version is available.

### Initial setup

1. **Check that the right game is open.** The top of the sidebar shows the active game space. Use **Switch** there to create or open a game space for another game. On a first start, or after upgrading from an older Foxy, an Arma 3 game space is ready for you.
2. **Set the game directory.** Open **Game space settings** from the gear icon at the top of the sidebar and point the game directory (for example **Arma 3 Directory**) to your installation, or click **Auto-detect** to find it from your Steam library.
3. **Optionally set app-wide paths** in **Settings > Application**:
   - **Steam Directory** - your Steam installation folder, or click **Auto-detect**. This enables Steam Workshop discovery and the Steam check before launch.
   - **Temporary Directory** - Foxy uses this for cache and intermediate files. If left empty, it defaults to the Foxy config directory (`%APPDATA%\Foxy` on Windows, `~/.config/Foxy` on Linux).
   - **Addon Backup Directory** - where addon backups are stored. If left empty, Foxy uses a `backups` folder inside its config directory.
4. If your Arma 3 profile files are stored in Documents or OneDrive, set **Arma 3 Profiles Directory** in Game space settings so Foxy launches with `-profiles=<path>` and avoids cloud-sync conflicts.

Foxy warns when a path you choose is inside a OneDrive folder, because cloud sync can lock or corrupt files Foxy and the game are writing.

### Swifty compatibility

If you are coming from Swifty, Foxy is fully backwards compatible with Swifty repositories. No server changes are required: Foxy detects the legacy MD5 protocol automatically and syncs accordingly. The [Swifty Migration](#swifty-migration) wizard can import your existing setup.

---

## Game Spaces

A **game space** is a separate workspace for one game, with its own repositories, repository spaces, game settings, mod stores, benchmarks, and database. Exactly one game space is open at a time, and Foxy reopens the last one on the next launch.

### Supported games

| Game | What Foxy does |
|------|----------------|
| **Arma 3** | Repositories, profiles, server join, Creator DLCs, Steam Workshop, TeamSpeak 3 plugins, editor missions. |
| **Total War: WARHAMMER III** | Repositories of `.pack` mods, Steam Workshop management, and launch through the `used_mods.txt` mods manifest, including continuing a campaign save from the command line. |
| **Arma Reforger** | Repositories, launch with `-addons`/`-addonsDir` built from the enabled addons, server join with `-client`, and Workshop addons managed by GUID from the command line. |
| **Generic game** | Any other game: you set the executable, launch arguments, mods manifest file, and optional Steam App ID yourself. Repositories can deliver mods or the game itself (see [Custom game repositories](#custom-game-repositories)). |

### Custom game repositories

A Generic game space can use repositories like any other game. A repository can deliver the game itself, published with `foxy-server-backend-cli` as a custom game repository (see the Server Admin Guide), and it can also carry mods for it. When the publisher releases a new build, Foxy downloads only the parts of each file that changed and reuses the rest of the file you already have, so a small fix to a large game executable does not mean downloading the whole file again.

1. Create a game space for **Generic game**.
2. Add the repository with **+ Add repository** and choose the folder to download into, then update it.
3. Click **Launch** in the repository view. Foxy starts the game from the downloaded folder with the repository's launch parameters. It needs no Game Directory, Executable, or Steam setup, and Steam does not have to be running.

The repository view shows the game in a **Game** section with the file it starts and an **Open game folder** button. The game is never listed as an addon and cannot be disabled, so it always stays up to date. Addon tabs appear in the repository settings only when the repository also has mods, or when you have added external addons; enabled ones are available to the Generic game's launch template as `{mods}`.

Close the game before updating it: Windows does not let Foxy replace a running executable. Saves, logs, and other files the game writes into its folder stay in place: updates only remove files there that the repository once published.

From the command line, the same steps are `foxy game create "My game" --game generic` and `foxy game use <id>`, then `foxy repo add --address <url> --path <folder>`, `foxy sync --repo-name "Name" --mode download`, and `foxy launch --repo-name "Name" --execute`.

### The game space panel

The panel at the top of the sidebar shows the open game space:
- **Switch** opens the **Game spaces** list.
- The **gear icon** opens **Game space settings**.
- The **game logo** opens the **game space overview**, which shows repositories, repository spaces, unique addons, mods on disk, last launch and update times, TeamSpeak 3 status, and your recent benchmarks.

### Creating, switching, and removing game spaces

- In the Game spaces list, click **Create game space**, choose the game, and enter a name. You can create several game spaces for the same game to keep separate setups apart.
- **Open game space** switches without restarting Foxy. Pending changes are saved to the current space first. While saving, Foxy shows **Switching game space** and freezes edits; you can cancel navigation. If a save fails, Foxy stays in the current space and offers **Retry**, **Discard changes and switch**, or **Cancel switching**. Discard waits for in-flight writes to finish and never saves those changes into the destination space. Checks, downloads, scheduled jobs, queued launches, backup work, and Steam Workshop tasks must finish before switching.
- **Remove game space** deletes only the Foxy workspace, not game installs or repository downloads. Before removal, Foxy lists that space's private frozen Workshop copies and extra-file payloads; choose whether to preserve/export them or discard them. Removal stops if preservation fails. Steam's shared Workshop content and other game spaces are not removed.
- **Rename** in Game space settings changes only the name shown in Foxy. The game space folder and its data stay where they are.

### What is shared and what is per game

Language, renderer, backups, and the other **Application** settings are shared by all game spaces. Scheduled jobs, cleanup folders, additional search folders, and pending updates belong to the game space they were created in.

Each game space stores its data under `games/<game space>` in the Foxy config directory. Only one operational Foxy window or command can own that config directory at a time, even when opening different game spaces. Close the other instance before continuing.

### Upgrading from an older Foxy

Windows updates preserve your saved repositories, settings, and databases. The [one-command install](#installing-foxy) and silent installers always keep this data. During a manual install, **Delete all existing Foxy user data** starts unchecked each time and requires confirmation before removing your setup. Leave it unchecked to keep your configuration; downloaded mod folders are kept even when you explicitly reset Foxy.

Standard uninstall removes the installed application files and preserves other files in a custom install directory. On Linux, use the installed prefix with `--uninstall`. The installer checks that the prefix belongs to Foxy and removes the shortcuts for that installation.

When you upgrade from a Foxy version without game spaces, your existing setup moves into an Arma 3 game space automatically. The previous files are kept as `.pre-gamespaces.bak` copies, so the change can be rolled back.

If valid legacy and game-space files disagree, Foxy preserves both and shows a review notice with **Open both folders** and **Mark reviewed**. A switch keeps your current workspace active while the destination is prepared; failure offers **Retry opening** or **Cancel opening**. Ordinary settings saves preserve a successfully saved application or game-space half and identify the half still unsaved. Valid unknown settings fields remain in their original file when an older build saves known settings.

---

## Adding Repositories

To add a repository:

1. Click **+ Add repository** at the top of the sidebar.
2. Paste either:
   - A **repository URL** (the direct address of the repository).
   - A **repository space URL** (a manifest that lists several repositories, see the next section).
3. Choose the **local folder** where the repository files should be stored. This is where Foxy checks files, downloads updates, and launches from.
4. Confirm to add the repository.

If you pasted a repository space URL, Foxy shows the repositories in that space and lets you choose which ones to add and where they should be stored. A repository URL always ends in a trailing slash; Foxy adds it for you.

### Blank local repositories

To make your own mod selection without a repository server, click **+ Add repository**, optionally enter a **Name** and **Local Path**, then choose **Create blank repository**. The address is not used. Foxy opens **External Addons**, where you can enable mods already installed by other repositories or found in **Additional search folders** in Game space settings. Turn on **Include Steam Addons** to include installed Steam Workshop mods for games that support them.

Use profiles to save different selections and launch the game as usual. This collection references existing files; it does not copy them or check for or download updates. Keep the source repositories or Workshop mods installed and update them through their original source. Removing the local repository keeps the mod files, even if **Delete files** is selected.

A blank address identifies a local repository. If no local folder is chosen, Foxy assigns a separate path under the active game space's `local-repositories/` directory so collections have independent identities. You can choose an existing mod folder instead. Adding a server address later enables ordinary repository checks and downloads for that folder.

### Duplicate detection

If you add a repository that already exists, Foxy asks whether you want to add it again. The same repository URL installed to two different folders is treated as two independent installs, each with its own state.

### Filtering and ordering repositories

- Use the **Filter repositories** field below the add button to search by name. The sidebar shows how many repositories match.
- Drag and drop repository cards to reorder them, and keep the repositories you use most near the top.

---

## Repository Spaces and Folders

### Repository spaces

Repository spaces group several repositories under one shared manifest. Communities use them to publish related repositories (for example a main modset, a training modset, and an optional extras modset) under one URL.

When you add a repository space, it appears as a collapsible section in the sidebar under **Spaces**. Click the space header to open its detail page, which shows:
- The space name and shared path.
- A list of **Available repositories** defined by the space, each with an **Add** button, optional server-provided description, and a filter field. When a repository has a description, Foxy also shows it on that repository's page and when hovering its sidebar entry.
- A **Matching existing repositories** section that can associate repositories you added earlier with the space.

Foxy rereads each space's manifest from the server at launch and every 30 minutes while it runs, so repositories the community adds to the space appear in **Available repositories** without re-adding the space. To reread it right away, click the globe **Refresh from server** button on the space page, or right-click the space in the sidebar and choose **Refresh from server**. A refresh updates the list of repositories the space offers, its name, and its images; it never installs or removes a repository on your disk.

If the published space no longer lists a repository you installed through it, the space page shows it under **Removed from the published space**. Choose **Keep in group** or **Keep standalone** for each local installation. Files stay in place either way.

### Shared paths

A repository space can define a common local folder for all its repositories. When a repository belongs to a space, its local path is inherited from the space's shared path and cannot be changed individually. Required repositories of the space are added automatically and see the same shared folder.

Foxy refreshes overlapping repository-space members before writing shared files. If a member is offline, Foxy tells you and compares against that member's last known checksums. Matching shared files can update, and Foxy keeps any files that the offline member may still need. Incompatible shared files and overlaps without a usable checksum stop the update and identify the affected members. For ordinary repository entries that share a folder, Foxy warns about version conflicts and lets the requested update proceed.

If only some of a repository's addons are installed in the shared folder, Foxy can check it and offer to download the rest. Addons already installed by another repository do not cause a wrong-folder warning for addons that have never been downloaded. Foxy still pauses if the configured folder is missing or most content with saved local verification state has disappeared; addons with misplaced nested files continue into the update diff so you can confirm or skip cleanup per addon. If all expected addon folders exist but are empty, Foxy can offer the initial download. It still warns if it has saved verification data for files that disappeared.

### Bulk operations

The repository space toolbar operates on every repository in the space at once:

- **Recheck all repositories** - runs a remote data refresh on every repository in the space. A confirmation dialog lists the repositories first.
- **Quick local check** - runs a quick local content check on all repositories in the space.
- **Update all repositories** - downloads pending updates for every repository in the space that has updates.

These operations and their confirmation lists follow the repository order you set under the space in the sidebar.

An **Update all** request freezes the repositories selected when you confirm it. Repositories added to the group later are not added to that run. If a queued repository is removed or its address or local folder changes before its turn, Foxy skips it and explains why. A profile change on an unchanged repository takes effect when that repository starts.

A progress indicator in the space header shows how many repositories are done and which one is active, with one block of triangles per repository. A repository that cannot start, for example because its folder is not writable, counts as failed, and one removed from the space or deleted during the run is taken out of it, so the run always finishes. **Cancel** stops the whole run, not just the repository in progress.

### Scanning and moving existing repositories

If you added repositories individually before adding the space, click **Scan existing repositories** to find matches, select the ones you want, and click **Move selected repositories**.

### Visual folders

Visual folders group repositories in the sidebar without changing where their files live. You can name, color, and collapse a folder, drag repositories into it, and run quick check, recheck, or update for everything inside it. When you delete a folder, you can choose whether to also remove the repositories it contains.

---

## Syncing and Updating

After adding a repository, check it against the remote server and download any updates. The check actions are in the repository toolbar.

### Refresh (remote data recheck)

Click the **refresh icon** to fetch the latest metadata, check local drift and build an update plan. The local check also runs when the server publication is unchanged.

### Quick local check

Click the **book icon** to run a quick local content check without contacting the server. It uses folder metadata and sampled BLAKE3 fingerprints to detect ordinary changes. It can miss edits outside sampled bytes when timestamps are preserved; no detected changes is not a fresh full integrity read. Missing metadata produces an incomplete result with a Refresh action and preserves the previous update list.

### Recheck repository integrity

Available from **Repository Settings > Configuration**, this reads every selected file and rebuilds its checksums. It first requests fresh server metadata. If the server is unavailable, it automatically checks against available cached metadata and labels the result accordingly. Files not described by that metadata remain unverified. Use this after major local changes or suspected corruption. If a quick local check of the repository is already running, Foxy offers **Stop check and run integrity recheck** or **Keep current check**.

The timestamp below the repository header shows the last successful remote check. Hover over it or focus it with Tab to see the last completed local check, whether it used a full read or quick checking, its metadata basis, and the last full integrity verification. Unreadable or changing files leave a check incomplete while accessible files can still be checked. A changing file is retried once. If a read stalls, Keep waiting, Skip this file, and Cancel remain available; skipping does not make the check complete. Command-line checks use a two-minute no-progress limit.

Missing files appear in the update results after a completed check. The **Integrity check needs attention** notice lists problems that prevent verification from completing, such as files Foxy cannot read.

If checksums could not be saved, Foxy reports that the result is unsaved and offers Retry save. Retained evidence is checked against the file identities and manifest before saving. If it is no longer valid, choose Discard and run the check again. New checks and downloads wait until the retained result is saved or discarded. Cancelling a check keeps completed stable verification work for later ordinary checks, while a new integrity recheck still performs a full read.

**Periodically check repository metadata** is enabled by default in Application settings, with a 30-minute interval. Checks run only while the active game space is idle and never start a download. Change the interval from 5 minutes to one day, or disable it. CLI settings use `--periodic-remote-check-enabled` and `--periodic-remote-check-interval-minutes`.

### Understanding the update flow

Before preparing an update, Foxy checks the current server metadata and refreshes the manifests and file-part metadata for pending addons even if the repository checksum is unchanged. Changed addon versions, pending addon refreshes, and integrity rechecks bypass cached HTTP validators. This lets it download files missing from older metadata and recognize manually copied files that the server publishes before cleaning up obsolete files.

At startup, a saved update is shown immediately and then checked with the server when **Auto recheck on launch** or **Auto quick scan on launch** is on for that repository. The check runs even when the repository checksum has not changed, and it includes a repository the quick local check cannot scan yet. The saved update stays on screen while that check runs. If the server does not answer, the local check stands and Foxy asks again later in the same session: one minute after startup finishes, then every 15 minutes, until the server answers or you check the repository yourself. Turning both startup settings off leaves the repository alone until you check it.

**Recheck repositories after a Foxy update** is on by default. When you install a newer Foxy, saved check results and update plans from the previous version are discarded before startup. Repositories that check on startup then get a fresh remote recheck, and the new results are kept for that Foxy version. Turn it off in Application settings, or with `foxy settings set --recheck-repositories-after-app-update false`, to keep the previous version's results.

If the local files check out but Foxy cannot reach the repository server, the repository shows **Server not checked. Local status uses cached metadata.** with the last successful remote check time. You can still launch; this status does not mean the installation is current with the server.

If the server changes after an automatic startup check or while an update confirmation is open, Foxy checks the repository version and published addon list again before reusing a saved update plan. Changed addon versions or membership rebuild the plan automatically, even if the repository checksum stayed the same. Newly changed addons join the update even when they were absent from the startup list. A clean local check alone cannot finish an update without checking the server.

Starting an update approves reaching the latest publication for the selected addons. If the publication grows before transfer begins, Foxy refreshes the plan and continues without asking again just because the size estimate increased. It still verifies the fresh plan and keeps the selected-addon scope.

Foxy checks that published file parts cover the declared file size before applying a manifest. It retries inconsistent metadata with a fresh request and stops before cleanup if it remains invalid. A database wipe can reuse server-validated manifest caches, but invalid cached layouts are refreshed automatically. If fresh metadata is still inconsistent, the repository administrator must republish it. Downloaded files must pass checksum verification before the update succeeds; a failure restores the previous files and invalidates remote metadata for the next attempt.

1. Run **Refresh** to check the remote server.
2. If updates are available, an **Update ready** banner appears on the repository.
3. Click the banner to open the **update view**, which shows which mods changed, how many files are affected per mod, and the total download size.
4. Start the download. A progress bar and status banner track the work, and the most active mods move to the top of the list.
5. When the download completes, the repository shows **Up to date**.

Before downloading, Foxy checks that the destination has enough free space and is on a drive it can use safely. If space runs short, Foxy tells you how much is missing and on which drive, and does not start writing.

Foxy also checks that no other program holds the files it is about to replace. A running game keeps its mod files open, so update before starting the game: if a file is in use, Foxy names it and stops before downloading anything. If the game starts during an update, the update stops as soon as a file cannot be replaced and restores the previous files.

A saved update plan is reused only after ordinary drift checks of selected files outside its download queue. Missing, resized or changed fingerprints rebuild the relevant scope, including same-size edits in previously clean addons.

Files that do not belong in an addon folder are part of the update too. These can be leftovers of older addon versions, files an earlier update could not remove, misplaced copies, or something you put there yourself. Old `.bisign` signatures and `.bikey` keys are the most common ones. Checks find them without reading your mod files again, and the repository shows an update even when nothing needs downloading. Nothing is deleted until the update starts.

The update view lists these files grouped by addon. Uncheck an addon to keep its extra files. Foxy remembers them, leaves them in place, and does not offer them again, but it still offers extra files that appear later. To remove a file you kept, delete it yourself. Everything else on the list is removed with the same rollback protection as replaced files, together with folders that become empty. If a file cannot be removed, for example because a program has it open, Foxy tells you how many are left and keeps the update pending. Automatic, scheduled, bulk, and command line updates remove listed files without showing them first, except the files you kept.

Files that another known addon or repository publishes are never offered, including nested addon folders and Windows path aliases. If several repositories share an addon folder and Foxy has to load their file lists again, for example after a database rebuild, extra files in that folder are offered once every repository you have used there is checked. Files the operating system creates, such as `Thumbs.db` or `.DS_Store`, are no reason for an update by themselves. A removal downloads nothing, and addons that only need removals finish in the same update as addons that need downloads. Required managed files, including empty files, still need repair when missing or changed. Known local differences also offer backup before replacement, alongside the automatic-backup setting.

On the first launch after upgrading, an old zero-file, zero-byte update notice is held as unconfirmed while Foxy checks the managed files locally. This compatibility check can run once even when automatic launch checks are off. It never contacts the server or deletes content. A failed or incomplete check remains unresolved; a saved notice with actual managed-file differences stays an update.

Explicit empty publications are supported and keep installed files and ownership records. Use **Review removal of retained files** for a separate confirmation of the exact previously managed files. Shared files cannot be removed through this action. A failed or omitted manifest is never treated as an empty publication.

Selected linked addon folders require approval of their resolved targets before updating. Foxy shows the destinations and known affected installations, then rechecks them before writing. Unrelated links elsewhere in a shared repository folder, including Workshop addons outside the selected repository, do not join this review or receive writes. Checking linked content alone does not approve modification. Another Foxy operation claiming the same shared addon blocks the update until it finishes.

If **Review update targets** appears after clicking Update, review its **Shared target** paths. **Approve targets and continue update** resumes that update; clicking Update again does not replace this review. A link into Steam Workshop means Foxy and Steam can modify the same files. Use a separate physical repository folder when those installations need independent versions. Merely enabling Workshop addon discovery does not link the folders. **Storage device changed at** means the path now resolves to a different drive than before; check that path before you approve it.

If a publication changes during metadata fetching, Foxy retries the snapshot once and then stops if it remains inconsistent. A full-file checksum failure rolls back the attempt and allows one fresh automatic attempt; a second verification failure remains failed with pending work preserved.

Each game space keeps one saved update plan at a time, for the repository that was checked last. Checking or updating any other repository replaces it. After a startup check finds updates in several repositories, only the last one checked starts downloading right away. The others still show their update, but each first rebuilds its plan, which takes about as long as a check. Nothing is downloaded twice. A saved update from an earlier session is checked again at the next startup, so a plan left over from an interrupted check is rebuilt or cleared before you download it.

### Delta patching

When possible, Foxy downloads only the changed parts of a file instead of the whole file. If a patch fails validation, Foxy falls back to downloading the full file automatically.

Temporary connection failures and busy servers are retried automatically before a file download is abandoned. After a retryable update failure, Foxy can also start a fresh attempt automatically while it remains open. This is enabled by default; turn off **Retry temporary download failures automatically** in **Settings > Application** to require a manual Retry. Each attempt checks the current plan again and shows a countdown with **Cancel retry**. A canceled sync never retries. Interrupted transfers resume from received bytes, and Foxy validates the server's resumed byte range before writing it.

If an update is interrupted, check the repository again and choose **Update** to continue. Foxy ignores its temporary download and lock files when checking the repository layout. If the update grew a file, Foxy checks the usable parts of the older copy and plans the remaining download.

### Cancelling

You can cancel an active sync while Foxy is hashing or downloading. Foxy stops pending work, cleans up temporary download parts, and returns to a clean idle state. When the sync is part of a folder or repository space run, or of a scheduled job, the rest of that run is cancelled too, and a scheduled job does not run its close or shutdown action. A bulk run makes one retry for a target when its failure may be transient, then continues with unaffected targets and shows a partial result. Retry failed targets from that result. A failed or skipped target never counts as a successful run.

Closing Foxy during a sync cancels it first and waits for the update to restore previous files. If restoration takes too long, Foxy keeps the window open and offers an explicit force-quit choice that explains recovery is incomplete. A force quit preserves recovery data; Foxy reports unresolved recovery on the next start. An unexpected crash keeps completed files and recovers forward, showing the repository as interrupted until it is checked and the update can be finished.

An interrupted update never stops the next one. Foxy first restores the available backups. If an older update already removed approved obsolete files and their rollback copies are also gone, Foxy saves a record of those files, even if their addon folders are gone. The same applies to a replaced file when both the file and its rollback copy are gone, for example after you deleted the addon folder of an interrupted update. Anything still unresolved when you start the next Download, such as a backup another program holds open, is recorded and kept on disk, and those files are downloaded again as part of that Download. While the repository storage cannot be reached, Foxy keeps every recovery record and waits. The repository shows as interrupted until a successful update has verified it. A recovery record that a crash left unreadable is rebuilt from its journal when possible, or set aside unchanged, so it never blocks updates.

If a downloaded file fails verification, Foxy redownloads just that file in full, then tries a single stream if needed. If that stream is interrupted, Foxy retries from the start of the file to bypass the server's byte-range responses. If the repairs fail, Foxy restores the previous files where possible, refreshes the repository metadata, and retries with whole files. The update stays pending if the final verification still fails. Foxy resumes a partial download only when it can identify the same published file. After automatic recovery redownloads files, Foxy shows a brief notice and keeps any remaining recovery backups.

When Foxy fetches addon manifests, its log includes the publisher's server CLI version and source commit when available. Foxy gets the stamp from the repository metadata or uses the configured space's metadata if it lists the repository. The repository and addon checksums in the log help match a failed update to the server's publication history.

Leftover `.foxy.bak` backup files never block an update. Foxy removes one during a Download when the file it copied sits next to it, and keeps it when that file is gone, because it may be the last copy of something you approved for removal. A file that cannot be removed during an update, for example because another program has it open, stays in place and pending while the rest of the update completes; the next Download removes it.

Foxy remembers a paused download for that repository installation across restarts. Click **Resume** on the repository or **Resume download** in the update dialog to refresh and validate the plan before Foxy transfers again. An explicit command line download also resumes that instance. Checks and dry runs leave it paused. Automatic, scheduled, and bulk downloads skip paused installations. Canceling a sync and pausing it are separate actions.

When Foxy cannot read a configuration file, it saves a `.unreadable` copy before allowing a replacement. The first save asks before replacing the active file. If Foxy could not preserve a copy, writes that would overwrite that file stay blocked until recovery is chosen.

### Progress and status banners

During any operation, the repository detail view shows a status banner with the operation name, the current step, a detail line, and an elapsed time counter. An animated icon next to the title names the kind of work: a radar sweep for local checks, a shield scan for an integrity recheck, broadcast waves for a remote data recheck, and a turning gear for database work.

During a repository update, **Estimated completion** includes preparation, transfer and patching, final verification, saving, and remaining repository updates in the current space, folder, or scheduled run. Foxy learns phase timings from successful updates of each installation and combines them with the current transfer estimate. Overlapping hashing and patching are not counted twice. The first update, an unprepared queued target, a retry, or a phase that takes longer than its learned estimate can show **unknown**. The queued counts distinguish estimated targets from unknown ones; the whole-run estimate stays unknown if any target lacks a usable basis. Pausing suspends the estimate, and finishing network transfer does not mean the update has finished.

The progress bar labels its separate network-only value **transfer estimate**. Successful phase timings are saved as the optional `update_timing` field in that game space's `repositories.json`; older configuration files need no migration or database reset. This is a desktop progress feature; CLI result and exit-code contracts are unchanged.

Checks show a verification map under the text: each cell is a slice of the data being verified, drawn as one triangle in rows of triangles pointing up and down by turns. Cells fill from left to right as hashing progresses, the cells being read blink, freshly verified cells glow briefly, and sparkles drift up from the cells being verified. While the amount of work is not known yet, a light sweeps across the map instead. A light runs around the banner's border while the work runs. After the operation, a completed banner shows the result, and its border flares with sparkles as it appears; dismiss it or use its action button (for example to review an update).

While work runs, progress bars are built from the same triangles as the verification map, side by side and pointing up and down by turns, and fill with mana in a few flat tones of the bar's color: every filled triangle blinks on its own rhythm, bubbles of light climb through the filled rows, single triangles twinkle, and the front triangles blink and glow as they fill, shedding sparkles. When the amount of work is not known yet, a beam of light sweeps along the triangles instead. Idle and paused bars use solid fills. Completed downloads show solid green bars and a solid green close button. Text on a bar sits on a soft dark backing so it stays readable over bright triangles.

Running work also shows outside the banner:

- A repository in the sidebar shows a small round cluster of triangles that fills with mana as the operation progresses, and a single row of triangles under its name.
- In the update view, completed mods have solid green bars, and the speed history marks its newest samples while the transfer runs. A paused download's bar has a solid fill, and on a cancel the bubbles sink while changes are rolled back.
- The speed history uses the same scales as Task Manager: download speed in megabits per second, disk writes in megabytes per second as Foxy writes them (patched files count their full rewritten size), CPU as a share of every processor thread (100% is the whole computer), and memory as Foxy's private working set.
- While Foxy's window is not in front, for example while you play, progress redraws at most 10 times a second, and once a second while the window is minimized or hidden to the tray, so drawing does not compete with the game.
- A repository space runs **Recheck all** and **Update all** as a row of blocks, one per repository: solid for finished repositories, triangles filling for the running one, and empty for the rest.

Turn on **Reduce motion** in Application settings to stop these animations. Progress values and status text keep updating.

---

## Repository Settings

Open repository settings with the **gear icon** in the repository toolbar, or press **Enter** when a repository is selected. The view has four tabs: **Configuration**, **Addons**, **Optional Addons**, and **External Addons**.

### Configuration tab

#### Identity

- **Name** - the display name for this repository.
- **Address** - the remote URL of the repository.
- **Local Path** - the folder for this repository's files. If the repository belongs to a space, the path is inherited from the space and cannot be edited here.

While a check, update, or database wipe of the repository is running, **Address** and **Local Path** are read-only, so the running work keeps writing to the repository it started with.

#### Sync and display settings

Each of these can be **Use global** (inherits from Application or Game space settings), **On (override)**, or **Off (override)**. Only the settings that apply to the open game appear:

- **Auto recheck on launch** - refresh this repository's remote data when Foxy starts. A saved update is confirmed with the server even when the repository checksum has not changed.
- **Auto quick scan on launch** - run a quick local check on this repository when Foxy starts. A saved update is confirmed with the server first, instead of only comparing the stored file list with the disk. If the server does not answer, the local check runs and Foxy tries the server again later in the session.
- **Auto backup addons before update** - back up changed addons before downloading updates.
- **Auto apply repo.json launch parameters** - apply launch parameters published by the repository.
- **Auto apply repo.json DLC content** - apply the Creator DLC selection published by the repository (Arma 3).
- Showing or hiding the repository image, the **Editor Missions** list, and the **Servers** list.

While **Auto apply repo.json launch parameters** is on, the launch parameter fields are read-only and marked as managed by `repo.json`, because the repository overwrites them on every refresh. Turn the setting off, or select a launch profile, to edit them.

#### Hashing algorithm

- **Prefer Foxy (BLAKE3)** (default) - fast BLAKE3 hashing.
- **Prefer Swifty (MD5)** - forces legacy MD5 hashing for older server setups.

If a repository does not support FoxyMode, Foxy uses MD5 regardless of this setting and shows a **Legacy Protocol (MD5)** warning banner.

#### Maintenance actions

- **Recheck repository integrity** - full remote fetch and a rebuild of the stored checksums for every file.
- **Force redownload repository** - removes local files and downloads everything again. Foxy first checks that the repository can be reached, so an offline server never leaves you with deleted files and nothing to download.
- **Wipe repository database entries** - clears cached metadata for this repository without deleting local files.
- **Delete repository** - removes the repository from Foxy. Downloaded files stay on disk unless you tick **Delete files**; see [Deleting a repository](#deleting-a-repository).

#### Deleting a repository

You can delete a repository here or from its right-click menu in the repository list. Either way, Foxy removes it from the list and clears its cached records. Downloaded files stay on disk unless you tick **Delete files** in the confirmation.

With **Delete files**, Foxy removes the files it downloaded for this installation and then any addon folders left empty. It keeps:

- files that another repository in your list also uses;
- files Foxy did not download, such as your own files inside an addon folder.

**Delete files** removes nothing while another repository in your list uses the same folder or an overlapping one, such as repositories sharing a repository space's folder or a clone of this entry. When you tick the box, the confirmation shows a warning saying so before you confirm, and only this list entry is removed. If you no longer need the files, delete the folder yourself once nothing else uses it.

The same address installed to an unrelated folder is a separate installation: deleting one copy leaves the other's files and records alone.

---

## Profiles

There are two kinds of profiles in Foxy.

### Launch profiles (per repository)

Launch profiles are presets for how the game starts with a specific repository. They store Creator DLC toggles, launch parameters, addon enablement, and extra command-line parameters, so you can switch between servers, unit setups, or optional addon combinations quickly.

- **Switching**: a profile dropdown appears next to the repository name when profiles exist. **Default** uses the repository's base settings.
- **Creating**: in Repository Settings > Configuration, create a new profile. It starts from the current repository settings.
- **Copy Profile** duplicates an existing profile.
- **Export** copies the selected profile to the clipboard as JSON; **Import** adds a profile from the clipboard without switching to it. A name clash gets a suffix, and the currently selected profile stays active.

Each profile controls:
- **Creator DLC toggles** (Arma 3) - CSLA, Expeditionary Forces, Global Mobilization, Reaction Forces, Spearhead 1944, S.O.G. Prairie Fire, Western Sahara.
- **Basic launch parameters** - for Arma 3: `-skipIntro`, `-noSplash`, `-world=empty`, `-loadMissionToMemory`, `-enableHT`, `-hugePages`, `-noLogs`. Other games show their own set.
- **Additional parameters** - free text for extra command-line arguments.
- **Addon enablement** - which addons, optional addons, and external addons are enabled.
- **Include Steam Addons** - whether Steam Workshop addons appear in the external addons list.

Profile names support UTF-8 text, so non-English names display and launch correctly.

### Arma 3 player profiles

The **Profiles** tab in Game space settings manages your Arma 3 player profiles: clone, rename, or delete them. Deleted profiles are moved to the Foxy backup directory, default profiles are protected, and changes are blocked while Arma 3 is running.

**Profile backups** are enabled daily by default. Foxy keeps the latest three backups of each player profile's settings, keybinds, variables, and editor preferences. Missions and saved games are excluded. Foxy checks for due backups while the Arma 3 game space is open, including when Foxy is otherwise idle and when you open the space with a backup overdue. If Arma 3 is running, the automatic backup is deferred and checked again later. Days when Foxy is closed do not create backups. Choose a different **Interval (days)**, select **Each app start**, or turn automatic backups off. **Back up now** works independently of the automatic schedule.

Profile backup scheduling and restore are available in the desktop app. CLI `profile` commands manage repository launch profiles, not Arma 3 player profile backups.

With the game space open, the backup list remains available even if a profile has been deleted or damaged. Use **Restore** and confirm replacement of its profile files, **Export ZIP** to save a portable copy, or **Open backup folder** to inspect it on disk. Restore preserves the overwritten files in a separate recovery folder; an interrupted restore is rolled back when you next open the game space. **Delete all backups** requires confirmation and removes this game space's profile backups and recovery copies. Backups are stored under `games/<space_id>/profile_backups/`, separately from addon backups and deleted profiles. Installing this feature preserves existing databases and needs no database reset. Arma Reforger does not currently support player profile management or these backups.

---

## Managing Addons

Repository Settings has three addon tabs: **Addons**, **Optional Addons**, and **External Addons**.

### Addons tab

Lists the addons provided by the repository. Each addon is a card with its name and local path. You can:
- **Click a card** or its **checkbox** to enable or disable the addon.
- Use **Enable all** / **Disable all**. In all three addon tabs, **Filtered only** is off by default, so these buttons affect every addon in the tab. Turn it on to affect only addons matching the current filters, including matching addons outside the visible scroll area. Hover over **Filtered only** for an explanation.
- **Filter** by name, by state (All, Enabled, Disabled), or by favorites, and mark addons as favorites.
- Turn on **Search addon files** to match the filter against files inside addon folders; matching addons expand automatically.
- **Right-click** a card for more actions:
  - **Open addon directory**
  - **Open on Steam Workshop** for games with Steam Workshop support, or **Open on Arma Reforger Workshop** for Reforger. Opens the addon's public page in your browser using its Workshop ID. Foxy checks local metadata first, then the repository's metadata if needed; Reforger folders ending in a Workshop GUID also work before downloading. Addons without an identifiable Workshop ID show a notice.
  - **Manual addon backup** (requires a backup directory)
  - **Restore addon backup**
  - **Recheck addon integrity**
  - **Standalone download**
  - **Force redownload addon**

### Optional Addons tab

Lists addons the repository marks as optional. It works like the Addons tab. Your optional addon choices persist across refreshes and restarts, so a disabled optional addon is never silently re-enabled or re-downloaded.

When you enable or disable an addon here or on the Addons tab, or switch to a profile with a different selection, Foxy runs a quick local check of that repository. The check starts once no other check, update, or scheduled job is running. If Foxy already has the newly enabled addon's file list, the status shows whether it needs downloading. If the check reports incomplete metadata, click **Refresh** to fetch the file list and see what's needed. A repository whose status is not known yet waits for its first check instead.

When a repository moves an addon between required and optional, profiles adopt its newly published default, and Foxy names the affected addons. Choices you made within a category that did not change are kept.

### External Addons tab

External addons are mods found outside the repository: in repository-space shared paths, in additional search folders you register in Game space settings, or in your Steam Workshop content. The tab adds:
- **Include Steam Addons** - toggles Steam Workshop addons in the list.
- **Origin filter** and **Group by origin**. An addon shared by several repositories appears when filtering by any of them, including repositories that list it as optional.
- **State filter** (All, Enabled, Disabled).
- A **Refresh** button that rescans every addon source.

Right-click an external addon to open its Workshop page as well. External addons use their local metadata or Steam Workshop install path.

In the game space's **Steam Workshop** tab, right-click a mod's name for the same action. This also works for generic games with a configured Steam App ID; the existing **Open** button provides keyboard access.

### Client-side addons

For Arma 3, a repository can mark addons as client-side (for example UI mods the server does not run). Foxy uses that to explain what it is about to enable when you join a server.

---

## Launching the Game

### Server cards

When a repository defines servers, the detail view shows **server cards** with each server's name, address, online status, and player count. Refresh the status with the **satellite icon**. Use **Arrow Left** / **Arrow Right** to move between cards.

### Launch and Join

- **Launch** starts the game with the addons and settings of the selected profile.
- **Join** starts the game and connects to the selected server. Offline servers have no Join action.

If an update is replacing files needed by that installation, Launch or Join waits in a cancellable queue for that exact repository and folder. Foxy checks readiness again when the update ends. A failed update does not launch the game, and work in another folder does not block it.

If you choose a different Launch or Join action while one is waiting for that same installation, Foxy asks whether to replace the saved action. Only the confirmed action continues, after readiness is checked again. A launch counts as handed off when the start command succeeds; that does not prove the game opened or a server connection completed.

If extra files cannot be prepared, choose **Retry**, **Continue for this launch**, or **Cancel**. If a frozen Workshop copy is missing, Foxy asks before using the live files: **Use live copies for this launch** can change that launch's mod versions and leaves your saved pins unchanged. On the command line, `--allow-incomplete-preparation` and `--allow-live-fallback` give the same consent for one `foxy launch` or `foxy game launch`.

When you join an Arma 3 server, Foxy reads what the server reports and can:
- match server requirements against local addon names, including common abbreviations, and let you choose when multiple addons match,
- warn when the server needs addons that you have locally but disabled for this launch, and offer **Save enabled addons for future launches** (checked by default when disabled required addons are listed) so re-enabling them persists to your active profile, and
- offer to **match the server's Creator DLCs**: enable the Creator DLCs the server requires and disable enabled ones it does not use, for that launch only. If a server runs a Creator DLC compatibility-data mod that reports the same app ID (such as Reaction Forces Compat Data), click **Ignore** on that DLC row to skip that check for the repository; you can remove it later under **Creator DLCs** in Repository Settings.

### How each game launches

- **Arma 3** - Foxy builds the `-mod=` line from the enabled addons and Creator DLCs and adds your launch parameters. An addon folder listed in both the repository and external addons is loaded once.
- **Total War: WARHAMMER III** - Foxy writes the enabled mods to `used_mods.txt` in the game directory before launch.
- **Arma Reforger** - Foxy builds the `-addons` and `-addonsDir` parameters from the enabled addons, and passes a selected server as `-client <address>:<port>`. Packed addon folders containing a `.gproj` and root-level `.pak` files appear in the addon list without needing an `addons` subfolder. The Arma 3 editor mission list is hidden in this game space.
- **Generic game** - Foxy uses the executable, argument template, and mods manifest you set in Game space settings. Launching from a repository adds the repository's launch parameters and offers its enabled addon folders as `{mods}`. A repository that delivers the game itself starts its downloaded executable directly instead (see [Custom game repositories](#custom-game-repositories)).

Enabled [extra files](#extra-files-and-config-packs) are copied into the game directory before each launch.

### Linux, Proton, and Wine

The Windows build of **Foxy is confirmed to work on Linux under both Proton and Wine**. A native Linux build is also available; see [Installing Foxy](#installing-foxy).

When Windows Foxy runs under Proton or Wine, it can detect and start native Linux Steam, find its Arma 3 libraries, and launch Arma 3 through Steam's selected Proton version with the enabled mods and server settings, skipping the Arma launcher. Native, Flatpak, and Snap Steam installations are supported.

1. Install Arma 3 in Steam, configure it to use Proton, and start it from Steam once to finish its initial setup.
2. Use **Auto-detect** for the Steam directory in **Settings > Application** and the Arma 3 directory in **Game space settings**, or select their folders through Wine's mapped drives.
3. Enable your addons and use **Launch** or **Join** as usual. Mod, profile, and editor mission paths are translated for the game's Proton prefix.

### Steam and TeamSpeak checks

With **Check Steam is running before launching** turned on in Game space settings, Foxy warns when Steam is not running and offers to start it. **Check TeamSpeak is running before joining** does the same for TeamSpeak 3 when the repository ships a TS3 plugin. Repositories can override both checks.

When you click **Join**, these warnings appear before Foxy checks the server and its addon requirements. Use **Launch Steam** or **Launch TeamSpeak** to start the missing client, then **Join** to continue with the server checks, or **Cancel** to stop.

When the Steam check is enabled, **Launch** and **Join** stay disabled in the warning dialog until Steam is running. TeamSpeak 3, missing external addons, addon selections, and Creator DLC differences are advisory: you can continue after reviewing them. Missing external addons are also reported on Join when server-addon checking is disabled or the server reports no addons. An offline server or an invalid game installation still stops the launch or join. If the server is online but does not report its addon list, Foxy says so and offers **Retry addon check**, **Join without addon check**, or **Cancel**.

The warning dialog checks for Steam and TeamSpeak in the background, keeping its buttons and keyboard controls responsive while waiting for either client to start. When the checklist came from the server's addon list, Foxy refreshes the server requirements and relevant local addon state again before Join starts. If the checklist changed, Foxy preserves compatible choices and asks you to confirm the difference. A failed final refresh keeps the reviewed Join available for **Retry** or **Cancel**. A different installation's queued Launch or Join offers **Replace queued launch** or **Keep current request**; only one action remains queued.

On Windows, Steam detection and the running-client checks do not open command windows. This also applies to the Arma 3 running check before managing profiles.

Long addon warning lists scroll inside the dialog, with launch and cancel buttons kept below the scrolling content. Server addon matching recognizes both folder and display names, and keeps metadata separate for each local installation of a repository.

If the database needs rebuilding, a separate reminder appears after these readiness and addon/DLC warnings, before each **Launch** or **Join**. The green **Wipe database and continue** button rebuilds it and then resumes your selected action. **Continue without wiping** proceeds for this action only, and **Cancel** stops it. The reminder explains that mod checks and updates stay blocked until rebuilding succeeds; see [database rebuilding](#foxy-asks-to-wipe-and-rebuild-the-database).

If you disable the Steam warning, Foxy tries to start Steam automatically before launching a game that requires it. If Steam cannot start or is no longer running, the game does not launch. This requirement also applies to command-line launches and the Eden Editor; Generic games configured without a Steam App ID can launch without Steam.

Foxy never runs the game with administrator rights, even if Foxy itself was started as administrator, so Discord, TeamSpeak hotkeys, and OBS capture keep working in the game window.

### After launch

In **Settings > Application**:
- **Close after launch** closes Foxy after the game starts.
- **Hide to tray after launch** minimizes Foxy to the system tray instead. It is available only when Close after launch is off.

---

## Steam Workshop

For Steam games, Foxy manages Steam Workshop mods next to repository content. Open **Game space settings** and choose the **Steam Workshop** tab while that game space is open. The game space needs a Steam App ID: built-in games have one already, and for a Generic game you set it in Game space settings.

### Adding and sharing mods

- **Import share code** accepts Workshop ids, Workshop links, collections, or a pipe-separated list from a friend. Keep **Subscribe and download through Steam** on to download the mods, and turn on **Freeze each mod after downloading** to pin them right away.
- **Copy share code** copies your enabled mods as a pipe-separated list that other mod managers understand.
- **Compare with** checks a friend's share code against your setup. Foxy shows whether your enabled mods match, whether the load order differs, and offers **Import missing** to download only the mods you do not have.
- The **state checksum** covers your enabled mods, the game build, and load order. Click it to copy; a friend with the same checksum runs the same setup.

### Managing the list

- Enable or disable each mod, and use **Load earlier** / **Load later** to change the load order.
- **Freeze** keeps a private copy of a mod at its current version so a Workshop update cannot change your setup. **Unfreeze** follows Steam updates again, and **Freeze all** freezes every mod at once.
- **Export bundle** writes a `.foxyshare` file with the mod list and every frozen copy. **Import bundle** reads one a friend sent you.
- **Remove** unregisters a mod from this game space. Turn on **Also delete Foxy's frozen copy** to remove that space's private snapshot. It does not unsubscribe from Steam or delete Steam's shared live copy. **Unsubscribe in Steam** is a separate action that keeps the local entry; deleting the shared files is a separate choice there.
- Bundle import previews selection changes. **Merge** applies incoming items and keeps unlisted selections. **Match** adopts the bundle's enabled selection and order, disabling unlisted items while keeping their downloaded payloads. You can inspect a bundle before importing it.
- **Refresh** fetches titles, sizes, and update times from Steam; **Open** shows a mod's Workshop page.

Arma Reforger Workshop addons are managed by GUID on the command line with `foxy game reforger`, including addon freezing.

---

## Extra Files and Config Packs

- **Managed extra files** store config folders and other files that are not mods inside Foxy, and copy the enabled ones into the game directory before each launch. Manage them with `foxy config extra-file list|add|remove|set|activate`.
- A **`.foxypack` config pack** exports a game space's repositories, Workshop ids, profiles, and extra files so you can import them on another machine. Packs reference mods by id and never carry mod files. Import applies the configuration as one recoverable change, including replacing existing configuration and payloads. Use `foxy config export <file>` and `foxy config import <file>`.

Both are command-line features for now.

Extra files are applied in their stored order, with later entries winning at shared destinations. Use `--order <zero-based position>` when adding or setting an entry. Preview `foxy config extra-file activate --dry-run --json` before approving new overlaps with `--approve-extra-file-layers --yes`. Launch previews include the same preparation details. If a destination changed since its last successful activation, choose `--keep-extra-file <id>` or `--reapply-extra-file <id>` for this attempt. Reapplying requires `--yes`; Keep preserves the current file and the stored template. GUI launches offer the same choices. Failed preparation restores the files as they were immediately before that attempt.

Refreshing all Workshop pins stages every requested snapshot before changing the active selection. If any snapshot or the final save fails, the previous active pins remain selected.

---

## Editor Missions

For Arma 3, editor missions are shown inside the repository view, close to the addons, profiles, and servers they depend on.

- Open, duplicate, or delete detected singleplayer and multiplayer mission folders, or launch Eden Editor for them. Mission subfolders are scanned recursively.
- Missions are listed by the title set in the mission. When several missions share a title, for example because they come from one template, or a mission has no title, the folder name is shown instead, with the shared title next to it.
- Right-click a mission and choose **Copy path** to copy its full folder path to the clipboard.
- Use the terrain filter next to **Show folders** to narrow the list to one map.
- Use the mission context menu to remove addon dependencies from `mission.sqm`.
- If additional or external addons are enabled, Foxy warns before launching Eden Editor, because saving can write those dependencies into `mission.sqm`. The warning lists every enabled additional/external addon with a tick; untick the ones to leave out and choose **Launch with selected addons**, launch without any additional/external addons, or cancel. These choices apply to that editor launch only and do not change repository settings.

Game space settings can hide the Editor Missions list, and Repository Settings can override that per repository.

---

## Application Settings

Open Settings with the gear icon or **F2**. The Settings view has these tabs: **Application**, **Benchmarks**, **Cleanup**, **Direct download**, **Backup Manager**, **Scheduling**, and **Customization**. Everything that belongs to one game lives in [Game Space Settings](#game-space-settings) instead.

### Application tab

#### General options

- **Language** - System (auto-detect) or one of 41 bundled languages. Arabic, Hebrew, Persian, and Urdu can display mixed right-to-left text, numbers, and Latin names on the same line. Arrow keys in text fields move through right-to-left text in logical character order.
- **Download Speed Limit** - a maximum download speed in Mbps, or **Unlimited**.
- **Retry temporary download failures automatically** - automatically retry retryable update failures while Foxy remains open. Enabled by default; turn it off to wait for a manual Retry after the current attempt fails. The CLI can set this desktop preference with `foxy settings set --retry-failed-downloads <true|false>`; a CLI sync itself returns failure for its caller to handle.
- **Periodically check repository metadata** - look for updates while the active game space is idle, every 30 minutes by default, without starting a download. See [Syncing and Updating](#syncing-and-updating).
- **Proxy** - how Foxy reaches repositories, app updates, Steam Workshop details, images, and direct downloads. **System proxy settings** (the default) uses the proxy set in Windows or in the `HTTP_PROXY` and `HTTPS_PROXY` environment variables. **No proxy** connects directly. **Manual proxy** uses an HTTP or HTTPS proxy you enter, such as `http://proxy.example:8080`, with an optional user name and password and a comma-separated list of hosts to connect to directly. The password is stored in Foxy's settings file as plain text and is hidden from `foxy settings show`. SOCKS proxies are not supported. If you change the proxy while work is running, the current attempt keeps its connection: choose **Apply to new work** to keep going, or **Restart this work now** to cancel, restore the files, and start again with the new proxy. From the command line, use `foxy settings set --proxy-mode <system|none|manual>`, `--proxy-url`, `--proxy-username`, `--proxy-password`, and `--proxy-bypass`.
- **Auto backup addons before update** - back up addons before any download.
- **Auto recheck repositories on launch** - refresh repository metadata when Foxy starts, and confirm any saved update with the server.
- **Auto quick scan for changes on launch** - run quick local checks when Foxy starts. A repository with a saved update is confirmed with the server first. A server that does not answer is tried again later in the session, first after a minute and then every 15 minutes.
- **Recheck repositories after a Foxy update** - on by default. After Foxy itself is updated, discard saved check results and update plans from the previous version, then remote-recheck repositories that check on startup. The new results are kept for that Foxy version. Command line: `foxy settings set --recheck-repositories-after-app-update <true|false>`.
- **Hide repository image** - hide the banner image at the top of repository and repository space views.
- **Reduce motion** - stop the blinking, bubbling, and sparkling animations on progress indicators and turn off interface transitions. Progress and status text still update. See [Progress and status banners](#progress-and-status-banners).
- **Close after launch** / **Hide to tray after launch** - see [Launching the Game](#launching-the-game).

#### Performance options

- **Renderer** - **Auto (WGPU)** (recommended), **WGPU**, or **Glow**. Auto uses WGPU but lets Foxy switch to Glow (OpenGL) after a graphics crash. Changes take effect after a restart.
- **CPU usage limit** - the most of the whole computer's processor time Foxy's hashing, checking, and patching may use, on average: **90%** by default, anything from 10% to 100%, shown next to the control as about how many threads that is. The rest stays free for a game or other programs; a lower value makes checks and updates take longer when Foxy would otherwise use more. Tick **No limit** to let Foxy use every thread when nothing else needs it. It caps how much Foxy takes, while **Work priority** decides who goes first when another program also wants the processor. Command line: `foxy settings set --cpu-usage-limit <10-100>` or `--cpu-usage-unlimited`.
- **CPU Threads** - the processor threads Foxy plans hashing, scanning, and checking work around. **Auto** uses every thread the system reports, which is shown next to the control as **Detected**. Untick **Auto** to enter a count yourself. **Safe limits** keeps it within the detected threads; untick it to enter any count up to 1024. From the command line, use `foxy settings set --cpu-threads <N>`, `--cpu-threads-auto`, or `--cpu-safe-limits <true|false>`.
- **Work priority** (Windows) - processor priority of the threads that hash, scan, check, and download: **Normal**, **Below normal** (a running game gets the processor first), or **Lowest** (Foxy works only when the processor is otherwise idle). The interface and the programs Foxy launches, such as the game, keep normal priority. Command line: `--work-priority <normal|below-normal|lowest>`.
- **Low disk priority** (Windows) - runs those threads in Windows background mode, which lowers their disk and memory priority so games and other programs load faster while Foxy checks or downloads. Command line: `--low-disk-priority <true|false>`.
- **Storage type** - Foxy chooses how many files to read at once from each drive's type. **Auto-detect** is the default; choose **SSD**, **HDD**, or **Removable drive** when detection is wrong, for example a USB SSD detected as removable. The choice applies to every drive. Command line: `--storage-type <auto|ssd|hdd|removable>`.
- **Memory pressure** - Foxy lowers hashing and download concurrency when memory runs low. **Auto** measures free memory before each check and download, and on Windows without a pagefile also how much memory Windows can still give to programs; **Normal**, **Constrained**, and **Severe** force a level. Command line: `--memory-pressure <auto|normal|constrained|severe>`.
- **Progress frame rate** - how many frames per second Foxy draws while work shows progress: **Auto (30 fps)**, 20, 10, or 5 fps. Lower values use less processor time.
- **Hashing profile** - **Auto** benchmarks the first hashing work and picks the fastest profile; **Conservative**, **Balanced**, and **Aggressive** set the concurrency yourself.
- **Skip unchanged files after a database reset** - after a database reset, trust files Foxy already verified and that Windows shows as untouched since, instead of reading them again. An integrity recheck always reads every file.

Only **Renderer** needs a restart. Storage type and memory pressure apply from the next check or download, the CPU usage limit and the two priorities apply as soon as Foxy's work threads next wake, and CPU Threads sets the worker threads of the next check or update. Saved benchmarks record the CPU usage limit, CPU Threads, work priority, low disk priority, and memory pressure settings, and the repository storage type they ran with.

#### Diagnostics

- **Extended diagnostics logging** - writes detailed hashing, download, database, disk, and memory diagnostics to the log files. Turn it on when you report a performance problem.
- **Show FPS counter** and **Show memory diagnostics icon in footer** - help diagnose UI performance and memory use. **F4** opens memory diagnostics.
- **Show Debug Windows** - developer debug panels.

#### Utility buttons

- **Open config directory** - opens the folder with Foxy's configuration, settings, and database files.
- **Open log folder** - opens the folder with Foxy's log files.
- **Export logs to ZIP** - packages diagnostic information, Foxy log files, and the last prepared cleanup file list into a timestamped ZIP archive for support. **Include Arma 3 logs when exporting logs** is enabled by default and adds available Arma 3 report and log files to the archive. Clear the checkbox to exclude them from every log export.
- **Migrate from Swifty** - opens the [Swifty Migration](#swifty-migration) wizard.
- **Reset all settings** - resets all settings to their defaults. Repository data is cleared too.
- **Wipe Database** - removes all cached repository data from the database, optionally also deleting saved benchmarks. Use it only as a last resort.

#### Paths

- **Steam Directory** - supports **Browse** and **Auto-detect**.
- **Temporary Directory** - optional working directory for cache and intermediate files.
- **Addon Backup Directory** - where addon backups go. If empty, a `backups` folder in the Foxy config directory.

#### App Updates

Foxy can check for updates to itself from two sources:

- **Server** - a self-hosted `foxy-app-updater.json` manifest. Enter it in **Update source URL**. If the field is empty, Foxy fills it from repository-space metadata first and repository metadata second. A value you type yourself is treated as your override.
- **GitHub** - the releases of a public GitHub repository, in `owner/repo` format.

Options:
- **Auto-check for updates on launch**.
- **Check Now** - check right away.
- **Browse All Versions** - opens the Version Browser to upgrade, reinstall, or downgrade to any published release.

When an update is available, Foxy shows a prompt at startup (it asks again on every launch until the update is installed) and a green update badge in the footer. A pre-release build counts as just below the release it previews: it shows as `1.2.2-pre`, for example, and is offered the stable `1.2.2` and anything newer, but never an older release. Downloads are verified with a BLAKE3 or SHA-256 hash before installation. GitHub updates use an attached checksum file when available, or GitHub's SHA-256 asset digest. An installer without a supported hash cannot be installed through the updater.

**Install and Restart** waits for accepted work and saves to finish before it starts the verified installer, and shows **Foxy update queued** until then. **Cancel queued installation** keeps the current version. If the installer cannot start, the dialog shows why and keeps it available for **Retry**.

---

## Client and Server modes

The **Player content publication** section works from the selected committed deployment record, even when the current draft or running activation differs. Enter an absolute **Offline output folder** outside Foxy data, installations, and registered content sources, then choose **Plan player content**. For Arma 3, Required bindings are shared addons; select optional recommendations in the review and plan again. Server-only content is excluded. Public addon keys are included only when **Include public addon keys** is checked, and **Publish player content** stays unavailable until you confirm permission to redistribute the selected Arma addons. For Reforger, the review lists the committed scenario and pinned addon references with realized versions and providers. Publishing creates a local reference fragment; players still need access to the providers. Publishing accepts a new destination; **Verify published player content** checks an existing output against the reviewed selection. Nothing uploads or starts a server.

The **Unattended owner export** section is available where server capabilities support it. Choose **Preview export**, review the generated definition and warnings, enter an absolute **Destination file**, then choose **Save new definition**. Foxy refuses to overwrite an existing file. Register or import the definition separately under the account that owns the config root and its prepared credentials. On Linux, the systemd user unit runs the foreground owner and allows up to 15 minutes for shutdown; a forced timeout leaves save state uncertain. On Windows, the current-user task runs only after that user logs in. Stopping through the unit or task may stop Foxy and its servers; stop all instances before the idle-only owner shutdown. See the [Server Admin Guide](Server-Admin-Guide.md#owner-service-export-and-player-publication) for platform details.

Server mode starts with a foreground owner. **Detach owner and keep server running** explicitly keeps that owner and its servers running after the window closes. Reopen Server mode or use **Reconnect to server owner** to refresh the same owner's status. A detached owner keeps its original game space and database claim when you change spaces; that space cannot return to Client mode until its servers are stopped and the idle owner is shut down. The CLI provides `server supervise --detach`, `server instance start --detach`, and idle `server supervise --shutdown`, each with `--yes`. See the [server guide](Server-Admin-Guide.md) for the complete flow.

In **Operations**, server monitoring separates process existence, local query readiness, freshness and health. CPU is a percentage of one logical processor and can exceed 100%; memory is resident bytes. Game FPS and scenario readiness remain unknown. Query timeouts do not mean the process exited. Logs keep at most 128 lines/32 KiB from the current run, with private paths, endpoints, identifiers and credentials redacted. Search, pause logs, auto-scroll, copy and sanitized JSON export use that bounded snapshot; pausing logs keeps process and query status live. An export requires a new destination file. The CLI provides the same data through `server instance monitor`, `logs`, and opt-in `monitor --follow --stream-json`; normal `--json` returns one result.

The server draft page includes **Configuration import and instance packs**. Review existing Arma files with operator ownership to preserve unknown directives, or explicitly convert supported fields to managed configuration. Imports mask passwords and report unresolved paths before apply. Portable pack imports create a new unbound draft; exports exclude credential values, binaries and saves. See [import/export](Server-Configuration-Import.md) for the workflow and sanitized exports.

Use the [Mission library](Arma-Server-Missions.md) to review PBO/folder imports or hash-verified HTTP downloads, add exact revisions to an ordered cycle, and enable/disable, reorder or remove bindings. Refreshing an imported source leaves previous cycle pins and committed runtimes unchanged until explicit rebinding and deployment.

Foxy starts in **Client mode**. In **Settings > Application**, choose **Application mode > Server mode (WIP)** to open Server mode. The preference applies to all game spaces. Arma 3 and Arma Reforger offer typed instance drafts; other games show that dedicated server management is unavailable and hide draft controls. Exact tested native Arma and Reforger runtimes use the shared activation and foreground lifecycle flow on Windows/Linux x64. The Server sidebar keeps the active game space and selected instance visible: **Switch** opens Game Spaces, **Add server** starts the create/import flow, the filter finds instances, and the reload button beside it rereads saved drafts. Each row shows the instance's runtime status as text. The workspace tabs are **Overview**, **Addons**, **Setup**, **Deployment**, **Operations**, **Backups and recovery**, and **Tools**; choosing a tab opens its first page. The header above the tabs shows the running state, whether the saved settings are deployed, and the next action: **Save changes** and **Discard changes** while you have edits, otherwise **Review deployment**, **Start server** or **Stop server**. It stays in place on every tab. Overview shows a server summary with **Edit configuration** and **Configure addons** shortcuts, and **Get this server ready** until every setup step is done. **Not running** means Foxy is not running this instance. If a game space has only one server, Foxy selects it when Server mode opens. **Addons** has **Server loadout** and **Addon profiles** pages. Setup contains draft and configuration work; Deployment starts with **Review and deploy** and also contains missions, acquisition and the detailed preparation and activation steps; Operations contains monitoring and administration; Backups and recovery contains restore and recovery reviews; Tools contains Steam accounts and owner service export. See the [Server workspace map](Server-Admin-Guide.md#finding-your-way-around-server-mode), [Arma foreground lifecycle](Server-Admin-Guide.md#arma-foreground-lifecycle) and [Reforger native scope](Server-Admin-Guide.md#reforger-native-adoption-and-foreground-lifecycle).

The **Addon profiles** page registers folders that contain local addon candidates and lets you create or edit profiles by searching the indexed candidates. Review selected profiles and their server bindings before using them in server content workflows. For Arma, **Server loadout** keeps binding roles, order and headless-client inheritance separate from profile registration. For Reforger, **Addons** presents native addon review and lock status; use **Setup** to edit desired addon intent. Registration and profile editing do not by themselves acquire or activate content.

Enter a **New instance name** and choose **Create draft**. Foxy opens the new server with **Get this server ready**, which lists the dedicated server, missions or scenario, optional addons and deployment, and opens the page for each step. **Save changes** in the server header, or Ctrl+S (Command+S on macOS), validates and atomically saves the draft. **Discard changes** restores the loaded version. **Rename draft** changes only its display name, **Clone draft** copies its settings under a new ID, and **Remove draft** confirms removal of the record while keeping game files. Clone preserves network ports, so choose distinct ports before any future deployment. Reforger addon entries describe desired intent; these forms do not acquire addon files.

Reforger drafts offer **Use explicit IPv4 bind address** with four labeled address octets. Enabling it starts at `127.0.0.1`; an enabled A2S query port uses the same address. Leaving it unchecked preserves the engine's default binding in the preview. Native activation requires an explicit address and A2S port while unspecified endpoint defaults remain unverified. The CLI definition uses the optional `bind_address` field; see the [loopback definition example](../examples/json/server_backend/reforger_native_definition.json).

Save or discard edits before selecting another draft, reloading or switching game spaces. Errors retain entered configuration and existing saved data; stale revisions require discarding local edits and reloading the latest draft before retrying. Closing with unsaved edits offers Cancel or Discard and close. A save in progress finishes before an ordinary close or game-space handoff. Draft reads/writes run in the background, so the interface stays responsive.

Client and Server modes remember separate navigation during the session. Returning from Settings, Help or Game spaces uses that mode's previous view. Changing game space resets draft selection, editors and both remembered routes. Use Tab/Shift+Tab to traverse controls, Enter to activate buttons, and Up/Down on focused instance rows to change selection. The two Application mode choices also support arrow keys and Enter/Space. Long forms scroll at larger text sizes.

Before entering Server mode, Foxy finishes client operations, drains saved changes, stops its filesystem watcher and closes the client database. It then starts or authenticates a foreground owner for that exact game space. The owner holds the exclusive database claim; the Server desktop and attached CLI do not open Turso. Client startup checks, repository schedules, profile backup work and other database-backed tools stay paused. Settings shows ownership progress and a retry action if the transition fails.

**Inspect installation** shows executable-version metadata on Windows and matching local Steam app/build/branch metadata for Arma when available. Unknown or conflicting metadata stays explicit. It also reports an exact executable match to the native-tested Arma `2.22.154089` layout patterns on Windows or Linux, covering shared root-relative directories and separate runtime copies with base keys retained. Changed or untested executables remain unsupported. Layout compatibility does not verify this instance's deployment or vendor authenticity, and acceptance is limited to the tested scenarios rather than a broad platform release. See [installation inspection](Server-Admin-Guide.md#server-instance-drafts) for the evidence and limits.

For a saved draft, choose **Browse** to pick the dedicated server folder, or enter a **Dedicated installation directory** and choose **Inspect installation**. Browse inspects the folder right away. Foxy reads the expected native x64 dedicated executable and records its size and BLAKE3 identity. **Adopt and bind inspected installation** saves that observation and binds it to the selected draft. It leaves the external installation unchanged and does not grant Foxy permission to update or remove it. Another draft can select that recorded installation and choose **Apply installation binding**; selecting **No installation** clears the binding. Save or discard draft edits before these operations.

**Review deployment preflight** examines the saved revision and shows proposed per-instance runtime, profile, config, content, key, mission, BattlEye and log paths. It creates nothing. It reports changed executables, tested layout compatibility, unsafe or existing destinations, collisions among saved ports and missing mission/scenario information. Local version/channel metadata stays advisory; package completeness, host-wide ports, installation leases and this instance's materialized runtime remain unverified. Distinct proposed folders do not establish a launchable deployment. Provider downloads use the separate review and confirmation workflows below. Reviewed native activation and exact-layout Arma foreground lifecycle are separate operations described below and in the server guide.

Catalog schema v2 stores installation records and bindings alongside drafts. Foxy reads existing v1 drafts without writing; the next successful owned catalog save preserves the exact old bytes in `server/servers.v1.<hash>.json` and atomically saves v2. A failed migration leaves the original catalog usable. Future or corrupt schemas are refused. Copying a bound draft preserves its installation binding and ports, while its proposed runtime paths use the new instance identity.

Under **Saved configuration revisions**, choose **Preview configuration** to inspect rendered files. **Prepare configuration commit** captures the saved draft and current configuration generation; review the files and choose **Commit reviewed configuration snapshot** to archive and select them. **Refresh configuration history** lists retained revisions. Select a revision to Verify its exact contents or Review rollback; rollback confirms a change to the saved configuration selection. The draft, game installation, runtime and saves are kept. These snapshots are stored separately from proposed runtime folders and do not establish a launchable server. The [server guide](Server-Admin-Guide.md#configuration-previews-snapshots-and-rollback) documents the matching CLI and failure behavior.

The Arma draft form includes optional server/basic overrides, managed filenames, custom difficulty/AI and numeric mission parameters, grouped under **Basic network tuning**, **Server configuration overrides** and **Custom difficulty**. An unchecked setting, or a yes/no setting left at **Engine default**, is omitted so the engine keeps its default; an enabled empty list stays explicit. Decimal fields accept a decimal point or comma, and the generated files always use a point. Invalid text is marked in red and keeps **Save draft** disabled. Custom profiles apply to missions selecting **Custom**. Save, review/commit and prepare/activate the deployment before Start consumes the change. A newer draft does not change an existing runtime. Password references require protected bindings before activation. See [managed configuration](Arma-Server-Configuration.md) for examples and limits.

Page Up/Page Down scrolls the server form. Background operations restore focus to the relevant controls. Use Up/Down while the configuration revision selector is focused to choose a retained revision, then Tab and Enter to Verify or Review rollback. Override controls and row actions support keyboard focus, with field validation shown alongside inputs.

Use **Game spaces** in the server overview to switch the active space. Foxy prepares and authenticates the target owner before changing the active space; failure retains the previous space and owner. Open **Application settings** to return to Client mode. Foxy drains and stops an owner it started, then reacquires the client claim and reloads client state. An externally started owner must be stopped in its terminal first; a busy or failed claim keeps Client access closed. Closing the desktop stops and joins its own foreground owner after retained operations finish, while an attached external owner keeps running. This does not detach a server. Stop owned native sessions before changing mode or game space; closing the owner follows the reviewed foreground lifetime policy.

Use `foxy server supervise --game-space <id>` to host an owner in a terminal and `foxy server owner --game-space <id> --json` to authenticate and inspect it from another terminal. Server metadata saves use a serialized permission from the current owner, or the existing temporary exclusive claim when no owner is running. They still recheck reviewed revisions and fingerprints, finish cancellation cleanup and never open the owner's database. Pure inspection and dry runs do not start an owner or acquire a metadata permission.

From a terminal, `foxy ui --mode server` or `foxy ui --mode client` overrides the mode for that session without saving it. The mode selector explains this override and stays disabled until the app is restarted without `--mode`. Use `foxy settings set --app-mode server` or `foxy settings set --app-mode client` to save the default while Foxy is closed. `settings show` reports the saved `app_mode`. Existing operational CLI commands behave the same in either saved mode.

`foxy server context --json` reports the remembered game space, its resolved paths, and dedicated-server support status. Add `--game-space <id>` to inspect another existing space without remembering it. This command can run beside the desktop app and creates no files, logs, database, or directories. It refuses missing/corrupt `games.json`, unsafe or ambiguous space IDs, and unregistered games rather than repairing them. Context inspection does not imply installation or lifecycle authority; native Arma activation and separate foreground lifecycle are documented below and in the server guide. Server management commands reject `--wipe-db` before creating locks or preparing the game space, even without `--game-space`.

The CLI manages the same drafts with `foxy server instance ...`; `foxy server capabilities` reports implemented operations. Drafts live in each space's `server/servers.json`, outside the disposable sync database. Inspection and dry runs work beside the GUI; CLI saves require exclusive ownership of the selected space. Reviewed native Arma activation/recovery passed Windows and WSL acceptance for the exact tested layout; foreground Arma lifecycle requires a separate exact Start review and authenticated owner. See [Server instance drafts](Server-Admin-Guide.md#server-instance-drafts) for commands, revisions and the typed JSON editing workflow.

For a saved instance, **Server content planning** refreshes registered source profiles and lets you explicitly select profiles, choose required/optional/server-only roles, arrange their order, and preview source-to-destination paths. Present files remain unverified; missing files and acquisition requirements are reported in text. The preview uses the same core operation as `foxy server content plan <instance-id> --bindings bindings.json` and never downloads, copies or changes client addon selections. **Reload saved content bindings**, then preview and **Save reviewed content bindings** to retain an instance's reviewed selection. Saved identities become stale when catalog/source registrations change and must be reviewed again. Selection edits remain transient until Save; an empty reviewed selection clears bindings without deleting addon files. Save or discard draft edits first; refresh or instance changes clear old content selections. See [Preview content for an instance](Server-Admin-Guide.md#preview-content-for-an-instance) and [Save reviewed content bindings](Server-Admin-Guide.md#save-reviewed-content-bindings).

On native Windows and Linux builds where the active game's capabilities advertise content staging, the editor can plan a verified local stage from the current saved binding document. Planning hashes already-present local files only. **Stage verified local content** copies the exact reviewed manifest into an immutable, unselected archive under the instance's `content-stages/` folder; it does not download, activate, or establish deployment readiness. Refresh saved stages to see identifiers, then select one and choose **Verify recorded stage** to check its retained manifest and file bytes. Listing is not an integrity check. Progress and Cancel remain available while a background task runs; cancellation waits for owned temporary files to be cleaned up. Native Windows/Linux Arma activation acceptance exercised local stages, but staging does not establish provider or engine readiness.

**Review deployment preflight** checks the selected configuration archive as well as installation and path evidence. It also shows the count of registered installation consumers when inspection completes; liveness remains unverified. Unreadable registrations and unresolved cleanup appear as blockers. It reports missing or damaged configuration history and deployment blockers. The separate Server lifecycle panel permits Start only after an exact committed native runtime review is available; process observation does not establish engine readiness. The CLI returns the same preflight evidence for Arma 3 and Reforger. Inspection does not acquire installation leases or change the selected configuration. `foxy server installation consumers <installation-id> --game-space <id> --json` reads this consumer inventory separately. An empty inventory grants no maintenance authority.

For accepted native Arma and Reforger runtimes, **Start server** and **Stop server** are in the server header. Start reviews and starts the active deployment in one step. It reads **Start previous deployment** when saved changes are not deployed yet. You can stop a server while you have unsaved edits. **Overview** and **Operations** offer **Restart server**, and **Review the exact start plan** shows the runtime and launch details before you start that exact activation generation. Status reports an observed process separately from readiness, which remains unverified. Stop requests graceful shutdown and retains ownership if its wait expires; force termination is a separate explicit action and may lose saves. Restart uses the active deployment and only acts on the exact current run. Starting also accepts the displayed owner-close policy: closing a Foxy-owned Server window requests shutdown, waits five seconds, then force-cleans any remaining owned process tree with save uncertainty. An attached window does not stop its external owner. Stop owned sessions before switching game space or leaving Server mode; Foxy requires owned sessions to be idle for those transitions. For Arma, starting refuses a configuration with **Enable BattlEye** checked: managed runtimes do not include BattlEye files yet, and the server would never start its mission. See [Arma foreground lifecycle](Server-Admin-Guide.md#arma-foreground-lifecycle) and [Reforger native scope](Server-Admin-Guide.md#reforger-native-adoption-and-foreground-lifecycle) for matching CLI workflows and limitations.

For Arma drafts, the **Headless clients** editor section adds, edits and removes headless clients: name, start order, enabled, whether to load the server's required addons, extra sources to load or skip, and optional CPU, thread, memory and FPS limits. Each client also has **Start automatically once the server answers its query port** (on by default), a **Start delay (seconds)**, a **Join timeout (seconds)** and **Automatic restarts in 10 minutes** (3 by default, 0 turns them off). Save the draft, then commit, prepare and activate as usual. The reviewed start plan lists each headless client's launch arguments. Once the running server answers its query port, the owner starts the clients in order; before that they wait and nothing is started. For a running server the lifecycle panel shows each client's state, whether its own log reports a joined mission, its starts and automatic restarts, the next start and its last exit, with **Start**, **Stop** and **Restart** buttons per client and **Start headless clients** and **Stop headless clients** for all of them. A client that exits unexpectedly is restarted with a growing delay until its restart limit, then left stopped until you start it. A client you stop stays stopped. Each client has its own profile and logs, and the join password is handed over through a private file, never the command line. Stopping the server stops its headless clients first, and restarting the server brings back the clients you had not stopped. See [Arma headless clients](Server-Admin-Guide.md#arma-headless-clients).

After a Foxy owner crashed, **Operations** provides **Consumer recovery** to review leftover server and headless-client records. **Review crash cleanup** lists each record with its receipt state. A record is eligible only when a verified cleanup receipt proves the old owner's whole process tree exited. **Review cleanup confirmation** opens a confirmation with **Cancel cleanup** focused; Tab or Shift+Tab reaches **Apply reviewed cleanup**, and Enter activates the focused button. Apply retires only the exact eligible records of that review and reports how many were retired and how many remain. Unknown, pending, legacy and current-owner records stay untouched, and nothing is killed or restarted. The CLI equivalent is `foxy server instance recovery-plan` and `recover`; see [Recover witnessed consumers after owner death](Server-Admin-Guide.md#recover-witnessed-consumers-after-owner-death).

The **Operations** tab keeps maintenance jobs for the selected Arma 3 or Reforger instance. **Add maintenance job** opens a form: a name, the action, **Once** or **Recurring** with the date or weekdays and time, **Use UTC instead of local time**, **Enabled**, **Only restart when no players are connected**, optional **Require a verified backup before running** plus **Allow best-effort live backup when the server is running**, and the missed-run grace, deferral limit, attempts, retry delay and stop timeout. **Save job** stores it; a running server owner picks it up within a few seconds. Each job shows its schedule, policy, next run, last result (`backup_id` and consistency mode when created) and why it would not run as scheduled, for example when no server owner is running or when live rotation requires best-effort live backup mode. **Run now** asks for confirmation with **Cancel** focused; Tab reaches **Run job now**. While an occurrence is open, **Cancel occurrence** asks the same way with **Keep the occurrence** focused. **Remove job** keeps the recorded history. **Recent occurrences** lists the latest results with their reasons. A scheduled restart never starts a server you stopped, and an occurrence interrupted by an owner crash is shown as unknown and is never repeated. Backup jobs create verified archives (with witnessed stopped consistency by default, or live when explicitly enabled); unattended installation updates stay blocked. A queued Foxy update waits, and says why, while any game space has supervised server sessions, a detached owner or an owner that does not answer. The CLI equivalent is `foxy server maintenance`; see [Scheduled server maintenance](Server-Admin-Guide.md#scheduled-server-maintenance).

The **Backups and recovery** tab manages bounded self-verifying ZIP backups per instance (`deployments/runtime-state/` profiles and saves, redacted configuration, content/provider metadata, and engine references; plaintext secrets, RCon passwords, owner tokens and transient caches/downloads are excluded). Require witnessed stopped consistency by default or check **Allow best-effort live backup while the server is running** for explicit live mode. Use **Review backup plan** before **Create verified backup**, select stored backups to **Verify selected backup** or toggle **Pin selected backup** / **Unpin selected backup**, adjust **Keep last backups** and **Max total bytes**, and use **Review backup pruning** -> **Review prune confirmation** (focused on **Cancel**; corrupt entries, unknown files, pinned backups and the newest verified stopped-consistent backup are always preserved). CLI: `foxy server backup`; see [Consistent server backups](Server-Admin-Guide.md#consistent-server-backups-and-retention).

**Refresh restore status** shows whether an interrupted restore needs recovery. To restore, select a backup, choose **Review restore**, and check its compatibility, archive, exact file count/bytes and rollback space. Only a stopped-verified compatible archive is eligible; restore replaces covered save/profile files, keeps unknown files untouched, and retains replaced bytes for rollback. Choose **Restore selected backup** and confirm with **Restore reviewed backup**; **Cancel** is focused when the dialog opens. While recovery is pending, Start, activation and new backups are blocked. Use **Review restore rollback** to inspect the journal and roll back with its fingerprint; keep the server stopped until recovery finishes. Older Reforger backups without `provider_set.reforger_save_tree_version=1` remain inspectable but cannot restore the complete recognized save tree.

For Reforger, **Reforger sessions** lists recognized local save points with UUID, scenario, engine version, playthrough/save-point numbers, time, size and compatibility diagnostics. Choose **Refresh session saves**, then select **Use server configuration**, **Continue latest compatible save**, **Continue selected save** or **Start a new session**. Selected mode requires a save UUID. Choose **Review session intent**, check the inventory generation, fingerprint, selected point and blockers, then **Confirm session intent**. The confirmation opens with **Cancel** focused; **Save next-launch intent** only records what a later launch should request. Save or discard draft edits first and keep the server stopped with an idle persistence writer. Automatic selection applies to local default persistence; **Use server configuration** leaves a custom provider unchanged. Metadata compatibility does not prove that the engine will load the save, and external persistence data is not restored.

The server CLI exposes `foxy server restore plan|apply|status|rollback` and `foxy server session list|plan|apply`; both retain generation/fingerprint review gates and do not open Turso. Exact syntax is in the [Server Admin Guide](Server-Admin-Guide.md).

The **RCon** section below it configures RCon for the selected Arma 3 or Reforger instance. **Configure RCon** opens the port, listen address and, for Reforger, the permission every connection gets and the client limit; **Save RCon settings** stores them in the draft. **Set RCon password** opens a masked field; the password is kept in protected storage and never shown again. Arma RCon needs BattlEye on. Commit, prepare and activate the new revision, then restart the server, to apply a change. While the server runs, **Live RCon session** shows whether the owner is connected, **Test RCon connection** checks it, and the command field with **Send command...** asks for confirmation with **Cancel** focused. A command is sent exactly once; if no reply arrives its outcome is shown as unknown, so check the server before sending it again. **Recent RCon commands** lists earlier results. Arma typed administration remains in its own section; native Reforger typed administration is available through `foxy server reforger-admin` and is documented in the [Server Admin Guide](Server-Reforger-Administration.md).

Expand **Native Steam sessions** to prepare a protected per-space Steam session for later provider work. Enter a **Local Steam session alias** (not your account name), then the account name and masked password, and choose **Prepare native Steam session**. When Steam asks for a Guard code, a masked **Steam Guard code** field appears; press Enter or **Submit Steam Guard code**, and retry after a rejected or expired code. Mobile confirmation is approved in the Steam app. **Inspect prepared Steam session** checks local storage only. **Verify prepared Steam session** reconnects with the saved token and never asks for a password. **Test anonymous Steam connection** leaves saved tokens unchanged. **Cancel Steam authentication** closes the connection and keeps any earlier prepared session. Forget requires its confirmation checkbox. Passwords and Guard codes are never saved. A verified session does not install games or prove app entitlement. The CLI equivalent is `foxy server steam`; see the [Server Admin Guide](Server-Admin-Guide.md#native-steam-sessions).

On Windows or Linux x64, **Managed installation from Steam** installs a dedicated server without SteamCMD. Arma 3 uses its stable app and rejects `--channel experimental`. For Reforger, choose **Stable** or **Experimental**; this selects a separate dedicated-server app, while **Steam branch** remains a separate branch within that app (default `public`). Enter a **New installation folder** that does not exist yet (outside Foxy's data folder), then choose **Review native installation**. Foxy uses the prepared session alias from **Native Steam sessions**, or an anonymous connection when **Use an anonymous Steam connection** is checked. The review lists the channel, build, depots for your platform with sizes, free space and whether the session is entitled; it downloads nothing. **Install reviewed build** asks for confirmation, checks Steam again, then shows download and verification progress with a Cancel button. Only a fully verified folder is published and bound to the instance as a managed installation; cancellation before publication removes the temporary folder and leaves the destination absent. If binding is cancelled or fails after publication, the complete folder remains available for explicit adoption. Completion can win a late cancellation once final binding begins. The CLI equivalent is `foxy server installation install plan <id> --directory <path> [--channel stable|experimental]`; the same optional flag is accepted by plan/apply for install, update and repair. Omit it on maintenance to keep the installed channel. See the [Server Admin Guide](Server-Admin-Guide.md#managed-installation-from-steam).

**Workshop items for servers** (Arma 3) downloads Steam Workshop items with the prepared native session. Paste item ids or links into **Workshop item ids or links** and choose **Review Workshop items**; the review shows for each item whether it will be downloaded, updated, is already current or cannot be downloaded, and whether the session may download Workshop content. **Acquire reviewed items** asks for confirmation, then downloads and verifies each item separately, with progress and Cancel. A verified item is pinned as the content profile `workshop-<id>`, which you then select in **Server content planning** like other local content. Failed or cancelled items change nothing, and earlier revisions are kept. **Refresh tracked Workshop items** lists pinned items; **Verify pinned revision** re-checks the files without changing them, and **Repair the pinned revision of tracked items** downloads the same revision again. CLI: `foxy server workshop`; see the [Server Admin Guide](Server-Admin-Guide.md#workshop-items-for-servers).

For a bound managed installation, **Check updates** compares its recorded channel and Steam branch/build/depot selection without downloading. **Validate installed files** checks the full local inventory offline and reports added, missing or damaged files. **Review update** and **Review repair** use the new installation folder above; both reacquire the complete reviewed build, then switch only this instance after verification. The UI keeps the installed channel. CLI plan/apply can select a different channel with `--channel`; omitting it on maintenance retains the installed channel. Switching channel does not change the Steam branch. Repair can select a newer build, as shown in the review. The old installation, unknown files and peers remain intact. Stop all consumers of the old installation through their owners first; live or unresolved consumers and pending recovery block maintenance. No engine restarts automatically. Runtime compatibility is separate from installation: the exact tested Reforger runtime remains `1.9.0.37` on Windows or Linux x64. Retry by reviewing again. Cancellation waits for cleanup, and a complete published folder remains available if binding fails. See [maintenance commands](Server-Admin-Guide.md#managed-installation-maintenance).

Unfinished installation maintenance remains blocked after its owner exits. Restarting Foxy or seeing an empty consumer inventory does not clear it. Use the reviewed **Deployment recovery** controls below to inspect and resolve only the exact retained transaction outcome; there is no clear/force shortcut.

After **Review deployment preflight**, **Recovery and admission review** shows pending or unreadable maintenance, receipt history and native layout, stopped-owner, trust and handoff requirements. Expand **Recovery evidence** to inspect selectable fingerprints and local metadata matches. Foreign evidence is labeled separately, and long history is explicitly truncated. This diagnostic report does not verify archive contents or process liveness. The separate Deployment activation panel verifies the runtime and offers fingerprint-bound recovery. The CLI's `server installation consumers` output includes the same `recovery_inspection` report.

## Game Space Settings

Open Game space settings from the gear icon at the top of the sidebar. The tabs that appear depend on the game:

- **Game tab** (named after the game) - the game space name, the game directory with **Auto-detect**, and the settings for that game. For Arma 3 these are **TeamSpeak 3 Directory**, **Arma 3 Profiles Directory**, **Auto apply repo.json launch parameters**, **Auto apply repo.json DLC content**, **Warn before launching editor with external addons**, **Show Editor Missions list**, **Show Servers list**, **Check server addons before joining**, **Check TeamSpeak is running before joining**, and **Check Steam is running before launching**. A Generic game adds the executable, launch arguments, mods manifest, and Steam App ID. Repositories inherit these toggles unless they override them.
- **Profiles** - Arma 3 player profiles (see [Profiles](#profiles)).
- **Steam Workshop** - see [Steam Workshop](#steam-workshop).
- **Additional search folders** - folders where Foxy discovers external addons. Click **Add new folder**, give it an optional **Alias**, and use **X** to unregister it (the folder on disk is not deleted).
- **TS3 Plugin** - see [TS3 Plugins](#ts3-plugins).

You can open the settings of a game space that is not open. Changes are saved to that game space and take effect when you open it. Profiles, Steam Workshop, and TS3 Plugin need the game space to be open.

---

## Scheduling

The **Scheduling** tab in Settings runs rechecks and update downloads at a chosen time.

If you edit, disable, or delete a job while its run is active, Foxy asks whether the change applies to future runs only or should also stop the current run and its close or shutdown action.

- Jobs can run once or on recurring weekdays, for a single repository, a repository space, or a custom selection of repositories.
- Each job can be enabled, disabled, edited, deleted, or started right away with **Run now**.
- A job can close Foxy or shut down the PC when it finishes, optionally only if everything succeeded. Shutdown starts a 60-second countdown that you can cancel. A repository the job could not start, for example one that was removed or moved to another folder, counts as not succeeded, and the countdown waits while another check or download is still running.
- If Foxy detects new gameplay during the countdown, it asks for confirmation again. It never closes a game automatically; if game detection is unavailable, Foxy says so rather than treating that as proof no game is running.
- Close and shutdown actions wait for jobs that are already due. If those jobs finish with different actions, **Scheduled actions conflict** asks you to choose one for the batch or **Cancel all post-actions**.
- Jobs only run while Foxy is open, and they belong to the game space they were created in.
- A job that falls due while a check, update, direct download, database wipe, or another job is running waits, and the Scheduling tab shows it as due. It starts as soon as that work finishes, however long it takes.
- A job is recorded as **missed** when its time passed more than 10 minutes before Foxy could start it because Foxy was closed or the computer was asleep. A missed job does not run late, so a "download then shut down" job never fires hours afterwards. The log names the reason.
- A recurring job whose time is skipped or repeated by a daylight-saving change still runs once.

---

## Benchmarks

Benchmarks record how a recheck, update, or redownload performed on your computer, so you can compare runs over time or attach them when you report a performance problem. They are stored per game space, together with their metrics, charts, and the matching slice of the log.

### Recording a benchmark

1. Open **Settings > Benchmarks** and turn on **Enable benchmarks**. Extended diagnostics logging stays on while benchmarks are enabled, so the log files grow faster.
2. Start a recheck, update, or redownload yourself.
3. When it finishes, Foxy asks whether to save the run. Choose **Save benchmark** or **Discard**.

### Reviewing benchmarks

- The Benchmarks tab lists your saved runs. Use **Search benchmarks**, the action, outcome, and repository filters, and the sort order to find a run.
- Open a benchmark to see stage durations, files checked, download sizes and speeds, patch savings, peak memory, average CPU, the power source and power plan, and charts for CPU, memory, disk writes, and transfer rates.
- **Speed of light** shows how close each operation ran to its reference, such as a bound, the run's own peak, or a nominal device rate. Cancelled or failed runs are excluded from best-case comparison.
- **Add notes about this run** and **Save notes** let you remember what was different, for example another disk, network, or hashing profile.
- Mark runs as **Favourite**, hide them with **Hide benchmark**, or delete them with **Remove benchmark**. **Show hidden** brings hidden runs back.

### Comparing and sharing

- Select two benchmarks and choose **Compare selected** to see them side by side. The older run is A by default; **Oldest as A** controls that, and **Swap A and B** exchanges the sides.
- Comparisons use blue for A and amber orange for B throughout the charts, badges, and bars. A has solid lines and circle markers; B has dashed lines and diamond markers. Comparison lines have no area fills, and download and disk-write rates appear in separate charts.
- **Export benchmark to ZIP** packages a benchmark with its charts and log slice for support. The file is named after the Foxy version, start time, and operation. **Open benchmarks folder** shows the stored files.
- The game space overview lists your recent benchmarks; **Open benchmarks** jumps to the tab.

---

## Backup Manager

The **Backup Manager** tab manages stored addon backups. Backups are created automatically before updates (if enabled) or manually from the addon context menu in Repository Settings.

### Viewing backups

The Backup Manager shows the total number of backups, unique addons tracked, total storage used, and the backup root directory. A **Filter** field searches by addon name, hash, or folder name. Backups are grouped by addon, and each entry shows its folder name, creation date, content hash, and size.

### Managing backups

- **Refresh** rescans the backup directory.
- **Open folder** opens the backup root directory.
- **Run cleanup now** applies the retention rules.
- **Delete backup** removes one backup; **Delete all backups** removes all backups for one addon.

Cleanup previews the exact backups it will remove. If the selected rules would delete the final recovery copy for an origin, Foxy asks for a separate confirmation before removing those copies. Restores prefer backups recorded for the selected repository installation; backups from another or unknown origin require you to review the source and destination first.

### Retention rules

- **Keep latest backups per addon** - how many recent backups to keep per addon (0 = unlimited).
- **Delete backups older than N days** - remove backups older than the given age.

Both rules apply when you click **Run cleanup now**; they do not run on their own.

### Restoring backups

Go to **Repository Settings > Addons** (or Optional Addons), right-click the addon, and choose **Restore addon backup**. Restoring happens there because Foxy needs to know the target addon path.

---

## Direct Download

The **Direct download** tab downloads repositories, addons, or individual files from a URL without syncing them into Foxy's database.

1. Go to **Settings > Direct download** and click **Direct download**.
2. Enter the **Download URL**.
3. Set the **Destination folder** (it defaults to the Temporary Directory, then the Foxy config directory).
4. Keep **Use global speed limit**, or uncheck it to set a custom limit or **Unlimited**.
5. Start the download.

The tab then shows the status, source URL, destination, and file progress. **Display update view** opens the full per-file progress view. Direct downloads get the same free-space and drive checks as repository updates. Existing destination files are previewed before replacement; approve replacement explicitly. Replacements are staged so a failed or cancelled transfer keeps the previous complete file. Direct downloads cannot replace files owned by a managed repository.

---

## Cleanup

The **Cleanup** tab lists addons that no repository uses any more, such as leftovers from removed repositories. Filter the list and click **X** next to an addon to remove it. Foxy previews the exact deletion set and asks separately before removing the final backup copy.

---

## Customization

The **Customization** tab personalizes the interface without touching repository data.

- **Themes** - apply a built-in preset, save the current look as a named theme, load or delete saved themes, and **Import theme...** / **Export theme...** to share a theme file.
- **UI scale** - make the whole interface larger or smaller.
- **Font sizes** - adjust sizes per view (main, settings, repository, update, repository settings, help, about). **Reset font sizes** restores the defaults.
- **Palette Colors** - adjust accent, backgrounds, text, log, success, and action colors. **Reset colors** restores the defaults.

---

## TS3 Plugins

The **TS3 Plugin** tab in Game space settings (Arma 3) manages TeamSpeak 3 plugin files found in your repository addons.

- Foxy scans your repository addon folders for `.ts3_plugin` files. Each plugin card shows the addon it belongs to, its file path, and its status: **Up to date**, **Update available**, or **Not installed**.
- **Install** (or **Reinstall**) opens the plugin with TeamSpeak 3. TeamSpeak must be closed first; while it runs, a warning appears and the install buttons are disabled.
- **Recheck** rescans for plugins.
- When a sync changes a plugin file, a banner on the repository offers to install the update.

---

## Swifty Migration

If you are switching from Swifty, the **Swifty Migration** wizard imports your existing repositories without changing your Swifty data. It opens automatically on first launch when Swifty data is found, and from **Settings > Application > Migrate from Swifty**.

The wizard:
1. **Scans** your Swifty installation for repositories, their names, addresses, mod folders, launch parameters, and Creator DLC selections.
2. **Detects server settings** - if your repositories point to a server that also hosts a Foxy update manifest or repository space, it fills in those URLs. You can edit them before importing.
3. **Detects global settings** such as the Arma 3 and temporary directories, and offers to apply them when Foxy's are empty.
4. **Lists** all detected repositories with checkboxes (**Select all** / **Deselect all**).
5. **Imports** the selection, including launch parameters, autocheck settings, and repository space bindings.

If a legacy setup has several entries from the same source, Foxy can migrate them as separate profile variants. After importing, Foxy fetches remote metadata for each repository automatically.

---

## Keyboard Navigation

| Key | Action |
|-----|--------|
| **F1** | Open Help from any screen |
| **F2** | Open or close Settings |
| **F3** | Show or hide the activity log |
| **F4** | Open memory diagnostics (when its footer icon is enabled) |
| **Tab** / **Shift+Tab** | Move focus between controls |
| **Enter** | Activate the focused control, open Repository Settings for the selected repository, or open the selected repository space |
| **Arrow Up** / **Arrow Down** | Move through repository lists, addon lists, server drafts, and other vertical lists |
| **Arrow Left** / **Arrow Right** | Move between server cards and option groups |
| **Page Up** / **Page Down** | Scroll long forms such as Server instances |
| **Escape** | Close dialogs, confirmation prompts, Help, Settings, and other overlay panels |

List navigation pauses while a dialog is open or a filter field has focus. When a startup prompt is open, **Enter** confirms its primary action. Repeated clicks on Launch, Update, and other long-running actions are ignored while the action is starting or running.

---

## Troubleshooting

### My repositories are missing

Check which game space is open at the top of the sidebar. Each game space has its own repository list.

### Another Foxy is using this configuration

Only one operational Foxy window or command can use a config directory at a time, even when they target different game spaces. If Foxy reports that it is already running for this configuration, or that another process is using the game space's database, close the other Foxy window or command first. `foxy version`, `foxy server context`, `foxy server inspect-addons`, and read-only `foxy server` inspections and dry runs can run alongside it.

If database initialization fails without reporting corruption, Foxy stops and preserves the database instead of replacing it. Check the log for the cause, resolve file access or storage problems, and try again.

If Foxy reports corruption but cannot make the usual database backup, it asks before discarding that database and rebuilding. This choice loses cached repository metadata, not downloaded mods or JSON configuration.

If Foxy cannot verify exclusive database ownership, it refuses to continue. Check that the config directory is accessible and its filesystem supports file locking, then restart Foxy. CLI commands return operation failure (`4`) for this condition and database busy (`6`) for another active owner. When switching spaces, Foxy stops the filesystem watcher and checks that database users have finished before releasing ownership. If tasks still hold the database, wait for them to finish and retry the switch.

### Foxy asks to wipe and rebuild the database

After an update, the stored database may have been made by an incompatible version. Rebuilding keeps your downloaded mods on disk, and Foxy rechecks your repositories afterward. Files Foxy already verified and that have not changed are restored from its verified-hash record instead of being read again, unless you turned off **Skip unchanged files after a database reset**.

Foxy checks the database itself, including leftover constraints from older versions. Updating a healthy database from 1.2.0 or 1.2.1 to the current version does not require another rebuild. If an earlier required rebuild was skipped and the database is still incompatible, Foxy asks for it again.

You can dismiss the startup warning and keep using Foxy, including **Launch** and **Join**. Postponing does not remove the rebuild requirement: mod checks, updates, and background startup scans stay blocked until rebuilding succeeds. Each Launch or Join gives you another reminder after the other launch warnings, with an option to continue without wiping for that action. A failed rebuild keeps the requirement in place. Command-line mod checks and updates are blocked too, while command-line game launches remain available. `foxy --wipe-db --yes` rebuilds the database from the command line.

### A settings or repository file could not be read

If `repositories.json`, `repository_spaces.json`, `repository_visual_folders.json`, or a settings file exists but cannot be read, for example after a manual edit, Foxy keeps a copy next to it named `<file>.unreadable` and tells you so. If that copy succeeded, the first save asks before replacing the unreadable file with what Foxy could load. If preserving the copy failed, writes to that file remain blocked until you recover it. While `repository_spaces.json` cannot be read, Foxy keeps the repositories' space memberships instead of removing them.

### Storage check notice

At startup Foxy checks the drives behind its paths and repositories. It warns about risky setups (a FAT32 or exFAT drive, a network share, a RAM disk, a read-only drive, or paths too long for Windows) and refuses to download where files cannot be stored safely, for example a file over 4 GiB on FAT32. Move the folder to a local NTFS drive, or follow the notes in the notice.

### Not enough free space

If an update does not fit on the drive, Foxy shows the update size, the free space, and how much is missing. Free up space or move the repository, then start the update again.

### Legacy Protocol (MD5) warning

A yellow **Legacy Protocol (MD5)** banner means the server still uses the older Swifty/MD5 protocol. Foxy works fine with it, but BLAKE3 (FoxyMode) is much faster. Ask your server administrator about migrating; hybrid mode lets a server support Foxy and Swifty clients at the same time.

### Interrupted or failed updates

1. Run **Quick local check** (book icon) to detect local file drift.
2. Run **Refresh** (refresh icon) to fetch fresh metadata.
3. If the problem persists, use **Recheck repository integrity** in Repository Settings > Configuration.
4. As a last resort, use **Wipe repository database entries**, then refresh again.

If downloads fail repeatedly, check your connection, open the repository URL in a browser, and read the activity log for the specific error.

If Foxy pauses with a layout or path-casing warning, compare the listed files with the expected addon folder layout. The warning lists files whose names and sizes match the manifest at a different location.

If a queued file is missing on the server (HTTP 404 or 410), Foxy stops the update and rolls back that attempt. Retry **Update** once: Foxy refreshes the server's file lists and rebuilds the plan, even when the server's repository checksum has not changed. Files that were already verified and left untouched keep their saved checksums. If the fresh plan still requests missing files, use **Recheck repository integrity** and send the log ZIP to the repository maintainer; the published files and manifests may disagree.

### Force redownload

If a repository stays in a bad state, use **Force redownload repository** in Repository Settings > Configuration. It asks for confirmation, checks that the server can be reached, then removes local files and downloads everything again.

### Steam Workshop tab missing or empty

Open that game space first and make sure it has a Steam App ID in Game space settings.

### External addons not detected

Check the additional search folders in Game space settings, and turn on **Include Steam Addons** if you use Workshop content.

### Launch fails or the wrong addons load

Check the selected profile in Repository Settings, the addon paths, and the Creator DLC toggles. If Foxy rejects a profile path, check whether it is inside OneDrive or contains characters that are unsafe for file handling.

### Foxy does not start, or starts with Glow

If Foxy crashes inside the graphics driver during startup, the next launch automatically tries a safer graphics setup, and if that also fails it switches the renderer to Glow and shows a notice explaining why. Keep the renderer on **Auto** unless you have a reason to force WGPU.

Overlays such as NVIDIA GeForce Experience or NVIDIA App, Discord, Steam, Bandicam, OBS, and Xbox Game Bar can attach to Foxy and cause pop-ups or rendering problems. Foxy is a desktop app, not a game, so you can exclude it from these overlays without losing anything. If the logs mention Vulkan layers such as `VK_LAYER_bandicam_helper`, update or disable that tool and restart Foxy. The in-app Help has per-tool steps under **Third-party overlays**.

### Slow checks or updates

Turn on **Enable benchmarks** in Settings > Benchmarks, repeat the action, save the benchmark, and share it with **Export benchmark to ZIP**.

### Activity log and log files

Open the activity log from the bottom-right footer button to see current work, recent core events, and errors. Use **Export logs to ZIP** immediately to its left to save diagnostic logs for support. The same export button is available in the activity log, Settings > Application, startup troubleshooting notices, failed repository checks and database wipes, bulk runs with failures, and error dialogs. You can also use **Open log folder** in Settings > Application. Log files older than 90 days are removed automatically, and Foxy keeps up to 16 recent log files.

If an update offers to remove files that belong to a mod, do not start it. Export logs after its check finishes. The log includes relative filename samples. When an update plan has been prepared, `cleanup_plan.json` also includes its full cleanup file list. Exporting uses the cached plan and does not scan or remove repository files.

---

### Arma administration

In Server mode, **Arma administration** provides player, ban and deployed-mission queries, announcements, GUID-checked moderation, lock/unlock and mission controls. **Review command** captures the current owner and run; confirmation focuses **Cancel** and supports Tab/Shift+Tab/Enter with visible focus. A reply alone does not prove the requested effect completed. Mission controls select only deployed content and do not restart the server process.

Arma scheduled jobs may announce before restart or rotate a deployed mission. Reforger jobs can reload the current scenario in the same process. Cancelling an Arma announcement delay keeps the current server running. Stop drains managed headless clients before the recorded RCon shutdown and waits for cleanup. Both games support scheduled backup jobs with stopped consistency by default or explicit live capture; Arma `--require-backup` policies apply to rotation/restart. Only unattended installation update jobs remain blocked. See [Arma administration and maintenance](Server-Admin-Guide.md#arma-administration-and-maintenance) and [Reforger server administration](Server-Reforger-Administration.md) for CLI equivalents and outcome semantics.

## CLI Usage

Foxy includes a full command-line interface in the same binary (`Foxy.exe` on Windows, `foxy` below). It uses the same config directory and game spaces as the desktop app, and works on the active game space.

### Common commands

| Command | Description |
|---------|-------------|
| `foxy version` | Print the Foxy version, build kind, and source commit |
| `foxy server context [--game-space <id>]` | Inspect an existing game space's server-mode context without writing or opening a database |
| `foxy server supervise --game-space <id>` | Host one foreground owner until shutdown; no game starts merely from supervision and Turso stays closed |
| `foxy server owner --game-space <id> --json` | Authenticate and inspect its exact scope without opening Turso |
| `foxy server capabilities [--game-space <id>]` | Show implemented draft operations and server-operation gates |
| `foxy server instance list\|show\|add\|clone\|rename\|replace\|validate\|remove [--game-space <id>]` | Manage typed Arma 3/Reforger drafts; saves require exclusive ownership, edits require current revisions |
| `foxy server instance start-plan\|start\|status\|stop\|restart <id> [--game-space <id>]` | Review/control an exact activated native Arma or Reforger runtime through an existing foreground owner; actual effects require reviewed generations and `--yes` |
| `foxy server installation list\|inspect [--game-space <id>]` | List adopted records or inspect an existing directory with `--directory` |
| `foxy server installation consumers <installation-id> [--game-space <id>]` | Inspect registered consumers; liveness and maintenance authorization remain unverified |
| `foxy server instance adopt\|bind\|preflight [--game-space <id>]` | Bind an installation with a revision check or inspect deployment blockers without writing |
| `foxy server instance render <id> [--game-space <id>]` | Preview rendered configuration without writing |
| `foxy server configuration plan\|list\|commit\|verify\|rollback [--game-space <id>]` | Manage configuration-only snapshots; commit needs reviewed tokens and rollback needs `--yes` |
| `foxy server content list\|add-folder\|add-profile [--game-space <id>]` | Register source intent; writes require exclusive space ownership, dry runs write nothing |
| `foxy server content plan <instance-id> --bindings <file> [--game-space <id>]` | Preview ordered profile roles and source/destination paths without acquiring or applying content |
| `foxy server content bindings show\|plan\|save <instance-id> [--game-space <id>]` | Inspect/review/save instance-owned content intent; saving requires the reviewed plan fingerprint and exclusive space ownership |
| `foxy server content stage plan\|apply\|verify\|list <instance-id> [--game-space <id>]` | Hash saved local content, retain an unselected stage, verify its integrity, or list stage IDs without verifying them |
| `foxy server deploy plan <id> [--stage ID] [--expected-revision N] [--expected-configuration-generation N] [--game-space ID]` | Review the persisted active configuration with one explicitly selected retained content stage; the report is read-only and has no apply authority |
| `foxy server deploy select-plan <id> <record-id> --expected-deployment-generation N [--game-space ID]` | Review selecting an indexed offline record and verify its referenced archives without changing state |
| `foxy server deploy select <id> <record-id> --expected-deployment-generation N --expected-plan-fingerprint FP [--game-space ID] [--yes]` | Select the reviewed offline record; every non-dry-run invocation requires `--yes` |
| `foxy server deploy prepare\|commit\|list\|verify ...` / `runtime ...` / `pins\|pin\|unpin` / `reconcile ...` | Prepare, commit, copy, pin, verify, or safely reclaim offline deployment records and preparations |
| `foxy server deploy run status\|plan\|apply <id> ...` | Compare the saved server with its active deployment, or review and deploy it in one operation without starting it; apply requires the review fingerprint and `--yes` except dry-run |
| `foxy server deploy activation plan|apply|status|recovery-plan|resolve ...` | Review and activate an exact native Arma or Reforger runtime or review/resolve its transaction; apply/resolve require the fingerprint and `--yes` except dry-run |
| `foxy server steam status\|login\|resume\|anonymous\|forget [--game-space <id>]` | Manage protected per-space native Steam sessions |
| `foxy server installation install\|update\|repair\|check\|validate ...` / `foxy server workshop ...` | Install, check, validate, update or repair dedicated installations and acquire/verify Arma 3 Workshop items natively |
| `foxy server headless ...` / `maintenance ...` / `backup ...` / `restore ...` / `session ...` | Configure headless clients, maintenance schedules, server backups, save/profile restores and Reforger session intent |
| `foxy server rcon ...` / `admin ...` / `reforger-admin ...` / `keys audit ...` | Configure or run RCon, typed Arma/Reforger administration, and public `.bikey` key trust audits |
| `foxy server publish plan\|apply\|verify ...` / `service export ...` | Publish reviewed player content repositories/exports and export systemd or Task Scheduler owner definitions |
| `foxy server inspect-addons ...` | Query a live Arma 3 server for its reported addon list without opening the database |
| `foxy settings show` / `set` / `reset` | Inspect or change settings |
| `foxy repo list` | List repositories |
| `foxy repo add --address <url> --path <path>` | Add a repository |
| `foxy repo sync --repo-name "Name" --mode remote-refresh` | Refresh a repository |
| `foxy sync --repo-name "Name" --mode quick-check --json` | Check local files; `diff` also lists the extra files a download would remove (`change_kind` is `deleted`) |
| `foxy sync --repo-name "Name" --mode download` | Download pending updates and remove extra files from addon folders (`sync` is short for `repo sync`) |
| `foxy sync --repo-name "Name" --mode download --approve-linked-targets` | Approve the listed junctions or symlinks for this download |
| `foxy sync --repo-name "Name" --mode download --approve-storage-change` | Approve the listed storage-device changes for this download |
| `foxy repo force-redownload --repo-name "Name" --yes` | Remove local files and download everything again |
| `foxy addon list --repo-name "Name"` | List addons for a repository |
| `foxy addon set --repo-name "Name" --addon "@addon" --enabled true` | Enable or disable one addon (`--enabled false` disables it) |
| `foxy profile list --repo-name "Name"` | List launch profiles |
| `foxy profile select --repo-name "Name" --profile "Profile"` | Switch the active profile |
| `foxy space list` | List repository spaces |
| `foxy space sync --space-id <id> --recheck-all` | Recheck every repository in a repository space |
| `foxy game list` / `use <id>` / `create <name> --game <game>` / `remove <id>` | Manage game spaces; removal with private payloads requires `--preserve-payloads` or `--discard-payloads` |
| `foxy game launch --execute` | Launch Total War: WARHAMMER III or a Generic game with its Steam Workshop mods, without a repository |
| `foxy game reforger ...` | Manage Arma Reforger Workshop addons by GUID |
| `foxy workshop ...` | Add, import, enable, order, freeze, share, remove locally, or explicitly unsubscribe from Steam |
| `foxy config export <file>` / `import <file>` | Export or import a `.foxypack` config pack |
| `foxy config extra-file ...` | Manage extra files |
| `foxy direct-download --address <url>` | Download content by URL without a database sync; replacement requires `--overwrite --yes` |
| `foxy launch --repo-name "Name" --execute` | Launch the game with a repository and profile |
| `foxy ui` | Start the desktop app from a terminal |

Run `foxy --help` to list every command, and add `--help` after any command to see its options.

`server deploy plan` reads the saved active configuration selection, not a revision highlighted while browsing configuration history. Supply `--stage ID` to review that exact retained content archive. Omitting `--stage` produces a completed report with a missing-content blocker; Foxy never guesses the latest stage. The deterministic review fingerprint identifies the report but cannot be used to apply or activate anything. Configuration integrity, whether it still matches the saved draft, stage integrity, and whether its bindings match current saved intent are reported separately. A completed report exits `0` even when blocked. Stale expected revision or configuration generation exits `2`, a missing instance exits `3`, and corrupt catalog/configuration-selection/binding-store state or other storage failures exit `4`. A corrupt selected archive is represented as a completed integrity blocker. The command is read-only and may run beside an owner of the game-space database; `--dry-run` is the same plan, and `--wipe-db` is refused. It does not open or claim the database, initialize logs, write files, access the network, or rehash the adopted executable.

### Save an offline deployment record

On supported native Windows/Linux builds, the **Deployment records** panel can prepare a record from a clean saved instance, its persisted active configuration, and an explicitly selected retained stage. It never chooses the newest stage automatically. The report shows its manifest, record ID, fingerprint, expected offline-selection generation, and readiness blockers. Saving consumes that exact reviewed plan. The saved record updates only an offline selection; it does not activate, copy, deploy, or launch the server. Runtime/provider/engine readiness remains false.

The CLI offers the same core operation:

```text
foxy server deploy prepare <instance-id> --stage <stage-id> --expected-revision <n> --expected-configuration-generation <n> --expected-deployment-generation <n> --game-space arma3 --json
foxy server deploy commit <instance-id> --stage <stage-id> --expected-revision <n> --expected-configuration-generation <n> --expected-deployment-generation <n> --expected-plan-fingerprint <fingerprint> --game-space arma3 --json
foxy server deploy list <instance-id> --game-space arma3 --json
foxy server deploy verify <instance-id> <record-id> --game-space arma3 --json
```

`--stage` is an exact retained stage ID. The configuration is the saved active selection, not a history row merely highlighted in the editor. Expected revision and configuration generation guard those saved inputs; expected deployment generation guards the offline selection state. `prepare` returns a deterministic fingerprint. `commit` recomputes the plan and requires the same fingerprint before writing. `--dry-run server deploy commit ...` performs that comparison but creates no claim or files. `list` is only an identifier inventory; `verify` independently checks the retained record and referenced configuration/content archives, so later source or current-selection changes do not invalidate an intact record.

Records live under `server/instances/<id>/deployments/records/<record-id>/manifest.json`; `server/instances/<id>/deployments/state.json` stores the offline selection generation and record IDs. The manifest pins existing immutable configuration and content archives by ID and fingerprint; it does not copy their bytes, and no garbage collection is performed. Only actual commit takes an exclusive game-space claim. Prepare, list, verify, and commit dry-run do not open Turso and may run beside the database owner. Server commands reject `--wipe-db`. Cancellation is cooperative and waits for owned temporary cleanup; an interrupted commit may leave a complete unselected archive, and unknown entries are preserved. Busy exits `6`; stale or invalid input exits `2`, missing instance/record exits `3`, and storage failures exit `4`. A completed review can contain blockers and still be a valid report; a corrupt selected archive is a blocker, while corrupt catalog or selection state is a storage error.

### Prepare an offline copy of a selected deployment record

On supported native Windows/Linux builds, the **Offline deployment preparation** panel can copy the currently selected indexed record into a separate immutable prepared generation. It works from the loaded record selection and generation, including while the editor has unsaved changes. Review the record ID, expected generation, fingerprint, preparation ID, destination, configuration/content layout, file count and byte total, then choose **Build reviewed preparation**. Refresh lists candidate generations but does not verify them; select a specific ID and choose **Verify selected generation** to check its manifest and bytes.

The CLI follows the same contract:

```text
foxy server deploy runtime plan <instance-id> --expected-deployment-generation <n> --game-space arma3 --json
foxy server deploy runtime build <instance-id> --expected-deployment-generation <n> --expected-plan-fingerprint <fingerprint> --game-space arma3 --json
foxy server deploy runtime list <instance-id> --game-space arma3 --json
foxy server deploy runtime verify <instance-id> <preparation-id> --game-space arma3 --json
```

The generation is the offline selected-record generation, and Build must use the exact fingerprint returned by Plan. The copy includes the full pinned configuration archive and content stage under `server/instances/<id>/deployments/prepared/prepared_<hash>/`, with `configuration/`, `content/` and a root `manifest.json`. It is not an accepted engine runtime layout. Plan, List, Verify and Build `--dry-run` do not claim or write; a real Build claims the captured game space without opening Turso. `--yes` is not required. The operation never changes record selection, active deployment, runtime files or process state, and does not install, activate, acquire a lease, or clean up other generations. Verification is self-contained after the original archives are removed, provided the current context and instance still exist. Busy exits `6`; stale/invalid input exits `2`, missing instance/preparation exits `3`, and corrupt/future data or storage errors exit `4`. Windows and WSL native activation acceptance exercised this local-copy path, without establishing broad platform release support.

### Review and deploy a server

**Deployment > Review and deploy** copies the saved settings, missions and addons into a private server folder and makes that copy active. Your dedicated server installation and addon folders are not changed.

1. Save your changes and choose **Review deployment**.
2. Resolve every listed problem. Each one has a button that opens the right page.
3. Check what changed, the missions or scenario, the addons, and the size of the copy. Foxy keeps three copies of the content for each deployment.
4. Choose **Deploy**. Select **Start the server after deploying** first if you want both.

The running step is shown while Foxy works, and you can cancel. If a deployment fails or is cancelled before activation, the previous deployment stays active. If the result of the activation could not be confirmed, Foxy asks you to review its recovery before you deploy again. If anything changed after your review, Foxy stops and asks for a new review.

Addons that must be downloaded are not fetched by this step. Download them under **Server content** first. Deployment needs a dedicated server build that Foxy has been tested with.

The same operation is available in a terminal: see [One reviewed deployment](Server-Admin-Guide.md#one-reviewed-deployment). The pages below run each step separately.

### Activate a reviewed native deployment

The **Native deployment activation** panel supports adopted installations matching the exact tested Arma `2.22.154089` or Reforger `1.9.0.37` executable/layout on Windows or Linux x64. Refresh activation status, select a prepared generation, then choose **Plan activation**. Review the preparation ID, offline-selection and activation generations, runtime candidate, fingerprint and payload inventory before choosing **Activate reviewed deployment**. The operation makes a complete private runtime copy and updates the active reference. It does not modify the adopted installation or prepared source, and it does not start the engine.

For Arma, the fixed boundary accepts the selected base engine payload, saved reviewed configuration, mission templates, required and server-only staged addon files, the tested base `a3` key and public keys you explicitly trust in the **Server signature keys** review. Optional addons stay recommendations and are not loaded. See [Arma server signing keys](Arma-Server-Keys.md). Reforger requires explicit IPv4/game/A2S endpoints and a saved scenario. The **Reforger addon revisions** panel reviews isolated native acquisition and retains exact addon versions and dependencies. Save the draft and current empty repository bindings, review the acquisition, then confirm it. Refresh the selected lock to inspect desired latest intent, realized pins and any optional omissions. Stage and review that set before activation. A degraded lock keeps missing optional intent; the runtime excludes those rows and pins every realized version. See [Reforger addon revisions](Server-Admin-Guide.md#reforger-addon-revisions) for the matching CLI workflow.

The Server page and `server configuration import-reforger` / `export-reforger` keep typed fields and unknown server.json values, and a scenario listing can be stored from an engine log. A resource name, including one that appears in a listing, does not prove the scenario file exists. Both games keep mutable per-instance profile/config/cache/runtime state separately from the immutable runtime. Use the separate foreground lifecycle workflow for Start/Status/Stop/Restart; process ownership does not establish scenario readiness or saved-game durability. See [Reforger native lifecycle](Server-Admin-Guide.md#reforger-native-adoption-and-foreground-lifecycle) for the tested scope and private paths.

The **Deployment recovery** controls show a read-only fingerprint-bound review of retained transaction evidence. Resolve only the displayed expected outcome. If an operation response is uncertain, refresh status and review recovery before trying again. A timeout is not proof of failure, so do not submit a new activation request to repeat an uncertain operation. See [Native activation and recovery](Server-Admin-Guide.md#native-activation-and-recovery) for CLI flags and owner behavior.

To select an older saved record, choose its explicit ID from the refreshed inventory and use **Review offline record selection**. Foxy verifies that the ID is indexed and verifies both referenced archives, then shows the previous and proposed full IDs, selection generation and fingerprints in a confirmation dialog. Confirm changes only the offline record selection. It does not require a clean draft and preserves unsaved draft edits; current source, configuration and binding intent do not affect this historical archive review. Cancel drops the retained plan. If the selection index, target row, active space or expected token changes, the plan is rejected. Apply rechecks the exact raw state fingerprint and review token before updating only the existing state file. The state schema remains version 1; no archive is created, removed, copied or garbage-collected. A no-op selection leaves the generation unchanged. Every non-dry-run CLI `select` requires `--yes`, including a no-op; `--dry-run` exempts it and performs the same plan/fingerprint check without claiming or writing. `select-plan`, dry-run, list and verify are read-only and may run beside a busy database owner. Actual select claims only the captured space and does not open Turso. As elsewhere, `--wipe-db` is refused; invalid/stale/confirmation failures exit `2`, an unindexed record or missing instance exits `3`, storage/future-schema failures exit `4`, and database busy exits `6`.

`foxy workshop bundle import` previews selection differences and accepts `--mode merge` or `--mode match`. `foxy repo remove` and repository file deletion are scoped to the selected address and local folder, so another installation of the same address remains independent.

### Global flags

| Flag | Description |
|------|-------------|
| `--config-dir <path>` | Use a different config directory (also `FOXY_CONFIG_DIR`) |
| `--json` | Machine-readable JSON output |
| `--toon` | Machine-readable TOON output; implies `--json` behavior |
| `--quiet` | Less progress and informational output |
| `--no-progress` | No live progress updates (screen-reader friendly) |
| `--yes` | Confirm destructive operations |
| `--dry-run` | Preview a change without writing it |
| `--wipe-db` | Wipe and rebuild the whole local database after a schema upgrade; requires `--yes` |

### Repository selectors

Most repository commands accept either `--repo-name <name>` (case-insensitive) or `--repo-url <url>` (normalized with a trailing slash).

### Sync modes

`repo sync` and `sync` support:
- `remote-refresh` - fetch the latest remote metadata.
- `quick-check` - fast local content check.
- `recheck` - full recheck against remote data.
- `recheck-integrity` - full remote fetch and local hash recalculation.
- `download` - download pending updates.

### Exit codes

| Code | Meaning |
|------|---------|
| `0` | Success |
| `2` | Validation error |
| `3` | Not found |
| `4` | Operation failed |
| `5` | Partial success |
| `6` | Busy: another Foxy window or command is using this config directory or game space database |
