# 1.3.0

# 1.2.4
## Added
- Server admins can add an optional `description` for each repository when generating `repository_space.json` with `create-space`. Foxy shows descriptions in the **Available repositories** list, on repository pages, and in sidebar tooltips. The space filter also searches descriptions.
- The Arma 3 Eden Editor launch warning lets you choose which additional or external addons to load for that launch. The list has a visible scroll bar and a hint in every bundled language.
- The server CLI records its version and source commit in the `generatedBy` field of repository and repository-space manifests. It also keeps a history of successful publications and their checksums beside the output directory. Foxy logs the generator information alongside checksums when it fetches addon manifests.

## Changed
- The client CLI lists download destinations that need approval. For `repo sync --mode download` and `repo force-redownload`, use `--approve-linked-targets` to approve listed junctions and symlinks, and `--approve-storage-change` to approve listed storage-device changes. Completed syncs include `linked_targets` and any recovery or shared-file `notices` in their JSON output.
- On Windows without a pagefile, **Auto** memory pressure also checks how much memory Windows can still allocate. Foxy can reduce how many files it checks or downloads at once even when some RAM is still free. Windows logs show the commit limit and how much remains available.

## Fixed
- Foxy checks the current published file's identity before reusing a partial download. Files that fail verification are downloaded again in full, with a retry from the beginning if a single-stream repair loses its connection. If verification still fails after retries, Foxy restores previous files where possible and keeps the update pending.
- Foxy can recover from an interrupted update even if an addon folder was deleted. It keeps needed recovery backups and shows a localized notice when it redownloads files it could not restore. If a program holds a file open, Foxy leaves that removal pending and continues with the other approved removals.
- Updates rebuild incomplete download plans during the same run and can reuse verified parts of local files when the published version is larger. Local checks flag missing file lists for newly enabled addons so you can fetch them with **Refresh**.
- Confirmed missing files appear in update results. The integrity warning focuses on problems that prevent Foxy from reading files or saving verification results.
- Folder layout and path casing warnings now look for files with matching names and sizes at unexpected paths. Temporary download and lock files are ignored, so interrupted downloads can resume without a false layout warning.
- If a repository that shares files is unreachable, Foxy names it in a localized warning and checks against its last known checksums. Compatible files can update, and Foxy keeps files that the unreachable repository may still need. In a repository space, incompatible shared files or overlaps without a usable checksum still block the update.
- Arma 3 server joins give full addon names priority over abbreviations and shortened names, and distinguish compatibility addons from their base mods. If a required addon is missing from this installation, Foxy can suggest an installed copy from another repository.
- Arma 3 server joins read Creator DLC requirements more reliably. Foxy includes each addon folder once in the launch command, even if it is selected in both the repository and **External Addons**.
- The client CLI accepts `--enabled true` and `--enabled false` for `addon set` and `game reforger set`. The bare `--enabled` flag still enables the addon.

# 1.2.3
## Added
- Install or update Foxy with one command on Windows, Linux, and macOS. Running the command again updates your copy and keeps saved repositories, settings, and databases. The README and User Guide list every install option and how to remove Foxy.
- On a Windows server or virtual machine with only a basic or virtual display adapter, the install command adds CPU drawing next to Foxy so the window can open without a graphics driver. Drawing uses at most 4 processor threads, and the picture updates about 4 times a second.
- When joining a server requires enabling disabled local addons from the repository, the confirmation dialog now offers an option to save those newly enabled addons to your active profile before launching (checked by default when disabled required addons are listed).
- Server tool: `create` and `create-space` now accept `--no-mod-line-files` to skip checking and rewriting `modLineFiles` for a run, useful for test builds.
- Static direct-download links for the newest Foxy installer are now available on the install site (`https://yethesamartaka-foxy.github.io/Foxy/download/` for auto-detection, or `/download/windows/`, `/download/linux/`, `/download/linux-arm64/`, and `/download/macos/`).

## Changed
- Standalone Direct Downloads (in the desktop app and `foxy direct-download`) now use larger HTTP/2 flow-control windows for faster HTTPS transfers.
- After Foxy is updated or replaced with a different build (matching version, commit, build type, and binary BLAKE3 hash), saved repository check results and update plans from the previous build are discarded, and startup runs a fresh remote recheck for repositories that check on launch. The new results belong to the installed build. This is on by default and can be turned off in Application settings or with `foxy settings set --recheck-repositories-after-app-update false`.
- Server tool: `create-space --layout pool --clean` no longer requires `--yes` (`--yes` is still accepted, and `--clean --dry-run` still previews removals without writing).

## Fixed
- Newly added mods keep their published `enabled` default in existing saved profiles, and `foxy repo add` now reads `foxy_addons.json` for FoxyMode repositories so published `enabled` flags apply there too.
- Dismissing an addon context menu or popup by clicking an addon row no longer toggles that addon's enabled state.
- The update dialog no longer pushes its Update action button below the window when known local differences and the backup checkbox are displayed.
- Compatible updates in repository spaces and shared folders are no longer falsely blocked by outdated local file metadata; Foxy refreshes the affected sibling addon manifests before checking for shared-file conflicts.
- Files removed from a server's addon manifest remain listed as zero-byte deletions (including alongside addons with downloads) until removed in an approved update, without distorting download size estimates or deleting files still owned by another addon or repository.
- Startup and quick repository checks now detect missing files that were previously installed and later removed (such as when a server rolls an addon back to an earlier version), reporting them as additions with matching file counts and transfer estimates instead of hiding them behind stale database checksums until download preparation.
- Repositories sharing a folder now clean up obsolete files and complete remote checks without false cleanup prompts or failed refreshes; Foxy retries transient database snapshot conflicts automatically, re-verifies full mod state during integrity rechecks and forced redownloads with consistent addon-name matching across platforms, and stops promptly on cancellation right after checking the server.
- Server tool: `create-space --per-repo-keys` with `--additional-keys` now writes keys only into each repository's own `keys` folder instead of also creating the combined keys folder. Add `--collect-keys` to get the combined folder as well.
- Server tool: an explicit `modName` in `config.json` now overrides a wildcard match for the same source folder (for `enabled`, `clientSide`, or moving between `requiredMods` and `optionalMods`) instead of publishing a duplicate entry and leaving disabled mods in the server launch line. Other duplicate published mod names are rejected during `create` and `create-space` as well as `validate`.
- Server tool: collecting keys into output-managed folders (`<output>/keys` and `<output>/<folder>/keys`) now clears stale `.bikey` files from removed mods while keeping external `--keys-output` folders non-destructive, and `create-space --layout pool --clean` also removes stale repository symlinks when a shared mod is dropped from one repository.

