# Test kit case format

Cases are UTF-8 JSON objects. Real cases belong in the ignored `cases/`
directory. `${REPO_ROOT}`, `${RUN_DIR}`, and `${ENV:NAME}` placeholders are
expanded in string values before execution. The resolved case is stored only in
the ignored run directory.

## Common fields

| Field | Required | Default | Values |
| --- | --- | --- | --- |
| `id` | yes | none | kebab-case string |
| `kind` | yes | none | `ux` or `perf` |
| `description` | no | empty | string |
| `enabled` | no | `true` | boolean |
| `tags` | no | `[]` | string array |
| `build` | no | perf: `release`, UX: `debug` | `debug` or `release` |
| `harness` | no | `gui` | `gui` or `cli` |
| `timeout_s` | no | `3600` | positive integer |
| `config_dir` | no | run-local `config` | isolated path, never the live Foxy root |
| `config_seed` | no | none | directory copied into `config_dir` before the fixture |
| `fixture` | no | generated from `repository` | agent-gui fixture object |
| `config_files` | no | `{}` | synthetic JSON files written under the isolated `config_dir` after fixture setup and before launch |
| `origin` | no | none | `{root, port}` local origin served for the run |
| `profile` | no | `false` | boolean; sets `FOXY_PROFILE=1` for the run |
| `notes` | no | empty | Free text kept with the case; ignored by the runner |

The generated fixture fetches `foxy_addons.json` (falling back to `repo.json`)
to enable the repository's published required and optional addons, and is
written straight into the isolated config directory in the legacy flat layout
so Foxy's one-shot game-space migration converts it on first start. Supply
`fixture.files` to use an exact fixture instead; only `settings.json`,
`repositories.json`, and `repository_spaces.json` are accepted.

`config_files` adds or replaces run-local `.json` files after fixture generation
and before Foxy starts. Paths are relative and cannot traverse outside
`config_dir`; the runner rejects links and non-file destinations. Use this for
synthetic split settings or a multi-space `games.json`, not for runtime user
data.

GUI runs use the window state supplied by the case or its config seed. When the
run has no `window_state.json`, the runner copies `.local/testkit/window_state.json`
from the checkout if present, then falls back to the normal Foxy window state
under `%APPDATA%`. Any geometry saved during the run goes into its isolated config.

`config_seed` copies a real Foxy configuration directory into the isolated
config directory, so a case can measure an already-populated profile - real
repositories, real spaces, a warm database - instead of a bootstrap. The source
is only read; `database.lock`, `database.owner`, `logs/` and `backups/` are
skipped because they belong to whichever app instance is running, and
`guards.require_no_other_foxy` is what keeps the copy from being torn by a live
app writing into it. A seeded case needs no fixture: supplying one anyway would
write the flat legacy layout over the seed and trigger the game-space migration
on the very state the case is measuring, so fixture generation is skipped unless
the case sets `fixture.files` explicitly. The copied byte count is recorded in
`config-seed.json` in the run directory.

When `origin` is present the runner serves `origin.root` on `origin.port`
(loopback, byte-range capable) for the duration of the case, and a perf case
additionally refuses to start when the repository's manifest publishes no
mods.

An origin may declare `synthetic` as an array of `{root, seed, repo_name?,
mods, files_per_mod, file_bytes, pbo_entries?, entry_bytes?, mod_seeds?}` versions.
`mod_seeds` contains one 32-bit seed per mod, which lets versions change selected
addons while keeping other synthetic addons byte-identical. A positive
`pbo_entries` generates PBO files whose entries can be mutated for delta repair;
`entry_bytes` defaults to 64. The runner generates each repository
under its own `root` before starting the server; every root must stay under the
case run directory. Different seeds produce different payload bytes with the
same published file names, so `origin-switch` can reproduce an in-place update
without an external fixture. The runner uses the testkit repository generator
when preparing these versions.

`profile` turns on the app's deep profiler. The run then emits `PROFILE ...`
lines that the kit parses into `profile-<iteration>-<operation>.json`:

- `totals`: wall clock, phase-covered time, the time no phase claims, and
  call/row/byte counts for database reads, database writes and filesystem calls
- `phases`: `purge`, `pre-download`, `download`, `hash`, `finalize`
- `db`: one row per (phase, read/write, `verb table`) with calls, rows returned
  or affected, total time and the slowest single call
- `fs`: one row per (phase, operation) with calls, bytes or entries, total time
  and the slowest single call
