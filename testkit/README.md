# Foxy test kit

The test kit runs explicit developer-machine UX and performance cases against a
real Foxy executable. It never runs from `cargo test`, CI, hooks, or builds.

The kit is three Rust workspace members:

- `testkit/runner` (`foxy-testkit`), the binary that runs everything below
- `testkit/oracle` (`foxy-testkit-oracle`), the independent payload verifier
- `testkit/mutator` (`foxy-testkit-mutate`), the payload mutator

Requirements:

- The Rust toolchain pinned in `rust-toolchain.toml` and the MSVC target used by Foxy
- A case JSON file under the ignored `testkit/cases/` directory
- For GUI cases, an interactive desktop session

Before a `--no-build` performance run, build the release app, debug runner,
and release oracle explicitly: `cargo build -p Foxy --bin Foxy --release`,
`cargo build -p foxy-testkit`, and
`cargo build -p foxy-testkit-oracle --release`. Mutation operations still run
the mutator's Cargo freshness check.

Build it once, then invoke it directly:

```powershell
cargo build -p foxy-testkit
.\target\debug\foxy-testkit.exe --help
```

Run a case:

```powershell
foxy-testkit run --case .\testkit\cases\ux-boot-smoke.json
foxy-testkit run --case .\testkit\cases\perf-repo.json
```

The tracked `examples/state-*-ssd.example.json` cases generate their own local
origins and repository folders under each run directory. They exercise file
rollback on cancel and normal close, forward recovery after a process kill,
paused state across restart, and queued repository identity and membership
changes. Run one after building the app, runner, and oracle:

```powershell
foxy-testkit run --case .\testkit\examples\state-recovery-ssd.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-paused-restart-ssd.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-bulk-queue-identity-ssd.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-delta-clean-check-ssd.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-n01-external-edit-rollback.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-n05-foxypack-atomic-import.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-n03-n14-workshop-selection.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-r14-unknown-settings-roundtrip.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-r03-r18-single-config-process.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-r21-r22-extra-file-review-ssd.example.json --no-build
```

The R14 case saves a known setting through the running GUI, waits for the
persisted JSON, restarts Foxy, then checks valid unknown fields in both split
settings files. The R03/R18 case starts a second CLI command against the same
isolated root while the GUI is open, targets a different space, and requires
`DATABASE_BUSY=6` plus byte-identical registry and settings files. Both use
generated loopback repositories and per-run configuration directories.
The R21/R22 CLI case checks edited destinations, Keep versus Reapply, retained
templates, and explicit approval of a changed later-layer winner, asserting
file contents before and after each decision.

The hash-check recovery examples use generated origins and repository paths
under `${RUN_DIR}`. Run them sequentially after building the app, runner,
oracle, mutator, and repository generator. The unreadable-file lock case is
Windows-only:

```powershell
foxy-testkit run --case .\testkit\examples\state-h2-offline-local-check.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-h3-refresh-local-drift.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-h4-same-size-after-plan.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-h8-offline-integrity.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-h10-approved-extra-cleanup.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-empty-publication-recovery.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-integrity-cancel-recovery.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-independent-copy-refresh.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-extra-files-removed-by-update.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-minimized-quick-check.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-unreadable-integrity-recovery.example.json --no-build
```

The update-liveness examples replay the update flows real users reported as
not offered, not finishing, blocked, or needing a second click after 1.2.1
(`conventions/SYNC_ALGO_CONVENTION.md`, Regression Guardrail 11): files that
grow on the server, Foxy's own leftovers from an interrupted install, an update
that removes files interrupted by cancel, close and kill, a damaged install
under a large republish, a newly enabled optional addon (CLI), and a first
Download or bootstrap Refresh over shorter files whose local hashes were lost
(missing part rows, then a database rebuild), an interrupted update whose
revert cannot finish, leftover rollback backups, a dropped file another program
holds open, and stale partial files after a same-size republish. Successful
updates assert `failed_pipelines`, `incomplete_pipelines` and `failed_syncs` are 0.
U11 deliberately serves wrong bytes at the published length, requires rollback
and retained pending work, then verifies recovery with a coherent publication.
Run the cases sequentially after
any change to hashing, quick scan readiness, layout preflight, rollback
recovery, download cleanup, or download queue construction:

```powershell
foxy-testkit run --case .\testkit\examples\state-u01-grown-files-one-click.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u02-interrupted-install-leftovers.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u03-removal-rollback-recovery.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u04-grown-and-missing-files.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u05-enable-optional-addon.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u06-first-click-after-incomplete-metadata.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u07-unrestorable-recovery-one-click.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u08-leftover-backups.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u09-removal-held-open.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u10-stale-download-part.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u11-verification-retry.example.json --no-build
foxy-testkit run --case .\testkit\examples\state-u12-single-stream-repair.example.json --no-build
```

U02, U03, U06 and U07 fail on 1.2.3 (`1e42aa8`) and pass once the fixes are
in; U07 reproduces the `failed-prior-recovery` chain. U05 fails there too,
because that build rejected `addon set --enabled false`. On 1.2.3, U08 shows the
backup that may be the last copy of a file deleted, and U09 shows one
undeletable file stopping every other removal.
U10 also fails on 1.2.3. Its first Download ends in checksum mismatch and leaves
the addon pending.
U10 exercises sequential transfers. The Foxy loopback test
`ranged_download_replaces_an_older_short_part_with_legacy_metadata` sets up a
shorter staged file with legacy metadata and checks that the ranged downloader
fetches the full current publication.
U12 serves incorrect bytes for ranged GETs and cuts the first two whole-file
responses short. A single Download must finish with zero pending addons and
the independent oracle must verify the installed file.
U01 and U04 guard the same flows without depending on that bug's exact shape.
To repeat that check, build the old commit in a worktree under `.local/` and
pass its executable with `--foxy-binary`.

These are correctness cases, not performance baselines. Their file-state
assertions compare deterministic per-file BLAKE3 digests stored in the isolated
run directory. The shared-path driver intent is accepted only when
`FOXY_TESTKIT_RUN_DIR` and `FOXY_CONFIG_DIR` prove the app is inside that same
synthetic run. To run the same cases against a preserved executable for a
before/after comparison, pass `--foxy-binary` with an executable under the
ignored repository `.local/` directory; e.g. `--foxy-binary
.local/reference-build/Foxy.exe`. The override does not change any case fields.