# 1.2.2
## Added
- Repository updates show an estimated completion time that includes preparation, transfer and patching, verification, saving, and queued repository updates. Estimates learn from successful updates of each installation; unmeasured work, pauses, retries, and expired estimates stay explicit instead of showing zero remaining time. All new text is translated into every bundled language.
- Arma 3 profile backups in Game space settings > Profiles are enabled daily by default and keep the latest three versions per profile. Choose an interval in days or back up at each app start, create backups manually, restore missing or damaged profiles, export a ZIP, open the backup folder, or delete all profile backups. All new text is translated into every bundled language. Existing databases are preserved.
- Create blank repository in the Add repository dialog makes a local mod selection without a server. Combine installed mods from other repositories, additional search folders, and Steam Workshop through External Addons, save profiles, and launch as usual. Removing the collection keeps existing mod files. The new text is translated into all bundled languages.
- Periodic repository metadata checks run while Foxy is idle, with a configurable interval that defaults to 30 minutes. They find updates without starting downloads.
- Integrity rechecks can fall back to cached metadata when the server is unavailable, and repositories show the basis and time of their last checks. Empty publications keep installed files until a separate reviewed removal.
- Temporary update failures can now retry automatically while Foxy stays open, with a countdown and Cancel retry control. This is enabled by default and can be disabled in Application settings or with `foxy settings set --retry-failed-downloads false`. Bulk runs retry a temporary failure once before continuing with other repositories.
- Launch and Join can wait for an update that is replacing files the game needs. The queued launch can be cancelled, checks readiness again after the update succeeds, and does not launch after a failed or cancelled update.
- Addons, Optional Addons, and External Addons now have a default-off Filtered only checkbox. Turn it on to make Enable all and Disable all affect only addons matching the current filters.
- Right-click an addon to open its Steam Workshop or Arma Reforger Workshop page in your browser, including optional and external addons.
- Generic game spaces can now use repositories, including repositories that deliver the game itself. The game shows in its own Game section instead of the addon list, always stays up to date, and Launch starts it directly without any game directory or Steam setup. Updates to the game download only the changed parts of its files.
- Server tool: `new --game generic` writes a config for publishing a custom game, with a `gameBuild` setting that names the game folder and the executable to start. Its new `"chunking": "content"` setting lets players download only the changed parts of rebuilt executables and data archives instead of whole files. Existing repositories are generated exactly as before.
- CPU Threads in Application settings lets you choose how many processor threads Foxy uses for hashing, scanning, and checking. Auto keeps the current behavior and shows the detected thread count. A manual count stays within the detected threads while Safe limits is on; turn it off to enter any count up to 1024. The command line offers the same through `foxy settings set --cpu-threads`, `--cpu-threads-auto`, and `--cpu-safe-limits`, and saved benchmarks record the setting.
- CPU usage limit in Application settings caps how much of the computer's processor time Foxy's hashing, checking, and patching may use, so a game running alongside keeps headroom. It defaults to 90% of all processor threads; choose anything from 10% to 100%, or No limit. It works on Windows, Linux, and macOS, applies without restarting, and is also available through `foxy settings set --cpu-usage-limit` and `--cpu-usage-unlimited`. Saved benchmarks record it, and the log notes how long the limit paused work.
- Work priority and Low disk priority in Application settings let a running game take priority while Foxy checks or downloads on Windows. Choose Normal, Below normal, or Lowest processor priority, and optionally lower disk and memory priority. Foxy's interface and the programs it launches keep normal priority. The command line offers the same through `foxy settings set --work-priority` and `--low-disk-priority`.
- Storage type lets you override incorrect drive detection with SSD, HDD, or Removable drive for all drives. Memory pressure lets you override the measured memory level when planning checks and downloads. Both default to automatic detection, apply to the next check or download without restarting, and are also available through `foxy settings set --storage-type` and `--memory-pressure`.
- Progress frame rate in Application settings lets you keep the default 30 fps or choose 20, 10, or 5 fps to use less processor time while showing progress.
- Proxy settings let Foxy use the system proxy, connect directly, or use a manual HTTP or HTTPS proxy with an optional user name, password, and list of hosts to reach directly. The choice covers repositories, app updates, Steam Workshop details, images, and direct downloads, and is also available through `foxy settings set --proxy-mode` and the related proxy options. Passwords are masked in the interface and hidden from settings output, but stored as plain text in Foxy's settings file.
- Failed repository checks, failed database wipes, bulk rechecks or updates with failures, and dialogs that show an error now offer Export logs to ZIP next to the message, so you can share the logs with support without opening Settings. The ZIP also includes the last prepared cleanup file list to help diagnose updates with no download.
- Launch now asks before using live Workshop files when a frozen snapshot is missing, and reports whether the command was handed off without claiming the game or server connection succeeded. Failed preparation offers Retry, continue for this launch, or Cancel.
- Direct downloads preview destination collisions and support replacement only with `--overwrite --yes`. Workshop bundle import offers Merge and Match modes, and removing a game space can preserve its private mod and extra-file payloads.

## Changed
- Benchmark comparisons use consistent blue for A and orange for B, with solid and dashed lines and distinct markers. Download and disk-write rates have separate charts, and comparison graphs no longer use overlapping area fills.
- Reduced processor use when drawing repository status in the sidebar, especially with multiple repositories and large addon selections.
- Proxy changes during an update offer applying them to new work or restarting the accepted work after cancellation and recovery. Extra files now support ordered layers, review changed destination files before replacement, and restore the latest pre-attempt contents after a failed launch.
- Switching game spaces prepares the destination while keeping the current workspace available. Divergent legacy configurations stay preserved with a persistent review notice, and removed repository-space members offer keeping the local installation in the group or as standalone.
- Scheduled close and shutdown actions wait for jobs already due, resolve conflicting actions explicitly, and check gameplay again after saving. Recurring jobs handle skipped and repeated daylight-saving times once.
- Quick local checks stay offline and report incomplete metadata explicitly. Refresh also checks local drift, and updates revalidate selected files outside their prepared queue, including same-size edits.
- Checks retain completed stable file verification when cancelled, retry files that change during reading once, and offer controls for stalled reads. Unreadable files and unsaved results remain incomplete, with a guarded Retry save action where possible.
- Updating selected linked addon folders requires review of the resolved targets and affected installations. Unrelated Workshop links and other addons in a shared folder are excluded. Known local differences offer backup before replacement.
- Paused repository updates stay paused after closing and reopening Foxy. Resume checks the current update plan before downloading; scheduled and bulk updates respect the saved pause.
- Before joining, Foxy refreshes the server's addon requirements and local availability. Changed requirements keep compatible choices and ask for confirmation again.
- Updating shared files with conflicting versions is blocked within a repository space. For independently configured repositories sharing a folder, Foxy warns which other repositories will need updating and keeps their status accurate.
- When a repository server is unreachable, its page distinguishes cached local status from remote freshness and shows the last successful server check.
- Editing, disabling, or deleting a running scheduled job now asks whether to change future runs only or also stop the current run and its close or shutdown action.
- Progress bars show triangles only while work is running. Idle and paused bars use solid fills, and completed downloads turn solid green.
- Saved benchmarks now record work priority, low disk priority, and any forced memory pressure, with the settings shown in benchmark details and text exports.
- While Foxy's window is in the background it redraws at most 10 times per second, and once per second when minimized or in the tray, so showing progress uses less processor time while you play. The FPS counter no longer keeps a background window redrawing.
- A different Launch or Join request for an installation already waiting on an update asks whether to replace the queued action. Install and Restart waits for accepted work and saves to finish before handing off to the installer; a failed handoff keeps the verified installer available to retry.
- Workshop Remove now unregisters an item from the active space without silently unsubscribing from Steam or deleting shared Workshop files. Bundle Match disables unlisted selections while retaining their payloads, and importing a clipboard profile no longer switches the active profile.
- Scheduled shutdown asks for confirmation again if Foxy detects new gameplay during its countdown. When an addon changes between required and optional, profiles adopt the new published default selection while preserving overrides within an unchanged category.
- The Windows installer now matches Foxy, with the Foxy logo and colors, a Welcome page, and light and dark appearance that follows your Windows setting. Silent updates are unchanged.