- `stages`: the app's own `PIPELINE SUMMARY` table, parsed; present whether or
  not profiling was on

Per-call timing can cost roughly 5-10% on database- and filesystem-bound
lanes, while a network-bound lane may show no separable cost. Measure it per
lane, and never compare a profiled row with an unprofiled one. Keep a profiled case under its own id, as
`perf-db-parts-bulk-profiled` does, rather than turning the flag on and off
inside one case history. Profiling locates cost; the unprofiled twin tracks it.

Filesystem coverage includes download transfer and range paths, hashing reads,
addon folder scans, positional read/write helpers, and file removal. Metadata
refresh and local-path preflight also report `exists`, `metadata`, `read_dir`,
and `read_dir_next`. Simple-download buffered flushes report `flush` separately
from writes into the buffer. This is targeted coverage, not a process-wide
filesystem trace; uninstrumented calls remain outside the filesystem totals.

## UX fields

| Field | Default | Meaning |
| --- | --- | --- |
| `steps` | required | Driver command objects accepted by `agent-gui scenario` |
| `screenshots` | `on-failure` | `none`, `on-failure`, or `each-step` |
| `stable_render` | `true` | Enables deterministic rendering before the scenario |
| `allow_warnings` | `[]` | WARN/ERROR message substrings allowed for this case |

A UX case passes only when the scenario passes and its bracketed log slice has
no unallowlisted WARN or ERROR entries.

Stable rendering zeroes egui's animation time, which also freezes Foxy's
progress animations. A case meant to be watched, such as the
`ux-animations-test` showcase, sets `"stable_render": false` and paces its
scenes with `{"command": "pause", "ms": N}` steps, which hold for that long
while the app keeps running. It opens each scene with a
`{"command": "caption", "title": "...", "detail": "...", "ms": N}` step: an
English-only card over the app that names the scene and holds like a pause.
A `{"kind": "download-transferring"}` wait holds a download scene until bytes
flow, past the check and planning stages that come first. A UX case may also use the `repository`, `extra_repositories`, `space`,
and `settings` fixture fields described below.

## Performance fields

| Field | Required | Default | Meaning |
| --- | --- | --- | --- |
| `repository` | yes | none | `{name,address,path,space_id}`; a generated `path` or space `shared_path` under `${RUN_DIR}` is created empty before launch, as a freshly picked folder is, so a first check does not stop at Foxy's moved-folder guard |
| `extra_repositories` | no | `[]` | Further `{name,address,path,space_id}` entries written after `repository`; an entry with `"unreachable": true` skips the manifest probe and gets no addons (an offline host in a startup graph) |
| `space` | no | `null` | Repository-space fixture object |
| `operations` | yes | none | Ordered operation objects |
| `repetitions` | no | `3` | Recorded passes |
| `warmup` | no | `false` | One unrecorded pass before recorded passes |
| `metrics` | no | all | Dotted metrics included in reports |
| `thresholds` | no | `{}` | Per-metric `{min,max}` hard gates |
| `guards` | no | defaults below | Precondition object |
| `settings` | no | none | object merged into the generated `settings.json` (a bandwidth cap, a hash profile); ignored with `fixture.files` or a `config_seed` |
| `origin` | no | none | `{root, port}` served in-process for the run. `delay_ms` holds every response back that long. `truncate_first_responses`, `truncate_after_bytes`, and optional `truncate_path_suffix` create deterministic incomplete-body retries. `truncate_whole_responses_only` limits truncation to requests without a Range header. `corrupt_range_path_suffix` alters the first byte of matching ranged GET responses and preserves their length. `burst_after_bytes`, `burst_first_bps`, and `burst_second_bps` pace a `.bin` response across two body phases. |

The generated fixture turns the startup checks off (`auto_recheck_on_launch` and
`auto_quick_scan_on_launch` are `false` in `settings.json` and on every generated
repository), although both default to `true` in the app. A case that replays a user's
startup path sets both flags to `true` in `settings` and on the `repository` object;
the repository value wins, so `settings` alone leaves the startup check off. With
the startup checks on, a `close_after_promoted_file` download restarts the app
inside its own operation, so the restarted process's startup sync becomes its
last `Pipeline summary` and `expect_outcome` sees that sync instead of the
cancelled one. Keep close-and-restart operations in a case with the startup
checks off, as `state-u03-removal-rollback-recovery` does, and cover the startup
path in a separate case.