Record the overridden executable's version, source revision/diff and SHA-256
beside its run IDs. Ledger `git_sha` and `git_dirty` currently describe the
runner's checkout, including when `--foxy-binary` selects another build. The
`compare` command compares database modes/write gates, not executable revisions.
For manual build comparisons, preserve the exact case template and publication
as well as the binary mapping; see [case hash limits](LEDGER_FORMAT.md#case-hashes)
when the resolved case contains a unique run directory. Such evidence must not
be accepted with a misleading build identity or incompatible profile.

Run a whole suite (a failing case does not stop the rest):

```powershell
foxy-testkit suite --filter "ux-*" --no-build
foxy-testkit suite --tag database --no-build
# the flagship lanes: O1 download and O6 clean recheck (small-ssd), O8 startup; rerun
# them after any change that can touch download, sync or startup paths
foxy-testkit suite --filter "perf-redownload-small-ssd,perf-startup-arma3-live" --db-write-gate 4 --no-build
```

A filter is a glob, or several globs separated by commas (any may match), so
a fixed lane list runs as one suite without tagging the case files; tags are
part of the case hash and would start a new ledger history.

Validate a case without building or touching its repository path:

```powershell
foxy-testkit run --case .\testkit\examples\perf-repo.example.json --validate-only
```

Accept a performance baseline only from a clean worktree:

```powershell
foxy-testkit run --case .\testkit\cases\perf-repo.json --accept
```

Acceptance also requires a release build and at least five compatible,
successful warm or explicitly evicted samples for the measured operation
lane; an incidental lane with fewer is recorded as `unbaselined_operations`
and never compared. Noisy HDD and network cases should use seven or more
repetitions. A finished run made without `--accept` (or whose acceptance was
refused) can be accepted afterwards from its rows, provided it ran on a clean
worktree:

```powershell
foxy-testkit accept .\testkit\runs\<case-id>\<run-id>
```

Compare WAL and MVCC without changing the case workload:

```powershell
foxy-testkit run --case .\testkit\cases\perf-db-refresh-main.json --database-mode wal
foxy-testkit run --case .\testkit\cases\perf-db-refresh-main.json --database-mode mvcc
```

Put the two variants side by side once both have rows:

```powershell
foxy-testkit compare --case-id perf-db-refresh-main
```

A variant is a mode *and* a gate size, so both sides are named explicitly:
`--baseline-gate` / `--candidate-gate` (default 1 each). Pass the same mode on
both sides to compare two gate sizes instead of two engines. `compare` refuses
when either side has no rows.

Sweep the whole matrix over one frozen case, then read it as a curve:

```powershell
foxy-testkit sweep --case .\testkit\cases\perf-db-refresh-main.json --modes wal,mvcc --gates 1,2,4,8
foxy-testkit report --case-id perf-db-refresh-main --op remote-refresh
```

`--db-write-gate 0` leaves `FOXY_DB_WRITE_GATE` unset and records whatever size
the app chose, so the kit measures the shipping configuration; any value from 1
to 8 forces that size instead.

`--database-mode` is recorded in every row and uses a separate baseline. `mvcc`
sets `FOXY_DB_MVCC=1`; `wal` clears it. The runner confirms the effective mode
from Foxy's startup log before trusting a measurement. The shipping write gate
default is `min(4, cpus)`.

`FOXY_DB_POOL_IDLE` is inherited by the app, so exporting `FOXY_DB_POOL_IDLE=0`
before a run turns the connection pool off and gives a same-binary A/B against
the pooled configuration. The shipping idle limit is 6. Every row records
`db_pool_idle` when the variable was set, and comparisons never cross it.

Every run gets its own config directory below
`testkit/runs/<case-id>/<run-id>/config`. The runner refuses `%APPDATA%\Foxy`,
does not copy a database, and never deletes a repository target during cleanup.
Performance cases may intentionally mutate or redownload their configured
target, so review the case before running it. A case that should measure a
rotational disk needs an `evict-cache` operation ahead of the measured one:
the ledger's `cache_state` only records the iteration, and the payload a
`setup_once` download just wrote is otherwise served from the page cache.

Foxy is spawned inside a Windows job object with
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Graceful shutdown is still attempted
first, so a normal run exercises Foxy's real shutdown path, but no orphan can
outlive the runner even if the runner itself is killed.

## Measuring startup

GUI runs open at the normal saved Foxy position by default. To use a separate
position for this checkout, put a saved `window_state.json` in `.local/testkit/`.
An explicit window state supplied by the case takes precedence.

A case whose operation is `startup` restarts the app and reads the app's own
`SOL op=startup` timeline (`conventions/SPEED_OF_LIGHT.md` O8). Pair it with
`config_seed` so the launch it measures is one against a populated profile:

```json
{
  "config_seed": "C:/Users/<you>/AppData/Roaming/Foxy",
  "operations": [{ "op": "startup", "wait_timeout_s": 600 }]
}
```

The seed is copied into the run's isolated config directory once, before the app
starts, and the live directory is only ever read. Close Foxy first: the copy is
protected by `require_no_other_foxy`, not by a lock. See
[`examples/perf-startup.example.json`](examples/perf-startup.example.json).

Foxy ties saved repository check results and pending-update plans to the app
build that wrote them. The record is `check_cache_app_version.json` in each
game space (`app_version`, `git_hash`, `build_kind`, and `exe_blake3` of the
running binary). When that file is missing or does not match the running
binary, and `recheck_repositories_after_app_update` is on (the default, in
`app_settings.json`), startup deletes those results and the pending-update
rows, then remote-rechecks repositories that check on launch and writes a new
cache for the running build. A `config_seed` is copied once per run, so
iteration 0 of a startup case is that cold remote recheck whenever the seed's
stamp does not match, and later iterations in the same run see the new stamp.
Those later iterations no longer have the pending updates the seed started
with. For a warm startup or recheck that must keep the seed's saved updates,
set `recheck_repositories_after_app_update` to false in the seed, or write
the running binary's `app_version`, `git_hash`, `build_kind`, and `exe_blake3`
into each seeded game space's `check_cache_app_version.json` before the run.
Turning the setting off keeps the previous build's cache.

## Measuring memory

Every operation is bracketed by a process memory sampler, so memory is a
dimension of every perf row rather than something only a memory case records.
The reduced block lands in `summary.memory` and in the ledger row's `memory`;
the raw series is written to `memory-<iteration>-<operation>.json`.

`perf-memory-arma3-live` is the dedicated case: it seeds the live configuration,
then measures launch to sync verdict, a recheck of the largest repository, a
`ui-walk` through the views a user actually opens, and a no-change sync.

```powershell
foxy-testkit run --case .\testkit\cases\perf-memory-arma3-live.json --no-build
```

Read private commit, not working set: the OS trims resident pages under
pressure. Saved benchmark memory samples prefer private working set on Windows,
so their endpoint/peak values cannot stand in for testkit quiet-window private
commit. Compare the same phase and pending/preview state over repeated cycles.
An empty isolated `--config-dir` with the same renderer gives a separate empirical
base-state observation; it includes app/runtime costs and moves with eframe,
wgpu and the graphics driver. Do not subtract separately observed peaks to
invent an allocation minimum. `conventions/SPEED_OF_LIGHT.md` M1 owns the model;
`conventions/SPEED_OF_LIGHT_MEASUREMENTS.md` holds dated observations.

The memory watch continues through `memory_settle_ms`. `memory.cpu_s` includes
that tail, while the operation's elapsed time excludes it. An `fps` probe can
keep frames running briefly into the tail. Use the raw cumulative `cpu_series`
and a declared operation boundary for action-only CPU; retain the original
total and report the sampler's boundary precision. Keep renderer, view, frame
work and probe cadence fixed, and label forced-frame attribution cases.

## Deep profiling

A case with `"profile": true` runs Foxy with `FOXY_PROFILE=1`, and the run gains
`profile-<iteration>-<operation>.json`: a phase timeline, every statement through
the database seam split read/write and attributed to its phase, the instrumented
filesystem calls, and the app's own `PIPELINE SUMMARY` table parsed into rows.

The same profiler is what the "Extended diagnostics logging" application setting
turns on for users, together with debug-level records and periodic `RESOURCES`
samples; a user log with that setting on carries the `PROFILE` lines a
profiled case does. Per-call timing can cost roughly 5-10% on database- and
filesystem-bound lanes and may be inside noise on a network-bound lane. Measure
per lane; profiled and unprofiled rows are never comparable. Keep the profiled variant under its own case id
(`perf-db-parts-bulk-profiled` beside `perf-db-parts-bulk`) rather than toggling
the flag inside one history. See `CASE_FORMAT.md` for the field and for what the
filesystem instrumentation does and does not cover.

## Measurement table

`measurements` renders the curated table for
`conventions/SPEED_OF_LIGHT_MEASUREMENTS.md` from structured records rather
than hand-typed numbers: for every case ledger, the latest valid run reduced to
one line per operation lane (label, cache lane), with the SoL and its kind,
median elapsed, the accepted baseline it compares with (or `legacy`, `expired`,
`no lane`), the work counters, outcome, build and run id:

```powershell
foxy-testkit measurements                       # every case, Markdown
foxy-testkit measurements --filter tfr-scifi    # cases whose id contains the text
foxy-testkit measurements --json
```

Paste the rows that change a decision into the measurements file; keep raw
artifacts in `testkit/runs/`.

## Calibration

`calibrate` measures the independent references a row's calibrated ratios
cite (`conventions/SPEED_OF_LIGHT.md`, Baselines B1, B2/B3, B4, B6) and keeps
them in `testkit/ledger/calibration.json`, one entry per lane with a dated id
and the environment fingerprint:

```powershell
foxy-testkit calibrate --case .\testkit\cases\perf-redownload-small-ssd.json
foxy-testkit calibrate --case .\testkit\cases\perf-tfr-scifi-stale-check-hdd.json --lanes disk
foxy-testkit calibrate --case ... --lanes network --seconds 30 --connections 96
```

`network` loads the origin with 2 MiB range requests over its largest files
(one connection, the 8/24/48 curve, then the request budget) and records the
sustained plateau rate; `latency` records connect, fresh and reused
`repo.json` request times; `disk` writes, unbuffered-reads and warm-reads a
1 GiB file beside the case's repository path, single-reader and one reader
per core (so run it once per volume); `hash` measures compute-only BLAKE3 and
MD5; `metadata` enumerates the repository tree twice (first pass and warm
entries per second, per volume); `db` inserts and deletes 200k part rows in a
throwaway Turso database on the case volume, with a keyed-update pass in
between (insert, update and delete rows per second at gate 1, per volume);
`hosts` records connect, fresh and reused request times for any list of URLs
(`--hosts https://a/repo.json,http://b/repo.json`, the case address when
omitted), HTTPS included, one entry per host under `lanes.hosts`.
`https_loopback` measures TLS handshake, fresh request and kept-alive reuse
against a local fixture with a new trusted CA for each run. Its
`https-loopback-ipv4` id is a protocol control, not a remote-host reference. Run the
network lane with nothing else on the path. Every
later run selects the lanes that match it and derives `sol_calibrated` on
the row (see `LEDGER_FORMAT.md`); recalibrating retires the baselines that
cited the old lanes.

`device_io` separately measures one-megabyte random unbuffered reads and a
mixed random-read/durable-write workload on the case volume. It records its own
volume-keyed reference so these diagnostics do not replace the sequential
`disk` bound used by existing ratios. On non-Windows hosts, unbuffered fields
remain `null`.

## Replay

`replay` rebuilds ledger rows from artifacts an earlier run already wrote, in
milliseconds and without running Foxy at all. It is the fastest way to verify a
change to a parser, a metric, a threshold, or a ledger field, and it checks that
change against every recorded run rather than one fresh one:

```powershell
foxy-testkit replay .\testkit\runs\perf-db-refresh-main\20260909T045957Z-07cbda32
foxy-testkit replay --all
```

Each ledger row carries `derived_schema_version` (currently version 8). Replay reports a rebuilt row
from an earlier schema as an intentional migration, while any difference within
the current schema still makes `--all` exit non-zero. `case_hash` and timestamps
are excluded. UX runs have no rows and are reported as skipped.

## Local origin

A case may serve its own repository from `testkit/origin/data/<name>` instead
of depending on a remote server whose published payload can change between
runs. Build a mirror with:

```powershell
foxy-testkit mirror --upstream http://host:8080/mody/Repo/ --output .\testkit\origin\data\my-mirror --repo-name "My Mirror" --force
```

The default mirror is manifests only (`repo.json`, `foxy_addons.json`, and each
mod's `foxy_addon.json`). That is the whole input to a metadata rebuild, so the
database lane gets every part row the real repository would produce for a few
MB on disk. Pass `--payload` when a case needs real bytes. Generate a row-heavy
origin instead with `foxy-testkit synthetic`.

`synthetic` writes flat `.bin` files by default, which produce one manifest part
each. Pass `--pbo-entries N` to write PBOs of `N` entries instead: the repository
generator splits a PBO into one part per entry, so part rows scale with entries
rather than with payload size. `--entry-bytes` sets the payload behind each
entry.

For a versioned multi-mod case that changes only selected addons, repeat
`--mod-seed` once per mod; payload under each mod then depends on its own seed.
Case `origin.synthetic` versions accept the corresponding `mod_seeds` array.

```powershell
foxy-testkit synthetic --output .\testkit\origin\data\synthetic-parts --mods 96 --files-per-mod 8 --pbo-entries 562 --entry-bytes 64 --force
```

That is 433 248 part rows in 42 MB, matching a real 96-mod repository row for row
while moving three orders of magnitude fewer bytes. It is what
`perf-db-parts-bulk` uses to exercise the deferred bulk part insert, which is the
largest single write Foxy performs.

Large files are written in 8 MiB pieces, so `--file-bytes 2147483648` is fine.
`--tail-file-bytes` can give the final flat file a different size for an uneven
final-wave case; it is unavailable with `--pbo-entries`. `--mode swifty` makes
the generator publish the legacy MD5 layout
(`mod.srf` per mod, no `foxy_addon.json`) for a hash-algorithm lane. The
distribution and algorithm cases document their generator lines in `notes`:
`synthetic-tiny` (16 x 2000 x 8 KiB), `synthetic-large` (one 2 GiB file) and
`synthetic-md5` (8 x 50 x 1 MiB, swifty mode). The oracle reads FoxyMode
manifests only, so an MD5 case keeps the `expected_files` guard instead.

An `origin` block can also carry `delay_ms`, which holds every response back
that long: with an `extra_repositories` entry marked `"unreachable": true`
(a closed port, no manifest probe) that is the adverse-origin startup graph
(`perf-startup-adverse-origins`).

Set `burst_after_bytes`, `burst_first_bps`, and `burst_second_bps` together
to pace each `.bin` response through two body-rate phases. The runner records
per-operation `origin_burst` phase bytes, summed response service time, observed
rates, and cap overshoot. Concurrent ranges make these phase times different
from the enclosing download wall time.
`perf-synthetic-origin-burst-ssd` uses a 64 MiB synthetic file, checks each
phase across the app's range requests and the independent payload oracle, and
keeps this variable-rate lane separate from a steady-rate network calibration.

Two repositories that publish the same addons (a repository space, or two
standalone repositories installed into one folder) are two copies of one
origin under one root. `perf-sibling-shared-folder-check` serves
`testkit/origin/data/sibling-synthetic/` with `repo-a/` and `repo-b/`, both a
plain copy of `synthetic-writes`:

```powershell
Copy-Item -Recurse .\testkit\origin\data\synthetic-writes .\testkit\origin\data\sibling-synthetic\repo-a
Copy-Item -Recurse .\testkit\origin\data\synthetic-writes .\testkit\origin\data\sibling-synthetic\repo-b
```

The case downloads `repo-a`, then checks and updates `repo-b` through the
operation-level `repository` field; the second repository must come out clean
with no hashing and no failed pipeline.

A case declares `"origin": {"root": ..., "port": ...}`; the runner serves it
in-process for the life of the run, so there is no origin process to leak. Serve
one by hand with `foxy-testkit origin --root <dir>`, and measure the server
itself with `foxy-testkit origin bench`.

A FoxyModeV1 repository publishes its mod list in `foxy_addons.json`.
`repo.json`'s `requiredMods` / `optionalMods` are the legacy Swifty path and
are normally empty, so anything that reads a mod list from `repo.json` alone
will see an empty repository.

Real cases, ledgers, baselines, and run artifacts are ignored because they can
contain machine paths, server credentials, and large logs. Copy an example into
`testkit/cases/`, replace placeholders locally, then run it.

The explicitly audited accepted HDD Auto hash baseline is committed at
`testkit/ledger/perf-tfr-scifi-cold-auto-hash-hdd.gui.release.wal.gate-4.baseline.json`.
Its reproducible case template is
`testkit/examples/perf-tfr-scifi-cold-auto-hash-hdd.example.json`; set
`FOXY_TESTKIT_REPO_URL` and `FOXY_TESTKIT_HDD_PAYLOAD` to the matching origin
and HDD payload path before running it. The baseline records seven evicted
integrity rechecks at a 25.21 s median. Its calibrated hash ratio exceeds one,
so use the elapsed time as the accepted comparison until the B2+B6 reference
is reviewed.

The GUI driver injects discrete input events. A clean scroll case is useful
evidence, but it cannot prove that interactive hover, momentum, and DPI paths are
free of every egui multi-pass issue.

## Watching the animations

`examples/ux-animations-test.example.json` is a showcase for a person to
watch, not a check. It walks the progress animations scene by scene, for about
four minutes:

1. a Check for updates into the empty payload folder: the verification map,
   the light running around the border, the sidebar's orb of triangles and its
   single row of triangles, then the finished banner's flare;
2. a 4 Mbps download, held by a `download-transferring` wait until bytes flow,
   first behind the Updating banner, then in the update view's mana triangles,
   including the paused state, and then the same download seen from the
   repository list;
3. a cancel, where the bubbles sink;
4. a faster download to the end, for the completion surge;
5. an integrity recheck and 6. a quick check;
7. a repository space Recheck all, run as a row of triangle blocks.

It turns `stable_render` off so the animations move, opens each scene with a
`caption` step naming it and what to watch, holds each scene with `pause`
steps, and saves `screenshot-<step>.png` after every step in the run
directory, so review notes can name the frame they mean. It serves
`testkit/origin/data/` as one origin and needs `synthetic-parts`,
`sibling-synthetic`, `synthetic-tiny`, and `synthetic-large` there (see Local
origin above). Close any other Foxy first and keep the window in view:

```powershell
Copy-Item .\testkit\examples\ux-animations-test.example.json .\testkit\cases\ux-animations-test.json
cargo build -p Foxy --bin Foxy --release
foxy-testkit run --case .\testkit\cases\ux-animations-test.json --no-build
```

Each run fills about 350 MB of its run directory (the 43 MB download, the
database, and the screenshots); delete old runs under
`testkit/runs/ux-animations-test/` once reviewed.

## Kit correctness

The kit's own gates run from `cargo test -p foxy-testkit -p foxy-testkit-oracle`:

- `tests/oracle_independence.rs` walks `cargo metadata` and asserts every crate
  the oracle resolves to comes from a registry, so the oracle can never share an
  implementation with the code it verifies. `cargo-deny` cannot express this
  because its bans check skips path dependencies.
- `src/collect/snapshots` pins every log parser with `insta` against real
  recorded slices in `tests/log-corpus/`. Refresh with `cargo insta review` only
  when the log format changed on purpose.
- `tests/driver-corpus/` holds real `agent-gui` responses. The kit mirrors the
  driver types rather than importing them, so a Foxy change that breaks the wire
  contract fails here instead of compiling clean. Refresh the corpus in the same
  commit as a deliberate driver change by setting
  `FOXY_TESTKIT_DRIVER_CAPTURE=<dir>` for a run and copying the envelopes in.

See [CASE_FORMAT.md](CASE_FORMAT.md), [LEDGER_FORMAT.md](LEDGER_FORMAT.md), and
[OPTIMIZATION_LOOP.md](OPTIMIZATION_LOOP.md).