## Fixed
- A second operational Foxy process now refuses the same configuration directory even when targeting a different game space. Recovery blocks only affected storage targets, while a changed device at the same path requires review before updates write to it.
- Same-folder repository presets keep readiness for their own addon selection. Closing after changing a selection saves it promptly and leaves it unchecked until checked again, respecting disabled startup checks.
- Partial settings saves retain the successfully saved half, report the unsaved half, and preserve valid unknown settings fields in their original files.
- Replacing a queued launch across installations keeps only the newly confirmed action. Failed final Join refreshes retain Retry and Cancel, and backup restoration explicitly resolves a waiting automatic update retry.
- Patch fallback and repeated transfers reset and label the affected attempt's progress instead of reusing stale counters. Refreshing all Workshop pins keeps the previous active selection if any snapshot or final save fails.
- Extra local files no longer trigger update prompts when managed files match. Checks preserve those files, including older signatures and keys, and repair the folder baseline so later checks stay fast. Saved cleanup-only notices are checked locally instead of restored as updates. Approved updates still protect shared and nested managed files and restore removed files if cancelled or failed.
- Metadata publication races get one fresh retry before an update can proceed. Failed full-file verification rolls back and allows one fresh attempt; persistent checksum disagreement cannot report success.
- Database startup errors caused by file access or an incompatible operation no longer silently replace existing database records. Foxy preserves the database and reports the failure instead. A corrupt database that cannot be backed up requires explicit confirmation before it is discarded and rebuilt.
- Repository space rechecks, quick local checks, and updates now follow the repository order you set in the sidebar instead of the server's order.
- Downloads now retry temporary connection failures and busy-server responses without restarting the whole file attempt. Interrupted transfers validate resumed byte ranges, and cancellation stops waiting for stalled server responses promptly. This reduces repeated failures partway through an update and keeps invalid resumed data from being accepted.
- Fixed updates reusing outdated file lists after server changes, including updates already pending at startup or awaiting confirmation, and after a database wipe. Foxy now refreshes changed and pending addon manifests, includes newly changed addons, and validates saved update plans against current server metadata. This prevents missing published files, deleting manually copied files, or repeatedly downloading the same files. Inconsistent server metadata and failed verification are reported instead of claiming success.
- Repositories that share an addon folder no longer keep reporting updates for files the server has removed or renamed. Recheck and Recheck all now clear obsolete file records, including leftovers from an interrupted rebuild, and checking several addons at once no longer silently leaves those records behind.
- With either automatic startup check enabled, saved updates are now confirmed against the server even when the repository checksum is unchanged or the quick local check cannot scan the repository yet. Outdated update lists are rebuilt or cleared instead of returning at every launch.
- An interrupted metadata refresh no longer makes the next check treat partially saved repository or addon data as current, which could hide newer updates.
- Servers that do not answer a startup check are now tried again one minute after startup checks finish, then every 15 minutes while still unreachable. Foxy keeps the local check result meanwhile and waits for ongoing checks or downloads to finish before retrying, so a server coming back online can be checked without restarting Foxy.
- Joining a server or launching the game no longer freezes Foxy, ignores clicks, or keeps opening and closing command windows while Foxy checks whether Steam and TeamSpeak are running, including while the server addon dialog is open. Detecting Steam and checking whether Arma 3 is running before managing profiles no longer open command windows either.
- Joining a server that is online but does not report its addon list no longer stops with "Operation cancelled". Foxy now explains that the addon check failed and offers Retry addon check, Join without addon check, or Cancel.
- Launch now shows an error naming the game when it cannot be started, instead of doing nothing or naming Arma 3 for every game.
- Updates no longer report success while a mod file is missing. A file deleted or replaced after a check is now noticed and repaired by the update, even when the server did not change its addon.
- Updating a repository no longer deletes the saved patch plans of repositories in other game spaces, which made their next update download whole files.
- Updating while the game is running now stops before downloading anything and names a file the game keeps open, instead of downloading everything and then rolling back with a generic error. If the game starts during an update, the update stops and restores the previous files.
- An update whose patch failed and fell back to a full download now restores the original file when it is later cancelled or fails, instead of deleting it.
- Managed update rollback restores the pre-update files even if another process edits a promoted target before cancellation settles; failed restoration remains unresolved recovery. `.foxypack` imports recover as a complete configuration and payload change, and failed preservation prevents removal of a game space.
- Backup restore now prefers the matching game-space and repository origin; cross-origin or unknown legacy restores require review. Cleanup previews the deletion set and requires separate confirmation before deleting a final recovery copy.
- Deleting a repository removes files only for that repository installation (its address and local path); a same-address installation in another folder keeps its files and records. Direct-download replacements are staged so a failed or cancelled transfer keeps the previous complete file.
- Workshop selection on the command line now accepts explicit `--enabled true` and `--enabled false` values while keeping the existing bare `--enabled` form.
- Launch previews no longer write game preparation files. Failed launch handoffs restore generated manifests and managed extra files before reporting failure.
- Repository-space bulk updates now wait for linked-folder review and keep the original installation and shared-folder destinations while queued members move or detach.
- Closing Foxy during an update now waits for previous files to be restored and changes saved. A slow cleanup offers explicit force quit instead of silently exiting; interrupted restoration is retried on reopening. Unexpected crashes preserve completed update files and identify the installation as interrupted until checked.
- Starting Foxy in another game space no longer discards the restore data of an update that is still running.
- Cancel now stops the whole folder, repository space, or scheduled run instead of only the repository in progress.
- Deleting, reordering, or cloning a repository during a folder or repository space Update all no longer starts the next update on the wrong repository. Queued work keeps its original address and folder, skips changed or detached targets, and uses the current profile when an unchanged target starts.
- Repository space Update all and Recheck all no longer stay stuck with disabled buttons when a repository cannot start, is removed from the space or deleted, or stops without reporting a result.
- Scheduled jobs that fall due while a check, update, or another job is running now wait and start as soon as that work finishes, instead of being recorded as missed. A job is missed only when Foxy was closed or the computer was asleep, and the log says which. The Scheduling tab shows a job that is waiting.
- A scheduled close or shutdown limited to runs where everything succeeded no longer runs when some repositories could not start. Scheduled post-actions also no longer interrupt a running download and never run after the job was cancelled.
- Enabling or disabling addons, or switching to a profile with a different selection, now runs a quick local check of that repository. A repository no longer shows Up to date while a newly enabled addon is missing.
- Check results, scheduled jobs, and pending updates restored at startup no longer land on another folder's copy of the same repository, or on a different repository after one was deleted or reordered.
- A repository's address and local path are now locked while it is being checked, updated, or wiped. Changing them during that work could attach the results to the wrong folder and wipe data the running work still needed.
- Moving or deleting a cloned repository no longer wipes the original's data, and deleting one of two copies of a repository no longer leaves its records behind.
- Delete files now shows a warning in the confirmation when another repository in your list uses the same address, because the files are kept in that case. Previously nothing was deleted and nothing said so.
- Wiping a repository's database during its quick local check, or redownloading a single addon while a wipe is pending, is now refused instead of restoring stale results or deleting the addon folder without downloading it again.
- Deleting a repository while another one is updating no longer clears that update's progress and summary.
- Results that arrive after switching game spaces are no longer applied to the new space, and a running Steam Workshop task now has to finish before you can switch.
- A database compaction interrupted by a crash or power loss no longer starts Foxy with an empty database; the original is restored. An interrupted full database wipe now finishes on the next start instead of leaving a half-wiped database that looked healthy.
- Unreadable repository, repository space, folder, or settings files are preserved as `.unreadable` copies and require confirmation before a replacement is saved. If preserving the original fails, overwriting it is blocked. An unreadable game-space registry is preserved too, and a read error no longer removes every repository from its repository space.
- Switching game spaces freezes edits while outgoing changes save. A failed save offers Retry, an explicit discard and switch, or Cancel, with writes kept in their owning space.
- Command line sync no longer reports success when its worker stops without a terminal result.
- Command line: `foxy repo wipe-db` and `foxy repo force-redownload` no longer wipe the records of another folder's copy of the same repository.
- Command line: on a new installation, a first command such as `foxy repo wipe-db` no longer leaves the database marked as outdated, which blocked every later check and update until `foxy --wipe-db --yes` rebuilt it.
- Pre-release builds now get the update notification when the stable release of the same version is published, the same way older versions do. The update screens show a pre-release's version with `-pre`, such as `1.2.2-pre`.
- The download screen's CPU graph showed one processor thread as 100%, so a busy update could read above 600%. It now shows the share of the whole computer. On Windows the memory graph now matches the memory Task Manager shows, and disk writes are shown in MB/s as they happen instead of in bursts when files finish.
- Automatic memory pressure no longer reports severe pressure on a computer with plenty of free memory. It counted memory reserved beyond RAM on Windows, and swap left over from earlier on Linux and macOS, as pressure, which limited checks and downloads to one or a few files at a time and could make an update many times slower.
- Cancel now stops a check or update promptly while it hashes the files of added or changed addons. Foxy used to finish hashing those files first, which could take minutes on a hard drive.
- Checks and updates no longer spend a fraction of a second at their start and end listing every thread running on the computer just to log Foxy's own processor use.
- The uninstaller's Delete all Foxy user data checkbox no longer has its label cut off on high-DPI displays.

# 1.2.1
## Added
- The Help page now includes search across topic titles and text, making usage guidance easier to find.
- Export logs to ZIP is now available beside the activity log button in the footer and in troubleshooting notices and error dialogs, making it easier to share diagnostic logs with support.
- New animated progress: progress bars are made of small triangles in a few tones of the bar's color that blink and bubble while work runs, and sweep a light along while the amount of work is not known yet. A finished bar flashes once.
- Checks and integrity rechecks show a verification map that fills as files are confirmed, an icon names the running work, and a light runs around a running banner's border, which flares when the work finishes.
- Repositories in the sidebar show a small triangle orb and a line of triangles under their name while an operation runs, and repository space Recheck all and Update all show one block per repository as each one finishes.
- The update view's speed history now shades the area under its line and marks the newest sample while the transfer runs.
- A new **Reduce motion** setting in Application settings stops these animations and interface transitions. Progress and status text still update.