Supported operations are `startup`, `ui-walk`, `switch-game-space`,
`remote-refresh`, `quick-check`, `recheck`, `recheck-integrity`,
`force-redownload`, `download`, `download-full-files`, `wipe-db`, `mutate`, `restore`,
`evict-cache`, `origin-switch`, `seed-startup-state`, `seed-interrupted-update`,
`acquire-test-file-lock`, `release-test-file-lock`, `write-file`, `cli-command`,
`replace-test-file-with-directory`, `move-origin-addon-category`,
`capture-origin-requests`, `assert-origin-requests-unchanged`,
`assert-file-exists`, `assert-file-absent`, and
`assert-pending-update-count`, `ui-set-setting`, `wait-for-config-json`,
`assert-config-json`, and `second-process-game-use`.
`seed-startup-state` stops the
app, then in the case repository's database ensures a saved pending update (an
existing row is left as it is; a new row names the addon's first file as modified,
because an addon entry with no files and no bytes is a legacy cleanup hint that
Foxy defers to a local check at startup instead of restoring) and, when
`stale_link` is true, an addon file
link the published manifest does not list. When `incomplete_parts` is true, it
also removes part rows for the selected pending addon while preserving file
rows and installed bytes. It is not ledgered.
`seed-interrupted-update` (GUI harness) stops the app and writes the update
recovery record a lost process leaves behind, in the run's default recovery
folder under the fixed name `1-seededrecovery`, so recovery archives can be
asserted at `config/games/<space>/interrupted_updates/unrestorable/` and
`.../unresolved/1-seededrecovery.json`. `files` lists repository files with a
`state`: `renamed-aside` (moved to its `.foxy.bak` backup before the new file
arrived), `promoted` (backup holds the original, the file gets different
bytes) or `backup-lost` (both gone). `restore_requested: true` adds the revert
intent a closing app records, and `header: "torn"` leaves only the journal
readable. Pair it with `acquire-test-file-lock` on a backup to make a restore
fail. It is not ledgered. `origin-switch` makes the running case origin serve the operation's `root`
from the next request on, on the same listener and port, which models a server
republishing the repository in place. Every `.json` manifest under the new root gets a fresh
modification time, as a regenerated repository has, because the origin answers
conditional requests from `Last-Modified` alone; switching back to the first root restores the published
state for the next iteration. It is not ledgered and may be `setup_once`. Each operation may contain `wait_timeout_s`,
`expect`, `label`, and `repository`. A GUI download operation waits for the download to complete, or until its sync
ends without completing it (a failed preflight, say), checked once a minute, so a failure is recorded on the row
instead of holding the run for the whole `wait_timeout_s`. `repository` names the fixture repository
the operation acts on (the CLI `--repo-name`, or the GUI row with that name);
it defaults to the case `repository`. `extra_repositories` is what puts a
second repository into the fixture, so a case can download one repository and
then check its sibling in the same folder. Mutation and the manifest probe address
the case `repository`; the oracle verifies the operation's selected repository.
Setup operations are not ledgered. A GUI setup download without an explicit
expected outcome must complete and pass the configured oracle before measured
operations can start. `label` names the
operation's artifacts and its ledger row (`label` field) when a case repeats
one kind of operation inside an iteration, such as a quick check run twice to
prove the second one reads nothing; without it the second operation's
artifacts overwrite the first.

The two harnesses run the same mode through different entry points, and the
difference matters for the sync-path cases: the GUI `remote-refresh` is the
toolbar recheck, which also prepares the download queue so the following
`download` reuses it (`run_metrics.prepared_queue_reuses`), while the CLI
`remote-refresh` is `repo sync --mode remote-refresh` and prepares nothing. The
GUI `quick-check` is the toolbar quick check and `wipe-db` is the repository's
"wipe database entries" action (busy reason `repository-db-wipe`). Both
harnesses also drop the folder's verified-hash record, as the user action
does, so the next check reads every file; `"keep_hash_record": true` keeps
it, which measures a bootstrap that restores unchanged files instead (the
state a whole-database schema wipe leaves).

`download-full-files` is GUI-only and exists for the O2 control lane. It builds
the ordinary mismatch-scoped queue but suppresses delta plans, so only the
files a normal update would repair are downloaded in full. It does not widen
scope like `force-redownload` and is not a shipping user preference.