## Changed
- The repository space page has a cleaner, more modern layout matching the game space overview. Summary tiles show how many repositories and required repositories are added, how many have updates, and the total size. Each repository shows whether it is required or optional and whether it is added, with an **Add** button that stands out when it is not. Added copies list their update status with a quick link and **Detach**. The whole page now scrolls as one list instead of a small inner box, and a missing required repository is reported at the top of the page.

## Fixed
- Repositories in a repository space are now recognized even when their address differs from the space's list only in upper or lower case, so they no longer show as not added or leave a required repository reported as missing. Adding a repository whose address differs only in case from one already in the same folder now shows the duplicate warning.
- Updates no longer keep retrying obsolete file names after the server removes or renames files. Foxy stops on a missing server file, rolls back the attempt, and refreshes the file list on the next update without forcing a full redownload. Failed metadata refreshes and incomplete saved file lists can no longer be reused as a prepared update.
- On Linux, Windows Foxy running through Wine now detects and starts native Steam, finds its Arma 3 libraries, and launches Arma through Steam's selected Proton runtime with the enabled mods and server settings.
- Windows updates no longer repeat a previously selected full data reset, preserving saved repositories, settings, and databases. The reset checkbox always starts unchecked and must be explicitly ticked and confirmed for each manual install. Silent installers always keep user data. This fix does not require a database wipe.
- Opening a second Foxy window for the same game space now stops at the already-running notice without saving configuration, starting database tasks, or processing a pending database wipe.
- Joining a server now shows enabled Steam and TeamSpeak 3 warnings before checking the server and its addons. Steam must be running to continue; TeamSpeak remains an advisory warning. Missing external addons are also reported when server-addon checking is disabled.
- Foxy now detects incompatible databases left behind by a skipped rebuild after an older update. You can postpone rebuilding and keep using Foxy, Launch, and Join; each launch or join offers a separate reminder after the other launch warnings, with a green database wipe button. Mod checks and updates stay blocked until rebuilding succeeds. Healthy databases from 1.2.0 do not need another wipe.
- Joining a server no longer treats an addon as different just because its display name differs from its folder name, or mixes up addon names from separate installs of the same repository. Long addon confirmation lists now scroll while keeping the launch and cancel buttons visible.
- The update progress bar no longer seems to stop near the end when a repository has many small files and a few large ones. The bar and percentage now follow downloaded bytes instead of the number of finished files.
- Checking a partially installed repository in a shared folder no longer pauses with a wrong-folder warning when most of its addons have never been downloaded.
- External addons shared by several repositories now appear when filtering by any of those repositories, including optional addons.
- Foxy's version number now comes from the latest changelog release, keeping the displayed version and update checks in sync with the release notes.
- Resuming a paused download with a download speed limit no longer stops the download with an error.
- Cancelling a download now keeps showing the cancelling state until it finishes, instead of flipping back to download progress for a few seconds.
- Repository space Recheck all and Update all now show the first repository as running as soon as the run starts.
- Long repository space and folder names no longer push the repository list wider than the sidebar and cut off its collapse buttons.

# 1.2.0
## Added
- Game spaces: Foxy can now manage more than one game. Each game gets its own space with separate settings, repositories, and mods.
- Switch between game spaces from the sidebar without restarting Foxy. The last one you used opens on the next launch.
- A game space overview shows your repositories, mods on disk, last launch and update times, and recent benchmarks.
- Each game space has its own settings screen, and you can edit a game space even when it is not open.
- Total War: WARHAMMER III support: Foxy finds the game, syncs repositories of `.pack` mods, picks up Steam Workshop mods, and launches with your mod list.
- Arma Reforger support: Foxy finds the game, syncs repositories including packed local addons, launches with your enabled addons, and can join a server directly.
- A Generic game option for other Steam games, where you set the game executable, launch options, and mod list file yourself.
- A Steam Workshop tab in the game space settings to add, enable, disable, reorder, and remove Workshop mods.
- Freeze a Workshop mod to keep it at its current version, even when the author updates it on Steam.
- Share your Workshop setup with friends using a share code that other mod managers also understand.
- Compare a friend's share code with your setup and download only the mods you are missing.
- A setup checksum lets you and your friends quickly confirm you are running the same mods in the same order.
- Send and receive `.foxyshare` bundles that include the mod list and frozen mod copies.
- Extra files: keep config folders and other non-mod files in Foxy and copy them into the game folder before each launch.
- Config packs (`.foxypack`) move a game space's repositories, Workshop mods, profiles, and extra files to another computer. They never include the mod files themselves.
- Benchmarks: save how long a recheck, update, or redownload took, with charts for CPU, memory, disk, and download speed.
- Search, filter, add notes to, favourite, hide, and compare benchmarks side by side, or export one as a ZIP to share with support.
- When joining an Arma 3 server, Foxy offers to turn on the Creator DLCs the server needs and turn off the ones it does not use.
- Foxy warns at startup when a folder it uses is on a drive that can cause problems, such as FAT32 or exFAT drives, network shares, RAM disks, or read-only drives.
- Foxy stops an update before it starts when the drive does not have enough free space, and tells you how much space is missing.
- After a database reset, Foxy skips reading files it already checked and that have not changed since. You can turn this off in the settings.
- A new Extended diagnostics logging setting writes more detail to the log files, which helps when reporting performance problems.
- Right-click a repository or repository space in the list to run a quick local check, a remote data recheck, or open its settings.
- Repository spaces now pick up repositories the server adds, removes, or re-flags, at launch, every 30 minutes, and with a new Refresh from server button on the space page and in its right-click menu. New repositories appear in the space for you to add; Foxy never installs or removes one on its own.
- Foxy now shows a prompt at startup when a new version is available, with a more visible update badge and download button.
- `foxy version` now shows the exact build commit.
- New command-line commands for game spaces, Steam Workshop mods, Arma Reforger addons, extra files, and config packs.
- Server tool: `create-space` builds every repository of a repository space and its `repository_space.json` in one go.
- Server tool: `create-space` writes a `spaceChecksum` into `repository_space.json` so Foxy can tell when a space changed. Older Foxy versions ignore it.
- Server tool: mods shared by several repositories in a space can be stored only once on disk.
- Server tool: repositories can list the Creator DLCs they use and mark mods that only players need.
- Server tool: the server `-mod=` line is printed after each build and saved to `server_mod_line.txt`.
- Server tool: `modLineFiles` updates your server start scripts with the new mod line automatically.
- Server tool: collect all `.bikey` keys into one folder, or one keys folder per repository.
- Server tool: optional `optionals` folders can be left out of published mods.
- Server tool: Arma Reforger repositories and an export of the mod list for a Reforger dedicated server.
- Server tool: new `validate`, `verify`, `diff`, and `audit-keys` commands to check repositories before and after publishing.
- Server tool: preview a build with `--dry-run`, rebuild only changed mods with `--incremental`, and publish safely with `--atomic`.

## Changed
- Your existing setup moves into an Arma 3 game space automatically on first launch. Backup copies of the old files are kept, ending in `.pre-gamespaces.bak`.
- Settings are now split into app-wide settings (like language and backups) and per-game settings (like the game folder and launch options).
- Scheduled jobs, cleanup folders, extra search folders, and pending updates now belong to one game space instead of being shared by all games.
- Arma Reforger `.pak` files can now be updated in small parts instead of being downloaded whole.
- Foxy no longer needs administrator rights, and the Windows installer now installs for your user account only by default.
- Games, the Eden Editor, and Steam always start without administrator rights, so Discord, TeamSpeak hotkeys, and OBS keep working in the game.
- Only one Foxy window or command can use a game space at a time, which keeps the database safe. The command line reports this with exit code `6`.
- Foxy checks on every start that its database works with the installed version.
- The database rebuild prompt is easier to notice and rechecks all repositories after the rebuild.
- Force redownload first checks that the server can be reached, so your files are never deleted when the server is offline.
- Foxy checks that it can write to the repository folder before downloading.
- Foxy starts about twice as fast and uses noticeably less memory while idle.
- Checking repositories on hard drives is much faster.
- Checking repositories on SSDs adjusts itself to the drive's speed when the Auto hashing profile is used.
- Large updates finish faster, especially near the end of the download.
- Saving repository data during checks and downloads is faster.
- The window uses less CPU while a check is running.
- The recheck progress bar moves more smoothly and no longer jumps back at the end.
- Repository Settings opens faster for repositories with many addons.
- Launch parameter fields are locked while the repository is set to apply its own launch parameters.
- The Help page has been updated for game spaces, Steam Workshop, benchmarks, and the command line, and is translated into every language.
- Contributing is simpler: the contribution terms are now part of the Foxy Community Source License 1.1.0, and opening a pull request or committing to Foxy accepts them. The separate CLA, the pull request checkboxes, and the commit sign-off requirement and check are gone.

## Fixed
- On Windows, text fields could hide the text cursor and play the error sound on every key press until you switched windows. Foxy now fixes its keyboard focus by itself.
- Foxy no longer fails to start over and over after a graphics driver crash. It now tries safer graphics settings on the next start.
- Adding a repository space now fills in its shared folder.
- A required repository added with a repository space now notices changes to its files on disk.
- Swifty migration now brings over your Creator DLC choices.
- Repositories no longer show a false update right after a Swifty migration.
- Optional addons are now handled correctly when checking out a repository.
- Repository addresses typed in slightly different ways are now recognized as the same repository.
- Repository data containing non-English characters is now read correctly.
- Text no longer spills out of its box in several screens.
- On Linux, launching a game no longer fails with a "Permission denied" error for some Steam directory settings.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 1.1.0
## Added
- Repository visual folders let repositories be grouped, colored, and collapsed in the repository list, independently of repository spaces, with drag-and-drop into folders, folder-level quick check / recheck / update actions, and an option to remove contained repositories when a folder is deleted.
- Arma 3 profile management in Settings can detect, rename, clone, and safely delete profiles, with confirmation dialogs, protected default profiles, and backup-based deletion.
- Addon file search: a "Search addon files" toggle for the repository, optional, and external addon lists matches filter terms against files inside addon folders, auto-expanding matching addons, with manual expand/collapse via a context-menu action.
- An "Export Repository Structure" action.
- A collapsible per-addon diff in the download view.
- New themes: Red, Viola, and Austrian Owl.
- Early experimental macOS build support.

## Changed
- Startup quick scans are faster and churn less: addon fast-path preflight, serialized per-repo scans, skipping redundant tree-hash verification after bootstrap hashing, and skipping unchanged checksum/content-hash/display-name writes to reduce database churn.
- Hashing profile detection now tunes scheduling by storage class, using safer auto profiles and capped large-part hashing on HDDs while allowing boosted concurrency on SSDs, with clearer scheduler logging.
- General hashing and hash-persistence improvements, including a content-hash format without file creation time and automatic bounded startup database compaction and stale-artifact cleanup.
- Pending-update transfer estimates are more accurate, derived from prepared download targets.

## Fixed
- Addon folders now resolve case-insensitively across launch, backup, join preflight, force-redownload, and sync paths, avoiding failures on manifest/on-disk case mismatches.
- Repository-space required repositories are now auto-imported correctly, and a database-wipe race condition was resolved.
- Theme switching no longer causes garbled characters to appear in non-localized text.
- A dangling addon inventory cache was fixed.
- Checksum readiness for partless files is preserved, and quick scans no longer run against incomplete part metadata.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 1.0.0
## Added
- Theme customization support, including importing and exporting themes, built-in theme presets, and a new "Swiftier" theme, with improved color-picker spacing.
- A UI scale slider was added so the entire interface can be sized up or down to taste.
- Toast notifications were added across the app to give clearer, immediate feedback for common actions.
- Scheduled jobs can now be created from Settings to recheck repositories, download available updates, and optionally close Foxy or shut down the PC at a chosen time while Foxy is open.
- Scheduled jobs support one-time and recurring weekday schedules, single repository targets, whole repository spaces, custom repository selections, enable/disable controls, edit/delete actions, and a manual "Run now" action.
- Scheduled post-actions now show a cancellable countdown before Foxy closes or the PC shuts down, and can be limited to only run when all scheduled operations succeed.
- Pre-launch readiness checks for TeamSpeak 3 and Steam: before joining a server or launching Arma 3, Foxy can warn when a required TeamSpeak 3 plugin is shipped but TS3 is not running, or when Steam is not running, and offers in-modal "Launch TeamSpeak" / "Launch Steam" buttons. Both checks have a global toggle and a per-repository override, and auto-clear once the client starts.
- The download screen now shows live timeline graphs for download speed, disk write speed, hashing throughput, CPU, and memory usage.
- Automatic detection of the Arma 3 installation folder.
- File size information was added in more places across the UI.
- An agent GUI driver was added (a local `foxy ui --agent-gui` / `foxy agent-gui` interface) for automated UI inspection and control, egui_mcp along with an optional on-screen FPS counter in the footer.
- Repository filtering was added to the repository list, accompanied by inline filter help.
- "Export logs to ZIP" and "Open log folder" actions are now also available directly from the activity log bar.
- Hover support and tooltips were expanded across interactive controls for better discoverability.
- Build channels now distinguish official, development, and prerelease builds.
- License
- Added Slovak language

## Changed
- The local database backend was migrated to Turso, replacing the previous SQLite/SeaORM stack for faster and more reliable repository metadata storage.
- Repository hashing was reworked for faster first-download hash preparation, cumulative hashing with retained speed history, and more accurate recalculation, with several correctness fixes.
- Startup quick scans now run per repository concurrently, skip full tree loads on already-verified paths, and use a persistent addon hash cache to avoid repeated folder hashing on warm scans, for noticeably faster startup.
- Repository sync state is now scoped by both repository URL and local path, so repositories sharing a URL at different folders no longer interfere with one another.
- Small-update sync and sibling-repository propagation are faster, finalizing shared content hashes from addon rows instead of reloading full file/part trees.
- Maximum download speed utilization was improved.
- The download summary was reworked with grouped transfer, hash, and duration statistics and a localized speed graph.
- Addon card sizing and the download-screen font sizes were improved for better readability.
- Long addon, mission, and activity-log lists now reuse cached per-row text shaping for smoother scrolling.
- The default UI font was changed to Roboto.
- Theme rendering was improved for more consistent colors across the app.
- External Addons handling was improved, including better caching and visuals.
- The customization (theme/appearance) screen visuals were refreshed.
- The Help view, About view (now with Markdown rendering), and changelog view were improved for readability.
- The "Recheck Complete" message is now a dismissible information block instead of a persistent banner.
- The settings view UX and default values were refined.
- Repository update download and size estimates were made more accurate.
- The total-size and enabled-addons summary text was clarified.
- Swifty migration now strips the `-noLand` launch parameter from imported configurations.
- The bundled locale translation tooling was improved, along with translation fixes across languages.
- The Windows installer can now request administrator elevation when needed.

## Fixed
- Join preflight now performs additional missing-addon checks so required external addons are detected more reliably before launch.
- Stale preflight addon handling was corrected so external addons resolve and download from the right source.
- The startup check settings are now respected in situations where they were previously ignored.
- Resuming a cut-off download now works correctly instead of restarting the transfer.
- File system watcher behavior was corrected.
- A wrong update-state cache flow that could show an incorrect update status was fixed.
- Hash progress no longer flickers into the download progress bar during active downloads.
- Repeated editor-mission log spam was removed from the activity log.
- Expanding a repository space no longer occasionally requires an extra double-click.
- The selected server is now more clearly highlighted in the repository server list.
- The missing visual state for the editor mission "Show folders" toggle was restored.
- Repository image handling was improved to avoid misrendered or stale repository images.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.9.1
## Added
- Repository-space members can now use a custom local path override, with a "Default" action in repository settings to return to the shared space path.
- Ability to delete specific addon in repository settings.
- Repository deletion confirmations now include an optional "Delete files" checkbox for removing downloaded local files together with the repository entry.
- Destructive repository, addon, mission, folder, dependency, cleanup, and force-redownload actions now show confirmation dialogs before they proceed.
- A repository-shipped Foxy locale translation skill was added to make future localization updates easier to validate and review.