GUI sync operations handled by the common download/check/refresh/wipe path may
carry `ui_probe_ms`: a frame probe then polls the
app's `fps` intent at that cadence for the whole operation (the probe keeps
the app repainting, so frame intervals are real) and the row records
`summary.ui_probe`: `frame_ms_max` and `frame_ms_p95_worst` (the worst
figures the app reported from its last 240 frames across the reads),
`fps_min`, and the probe's own `rtt_ms_p50` / `rtt_ms_p95` (process spawn
included, so an upper bound on input latency, not a frame time). Expect on
`summary.ui_probe.frame_ms_max` to fail an operation that bought its
throughput by blocking the UI thread.

`foxy-testkit run --progress-probe-ms <ms>` polls the app's `progress`
intent at that cadence during every GUI operation of the run and records
`summary.progress_probe`: `samples`, `max_gap_points` and `mean_gap_points`
(how far the hash progress fraction strays from elapsed time, in percentage
points) and `percent_at_quarter`, `percent_at_half` and
`percent_at_three_quarters`. It is a run flag rather than a case field so a
frozen case keeps its hash; the polling costs one driver call per interval,
so keep the interval in seconds on a timed lane.

`run_metrics` also carries the redundant-work counters the checker cases
assert on: `hash_work_bytes` (bytes read by every `SOL op=hash` run in the
operation), `tree_verify_runs` (targeted tree-hash verifies the quick scan
triggered), `fs_watcher_starts`, `prepared_queue_reuses`,
`download_retries` from the final transfer report, and
`download_retried_files` from successful batch recovery. Expectations reach
them as `breakdown.run_metrics.<name>`.