## Changed
- Repository deletion keeps local files by default and requires an explicit opt-in before downloaded files are removed.
- Localization coverage was refreshed across all non-English languages for the latest destructive-action confirmations.
- The i18n checker now reports duplicate locale keys and can verify that specific changed strings were translated away from their English fallback.
- Quick scans that cannot make a reliable decision now leave the repository status unknown instead of treating the result as clean.
- Pending-update and active-download size estimates now account for planned delta-patch transfer sizes where available.
- Hash recheck and recalculation progress now includes file-part progress, including profile hashing.
- Force redownload now clears repository files and metadata on a background worker before starting the forced download.
- Single-repository database wipes now use bulk SQLite cleanup for faster repository metadata removal.
- Repository-space manifest imports, repository metadata fetches, addon hash recalculation, cached pending-update reads, and Join server-status checks now run off the UI thread.
- Swifty migration now binds imported repositories to imported repository spaces more reliably, preserves per-repository mod folder paths, and imports duplicate Swifty repositories as profiles on the existing Foxy repository.

## Fixed
- Recheck and hash bootstrap cancellation no longer leaves the UI stuck in a loading or cancelling state.
- Full-tree hash recalculation and auto hash-profile benchmarking now stop more cleanly when cancellation is requested.
- Finished repository sync workers are cleaned up more promptly, preventing database wipes, direct downloads, and maintenance actions from starting while a sync is still finishing.
- Quick scans with unavailable local paths no longer progress toward clean or update decisions.
- Quick-scan path preflight no longer flags a never-downloaded repository as mismatched only because its folder already exists.
- The local-path safety guard now recognizes addon content that is present on disk but not at the manifest's expected paths, and pauses before a likely near-full redownload.
- Explicit force redownload is no longer blocked by the local-path safety guard.
- Repository purge now clears leftover download and part records more reliably during force redownload and database wipes.
- Deleting a repository now also removes its database metadata, while preserving addons and files that are still referenced by another repository.
- Repository deletion from the main list and repository settings now uses the same confirmation behavior, including the optional file-removal choice.
- Stale delta-patch plans are cleared when a file falls back to a full download or no useful patch is available.
- Join preflight now recognizes matching external addons from other configured repositories and offers them as launch additions instead of misleading download suggestions.
- Join preflight remote-addon selections now trigger the specific source repository addon download and log the resolved source/addon decision.
- Addon hash recalculation no longer reports an addon as missing when all of its files already have local checksums.
- Repository-space shared-path changes no longer overwrite repositories that have a custom local path.
- TeamSpeak 3 plugin detection now recognizes manually installed plugins by comparing the `.ts3_plugin` package payload against files in TeamSpeak's plugin folder.
- The TeamSpeak 3 plugin settings card no longer overflows past the right margin.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.9.0
## Added
- Support for launching with `-profiles=<path>` so Arma 3 profile roots can be explicitly targeted.
- Addons can now be marked as favorites and filtered by favorite state.
- Drag-and-drop repository reordering support was introduced in the repository list.
- Server-side addon preflight and client-side addon metadata flow were added.
- Migration support was added for handling multiple repository entries of the same source as profile variants.
- New Application setting: UI renderer preference (`Auto`, `WGPU`, `Glow`).
- Automatic renderer recovery markers were added so Foxy can detect previous `egui-wgpu` panics and recover on the next launch.
- A startup notice modal was added when Foxy auto-switches renderer after a detected WGPU crash.
- New resource profiling utility was added to classify runtime memory pressure (`normal`, `constrained`, `severe`) for scheduler decisions.

## Changed
- Repository Settings and App Settings screens were reorganized and visually refined for clearer control grouping.
- Search now accepts multiple entries in a single query input.
- UTF-8 handling for profile and mission names was improved.
- Hashing pipeline behavior was optimized across several internal passes.
- Quick local check and remote data recheck descriptions were clarified.
- Logging behavior was improved, including cleanup of log files older than 90 days and increasing the max retained log files to 16.
- `eframe` now builds with the `glow` feature enabled so OpenGL renderer fallback is available at runtime.
- Hash scheduling now adapts concurrency to detected system memory pressure, including safe caps for auto and manual profiles.
- Auto hash-profile benchmarking now narrows candidate profiles under constrained/severe resources and records cap reasons in decisions/logs.
- Download scheduling now applies resource-tier limits (large/small file slots, active range requests, per-file range workers, and chunk targets).
- Download batching and range splitting now use scheduler-provided runtime limits instead of static constants.
- Settings schema/examples were extended with `ui_renderer: "Auto"` for config compatibility.

## Fixed
- Fixed accidental near-full repository redownload scenarios after repository path resets or mismatched local addon roots by adding a pre-download safety guard that pauses and explains the issue.
- Fixed repository local-path identity comparisons to treat equivalent path variants (trailing separators, canonicalized forms, Windows case differences) as the same path, reducing false reset/redownload triggers.
- Download progress and redownload sometimes crashing the app.
- Foxy now persists a WGPU crash marker from panic hook paths and switches to Glow on next launch, preventing repeated startup crashes on unstable WGPU/driver setups.
- Renderer fallback notice markers are cleaned up after dismissal to avoid repeated prompts.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.8.0
## Added
- German, French, Spanish, Portuguese, Brazilian Portuguese, Russian, Ukrainian, Polish, Japanese, and Simplified Chinese localizations are now included with full pluralization rules and formatting.
- Arabic, Bengali, Dutch, Hindi, Indonesian, Italian, Korean, Persian, Tagalog, Thai, Turkish, and Vietnamese localizations are now supported natively.
- Hebrew and Urdu localizations are now supported with dedicated font rendering.
- Swedish, Norwegian Bokmål, Danish, Finnish, Greek, Hungarian, and Romanian localizations are now included.
- Bulgarian, Serbian, and Croatian localizations are now included.
- Slovenian, Lithuanian, Latvian, and Estonian localizations are now included.
- Editor mission management tools can now be used directly from within the repository interface.
- Editor Missions now include a terrain filter dropdown beside "Show folders" for quickly narrowing the list to a single map.
- Editor mission dependencies can now be removed from `mission.sqm` directly from the mission context menu.
- Launching an editor mission with additional or external addons enabled now shows a warning with options to launch with addons, launch without them, or cancel.
- Launching an editor mission now shows a toast confirming that Arma 3 is starting, and repeated clicks during startup are suppressed so the app stays responsive while Arma 3 loads.
- Subfolder structures inside editor missions are now recursively supported and traversed flawlessly.
- A Swifty migration onboarding view now greets legacy users to simplify the shift to the new application environment.
- TeamSpeak 3 plugin installation integration now provides a seamless way to deploy and track required plugins.
- Drag-and-drop repository list reordering now allows users to customize the exact display ranking of their entries.
- An "Export logs to ZIP" feature in the Settings view now automatically compresses all diagnostic logs via Deflate into a local timestamped archive.
- Sync cancellation functionality now cleanly and safely aborts in-flight large hashing or downloading operations.
- Protective confirmation dialogs now intervene before profile deletion, profile reset, or settings reset operations.
- Observability logs are now thoroughly piped into the download, hashing, and delta patch systems to provide precise internal metrics.
- The external wiki documentation now includes a rigorous User Tutorial section to help beginners.
- A Server Admin tutorial section is now provided on the wiki to document advanced administration flows.
- Local content hashing passes now support generic payload optimizations, specifically targeting `gzip` archives.
- Mod downloading operations now visibly log detailed metadata during chunk retrieval.
- Progress events are now broadcast globally via an internal tokio channel during complex syncs.
- The UI application state now retains historical download speeds during an active session.
- Global settings can now hide the Editor Missions list and the Servers list from the repository view via two independent tickboxes (enabled by default), with per-repository override support similar to other global settings.

## Changed
- Downloader and sync pipeline optimizations now drastically improve file transfer velocities and general application stability.
- Hashing modules were refactored to introduce highly optimized file I/O algorithms for faster disk recalculations.
- Active mod downloads now dynamically bubble to the top of the queue so the mod with the highest progress is seen first.
- Application start-up sequences now run quicker and omit redundant diagnostic logging across regular boots.
- Repository space labels and name definitions can now accept an increased maximum character limit.
- Repository cards in the main application list now feature a denser vertical layout, enabling more on-screen items.
- SQLite connections now enforce enhanced WAL, synchronous schemas, and filesystem safety constraints during updates.
- TeamSpeak 3 plugin parsing logic has been refined, offering better safety guarantees and installation state resolution.
- Log outputs during complex file fetches and repository sync operations have been made cleaner and more concise.
- Internal layout rendering logic was modified to limit overall GUI idle CPU overhead.
- Download speed limiters have been re-tuned for smoother scaling across different network bandwith profiles.
- Temporary file cleanups have been hardened, preventing accidental accumulation of aborted data parts.
- Large repository operations such as tree recalculation now scale much more robustly on multi-core environments.
- The in-app help guide phrasing was revamped to better explain Foxy's specific configuration logic.
- Migration and repository space views were altered to support a clearer UI hierarchy.
- The download batching logic now favors size-adaptive split counts over rigid static allocation blocks.
- Repository list synchronization states were streamlined to trigger fewer expensive `egui` view recalculations.

## Fixed
- Over 20 significant cross-platform compatibility edge-cases between Windows and Linux were definitively addressed.
- Arma 3 profile paths located inside a Microsoft OneDrive synchronized location are now actively flagged and rejected to prevent file corruption.
- Advanced launch failure diagnostic messages now accurately guide users around networking and local permission faults.
- Severe `egui` ID-salt collision panics that could trigger under extremely fast download update scenarios are now impossible.
- An additional subset of UI re-rendering bugs (`egui id fixes vol2`) were caught and repaired prior to rollout.
- Users are no longer able to rapidly double-click interface buttons, avoiding duplicate operation starts.
- Transient download states now fully and visibly revert back to zero when a sync operation is canceled manually.
- Margins and UI padding inside the repository update interface and the swifty migration window are properly aligned.
- Repository database wipes now completely purge legacy metadata, fixing cases where "MD5 protocol" or "update available" banners lingered.
- Multiple rare filesystem lock conditions and application crashes occurring during download stream interruptions have been resolved.
- Activity logging traces will no longer become flooded with harmless Vulkan renderer framework warnings.
- The internal download speed and ETA estimation logic no longer presents wildly erratic numbers on very slow hard disks.
- Spurious "rogue update summaries" will no longer inadvertently appear when resolving aborted synchronization tasks.
- Mod sorting routines within active tasks correctly default to alphabetical organization when download progress points tie.
- Settings saving routines will correctly wait for the disk commit, solving scenarios where closing the app exactly after a change was discarding it.
- Canceling a download gracefully clears all internal pending queries.
- Missing pointer cursor feedback on hover inside the repository list interface was added back.
- Offline repository servers no longer show a Join action in their context menu.
- Cross-platform file path sanitization now more aggressively catches edge-case symbols and spaces.
- Optional addon enable/disable choices now persist across repository refreshes and app restarts, so unchecked optional addons are no longer re-downloaded or silently re-enabled after every sync.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.7.0
## Added
- GitHub Releases can now be used as an app update source alongside self-hosted update manifests, including update checks, version browsing, and changelog import from release bodies.
- Steam integration now auto-detects the Steam installation, adds a configurable Steam directory in Settings/CLI, and can start Steam automatically before launching Arma 3.
- Repository spaces now support bulk operations for rechecking or updating multiple attached repositories at once, with review/selection UI and CLI `space sync` include or exclude filters.
- Repositories can now supply Arma 3 launch parameters and Creator DLC content through `repo.json`, with global and per-repository opt-in controls.
- Foxy can now auto-discover an app update URL from `repository_space.json` or `repo.json`, and `foxy-server-backend-cli create` can write `appUpdateUrl` into generated metadata.

## Changed
- Repository space screens were redesigned for denser cards, clearer grouping, better scanability, and easier movement of matching repositories into a space.
- Settings now expose quicker maintenance actions such as opening the config directory and provide clearer save and folder-open feedback.
- App update settings now let users switch between server-hosted updates and GitHub-based updates from the same UI.
- Project docs and in-app descriptions were refreshed to better explain FoxyMode, Swifty compatibility, repository spaces, Steam integration, and update distribution.

## Fixed
- Long repository, repository-space, and profile names no longer break list rows, headers, toolbar actions, or close buttons in the UI.
- Steam Workshop addon detection and path handling are more reliable, reducing misclassification in external addon discovery.
- Manual app update URLs are now treated as user overrides until cleared, preventing metadata auto-fill from overwriting an intentional setting.
- Shared addons in repository spaces are no longer repeatedly re-downloaded across sibling repositories when local files already match the same remote version.
- Sibling checksum and content-hash propagation now uses guarded retryable SQLite transactions, reducing stale-state races during sequential space sync flows.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.6.1
## Added
- No additions in this release.

## Changed
- No changes in this release.

## Fixed
- No fixes in this release.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.6.0
## Added
- In-app application update system with configurable update source URL, launch-time auto-check, manual check, and footer update badge.
- New App Update and Version Browser screens with per-version changelog preview and ability to upgrade, reinstall, or downgrade to any server-provided version.
- Secure installer download pipeline for app updates with progress reporting, BLAKE3 integrity verification, and one-click install/restart flow.
- Repository update view can now copy an update manifest to the clipboard with the repository total and per-addon update sizes for sharing.
- Brief in-app toast notifications for clipboard-driven actions such as copying the update manifest, copying the activity log, and importing or exporting profiles.
- New `foxy-server-backend-cli` commands for app-update distribution: `setup-app-updater` and `new-app-update`, including `foxy-app-updater.json` generation and per-version changelog JSON export from `CHANGELOG.md`.
- Platform installer tooling: Windows Inno Setup script (`installer/windows/foxy-setup.iss`) and Linux self-extracting installer pipeline (`installer/linux/build-installer.sh`, installer header, `.desktop` template).
- CI artifact workflow support for building and uploading Windows and Linux installers via the `build_installers` toggle.
- English and Czech localization coverage for the new app-update and version-browser UI.

## Changed
- Windows launch behavior now detects installer-based deployments and skips runtime Start Menu shortcut registration when `unins000.exe` is present.
- Release documentation now includes local Windows/Linux installer build steps and app-update distribution workflow examples.

## Fixed
- Prevented duplicate/competing Start Menu shortcut creation paths by deferring shortcut management to the installer when applicable.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.5.0
## Added
- Hybrid hashing protocol support for repositories: FoxyMode (BLAKE3) plus HybridMode compatibility with legacy Swifty MD5 artifacts for gradual server migration.
- New `foxy-server-backend-cli` generation modes (`foxy`, `swifty`, `hybrid`) with Foxy manifest output (`foxy_addon.json`/`foxy_addons.json`) and optional non-animated progress mode for accessibility.
- Legacy protocol warning banner in the repository UI when a repository still uses the old Swifty MD5 protocol.
- Optional aliases for additional addon folders, available in both Settings UI and CLI (`settings set --set-additional-folder-alias` / `--clear-additional-folder-alias`).
- Collapsible origin groups in External Addons with persisted collapsed state.
- Improved external addon origin detection for Steam Workshop content with explicit `Steam Workshop` origin labeling.
- Locale-aware plural translation keys and formatting support for counts/messages that vary by language.

## Changed
- Repository settings header now includes the selected repository name (`Repository Settings - {repository_name}`) for clearer context.
- External addon discovery now uses stronger path normalization/canonicalization and deterministic origin selection.
- CLI help text and in-app help copy were expanded to better explain config directory behavior, sync modes, launch behavior, and direct-download defaults.
- UI interaction polish improved with broader hover feedback on interactive surfaces.
- Localization pipeline improved with locale-aware number/date/size formatting and locale-aware collation in user-visible lists.
- Download screen visuals were refreshed for clearer update-state presentation.
- Project dependencies were updated, including egui/eframe 0.34.x and related runtime crates.

## Fixed
- Case-insensitive addon name matching when resolving repository membership for discovered addons.
- External addon scanning now avoids pulling folders that are outside declared repository/additional-folder scope.
- CLI error output is now structured (`Action`, `Error`, `Detail`) to improve readability and assistive-tool parsing.
- Keyboard accessibility in repository flows improved with arrow-key navigation and Enter activation support.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.4.0
## Added
- Context menu actions for repository server rows, including quick refresh and join actions.
- Short-lived refresh indicators in the repository server list so active status checks show a spinner while they are in progress.