The hash-source counters say where an update's hash bytes came from and when
they were paid: `content_refresh_runs` and `content_refresh_files_sampled`
(`Content-hash baseline refreshed` passes, and the files they had to sample
from disk because no hash pass in the operation fingerprinted them),
`hash_source_segments_files` and `hash_source_reread_files` (delta-patched
files recorded from their apply segments versus re-read),
`hash_batches_after_download` and `final_hash_flush_files` (incremental hash
work that ran after `Download stage completed`, so an update whose hashing
stopped overlapping the transfer is visible), `download_large_files_limit`,
`download_small_files_limit` and `download_patch_applies_limit` (the profile
the destination's storage class selected), and `first_download_start_ms`
(first timestamped event of the slice to the first `Starting download for
mod`, the time an update spent preparing before the first byte).

The pipeline's own verdict is there too: `pipeline_outcome` is the outcome of
the last `Pipeline summary` line in the operation (`early-exit-clean`,
`failed-empty-queue`, ...) and `failed_pipelines` counts the `failed-*` and
`cancelled` ones. A sync that fails still clears its busy reason and returns a
summary, so a sync-path case must assert `failed_pipelines` equals 0 or it
passes on a failure the user would have seen as an error dialog.
`incomplete_pipelines` counts `incomplete-*` outcomes (`incomplete-integrity`,
`incomplete-local-metadata`), which the user also sees as "Verification is
incomplete". `failed_syncs` counts the app's own `Repository sync finished: ...
success=false` verdicts, including failures that end before any `Pipeline
summary` line is written (a Download that stops in its pre-transfer check did
exactly that). An update-flow case asserts all three are 0.

`ui-walk` runs an array of driver `steps` - the same command objects a UX case
uses - as one measured operation, and requires the GUI harness. A UX case
answers "did the scenario pass"; a `ui-walk` answers "what did walking the app
cost", which is a perf question and belongs on a perf row. The row records
`summary.total_ms` and `summary.steps`, and the operation fails if any step
fails or if fewer steps ran than the case listed. The scenario transcript is
written to `ui-walk-transcript.json` in the run directory.

`startup` measures O8, launch to sync verdict. It stops the running app, starts
a fresh one, and waits for the `startup-sync` busy reason to clear, which the app
holds from the moment startup work is dispatched until the last repository has a
verdict. It requires the GUI harness, and it fails when the run produced no
`SOL op=startup` line, because that means the app never reached a verdict. The
app's own line is the authoritative timeline; the runner's `elapsed_s` is only
the outer bracket and includes the driver's readiness polling. The row carries:

| field | meaning |
| --- | --- |
| `startup_total_ms` | process start to the last repository's verdict |
| `first_frame_ms` | process start to the first painted frame |
| `dispatch_ms` | process start to startup work being dispatched |
| `eligibility_ms` | dispatch to the eligibility plan landing |
| `verdict_ms` | dispatch to the last repository's verdict |

Because the operation restarts the app, the config directory persists across
iterations: iteration 0 is the unprepared first pass and later iterations are
warm. The ledger retains the historical `cold` label for that first pass, but
only an explicit `evict-cache` operation establishes a device-cold read lane.

A missing or different `check_cache_app_version.json` (one file per game space,
recording `app_version`, `git_hash`, `build_kind`, and `exe_blake3`) makes
iteration 0 discard saved check results and pending updates, then
remote-recheck, when `recheck_repositories_after_app_update` is true. That is
the default. Later iterations in the run keep the new stamp and follow the
normal startup path, without the pending updates the seed originally had. Set
the setting to false, or write the running binary's build identity into the
stamp file, when the case needs the seed's saved updates left in place. See the
startup section of `testkit/README.md`.

## Memory

Every operation is sampled from outside the process, so a footprint regression
shows up on a download row as readily as on a memory case's. The sampler reads
`PrivateUsage` and `WorkingSetSize` every 100 ms for the pid the run is driving
(the GUI child, or the `Foxy.exe` invocation for a CLI operation), and reduces
the series into `summary.memory`, mirrored into the ledger row as `memory`:

| field | meaning |
| --- | --- |
| `peak_private_bytes` | highest private commit seen during the operation |
| `retained_private_bytes` | lowest commit in the quiet window after it |
| `growth_private_bytes` | retained minus the operation's first sample, floored at zero |
| `transient_private_bytes` | peak minus retained: what the operation borrowed |
| `cpu_user_s`, `cpu_kernel_s`, `cpu_s` | process CPU seconds over the operation, user, kernel and both; `memory.cpu_s` is compared with a 15% advisory band |
| `cpu_machine_percent`, `cpu_machine_peak_percent`, `cpu_threads` | process CPU as a share of every logical processor (Task Manager's scale, the app's CPU usage limit scale): the average over the operation before the settle tail, and the busiest 1 s window; `cpu_threads` is the processor count both divide by. An `expect` on `summary.memory.cpu_machine_peak_percent` checks the limit holds. Off Windows these and `cpu_s` are the only fields with values: the sampler reads total CPU time there and leaves the private-commit, working-set, fault, read and user/kernel figures out |
| `median_private_bytes`, `peak_working_set_bytes`, `retained_working_set_bytes`, `process_peak_working_set_bytes`, `page_faults`, `samples`, `span_ms` | supporting detail |

Private commit is the gated metric because the OS trims working set under
pressure: commit moves when an allocation regression lands, resident pages move
when another process wants memory. `memory.peak_private_bytes` and
`memory.retained_private_bytes` carry a 15% tolerance and
`memory.growth_private_bytes` 50%, because footprint moves in allocator-sized
steps rather than in percent.

A settle window runs after the operation's own work and before the watch stops,
which is what separates "peaked here" from "still holding it"; it defaults to
1500 ms and an operation may set `memory_settle_ms`. It is charged after
`elapsed_s` is taken, so it does not enter any timing metric. The raw series is
written to `memory-<iteration>-<operation>.json` beside the other artifacts and
stripped from the ledger row, as is `cpu_series` (`[elapsed_ms, process CPU ms
so far]` per sample, on every platform), which places a CPU peak in the
operation.

A `startup` operation replaces the app mid-watch; the sampler notices the pid
change and discards the outgoing process's samples, so `start_private_bytes` for
a startup row is a fresh process rather than the one being replaced. For a CLI
operation the process exits at the end, so `retained_private_bytes` is the last
live sample and only `peak_private_bytes` is meaningful.

An expectation is `{path, equals}`, `{path, min}`, `{path, max}`, or
`{path, between:[low,high]}`. Dotted paths resolve against the collected result.
A numeric gate (`min`, `max`, `between`) fails when the value is missing or not
a finite number; add `optional: true` when the metric may legitimately be
absent for that operation and the gate should then be skipped.

The expectation view exposes the last aggregate patch action as `delta_patch`,
its typed per-file stage records as `delta_patch_stages`, and the last
`download`, `quick_scan`, `startup`, `remote_refresh`, `db_persist`, `db_purge`, and `space_switch`
records, in addition to `summary`, `sol`, `breakdown`, and `elapsed_s`. `origin_burst`
records per-operation request count, phase bytes, phase seconds, observed rates,
configured rates, and cap overshoot when the local origin enables a burst. Patch
cases should assert the aggregate outcome, conservation state, and fallback or
cancellation counters. A measured operation with `inspect_cleanup: true` also exposes
`summary.cleanup.residual_files` and the separate `.foxy.part`,
`.foxy.part.meta`, and `.foxy.tmp` counts without recording local paths.

The `mutate` operation adds `profile`, `seed`, `files`, `entries`, `bytes`,
optional `path` and optional `preserve_mtime`. `path` defaults to the
repository target. `restore` replays the run journals in reverse; several
`mutate` operations in one iteration each get their own journal. Supported
profiles are documented by `foxy-testkit-mutate --help`; `scattered` spreads
`entries` changes across `files` files, `adjacent` puts one contiguous run of
`entries / files` changed entries in each file (the locality counterpart).
`preserve_mtime` puts every mutated file's modification time back afterwards,
so a size-and-mtime fingerprint cannot see the change: that is how a prepared
patch plan is made to reach the apply stage against a source that no longer
matches, the apply-time fallback lane.

`evict-cache` drops the OS page cache for every file under `path` (default: the
repository target) by opening each one non-cached, and is not ledgered. Without
it an HDD case whose payload was just downloaded or mutated measures memory,
not the disk: the ledger's `cache_state` only records the iteration number.
Place it after `mutate` and before the first measured operation, and once more
before a `download` that should read its patch sources cold. Windows only; on
other platforms it walks the tree and reports `supported: false`.

## Guards

| Field | Default | Meaning |
| --- | --- | --- |
| `require_free_gb` | payload estimate times 1.5 when known | Minimum target-drive free space |
| `require_storage_class` | unset | `ssd`, `hdd`, or `removable` |
| `require_no_other_foxy` | `true` | Reject an already running Foxy process |
| `require_clean_worktree` | `false` | Reject a dirty Git worktree |
| `fail_on_db_wipe` | `true` | Invalidate a run whose logs show a DB wipe |
| `max_run_gb` | unset | Invalidate a run that downloads too much |
| `expected_files` | unset | Required `files_updated` for full-download operations |
| `oracle_command` | unset | Independent post-run argv array; nonzero exit invalidates the row |

`oracle_command` runs after every completed measured download and ordinary GUI
setup download, not after checks: a check that sits between a mutation and its
repair sees the mutated payload on purpose.

`oracle_command` is an **argv array**, never a command string. A bare string is
rejected with an error naming the fix rather than being split on whitespace,
because whitespace splitting on Windows paths is how that change produces a
mystery failure later. `${REPOSITORY_PATH}` and `${REPOSITORY_URL}` are expanded
in its arguments:

```json
"oracle_command": [
  "${REPO_ROOT}\\target\\release\\foxy-testkit-oracle.exe",
  "--repository-path", "${REPOSITORY_PATH}",
  "--repository-url", "${REPOSITORY_URL}"
]
```

It receives
`FOXY_TESTKIT_REPOSITORY_PATH`, `FOXY_TESTKIT_REPOSITORY_URL`, and
`FOXY_TESTKIT_RUN_DIR`. Do not use Foxy's own hash implementation as the oracle
when the hash path is the subject under test.

`foxy-testkit-oracle` is the shipped oracle. It is a separate workspace member
with **zero in-repo dependencies**, enforced by
`testkit/runner/tests/oracle_independence.rs`: it fetches the repository's own
published manifests over HTTP, does its own byte-range extraction, and shares no
code with the sync pipeline, part mapping, or storage layer. `--structure-only`
downgrades it to a presence-and-length check; a structural pass is weaker
evidence than a content pass and must not be read as one.

It checks **part** checksums, not file checksums. A manifest's per-file
`checksum` is a rollup over that file's parts and is not comparable to a
whole-file digest; the per-part `checksum` values are plain BLAKE3 over the
part's byte range. Part granularity is also the right one for the patch lane,
where a repaired file can have the correct length and wrong bytes in one part.

## Database variants

The case stays frozen while `--database-mode wal|mvcc` selects a runtime variant.
Rows and baselines are partitioned by `database_mode` and `db_write_gate` so
unlike modes are never treated as regressions of each other. The runner records
and verifies Foxy's effective startup `journal_mode` and `mvcc_enabled` values.

## Cancellation and game-space switch operations

A `download` or `force-redownload` operation with `cancel_after_s` lets the
transfer run that long, invokes `cancel-download`, and waits for the `core-sync`
busy reason to clear; the row's `summary.cancel_quiescent_ms` is the
cancel-to-quiescent latency and the app's `sync_action` record carries
`outcome=cancelled`. Give such an operation `"expect_outcome": "cancelled"` so
the runner requires that exact owned pipeline outcome and skips the
`expected_files` gate and oracle for it; a mismatch adds `outcome-mismatch`.
The download that follows is the recovery gate and the oracle verifies the
payload; rollback policy may leave no files reusable. `patch_fallbacks` and `patch_applies` in `breakdown.run_metrics`
count apply-time delta fallbacks and successful patch applies on any download
row, `patch_cancelled` the attempts a cancel interrupted (their plans stay
`planned` for the resume); `patch_range_requests`, `patch_gap_bytes` and `patch_copy_bytes` sum the
blob range requests, the bytes over-fetched to coalesce them and the bytes
copied from the local source, so an adjacent mutation and a scattered one are
told apart by resource cost, not only elapsed. `cancel_after_s` works on every
GUI sync operation (a `recheck-integrity` cancelled in its hash stage, a
patching `download` cancelled while applying), not only on full downloads.
For an integrity cancellation that must interrupt hashing itself, a GUI
`recheck-integrity` operation may use `cancel_after_hash_progress` with a
fraction strictly between 0 and 1. The runner polls the driver's
`recheck_hash_progress` and cancels only after that threshold is observed while
the pipeline remains active. If hashing or the pipeline finishes first, or the
threshold is not reached before `wait_timeout_s`, the operation fails instead
of recording a false hash-stage cancellation. The observed trigger fraction is
saved as `summary.cancel_trigger_hash_progress` beside the usual
`summary.cancel_quiescent_ms`.

A measured Download can set an exact `failed-*` pipeline `expect_outcome` for a
fault-injection case. The run checks the outcome and its explicit assertions, and
skips the payload-count gate and oracle for that operation. Use the next successful
Download to verify the final payload with the oracle.
`kill_after_s` on a GUI sync operation stops the process that many seconds
after it reports busy, without a cooperative cancel, and the next operation
starts the app again. The killed row has no pipeline outcome.

For deterministic recovery checks, GUI downloads also accept the boolean
`cancel_after_promoted_file`, `close_after_promoted_file`, and
`kill_after_promoted_file`. Each waits until the content digest of a file that
already existed in the target folder changes, then performs cooperative cancel,
normal app close and restart, or process kill respectively. The captured file
path is recorded in the operation summary. The normal-close path is allowed to
finish naturally; a failed case timeout then uses ordinary child-process cleanup.
`pause_after_s` pauses a running GUI download after the given
number of seconds and returns while it remains paused; payload and oracle gates
are skipped for that intentionally incomplete operation.

State operations do not produce ledger rows. `capture-file-state` stores a
deterministic relative-path/length/BLAKE3 map under the run directory, and
`assert-file-state` compares a run-local repository directory with that saved
map (`comparison` is `equal`, `different`, or `contains`). `contains` permits
additional recovered files but requires every captured payload file to retain
its exact bytes. Download sidecars are excluded from these payload snapshots.
An optional `path` is allowed only
inside the current run directory. `prepare-test-directory` creates such an
isolated path. `assert-repository-paused` checks a repository index in the
driver's paused-instance snapshot. `invoke-driver` calls a named `agent-gui`
intent with JSON params; destructive intents still require
`allow_destructive:true`. `wait-for-busy` waits for a named driver busy reason,
or for it to clear when `cleared:true`. `assert-space-bulk-target-count`,
`assert-space-bulk-completed-count`, `assert-space-bulk-failed-count`, and
`wait-for-space-bulk-target-count`
inspect the active bulk run's counts.
`write-file` creates a new file with UTF-8 content under the run directory and
fails if the path already exists. `overwrite_existing: true` explicitly replaces
an existing regular run-local file for fault injection; it cannot create a missing
target or replace a link. `capture-origin-requests` and
`assert-origin-requests-unchanged` snapshot and compare the in-process origin's
HTTP request count, which lets a local-check case prove it made no server
request. These controls require a case origin and are not ledgered.
`assert-file-exists` and `assert-file-absent` check a named regular file under
the run directory and are not ledgered.
`assert-file-content` compares that run-local regular file with the exact UTF-8
`content` value, without following a final symbolic link.
`assert-pending-update-count` checks that the named repository has at least the
requested number of pending addon updates in the GUI driver's current view; an
optional `maximum` makes the assertion an exact or bounded count, and optional
`addons` requires named addons to appear in the pending update set.
`ui-set-setting` changes one supported setting through the running app's
`agent-gui` driver. Pair it with `wait-for-config-json`, `startup`, and
`assert-config-json` to prove a UI save reached disk and survived restart.
Config JSON assertions resolve a dotted object/array path and compare its value
exactly; every target must be a regular file inside the isolated config root.
`second-process-game-use` is a GUI-only setup operation that waits for the GUI
startup work to settle before taking its config snapshots. Cases with pending
settings saves should first wait for the expected values on disk. It starts a separate
Foxy CLI process with the exact same run-local config directory and runs
`game use <space_id>`. It requires exit code 6 (`DATABASE_BUSY`) and verifies
that the listed config files are byte-identical before and after the attempt.
This checks the operational root claim while another game space is targeted;
it does not replace the database and physical-target lock checks.
`acquire-test-file-lock` and `release-test-file-lock` are Windows-only state
operations for deterministic file-operation failures. By default they hold an
existing regular file under the run's synthetic repository open with sharing
disabled, without writing bytes. With `allow_read: true`, they permit read
sharing while still blocking replacement and deletion; this mode is available
only to CLI cases and only for files under that run's config directory or
repository. GUI cases keep the exclusive default. The handle remains open
across operations and closes on release or when the run exits. Both operations
require the exact same path and `allow_read` value.
The testkit-only shared-path intent refuses to run without
`FOXY_TESTKIT_RUN_DIR`, when Foxy's config is outside that run, or when the new
path resolves outside it. These operations are intended for synthetic recovery
and queue cases, never for a live profile.

`cli-command` runs one allowlisted config-pack/extra-file, profile, addon-query, addon selection
(`addon set --repo-name <name> --addon <addon> --enabled true|false`) or offline Workshop CLI
command as a separate Foxy process. The runner always supplies its run-local
`--config-dir` and `--json`; case arguments cannot override either setting.
Every file argument must be listed in `path_arguments`, whose indexes are
validated against the command shape and must resolve under the current run
directory. `expected_exit_code` checks the process result and `expect` checks
dot-separated paths in Foxy's JSON envelope with exact `equals` values. The
runner also writes `cli-scenario-<label>.json` under the run directory. Each
invocation is a separate Foxy process, so later operations verify persisted
state from a fresh process. `replace-test-file-with-directory` can replace
only an existing regular file under the run directory with a directory, for
synthetic late-write failures. Both are state operations and do not create
ledger rows.

The offline Workshop allowlist includes local removal and selection plus bundle
export/import with `--backend none --skip-metadata`. Bundle paths remain run-local;
Steam unsubscribe and online backends are rejected. The N03/N14 example checks
selection after a fresh CLI process and verifies private and shared payload bytes.

`move-origin-addon-category` changes one addon between the required and
optional arrays in a synthetic Foxy-mode `foxy_addons.json`, recomputes the
published BLAKE3 repository checksum, and updates the matching `repo.json`
checksum. Its root must resolve under the run directory; pair it with
`origin-switch` to refresh manifest timestamps before a remote refresh.

For an N01 rollback case, a GUI download may combine
`cancel_after_promoted_file: true` with
`external_edit_after_promoted_file: "..."`. The runner waits for a managed
file's promotion, overwrites that same file inside the run-local repository,
then cancels the update. The operation summary records the relative path as
`external_edit_after_promotion`; a following `assert-file-state` should verify
the pre-update snapshot was restored.

`state-n05-foxypack-atomic-import.example.json` combines these operations to
export a run-local pack containing an extra-file payload and a Workshop item,
then holds the existing Workshop store file open for reads while denying
replacement and deletion. The import reaches the late Workshop write and
leaves its recovery journal when rollback is blocked by the same handle. After
release, a fresh CLI process recovers the journal; the case compares the exact
old payload and Workshop store bytes, verifies the journal is gone, and checks
the extra-file entry remains available.

The ledger row also retains `delta_patch_stages`, the typed per-file planning,
fetch, apply, promote, verify and finalize spans emitted during the operation.
Each span carries monotonic offsets, ownership ids and its own outcome, so a
case can distinguish stage overlap from summed service time and locate a
fallback or cancellation without parsing prose logs.

`switch-game-space` (GUI harness, `config_seed` with several game spaces) takes
`game_space` (the target space id from `games.json`), invokes the app's
`switch-game-space` intent, waits for the `SOL op=space_switch` record and then
for the target space's startup work to settle (`settle_timeout_s`, default
120). The row's `space_switch` record splits the request-to-visible time into
`drain_s`, `reset_s` and `reload_s`.