## Changed
- Local-only hashing now uses shared BLAKE3-based content hashes for quick checks, addon backup inventory, and related integrity diagnostics while keeping server-compatible MD5 tree checks where required.
- SQLite connection setup now applies WAL, busy-timeout, synchronous, temp-store, and foreign-key settings to every pooled connection, with shared retryable write transactions across sync and hash persistence paths.
- Repository refresh and quick-scan bootstrap queries were reduced and existing rows are reused more aggressively, improving large-repository responsiveness and lowering redundant database work.
- File-part hashing and delta-patch application now reuse file handles and buffers and avoid unnecessary full-file rereads during verification.
- Downloads now choose split counts based on file size, use a simpler buffered path for small files, and reduce bandwidth-limiter and per-mod progress overhead.
- Repository status banners were consolidated, and quick local check completion now reports elapsed time more clearly.
- Repository server rows were redesigned with clearer selection styling, status badges, and smoother refresh repaint behavior.

## Fixed
- Repository launch now preserves quoted additional launch parameters, applies selected profile launch options more reliably, and closes the app through the normal shutdown path after launch.
- Download and delta-patch fallback flows now retry interrupted range transfers, flush buffered writes before verification, and surface size or integrity mismatches more reliably.
- Purge and download-table cleanup flows now behave more predictably with foreign-key cascades enabled and transactional table truncation.
- Repository settings row expand/collapse state now persists through cached saves without marking the whole repository dirty.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.3.2
## Added
- Collapse/expand controls for repository spaces and the ungrouped repositories section in the repository list.

## Changed
- Repository list and repository-space views were optimized for better responsiveness with larger datasets.
- Repository addon, optional addon, and external addon lists now use cached/virtualized rendering for smoother scrolling and filtering.
- Settings/repository persistence and backup inventory refresh now run asynchronously with clearer in-app status feedback.
- Global repaint scheduling was tightened to reduce unnecessary redraws and lower idle UI overhead.

## Fixed
- Profile options, Creator DLCs, and basic startup parameter controls now resize and wrap correctly in repository settings.
- Repository settings no longer rebuild addon list data every frame, reducing UI stalls on large repositories.
- Missing pointer cursor feedback on the repository launch button.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.3.1
## Added
- No additions in this release.

## Changed
- No changes in this release.

## Fixed
- Color theme to be consistent across windows Light/Dark theme settings

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.3.0
## Added
- Delta patching for updates, with automatic fallback to full-file downloads when a patch cannot be applied.
- CLI support for scripted and automation-friendly operations.
- Standalone/direct download tools for downloading specific repository, addon, or file targets outside the normal database-managed flow.
- Addon backup support with a backup manager in settings.
- Memory diagnostics view.
- In-app help screen.
- Persistent window state across restarts.
- Repository operation-status indicators, elapsed-time feedback, and better progress visibility for long-running actions.
- Addon grouping by repository origin and repository-origin filtering for external addons.
- Option to hide the app to tray after launch.
- Button to open the destination folder for direct downloads.

## Changed
- Default language now follows the user's system locale.
- Startup quick-scan and recheck behavior was optimized for faster app startup.
- Repository, settings, and addon-list UI layouts were refined for clearer actions and better scaling behavior.
- User-entered local paths are now trimmed and sanitized consistently across UI and CLI.

## Fixed
- Local change detection edge cases involving deleted content, malformed PBO part paths, and quick-check accuracy.
- Fresh downloads now correctly handle deleted files and deleted-repository plans.
- Repository-space settings saving and repository-origin lookup issues.
- Crashes or broken UI states when opening addon tabs, closing version/about/help screens, or resizing/scaling the app window.
- Repo sync repainting issues and startup console/window behavior glitches.
- Language persistence and remaining unlocalized strings.
- Wipe-repository-database flow now clears repository status correctly.
- cDLC launch settings and external-addon save edge cases.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.2.3
## Added
- Better Linux support.
- Update summary is now shown when downloads finish in the background.

## Changed
- Hashing now runs after each downloaded addon instead of one large hash pass at the end.
- Hash persistence behavior was improved to reduce large write spikes during content/hash refresh operations.

## Fixed
- Potential UI corruption from repeated window resizing.
- Startup background task scheduling that could freeze the UI.
- Unconditional repaint loop causing unnecessary UI churn.
- Blocking image download/decode work on the UI thread.
- Activity log rendering path that cloned and processed too much data every frame.
- Repository list rendering path that recomputed and allocated too much every frame.
- Update modal work that performed large clone/sort operations every frame.
- Missing hot-path database indexes.
- N+1 query pattern in download target to addon/mod lookup.
- Per-file download target upserts in batch flow.
- Count-query behavior that materialized full tables.
- Download progress bar flickering.
- Missing numbers on the finished update screen.
- UI filter changes triggering repository saves during interaction.
- Incremental hashing path reloading the full tree repeatedly.
- Content-hash refresh persistence not updating rows efficiently.
- Normal sync link-table behavior that caused append-only growth (table bloat risk).
- SQLite pool/concurrency behavior that increased lock contention and could freeze the app under load.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.2.2
## Added
- Repository Spaces support for grouping repositories under shared space entries.
- Import support for remote `repository_space.json` manifests.
- New repository-space management flows in UI (select, view details, add, detach, and remove associations).
- Queue-based per-space sync processing and related state handling.
- New example fixture files under `examples/json/` for appdata and remote repository-space manifests.

## Changed
- Repository list UI now supports space-aware grouping and space detail presentation.
- Repository add flow was refined to better support repository spaces.
- Shared path reconciliation behavior was improved when loading or resetting repository-space data.
- Image checksum validation now accepts both MD5 and SHA1 with automatic detection.

## Fixed
- Improved matching/scanning behavior for linking existing repositories into repository spaces.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.

# 0.2.1
## Added
- Adaptive download speed limit (Mbps) setting with optional unlimited mode.
- Per-repository override for auto quick-scan on launch.
- Startup option hover descriptions for Arma launch flags and extra CLI params.
- More detailed hash recalculation progress reporting during sync.
- Safer app-close handling with retry/timeout logic for stubborn window shutdowns.

## Changed
- Local data model naming was standardized from "mods" to "addons".
- Quick local verification now focuses on pending updates and targeted file checks instead of broad scans.
- Hash recalculation pipeline now uses batched persistence and improved concurrency control for better large-repo behavior.
- Repository reset now forces a full download flow instead of a recheck-only pass.
- Startup quick-scan scheduling now filters repositories to only eligible targets.

## Fixed
- Improved path safety when removing repository content to avoid deleting outside intended directories.
- Better handling of synthetic debug repositories/folders so temporary debug entries are not persisted.
- Local file presence and path matching checks now better detect moved/missing files before deciding to skip downloads.
- Unexpected local addon files are now detected and cleaned up during targeted verification.
- Fixed cases where local tree-hash bootstrap could over-scan by initializing only missing hashes when possible.
- Fixed edge cases where files with valid part checksums but invalid part layout/size were incorrectly treated as valid.

## Removed
- Removed the previous governor-based download limiter in favor of the adaptive limiter.

## Reverted
- No reverted changes in this release.

# 0.2.0
## Added
- SeaORM downloader is now connected to the GUI.
- New in-app changelog screen.
- New in-app about screen.
- Localization support with English and Czech languages.
- New in-app activity log with copy support and file logging.
- Download controls for filtering, pausing/resuming, and force redownload.
- Repository tools: context actions, quick local scan/verify, hash recalculation, and DB wipe.
- Customizable UI palette and font sizes in settings.
- New settings action to open the log folder.

## Changed
- App branding renamed from Swiftier to Foxy.
- UI code reorganized under `src/ui`.
- Backend internals refactored for consistency.
- Hashing performance improved via parallelization and other optimizations.
- UI styling for interactive rows/checkboxes centralized through the palette system.
- Better Windows integration (Start menu registration and configurable icon build behavior).

## Fixed
- Fixed Czech locale encoding and BOM-related locale parsing issues.
- Prevented duplicate repository DB wipes when changing repository paths.
- Improved handling and visuals for unknown repository state.
- Included folder icon/build fixes and dependency updates.

## Removed
- No user-facing removals in this release.

## Reverted
- No reverted changes in this release.
