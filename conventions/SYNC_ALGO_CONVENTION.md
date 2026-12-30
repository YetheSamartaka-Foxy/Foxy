# Foxy Sync Algorithm Convention

This document is the canonical convention for Foxy's repository update system.
The settled [hash-check contracts](HASH_CHECK_CONTRACTS.md) define H1-H18 and
are acceptance criteria for future gap reviews, which must investigate uncovered
interactions rather than repeat those choices.
Load it before changing quick scan, remote refresh, tree hashing, download
queue construction, delta patching, full downloads, pending updates, or
post-download finalization.

The goal is simple:

1. Be fast when nothing changed.
2. Be precise when something changed.
3. Avoid part-level work until a file is already proven suspicious.
4. Avoid remote metadata work unless the repository checksum says it is needed.
5. Never let stale download targets, stale patch plans, or stale hashes decide a
   user's update state.

## Source of Truth

Bulk updates retain their exact pending repository instance through asynchronous
linked-folder review; a deferred preview is not a failed start. Completion belongs
to the captured active instance even if rows move. Write binding captures both the
installation root and its repository-space shared root and still requires explicit
approval for links used by selected managed addons below either root. Unrelated
Workshop links and other repository members' addons do not join the write scope.
Moving a queued member cannot retarget work
already running under the previous roots.

This convention owns the intended behavior for these current code areas:

- `src/core/api/quick_scan/`
- `src/core/api/sync_pipeline/pipeline.rs`
- `src/core/tasks/remote_repository.rs`
- `src/core/tasks/remote_mods/`
- `src/core/tasks/remote_files.rs`
- `src/core/tasks/remote_file_parts/`
- `src/core/tasks/calculate_hashes/`
- `src/core/tasks/delta_patch/`
- `src/core/tasks/download_files/`
- `src/core/models/download_target_file*.rs`
- `src/core/models/download_patch_*.rs`
- UI and CLI entry points that start `SyncMode` runs

When code and this document disagree, the code should be changed to match this
document unless the document is intentionally revised first.

Current schema note: Rust code exposes file parts through `FilePartEntity` and
`FoxyModFilePart`; the backing SQLite table is still named `subfiles`.
Migration 20 drops the former `file_subfiles` junction table because each part
row now stores its owning `file_id` directly.

## Terms

### Remote Tree Checksum

The checksum published by the server in `repo.json` and mod/file/part metadata.
This is the server's authoritative state.

For legacy Swifty-compatible tree checksums, parent checksums are MD5 rollups:

1. Part checksums feed file checksums.
2. File checksums feed addon checksums.
3. Addon checksums feed repository checksums.
4. Children are sorted by `data_order`.
5. Parent checksum input is each child `local_checksum`/remote checksum in
   order.
6. Stored tree checksums are uppercase.

FoxyMode may use BLAKE3 for part content checksums, but the tree relationship
is still ordered and deterministic. The expected algorithm is chosen from the
remote checksum length where needed.

Part boundaries of files that are not PBO or PAC1 archives belong to the
server. They are 5 MB fixed spans by default, or content-defined spans
(`"chunking": "content"` in the server config, `foxy_formats::ContentChunker`)
whose boundaries move with inserted or removed bytes. The client never
re-derives these spans: it hashes local bytes at the published
`remote_start`/`remote_length`, and delta planning matches moved content
through the checksum-and-length copy pool. Never add client logic that assumes
plain-file parts are 5 MB or that names them by size.

### Local Tree Checksum

The verified local equivalent of the remote tree checksum. It lives in
`local_checksum` on repositories, addons, files, and file parts (`subfiles` in
SQLite, `FilePartEntity`/`FoxyModFilePart` in Rust).

Local tree checksums are expensive because file verification can require
reading part byte ranges from disk. They are the only local values that may be
compared to remote tree checksums to decide exact download requirements.

### Local Content Hash

The fast local-only drift detector. It lives in `local_content_hash` on
repositories, addons, and files.

It is never compared to a server value. It only answers: "Does the local disk
state still look like it did the last time this entity was tree-hashed?"

It is stored for every file and addon that was just tree-hashed, including
those whose tree checksum differs from remote. An outdated-but-untouched file
is a confirmed pending update; its stored part state stays a true description
of the local file until the fingerprint drifts, so re-reading it on every
quick scan buys nothing. Update detection never reads the content hash: it is
decided by `local_checksum != remote_checksum` and by file presence and size.

Local content hashes must be file and folder based, not part based:

- Addon content hash: fingerprint of the published files listed under the addon
  directory (normalized relative path, size, modified time). Unowned files,
  folders and Foxy temp artifacts never enter it, so a file that does not
  belong there differs from the baseline at every check until it is gone.
- File content hash: fast file fingerprint using file metadata plus sampled or
  full file bytes.
- Repository content hash: ordered rollup of addon content hashes.

Part checksums are not part of the quick content hash layer.

The file fingerprint is taken by the hash pass itself: the part hasher copies
the eight sampled blocks out of the bytes it streams (`FingerprintTap`), and
reads a block back only when no part covered it, so the fingerprint costs no
second read and does not depend on the page cache. It is handed to the
content-hash refresh through the operation's `FoxyContext`
(`record_fresh_file_content_hashes` / `take_fresh_file_content_hash`). A
delta-patched file is fingerprinted the same way by the patch orchestrator
right after the output is promoted, and the fingerprint travels with its
`PatchedFileSegments` so a segment-verified file (`hash_source=segments`) is
never sampled either. The refresh samples the disk only for files no hash
pass in the same operation fingerprinted. On rotational media the eight
sampled reads per file cost more than a minute per few thousand files once the pass has evicted them; the
fingerprint describes the same bytes the tree hash does either way.

Hash reads parse an archive's layout through the same reader that hashes it,
so the table of contents and the payload after it are one read, and the
parts are hashed straight out of the reader's buffer. Existing files
(`PartSpanSource::DetectLocalLayout`) on a local disk are read around the
Windows cache (`direct_read.rs`: `FILE_FLAG_NO_BUFFERING`, aligned blocks,
several reads in flight on one overlapped handle, buffers pooled per run). On
rotational storage a `DiskTurn` lets one file issue reads at a time, from its
first read until its last is issued, so the head streams one file and the
next file's first read queues behind the current file's last. Freshly
downloaded files keep the cached reader, because their pages may still be
dirty in the cache. A file whose non-cached read fails is read again
through the cached reader, layout included, so a disk or filter driver that
refuses non-cached reads never turns into failed parts. The cached reader is 4 MiB, or 128 MiB with the
sequential-scan hint on rotational storage; it is also the fallback when a
non-cached open fails. On rotational storage the jobs run in order of each
file's first cluster, one sweep of the platter, with files that have no
extent of their own after them in path order; other storage runs files of at
least 16 MiB heaviest first and the small-file tail in path order. Order,
read size and reader never change which bytes are hashed.

Every hash run of a sync operation also refreshes a verified-hash record
(`verified_hashes.json` beside `database.db`, `verified_record.rs`): for each
file whose parts all matched the remote at the remote offsets, and whose NTFS
identity (volume, file id, size, write and change time, and the change-journal
USN where the volume keeps a journal)
was the same before and after the read, it stores that identity, a signature
of the manifest's parts and the fingerprint. A whole-database wipe leaves the
record in place. When the database holds no local state for a file, a sync
(unless the app setting `trust_verified_hashes`, "Skip unchanged files after a
database reset", is off) other than an integrity recheck or a force redownload
restores the file's
parts from the record instead of reading it, but only while the identity and
the parts signature are exactly as recorded. A repository's "wipe database
entries" also drops its folder's entries, so the next check reads every file.
The record proves the file was not written since it was read; it cannot see
a sector that decays without a write, which only an integrity recheck finds.

### Download Target

A transient row in `download_target_file` or `download_target_file_part`.
Download targets describe work for the current run only. They are not a durable
truth source and must not survive into later decisions as stale evidence.

### Delta Patch Plan

A transient per-file plan in `download_patch_file` and `download_patch_op`, with
patch artifacts under the Foxy temp patches directory. A plan can only be used
for the exact file version it was built for. Any validation failure falls back
to a full-file download.

## Core Invariants

Prepared queues require a complete enabled-addon file graph, including part rows
for every nonempty file. Local checksums matching newly published checksums do
not prove that the stored remote graph is unchanged or complete.

A Download first fingerprints the verified files of enabled addons that the queue does
not cover (`addons_with_changed_kept_files`). Any missing, resized or drifted file blocks
prepared-queue reuse and adds its addon to the pending scope of the quick
verify, so a file deleted or replaced after the check, which the watcher can
miss, is repaired instead of ending as an up-to-date repository. A failed check
counts as changed. Guarded by the `state-prepared-queue-local-delete-ssd` test
kit lane (oracle) and `addons_whose_kept_files_are_missing_or_resized_are_reported`.

Explicit pending-addon manifest refreshes bypass both repository skip gates and
the selected addons' unchanged-graph gate, even when published checksums match.
They also bypass conditional HTTP validators and the selected files' part-graph
reuse gate. Integrity metadata reads bypass conditional HTTP validators too.
Refresh those manifests before queue construction and unexpected-file cleanup;
unselected clean addons and ordinary clean startup scans keep their fast paths.

Repository index reads used by startup, refresh, and prepared-queue validation
request HTTP revalidation with `Cache-Control: no-cache`. A changed stored addon
version also forces an unconditional manifest read, even when that addon was
absent from the earlier pending scope. A prepared queue requires fresh canonical
repository and addon versions, matching addon membership, required/optional and
client-side flags, ordering, checksum mode, and repository-space path layout.
Both remote-refresh skip gates also compare those addon properties so a rejected
queue converges after the rebuild. Missing addon versions or an unavailable FoxyMode
index cannot authorize reuse. Local cleanliness alone cannot end a download
preparation before the remote gate.

After refreshing remote metadata, union the cached pending-addon hint with the
current instance's enabled addon tree mismatches before scoped bootstrap, local
verification, or queue construction. A server update can add pending addons
outside the startup payload; that payload must never hide the new work. A
repository whose part rows are staged as a fresh load (after a wipe, or a first
check over existing files) has every addon pending and nothing for the scope to
narrow, so its hash bootstrap still takes the whole-tree pass; the union keeps
scoping verification and the queue. Guarded by
`a_fresh_part_load_bootstraps_the_whole_tree_even_with_a_pending_scope`.

Before applying an addon manifest, validate nonnegative file/part spans and
contiguous ordered part coverage ending at the declared file length. Empty
entries remain valid, and whole-file manifests may omit parts. Retry invalid
metadata once without HTTP validators, including after a database wipe; reject
an invalid fresh response before file-row upserts or unexpected-file cleanup.

HTTP 404 and 410 during a file transfer stop the run without retrying the same
URL or reporting user cancellation. After all transfer and hash workers settle
and rollback finishes, invalidate the instance's enabled-addon remote checksums,
parent repository remote checksums, prepared targets, patch plans, pending
payload and cached manifest validators. Preserve file and part remote metadata
and untouched local state so the next update can refresh manifests, prune old
names and retain delta planning. Parents sharing the same addon rows must also
lose their remote checksum; a same-URL install in another folder is independent.
Content rollups do not include filenames, so unchanged published checksums
cannot veto this recovery. A failed addon manifest fetch keeps its remote
checksum empty, and an incomplete refresh must fail before downloading.

1. `repo.json.checksum == repositories.local_checksum` describes the previously
   verified local tree. Remote metadata can retain its fast path when the addon
   index and graph agree, but manual Refresh still checks current local drift.
2. `repo.json.checksum != repositories.local_checksum` means more work is
   needed, but it does not automatically mean full remote metadata is needed.
3. If `repo.json.checksum == repositories.remote_checksum` and local tree differs,
   the remote metadata graph is unchanged. Use existing DB remote metadata and
   verify local state.
4. If `repo.json.checksum != repositories.remote_checksum`, the remote metadata
   graph may have changed. Fetch remote addon/file/part metadata only for the
   changed or forced scope.
5. `local_content_hash` is valid for any entity whose tree checksum was
   computed from the disk state the fingerprint describes, clean or not.
6. A file is tree-verified again only when its current fingerprint differs from
   the stored one (disk drift), its `local_checksum` is empty (a hash that
   never ran or failed), or it is outdated, present on disk, and some part
   without local state fits inside the local file. A tree hash gives every
   part that fits a local checksum (read at the entry's local span, else at the
   remote one), so such a part is state a manifest update lost and the delta
   planner cannot copy from; one local read replaces a full download. A file
   whose unhashed parts all lie past its end (a plain file shorter than its
   only part, or an outdated file the update grew) hashes to the same state
   again and is not re-read. A tree mismatch with an
   unchanged fingerprint and known part state is reported from the stored
   checksums with no disk read. Patch preflight and per-op checksum
   verification still catch a stale local part hash and degrade that file to a
   range download, never to a wrong file.
7. Quick scan must never read part ranges. It can read addon folders and file
   metadata/content samples only.
8. Tree hash verification must be targeted to suspicious files whenever
   possible.
9. Targeted tree operations must not load unrelated file/part rows. They may
   load all repository/addon rows needed for correct rollups, but file and part
   rows must be scoped to affected addons or affected files.
10. Repository-level rollups must never be computed from a partial addon set.
    If the tree is scoped and not all addons are present, update file/addon
    state only, or load enough addon state to roll up safely.
11. Part-level mismatches decide patch/download granularity only after targeted
   tree verification.
12. Download targets and patch plans must be deleted before a new scoped run and
    after a successful run.
13. Patch-first execution is an optimization. Full-file download is always the
    correctness fallback.
14. Pending update cache is derived state. It may speed UI startup, but it must
    be invalidated or recomputed by the startup check, a clean quick scan, clean
    tree verification, a successful download, repository removal, or local path
    changes. A saved pending update is provisional until that startup check
    finishes. The cache belongs to the Foxy version that wrote it
    (`check_cache_app_version.json` in the game space). When that version
    differs from the running build and "Recheck repositories after a Foxy
    update" is on (the default), startup deletes the pending-update rows and
    the saved check results, records the running version, and remote-rechecks
    repositories that check on launch so the new cache is theirs. Turning the
    setting off keeps the previous version's cache.

### Addon Enabled State

`addons.enabled` is the durable scope signal for every DB-only read: quick scan
readiness, the repository content-hash rollup, and the pending update scope. It
must reflect the caller's effective addon selection, not just the value the
remote manifest last published.

Every sync run persists the caller's selection into `addons.enabled` before the
pipeline reads it. A remote metadata rebuild is skipped whenever the remote
checksum is unchanged, so the rebuild alone is not a sufficient write path.

The background quick-scan worker does not persist a selection; it reads
`addons.enabled` as the last sync left it. So the UI compares each instance's
enabled-addon fingerprint (`Foxy::addon_selection_fingerprint`, after the
selected profile) with the one the database last stored. A sync start records
the fingerprint. A change found when `repositories.json` is saved queues a
`QuickCheckOnly` sync for that instance, which persists the new selection and
refreshes the status. It starts only when the sync slot and every queue that
needs it are idle (`addon_selection_check_blocked`), and only for an instance
whose status is already known.

## Layered Decision Model

The system has four verification layers. Each layer may early-exit or escalate
to the next layer.

### Scoped Tree Loading Contract

Tree loading is one of the most expensive operations in large repositories.
Targeted update paths must distinguish between three scopes:

| Scope | Required rows | Allowed use |
| --- | --- | --- |
| Full repository tree | repository, all addons, all files, all parts | integrity recheck, first full bootstrap, full content-hash repository rollup, fallback repair |
| Addon-scoped tree | repository plus only affected addons/files/parts | pending-addon quick verify, unexpected-file scan, targeted bootstrap, queue rebuild |
| File-scoped tree with full addon headers | repository, all addon rows, affected file/part rows | partial file hashing where repository/addon rollup correctness must be preserved |

Rules:

1. A pending update cache may scope work to affected addon names, but only as a
   hint.
2. A clean scoped result may not clear the update state when cached targets
   still exist; run a full quick verification first.
3. Partial hash repair should load file/part rows only for requested files, but
   keep enough addon/repository rows to recompute ordered parent checksums.
4. Scoped content-hash refresh may persist file/addon content hashes for the
   scoped entities, but it must not rewrite repository `local_content_hash` from
   a partial tree. After an addon-scoped hash bootstrap, the pipeline reloads a
   file-scoped tree with full addon headers instead, so the refresh rolls the
   repository baseline up from the refreshed addons and the stored hashes of
   the rest. Skipping the rollup leaves the repository baseline empty, and the
   next quick scan re-samples every file to rebuild it.
5. Full tree loading is acceptable only for full integrity modes, first-time
   full bootstrap, or explicit fallback when scoped mapping is impossible.

### Minimum Work Planner

Every sync mode should build an explicit work scope before doing expensive work.
The scope is a monotonic plan: it may widen when evidence proves the original
scope was too narrow, but it must not silently widen to the full repository for
convenience.

The planner tracks:

- addon names from pending update cache, remote addon-list changes, or quick
  scan mismatches
- addon IDs resolved from the current DB graph
- file IDs proven suspicious by quick scan, manifest diff, or download results
- whether the remote graph is unchanged, partially changed, incomplete, or
  unknown
- whether repository-level rollups require complete addon state

Scope widening rules:

1. Pending cache gives the first addon-name scope for download mode.
2. A clean scoped quick scan with no cached targets can stop.
3. A clean scoped quick scan with cached targets widens to full quick scan
   before clearing update state.
4. A remote addon-list diff widens the scope only to addons whose remote
   checksum, enabled state, path identity, or DB link state changed.
5. Missing DB links widen to the affected addon or file set when they can be
   resolved from metadata.
6. Full repository scope is allowed only for first sync, explicit integrity
   mode, complete baseline bootstrap, or corruption repair where scoped mapping
   cannot be trusted.

The work scope should be logged once per major stage with counts for addons,
files, parts, and the reason the scope widened.

### Remote Addon-List Diff Contract

Remote metadata refresh must avoid fetching per-addon file manifests until the
repository-level addon list proves an addon needs deeper work.

After fetching `repo.json` or `foxy_addons.json`, compare the remote addon list
to the stored addon rows and repository links:

1. If an addon is new, removed, newly linked, unlinked, renamed, moved, enabled
   state changed, or its remote checksum changed, mark that addon changed.
2. If an addon remote checksum equals stored remote checksum and local path
   identity is unchanged, keep its existing file/part graph.
3. If an addon is changed, explicitly forced by recheck level, or DB graph is
   incomplete for that addon, fetch only that addon's file manifest. Pending
   local mismatch alone should reuse the existing remote graph when the addon
   remote checksum and graph completeness prove it is still valid.
4. If only repository-level metadata changed but addon checksums and links are
   unchanged, update repository metadata and skip all mod/file/part fetches.

This keeps ordinary remote updates proportional to changed addons instead of
repository size.

### Pending Scope Payload

The pending update cache should carry enough scope to avoid rediscovering the
same work on the next click.

A pending payload may include:

- addon name
- addon ID when known
- suspicious file IDs
- expected transfer bytes
- remote repository checksum seen when the payload was created
- remote addon checksum seen when the payload was created
- whether unexpected local files were detected
- whether tree verification already ran for the file set

Validity rules:

1. If the current `repo.json.checksum` differs from the payload checksum, keep
   the addon names as a hint but re-run the remote addon-list diff.
2. If addon path identity changed, discard file IDs for that addon.
3. If quick scan proves the scoped payload clean, clear it only after stale
   targets are also cleared or a full quick scan confirms clean state.
4. If download fails or is cancelled, preserve the payload with the remaining
   addon/file scope.

### Layer 0: Metadata Readiness

Purpose: decide whether quick local checks are even meaningful.

Readiness answers booleans, so it must be computed with queries that can stop at
the first row that settles one. Part-level readiness in particular contributes
only "is any remote part checksum missing" and "is any part still unhashed", and
both are already decided whenever the addon or file level is missing. Counting
every part row to reach those two answers is a full-table read on the launch
path; probe with `LIMIT 1`, and skip the probe when a higher level has already
decided.

Every readiness check in this layer is scoped to the repository's **enabled**
addons, exactly like the diff it gates. A deselected optional addon is never
downloaded, so its files can never earn local tree checksums, part checksums or
content hashes; counting it here would leave the repository permanently
ineligible for the fast path and force a manual recheck on every launch.

Required DB state (enabled addons only):

- repository row exists
- repository has linked addons
- addon rows have non-empty `remote_checksum`
- each enabled addon has linked file metadata or an accepted empty manifest
- file rows have non-empty `remote_checksum`
- part rows exist and have non-empty `remote_checksum` when the manifest uses
  parts
- local tree baseline exists, unless this run is explicitly allowed to bootstrap
- local content baseline exists for quick scan

The repository content-hash rollup follows the same scope: it is computed from
the enabled addons' content hashes only.

Early exits:

- If remote metadata is missing, do not quick scan. Run remote metadata refresh
  or initial bootstrap.
- If local tree baseline is missing, initialize tree checksums once.
- If local content baseline is missing but tree is clean, refresh content hashes
  from the current clean tree.

### Layer 1: Remote Repository Gate

Purpose: decide whether remote metadata needs to be fetched.

This layer fetches only:

```text
<repository_url>/repo.json
```

Then it compares:

```text
repo_json.checksum vs repositories.local_checksum
repo_json.checksum vs repositories.remote_checksum
```

Decision table:

| State | Meaning | Required action |
| --- | --- | --- |
| no DB repository row | first sync | fetch full metadata |
| DB graph incomplete | bootstrap or repair | fetch missing metadata |
| `repo_json.checksum == local_checksum` and baselines complete | local repo is verified current | early exit, no mod/file/part fetch |
| `repo_json.checksum == remote_checksum` but `local_checksum` differs | remote unchanged, local drift or incomplete local hash | skip remote metadata; run local quick/tree path using existing DB remote graph |
| `repo_json.checksum != remote_checksum` | remote changed | fetch remote metadata for changed or forced scope |
| forced integrity recheck | user requested full verification | fetch remote metadata and recalculate tree according to mode |

Important rule: remote recheck must not fetch every `mod.srf`,
`foxy_addon.json`, or part list merely because the user clicked recheck. The
repository-level checksum decides whether deeper remote fetches are needed.

The repository checksum alone never proves the stored remote graph is current.
Both skips (clean early exit and "remote graph unchanged") also require every
addon `checkSum` in the addon list already fetched with `repo.json`
(`foxy_addons.json`) to equal the stored `addons.remote_checksum`; a
difference forces a metadata rebuild scoped to the changed addons. Repositories
sharing a folder make this reachable: a sibling's download can bring the local
files to the new version first, so `repo_json.checksum == local_checksum` holds
while the stored file rows still describe the old manifest, and every later
recheck would skip again and leave the stale rows (old lengths and checksums)
deciding pending state and download sizes forever.

"DB graph incomplete" uses the same definition as Layer 0: enabled addons with
file rows but no part rows at all, and no deferred part rows buffered in the
running process, is an incomplete graph even when every file carries a remote
checksum. A deferred rebuild writes file rows inline and holds the part rows in
memory until the hash bootstrap persists them, so a process exit or a skipped
hash pass can leave exactly that shape behind; the gate must rebuild it, or a
local tree hash can never be produced and every sync re-reads the whole
repository for nothing (Layer 3 hashes whole files against part rollups).

### Layer 2: Quick Local Content Check

Purpose: detect local disk drift cheaply and decide which addons/files deserve
tree verification.

This layer is local-only. It must not fetch remote files or part manifests. It
must not read part ranges.

Algorithm:

1. Load repository, linked enabled addons, and stored `local_content_hash`.
2. If the caller supplied a work scope, load and hash only those addons first.
3. Compute current addon folder fingerprints for enabled addon directories in
   scope, keeping the folder listing of the same walk.
4. Review every folder whose fingerprint differs from the stored addon
   `local_content_hash` or that still holds a file the last manifest update
   dropped (`quick_scan::folder_review`). Compare the listing with the stored
   file lists without opening a file:
   - a file that does not belong there becomes a pending `Deleted` row
   - an addon whose published files still match its baseline needs no deep
     scan, whatever else lies in its folder
5. If no addon is left to deep scan, none has a tree mismatch and no file is
   offered for removal, early exit clean.
6. For each addon with a published-file mismatch, missing folder, or existing
   tree mismatch:
   - load expected file rows for only that addon
   - detect missing expected files
   - detect size mismatches
   - compute fast file content hashes only for expected files in that addon,
     including a file whose size differs when its last tree hash stored a
     fingerprint, so an outdated file whose fingerprint still matches is not
     read again
7. For each suspicious file, add the file ID to `files_needing_tree_verify`.
8. If `auto_tree_verify_on_mismatch` is enabled, run targeted tree hash
   verification for `files_needing_tree_verify`, then rerun quick scan once.
9. If quick scan proves the addon folder changed but all expected files are
   still valid and only harmless content baseline drift occurred, update the
   addon content hash baseline.
10. Persist pending update summaries only from the final quick scan result.

Minimum work rules:

- Do not enumerate file rows for addons whose folder fingerprint matches and
  whose tree checksum is clean.
- Do not look for extra files in a folder whose fingerprint matches: the
  baseline covers published files only, so a match proves there are none.
- Do not walk a folder again or open a published file because an extra file
  lies beside it. The listing from step 3 and the stored file lists decide.
- Do not compute file content hashes for every file in an addon when missing
  file or size checks already prove the addon needs update, unless file-level
  narrowing is required for patch planning.
- If a persistent addon hash cache miss occurs because the root fingerprint is
  volatile, compute only that addon's fresh folder hash and update the cache
  after the final clean result.

Quick scan outputs:

- clean result: no pending updates, clear pending cache
- suspicious addons/files: pending update summary, optional targeted tree verify
- missing addon folder: pending full addon update
- files that do not belong in an addon folder (dropped by an earlier manifest,
  left by an older version, or added by the user): pending `Deleted` file rows
  with zero transfer bytes, preserved until Update is approved

Checks, the update plan and the removal share one answer to what may go:
`unexpected_files::unowned_entries` (listed files whose normalized path no known
repository addon publishes) and `removal_rules::RemovalRules`. Never add a
second definition: a file that only the check offers stays pending forever, and
one that only the plan removes was never shown to anybody. The rules leave out:

- files in `kept_files`. Unchecking an addon stores each file listed for it
  when the update starts, before anything can fail or pause, because a retry
  knows nothing about the choice. A new file beside a kept one is still offered.
- files in a folder that a saved repository starts its custom game from
  (`Repository::game_build`), unless this repository once published them. The
  game writes its saves and logs there.
- files in a folder that another saved repository also installs into while the
  database lacks its file list, as after a wipe. That repository may own them, so
  they wait for its next check. One that was only added, never checked or
  downloaded, or that publishes the addon empty holds nothing back. Files this
  repository itself dropped are offered either way. Both folder rules compare
  real folders, under a repository's own path and its space's shared path, never
  the URL alone.
- operating system files (`Thumbs.db`, `desktop.ini`, `.DS_Store`, `._*`) as the
  only reason to update. They go along with other removals.

The rules find the saved repositories through the game space of the context
(`with_manifest_cache`). A check that cannot read them, or was started without a
game space, stays incomplete and offers nothing.

Pruned addon-file links retain the prior file records, matched by both remote
addon path and local folder. They tell a formerly published file from an added
one, but a database rebuild loses them, so detection must never depend on them.

Older versions saved baselines over the whole folder, extras included
(`FOXY_ADDON_FOLDER_HASH_V3`). Such a baseline still proves the published files:
the review offers the extras it absorbed and replaces it once, without a content
check. A migration that reads payloads or keeps the old baseline is a regression.
A baseline saved before the server dropped a file, or before a neighbour
published one into the folder, proves the rest in the same way.

The shared download-target estimator retains deletion rows from the current
diff, including addons with no transfer targets. Startup must persist that
complete result so subsequent scoped checks and the first prepared update
include cleanup alongside downloads. An addon that only removes files
(`ModDiffSummary::only_removes_files`) needs no transfer queue, patch plan or
file tree.

Quick scan must use the cheapest available cache:

1. Per-worker shared memory addon hash cache.
2. Persistent addon hash cache, keyed by stable addon root fingerprint.
3. Fresh addon folder fingerprint.

Cache correctness rule: a cache hit is valid only when the root fingerprint
matches the current folder state. A volatile or ambiguous fingerprint must miss,
not produce a false clean result.

Cache cost rule: the persistent cache's root fingerprint and the addon content
hash read exactly the same directory metadata, so they come from one recursive
walk. Validating the cache must never cost a second traversal, or a hit is only
half as cheap as a miss and the cache stops paying for itself
(`conventions/SPEED_OF_LIGHT.md` E8).

A tree-hash init the sync pipeline ran earlier in the same run is handed to
the quick scan as its pre-hashed set (`PreHashedFiles`), so the files it just
hashed are not verified a second time before they are reported. Files absent
on disk are excluded from the targeted init: they can never earn a tree hash
and are reported through the `!exists` path instead.

### Layer 3: Targeted Tree Hash Verification

Purpose: identify the exact files and parts that do not match the remote tree.

This layer may read local file byte ranges and part ranges. It must be scoped to
known suspicious files whenever possible.

Algorithm for a targeted file set:

1. Load a scoped tree for the target files. Keep all repository/addon rows needed
   for parent rollups, but load file/part rows only for affected files/addons.
2. Resolve target file indices from file IDs.
3. Hash parts for only those files.
4. Persist changed part `local_checksum`, `local_start`, and `local_length`.
5. Recompute file checksums from ordered parts.
6. Recompute affected addon checksums from ordered files.
7. Recompute affected repository checksums from ordered addons only when all
   addon rows required for the ordered rollup are available.
8. Refresh content hashes only for the files that were just hashed and the
   addons that contain them, reusing the fingerprints the hash pass recorded
   rather than sampling the files again. The unscoped full refresh survives
   only after the one-time full baseline init and the integrity recheck.
9. For a scoped content-hash refresh, persist scoped file/addon content hashes
   and recompute the repository `local_content_hash` only when every addon row
   is present (a file-scoped tree carries all addon headers; a mod-scoped tree
   does not).
10. Build or update download targets for files whose file or part tree checksums
   still differ.

Escalation to full tree hash is allowed only when:

- the local tree baseline is empty on first initialization
- the user requested integrity recheck
- DB corruption or missing links prevent safe targeted hashing
- a targeted path cannot map file IDs to tree nodes and correctness requires a
  full repair

## Startup Algorithm

Startup must not block first paint. Work that touches the UI runs after the
first rendered frame; work that does not - the database preflight and the
`repo.json` probe - starts as soon as the repository list is loaded, so its
latency hides under window and graphics-device creation instead of stacking on
top of it. See `conventions/SPEED_OF_LIGHT.md` O8 for the equation and the
measured split.

Two rules keep that safe:

- The early plan is skipped entirely when the database must not be opened: a
  process-lock conflict, or a schema generation that needs the wipe prompt.
- Only one plan runs per launch. The post-first-frame dispatch starts one only
  when the early plan did not.

For each configured repository:

1. Normalize repository URL with trailing slash.
2. Restore cached pending update payload if present, but treat it as provisional.
   When auto quick scan or auto recheck is on for that repository, startup
   confirms the saved update with the server even if `repo.json` is unchanged,
   including a repository the quick scan cannot check. Both settings off leaves
   the repository alone.
3. If auto remote recheck is enabled:
   - run the remote repository gate
   - if `repo_json.checksum == local_checksum`, finish clean for remote state
   - if remote changed or DB incomplete, enqueue remote refresh
4. If auto quick scan is enabled:
   - first run a cheap remote checksum probe against `repo.json`
   - if remote checksum differs from the stored remote checksum, or the
     repository has a saved pending update, do not quick scan as the final
     answer; enqueue a remote refresh
   - if remote checksum matches, there is no saved pending update, and baselines
     are ready, run quick local content check
   - if baselines are not ready and there is no saved pending update, skip quick
     scan and leave a clear reason in logs
5. Persist only final results:
   - clean quick scan clears pending cache
   - dirty quick scan saves pending cache
   - remote changed state should not be overwritten by a clean local quick scan

Early exits:

- No repositories configured: no workers.
- Repository not in DB: skip quick scan, remote refresh only if requested.
- `repo_json` probe timeout: do not mark clean or dirty from remote; fall back to
  local quick scan only if baselines are ready, and log that remote freshness is
  unknown.
- `repo_json.checksum == local_checksum` and content baseline ready: quick scan
  can finish in the addon-folder layer without tree work.

The probe has three answers, not two: **changed**, **unchanged**, and
**unknown**. Unknown is not unchanged. A server that is unreachable, a probe that
times out, an empty published checksum, and a checksum that cannot be compared
against local state all mean the same thing - nothing was learned - and
collapsing them into "unchanged" is how a real remote update goes unnoticed
until the user rechecks by hand. An unknown repository still runs its local quick
scan, but it is never *prevalidated*: prevalidation is the claim "nothing to
check here", and an unanswered probe does not earn it. Unknown keeps that local
verdict at launch. The same repositories are probed again in the session, 60
seconds after the startup checks settle and then every 15 minutes while they
stay unknown, off the paint path and never beside a sync, download, quick scan,
or queued startup recheck. A later answer uses the same routing as launch:
changed, or unchanged with a saved pending update, queues a remote refresh;
unchanged without one leaves the launch verdict in place. A repository leaves
the retry set once it answers, the user rechecks or updates it, it is removed,
or the game space changes. `SOL op=startup_probe_retry` records those retries
separately from `SOL op=startup_probe`.

Compare **remote against the last remote**, not remote against local. The
`repositories.remote_checksum` column holds the value `repo.json` published the
last time this instance was refreshed, so it is always the remote's own
algorithm and a difference means the published repository moved. The local
rollup is a fallback for an instance that has never completed a refresh, and it
is comparable only when both sides are the same width: a FoxyMode repository
stores a BLAKE3 rollup locally while `repo.json` may publish a SHA-1, and
comparing across algorithms can only ever produce a false verdict. Before this
rule the probe compared against `local_checksum` alone and skipped every
hybrid-checksum repository outright, which made those repositories permanently
unprobed rather than merely unknown.

Repository **spaces** have their own remote freshness, and it is not any
repository's. A server that adds, drops or re-flags an entry in
`repository_space.json` changes what the user is supposed to have, and no
`repo.json` reports that. Foxy fetches each configured space's manifest at
launch, every 30 minutes while it runs, and on demand from the space's **Refresh
from server** toolbar button and context menu item, always off the paint path
(`ui/app/repository/space_freshness.rs`). The change signal is the space
checksum: SHA-1 of the compact JSON `[name, imageChecksum, iconChecksum,
[[Name, Address, Requiered], ...]]`, published by `create-space` as
`spaceChecksum` and always recomputed by the client from the fetched content (a
hand-edited manifest can carry a stale value; a mismatch is logged and the
content wins). A refresh whose checksum equals the stored `manifest_checksum`
touches nothing. Otherwise it replaces the stored manifest (entries, name,
images, app update source) so the space offers what the server publishes, and
reports how the membership moved.
It never installs or removes a repository: adding or removing repositories on
the user's disk from a manifest they have not looked at is a change to their
installation, not a notification.

The **app's own** update is remote freshness too. A launch-only check leaves a
long-running session unaware of a release, so the check repeats while the
session runs: every 6 hours after an answer, every 15 minutes after a failure,
and never while a check, a download, or a staged installer is in flight.

The probe stage carries a whole-stage budget as well as a per-request timeout,
as a backstop for a probe that outlives its own timeout. The budget must stay
longer than the per-request timeout: cutting the stage first would abandon
repositories whose server is merely slow, and a slow server about to answer
"changed" is exactly the answer startup must not lose. Repositories still
unanswered when the budget elapses are treated exactly like a per-request
timeout: remote freshness unknown, the local quick scan decides, and the log
names how many were left.

A probe throws its `repo.json` body away once it has the checksum, and the
refresh it may schedule fetches the document again. That second round trip is
deliberate. Handing the probed body to the refresh would put a cached document
behind a general refresh entry point that a user-initiated recheck also calls,
so the one action a user takes when they distrust the automatic answer could be
served bytes fetched before they asked. Never let a startup-probe body answer a
later "is there an update now?" question.

## Manual Recheck Algorithm

Manual remote recheck means: "Tell me whether the remote repository differs from
my verified local repository."

Algorithm:

1. Fetch `repo.json`.
2. If checksum equals `repositories.local_checksum` and DB state is complete:
   - run quick local checking before deciding current local state
   - update cheap metadata fields if needed
   - persist the resulting pending state, or report incomplete verification
3. If checksum equals `repositories.remote_checksum` but differs from
   `local_checksum`:
   - remote did not change
   - run quick local content check
   - run targeted tree hash if quick scan finds drift
   - build pending update state from local tree mismatch
4. If checksum differs from `repositories.remote_checksum`:
   - fetch changed remote metadata
   - upsert remote addons/files/parts preserving valid local checksums
   - prune stale addon/file links and stale file parts from old manifests
   - run targeted tree verification for affected files/addons
   - build pending update state

Manual recheck must not perform a full hash of every file unless the local tree
baseline is missing or integrity mode was explicitly requested.

## Quick Check Algorithm

Manual quick check means: "Check local disk drift against my last verified
baseline."

Algorithm:

1. Do not fetch remote metadata.
2. Verify metadata and baseline readiness.
3. Run quick local content check.
4. If quick content mismatches exist, run targeted tree verification only for
   suspicious files when the mode requests automatic verification.
5. Persist pending update state.

If remote metadata is not ready, quick check fails incomplete, preserves pending
state and offers Refresh. It never fetches metadata to repair itself.

## Download Algorithm

Download means: "Make the local repository match the current remote repository."

Required inputs:

- normalized repository URL
- local path
- selected addon enable states
- current remote graph in DB or ability to fetch it
- pending update cache is optional and only scopes work optimistically

Algorithm:

1. Clear all download target and patch plan tables before building a new queue.
2. Run a scoped quick local verify:
   - if pending update cache exists, check those addons first
   - scoped quick verify must load only the pending addons' file/part metadata
     when it needs tree state
   - if scoped check is clean but cached targets exist, fall back to full quick
     verify before trusting the clean result
   - a clean local result still continues to the remote gate before clearing
     stale targets or reporting the update complete
3. Run remote repository gate:
   - if remote checksum equals local checksum, early exit clean
   - if remote checksum equals stored remote checksum but local differs, skip
     remote metadata fetch and use existing remote graph
   - if remote checksum differs from stored remote checksum, fetch remote
     metadata for changed or forced addons
4. Run post-remote quick verify:
   - use content hashes to scope suspicious addons/files
   - tree-verify suspicious files when required
   - reuse scoped tree state from bootstrap/hash repair where possible
   - persist pending updates
5. List unexpected local files only for pending addons, preserving any path
   another known sibling manifest owns. Plan preparation does not delete files.
6. Build download queue from tree mismatches:
   - file target for each mismatched file
   - part target rows for diagnostics and future partial support
   - patch plan rows for files where delta planning is valid and beneficial
7. If no pending updates remain, clear queue and early exit.
8. If pending managed-file updates exist but neither download targets nor
   approved cleanup work exists, fail loudly. A zero-transfer managed-file
   repair and an update that only removes files both remain valid.
9. Optionally back up affected addons before modifying files.
10. After update approval, validate enrolled linked targets, claim shared write
    ownership and open the rollback session. Remove planned extras through that
    session, then execute patch-first/full-download workers.
11. Hash final downloaded files incrementally using a tree loaded only when the
    first hash batch needs it.
12. Roll up affected addon and repository checksums, reusing the loaded tree
    instead of loading the full repository again.
13. Refresh content hashes for now-clean entities, reusing the same tree when
    it is complete enough for repository rollup.
14. Propagate checksums to sibling repositories sharing the same local paths.
15. Emit final diff and clear pending cache if clean.
16. Delete download targets and successful patch artifacts.
17. Commit rollback session.

Early exits:

- Remote gate clean before metadata fetch: retain the metadata fast path and
  finish local drift verification before reporting completion.
- Post-remote quick verify clean: stop.
- Empty download queue with no pending updates: stop.

Failure exits:

- Pending updates but empty download queue: fail.
- Backup failure: fail before modifying files.
- Download failure: rollback touched files.
- Cancellation: join the incremental hash worker first (it skips its final
  flush once a cancel is pending), rollback touched files, then clear the
  local hash baseline of every reverted file, so no checksum outlives the
  bytes it described. Invalidation includes every file row sharing that
  normalized local path, regardless of its remote checksum, plus their parts.
  Recompute affected addon and repository tree rollups from
  stored child checksums and clear only their content baselines in the same
  transaction. Keep parent tree checksums populated so recovery hashes only
  the invalidated files. Different-folder instances keep their state. Apply the
  same rule after a failed download restores files, including partial rollback failures. Guarded
  by `reverted_shared_files_invalidate_siblings_and_parent_baselines`. The
  pending-addon scope includes addons owning invalidated files alongside the
  cached pending work. Keep prepared-queue reuse when those files are already
  queued; otherwise rebuild within that addon scope. Keep the pending payload
  and patch plans for retry; load the payload using the repository instance's
  local path. A cancelled delta patch attempt keeps its plan
  (`planned`, not `fallback_full`) so the retry patches again. The rollback
  session records its state as a header manifest plus an append-only
  `journal.jsonl` (one line per registered, promoted, restored or committed
  entry); crash recovery replays the journal and ignores a torn last line.
  Once a managed update claims its targets, it owns them until rollback or
  commit settles. If another process edits a promoted target before rollback,
  restore the pre-update version anyway; a restore error remains unresolved
  recovery and cannot be reported as successful cancellation or readiness.
  Completed mods are also rolled back. A force-redownload retry may refetch
  their full payload so cancellation does not leave a partly updated repository.
- Integrity recheck: the hash pass takes the cancel receiver and exits with
  `outcome=cancelled` between batches.
- Hash bootstrap: the whole-tree, addon-scoped and targeted passes take the
  cancel receiver too. A cancel stops hashing between batches, waits for a
  running background part insert so the staged remote rows persist, and saves
  completed stable file results after identity/manifest validation. It never
  accepts partial addon or repository rollups as clean.

## Accepted queue, pause, and retry contracts

- A queued manual bulk run freezes the original target set and each target's normalized `(remote_url, local_path)` identity. Skip and report a queued target whose row was removed or now names a different instance. Membership changes after enqueue do not add targets. Resolve the current profile selection only when the unchanged instance starts.
- A paused repository instance is remembered per game space across close and restart. On explicit Resume, rebuild or validate current remote metadata and selected-addon coverage before transferring. Startup checks, scheduled jobs, manual queues, and bulk runs must honor the pause and leave the target pending.
- An update approval authorizes the latest publication for the selected addons. If the server changes the plan or byte estimate before transfer, refresh and rebuild the queue under the same selected scope. A stale plan is never reused; do not stop only because the estimate grew.
- After a retryable terminal failure, retry at most according to the app-global `retry_failed_downloads` option (default enabled) while the app stays open. Revalidate the plan before each attempt and show a countdown and Stop action. Exhaustion leaves pending work and a failure outcome. Explicit user cancellation does not enter this retry path.

## Remote Metadata Refresh Algorithm

Remote metadata refresh has two jobs:

1. Update the DB remote graph to match the server.
2. Preserve reusable local verification state when paths still refer to the
   same local files.

Repository stage:

1. Fetch `repo.json`.
2. Normalize URL and local path.
3. Upsert repository metadata. Keep the previous `remote_checksum`, or an empty
   value for a new instance. The fetched checksum is stored only after the
   addon data behind it has been applied, so a stored repository checksum means
   that refresh finished.
4. Check graph completeness without loading the entire tree.
5. If remote checksum equals local checksum and graph is complete, early exit.
6. If graph is incomplete or remote checksum changed, continue.

Addon stage:

1. Fetch addon list from `repo.json` or `foxy_addons.json` depending on FoxyMode.
2. Diff the remote addon list against stored DB addon/link state before
   fetching any per-addon file manifests.
3. Upsert addons by stable remote/local identity. An enabled addon whose
   published checksum changed keeps its previous `remote_checksum` until that
   addon's manifest is applied and its links are reconciled. A disabled addon
   has no manifest to apply, so its published checksum is stored in the upsert.
4. Preserve addon `local_checksum` and `local_content_hash` only when local path
   identity is unchanged.
5. Link addons to repository.
6. Skip disabled addons.
7. For enabled addons, skip file metadata fetch when:
   - addon remote checksum equals addon local checksum
   - addon remote checksum equals stored addon remote checksum
   - addon local path exists
   - addon content baseline exists
   - addon is not explicitly forced by recheck level
   - recheck level does not require addon refresh
8. In download preparation, pending addon names force a fresh manifest fetch
   even when their published checksums match the stored graph. A changed stored
   addon version also bypasses cached HTTP validators, including for addons
   outside the earlier pending scope. Other unchanged addons keep their graph.
   A remote recheck without a download plan (Recheck all, `repo sync --mode
   remote-refresh`) applies the manifests of the saved pending update's addons
   again (`reapplied_mod_manifests`), so stored metadata that disagrees with
   the server is rebuilt instead of keeping the update pending through every
   recheck. Unlike a forced refresh it revalidates the cached manifest and
   keeps each unchanged file's part graph, so a recheck after a wipe, whose
   saved update lists every addon, fetches and hashes nothing extra.

File stage:

1. Fetch `mod.srf` or `foxy_addon.json` only for addons that passed the addon
   stage as needing refresh. Manifest downloads have their own concurrency
   (`MANIFEST_FETCH_CONCURRENCY`), not the SQLite-sized mod task limit: the
   fetch writes nothing, and with few slots the small manifests queue behind
   the large ones. A sync keeps each manifest in the game space's
   `manifest_cache\` with the server's `ETag` / `Last-Modified` and sends
   them back; a `304` reuses the body from disk, so a check after a database
   wipe re-downloads nothing that did not change. A cached body that fails to
   parse is dropped and fetched in full; entries unused for 180 days are
   pruned.
2. Upsert file rows.
3. Preserve file local tree and content hashes only when local path identity is
   unchanged.
4. Reconcile `addon_files` links and prune stale links when safe. Skip the
   prune only when the repository instance linked no file before the rebuild.
   An empty `subfiles` does not prove that, because links outlive lost part
   rows, and an unpruned link keeps a file the server no longer lists missing,
   so its addon stays pending.
5. Diff the fetched file list before part processing. Mark changed only when
   file checksum, length, path identity, link state, or DB completeness changed.
6. Skip part metadata processing for a file when:
   - file remote checksum equals file local checksum
   - file remote checksum equals stored file remote checksum
   - local file exists with expected length
   - file part graph is complete
   - recheck level does not require file refresh

Part stage:

1. Load and upsert current manifest parts only for files that reached the part
   stage.
2. Preserve existing local part checksums unless remote part metadata changed.
   A clean file stores no part local checksums (its part state is derived from
   `files.local_checksum == files.remote_checksum`), so when its remote
   checksum changes the batch first writes that derived state onto the rows
   that keep their key. A row whose key changed because the manifest inserted
   or removed an entry before it takes the local state of the unclaimed old row
   with the same part path. Without this the delta planner finds no local part
   metadata and every updated file falls back to a full download.
3. Upsert file parts through `FilePartEntity`/`FoxyModFilePart`; do not
   recreate the removed `file_subfiles` junction table.
4. Delete stale `subfiles` rows no longer present in the manifest for those
   files.
5. Compare current part local checksums to remote part checksums.
6. Queue files with layout mismatch, file checksum mismatch, or part checksum
   mismatch.
7. Build delta patch plans for queued files when possible.

Deferred part rows:

- A rebuild into an empty `subfiles` may buffer the part rows in memory and let
  the tree hash bootstrap insert them in one pass. The rows are remote metadata,
  not hash state: every path that skips the hash pass (repository already
  complete, no hashable file on disk, first refresh before any download) must
  still flush them before the pipeline ends, and the flush must not depend on
  local files existing.
- When the verified-hash record may restore the files (trusted, on disk) and
  the repository has no `addon_files` links yet, the rebuild streams instead:
  each group of manifests fetched so far is upserted, applied, and its part
  rows committed together with its addon links while later manifests still
  download. Links must never land before their parts, because the
  completeness checks count files through `addon_files` and only probe for
  one part row. The rows stay in the deferred buffer, marked as committed, so
  the tree still takes them from memory and every flush skips them. Other
  checks hash long enough to hide the insert and keep the single flush.
- A hash pass that persists fresh staged rows, whole-tree or file-scoped,
  starts their insert in the background before hashing (skipping streamed
  rows) and afterwards writes local part state only for files whose parts do
  not derive clean from the file checksum. Writing every row again with its
  local state doubled the insert after a streamed rebuild.
- Both insert through `FoxyDb::bulk_insert_transaction`: its own retired
  connection with a 256 MiB page cache (the flush's whole speed-up: a 433k-row
  transaction spills at the pooled 16 MiB) and foreign keys off, so the caller
  checks inside the transaction that every referenced parent still exists.

Scope rule:

- A remote repository checksum change does not grant permission to recalculate
  every local addon. Fetch enough remote metadata to update the DB graph, but
  local hash repair and queue construction must stay limited to changed or
  forced addons/files.
- If the remote graph is unchanged (`repo.json.checksum ==
  repositories.remote_checksum`) and only the local tree differs, skip remote
  addon/file/part metadata fetches and operate from the existing DB graph.

## Delta Patch Planning

Delta planning happens after remote part metadata is current and before download
execution.

Inputs:

- target file row
- new remote parts
- old local part metadata snapshot
- current local file on disk

A plan is valid only if:

1. The target local file exists.
2. Old local part metadata contains non-empty local checksums and lengths.
3. New remote parts are sorted by `data_order`.
4. Operations cover byte range `0..file.length` exactly with no gaps.
5. Each op has non-zero length, except an empty entry (a zero-length part
   whose checksum is the digest of no bytes): it stays in the plan in its
   `data_order` place so the checksum rollups match, and transfer and apply
   skip it. An empty entry never forces a full download.
6. Copy ops point inside the current local file.
7. Insert ops define non-overlapping patch blob offsets.
8. Planned download bytes are less than full file bytes.
9. Savings meet the configured threshold.
10. Ordered target checksums roll up to the new file remote checksum.

Copy matching priority:

1. Same part display path, same length, same checksum.
2. Any old local part with same checksum and length.

Plan persistence:

1. Write patch artifact JSON atomically.
2. Create/truncate patch blob to planned insert byte length.
3. Save one `download_patch_file` row.
4. Replace all `download_patch_op` rows for the file.

If any step fails, do not block the update. Skip the patch plan and allow
full-file download.

## Patch-First Download Algorithm

For each download target:

1. If no patch plan exists, perform full download.
2. Load patch file row and artifact.
3. Validate DB/artifact file ID match.
4. Validate expected output size.
5. Load patch ops.
6. Validate operation coverage.
7. Validate planned target checksum rollup.
8. Preflight copy sources by sampling or checking copy op ranges.
9. If preflight fails, mark fallback and perform full download.
10. Download all insert-remote ranges into the patch blob.
11. Apply copy and insert ops into a temp output file. Adjacent copy ops that
    are contiguous in both source and output are streamed as one sequential
    run on a blocking thread with positional I/O; every part boundary is still
    hashed inside the stream, a part whose streamed hash misses its target is
    overwritten in place by the range download, and pause/cancel are checked
    per chunk. On a rotational destination at most two applies run at once.
12. Promote temp file atomically with rollback protection.
13. Verify final tree checksum from applied segment checksums.
14. On success:
    - mark done
    - clean patch artifacts
    - delete patch ops and patch file row
15. On any failure:
    - restore backup if promotion happened
    - mark fallback
    - clean patch artifacts unless diagnostics are enabled
    - perform full download

Patch fallback must never leave the target file in a partially patched state.

## Full Download Algorithm

Full download is the correctness fallback for every file.

1. Create or resume `*.foxy.part`.
2. Use simple sequential GET for small files (and any file when the server's
   session-level range check failed). Sequential parts resume from the part
   file length.
3. Use the ranged work queue for large files when the range check passed:
   the file is split into a uniform chunk grid, downloaded by parallel range
   workers, and completed chunks are recorded in a `*.foxy.part.meta` sidecar
   after their bytes are on disk. Ranged parts are pre-allocated to full
   length, so resume state comes only from the sidecar, never the part length.
   The grid is uniform per file but not fixed across files: `range_chunk_size_for`
   picks equal chunks whose count fills whole waves of the per-file worker
   ceiling, clamped to `[min_range_chunk, range_chunk_target]`. A file must
   never end on a partly populated wave.
4. Per-file range concurrency is a fair share of the global range budget:
   it grows as the queue drains so tail files and single-file downloads can
   use the full budget, and every range worker goes through the bandwidth
   limiter. The per-file ceiling equals the global budget, so the last file in
   a run can use all of it. A file that finishes wakes parked workers on
   `range_cap_changed` rather than leaving them on their poll interval.
5. Within a mod, queue large files longest-first, and keep the count of
   concurrently transferring large files at or below
   `max_active_range_requests / min_ranges_per_file` so the range budget is
   not oversubscribed. Oversubscription makes every file progress slowly and
   finish together, which is the worst possible shape for the tail.
6. Retry transient request/header failures and HTTP 408/429/5xx in place with
   bounded backoff, including reconnects, before failing a file. Bound response
   header waits and make header/body waits and retry delays cancellable.
   Keep HTTP 404/410 terminal so the next update refreshes obsolete manifests.
   Validate `Content-Range` on every initial and resumed range response, including
   sequential resumes, and reject oversized bodies before writing outside the
   requested span. Retry premature EOF from the received offset.
7. Validate final byte count (resumed chunks count toward it).
8. Remove the sidecar, then rename the live file aside to a sibling `*.foxy.bak`
   (same volume, no byte copy) and promote `*.foxy.part` onto the final path.
   Success deletes the aside file; failure renames it back. Do not copy the
   original into the config or temp directory.
9. Update in-memory and persisted progress at coarse intervals.

Never write directly to the final file path during transfer. Never trust a
full-length part file without either a valid sidecar or complete persisted
progress.

Changing the grid rule is resume-safe by construction: `plan_part_init` resumes
on the `chunk_size` recorded in an existing sidecar, never on the current one,
so a part file written by an older grid finishes on that older grid.

## Post-Download Hash Finalization

After patch or full download succeeds:

1. Hash only downloaded/touched files. A delta-patched file hands its
   per-part checksums from the apply to the hash stage (`hash_source=segments`);
   they are accepted only when every part sits at the remote offset with the
   remote length and checksum and the ordered rollup equals the file's remote
   checksum, otherwise the file is re-read (`hash_source=reread`). A full
   download of at least 32 MiB is hashed as soon as it lands, while its bytes
   are still in the page cache.
2. Persist updated part checksums.
3. Roll up file checksums from ordered parts.
4. Roll up addon checksums from ordered files.
5. Roll up repository checksum from ordered addons.
6. Reuse the incremental hash tree for repository rollup, final content refresh,
   and final diff when it is already loaded.
   Require every downloaded file to remain linked to the selected repository
   instance and have matching nonempty local/remote checksums before refreshing
   baselines, propagating state, committing rollback, or emitting success. On
   verification or finalization failure, restore touched files, forget reverted
   local hashes, invalidate remote metadata and manifest validators (even if
   rollback fails), and report failure.
7. If all affected tree checksums match remote, refresh content hashes for those
   files/addons/repository. Repository content hash may be refreshed only from a
   full tree or equivalent complete addon content state.
8. Propagate matching local tree/content checksums to sibling repositories that
   share the same local paths. Propagation settles only the shared addons, so
   it never clears a sibling's pending update or marks it synced; the sibling
   gets its own quick scan once the sync ends.
9. Emit a final diff.
10. If final diff is clean, clear pending update payload.

The repository is considered successfully updated only when
`repositories.local_checksum == repositories.remote_checksum` and no enabled
addon has pending mismatches.

## Preflight and Cleanup Rules

Before download:

- remove stale `.foxy.tmp`, `.foxy.part`, `.foxy.part.meta`, and `.foxy.bak`
  files only in target directories for the current work scope; sidecars and
  part files of queued targets are kept for resume
- remove patch artifacts in the game space's own patch folder that no
  `download_patch_file` row references; skip the sweep when the rows cannot be
  read
- validate persisted download progress against actual temp file sizes (and
  resume sidecars for ranged parts) only for files in the current queue
- perform a session-level connectivity check
- perform a session-level range support check
- perform disk space check using expected transfer bytes, not full bytes when
  patch plans exist

Before queue rebuild:

- truncate download target tables
- remove stale patch rows and artifacts for files not in scope
- rebuild target rows from the final scoped mismatch set, not from all stale
  mismatches in the DB

After successful run:

- truncate download target tables
- remove successful patch rows/artifacts
- commit rollback session
- clear pending updates if clean

After failed run:

- rollback touched files
- preserve enough pending state for retry
- do not mark repository clean

## Pending Update Cache Rules

Pending update cache exists for UI responsiveness and CLI `--update-all` style
operations. It is not authoritative.

It may be used to scope quick verification and queue rebuilds, but only as a
hint. A clean scoped check must fall back to full repository quick verification
before clearing updates if cached download targets exist.

Clear pending cache when:

- quick scan final result is clean
- post-download final diff is clean
- repository is removed
- local path changes
- remote graph is rebuilt and no mismatches remain

Keep or refresh pending cache when:

- quick scan finds local drift
- remote recheck finds remote change
- download fails or is cancelled after rollback

## UI and CLI Mode Contracts

### `QuickCheckOnly`

- local-only
- no remote metadata fetch
- uses quick content layer first
- targeted tree verification only when requested by mode
- updates pending cache only from a complete result
- missing remote metadata leaves the check incomplete, preserves pending state
  and asks for Refresh; no network escalation or plan preparation is allowed

### `RemoteRefreshOnly`

- fetches `repo.json`
- performs a quick local drift check even when the remote checksum matches
- fetches deeper remote metadata only when repo checksum or DB completeness
  requires it
- does not download
- may build pending update cache
- the manual UI "remote recheck" runs this mode with the `prepare_download_plan`
  option, so when updates are found it also builds the final scoped download
  queue, applies patch-plan transfer bytes, and emits that exact queue as the
  pending update payload - without downloading

### `RecheckOnly`

- same remote gate as `RemoteRefreshOnly`
- verifies local tree state when local checksum differs
- does not download
- may build pending update cache
- the addon force-redownload preflight runs this mode with the
  `prepare_download_plan` option to rebuild the final scoped queue and patch-plan
  transfer bytes the same way

### Preparing the download plan (`prepare_download_plan`)

- either recheck mode can set this option to build and persist the final
  download queue (with patch-plan transfer bytes) but stop before backup or
  transfer
- the plan is prepared up front during the recheck the user already triggered,
  so opening the confirmation modal is instant and a following `Download` reuses
  the prepared queue instead of running a second redundant recheck
- a filesystem-watcher change under the repository folder after the queue was
  prepared marks it stale (`discard_prepared_queue`), and the next `Download`
  rebuilds instead of reusing it; the watcher is suppressed while a sync that
  writes into the repository folder runs, so Foxy's own cleanup is not read as
  a user edit
- backup and network transfer still begin only after the user confirms; reuse
  re-probes `repo.json` and requires that invalidated enabled files are already
  queued. Files outside the queue widen the pending-addon scope only to their
  owning addons before rebuilding the plan.
- the download queue tables (`download_target_file*`, `download_patch_*`) are
  per database, not per repository, so a game space holds one prepared plan at
  a time: every sync that does not reuse its own prepared queue truncates them
  (`truncate_all_download_tables`), including a check of another repository.
  After a startup check of several repositories only the last one prepared
  keeps its plan; updating any other one rebuilds its plan first. This is
  intended. The pending-update record survives, so the repository still shows
  its update, and the rebuild costs about one check, not a download.

### `RecheckIntegrity`

- explicit expensive mode
- requests fresh metadata, then automatically falls back to accepted cached
  metadata if the server is unavailable, clearly labeling that historical basis
- reads every selected file and recalculates local tree hashes; incomplete
  cached metadata or unresolved read/save errors cannot become a full verdict
- refreshes content hashes only for clean tree state
- persists final pending cache

### `Download`

- quick verify first
- remote gate second
- targeted tree verification before queue build
- patch-first download
- full download fallback
- incremental final hash
- clear queue and pending cache only after clean final state
- with `force_redownload`, a bounded `repo.json` reachability probe
  (`tasks/remote_reachability.rs`) runs before the local purge; an unreachable
  repository fails the sync with no local files removed. The CLI
  `repo force-redownload` / `addon force-redownload` and the GUI addon force
  redownload run the same probe before deleting anything

## Performance Requirements

Expected no-change path:

1. Fetch `repo.json` only when remote freshness is requested.
2. Compare `repo_json.checksum` to `repositories.local_checksum`.
3. If equal and baselines complete, exit.
4. If quick local scan is requested, use addon folder fingerprints and cache.
5. Do not load the full tree.
6. Do not read part ranges.
7. Do not fetch mod manifests.
8. Do not build download targets.

Expected local-only drift path:

1. Addon folder hash detects changed addon.
2. File content hash narrows changed files.
3. Targeted tree hash reads only those files' parts.
4. Queue only files whose tree checksums still mismatch.

Expected remote-change path:

1. `repo.json` checksum detects remote change.
2. Fetch only needed remote metadata.
3. Preserve local checksums where remote/local path identity is unchanged.
4. Target tree hashing to changed files/addons.
5. Queue only mismatched files.

Expected pending-addon download path:

1. Use the pending update cache to scope quick verification to affected addons.
2. If tree bootstrap or repair is needed, load only those addons' file/part
   rows.
3. If partial file hashing is needed, load all addon headers but only affected
   file/part rows.
4. Scan unexpected files only under pending addon roots.
5. Rebuild download targets only for final pending addons.
6. Do not perform 100k+ or 1M+ row part-table reads for unrelated addons.

Expected remote addon-list-only path:

1. `repo.json` or `foxy_addons.json` changed.
2. Addon-list diff shows all addon checksums and links are unchanged.
3. Upsert repository-level metadata.
4. Skip all per-addon file manifests.
5. Run local quick/tree verification only if the local tree or content baseline
   is not already clean.

Expected remote single-addon change path:

1. Addon-list diff identifies one changed addon.
2. Fetch only that addon's file manifest.
3. Diff file rows and fetch/process parts only for changed or incomplete files.
4. Build patch plans and download targets only for that addon's mismatched
   files.
5. Reuse existing local checksums and content hashes for all untouched addons.

Rotational destinations keep the SSD network limits (throughput is bought
with connections, and the fine range grid measured faster on spinning media
than a coarse few-files profile) and only cap concurrent patch applies at two,
chosen from the destination path's storage class; memory pressure keeps its
conservative profile on any disk. The `SOL op=download` line then also reports
a disk light (`disk_bytes`, `disk_light_bps`, `disk_sol`) so a low network
ratio is not misread as a slow link.

Expected full-download throughput path:

The steady state of a download has been at the path ceiling since 2026-09-10,
so the only remaining costs are the two ends of the run. Hold these, and see
`conventions/SPEED_OF_LIGHT.md` O1 for the equations and how to measure:

1. Keep the global range budget busy until the last byte. A run whose
   throughput decays over its final seconds is tail-bound, not slow.
2. Bound the tail with the chunk ceiling. Once the queue is empty the link is
   carried by chunks still in flight, and the last one runs alone at one
   connection's rate, so the tail cannot be shorter than
   `range_chunk_target / R_conn`.
3. Buy aggregate throughput with concurrency, not with per-stream tuning. The
   server shapes each connection; the client's lever is how many are busy.
4. Do not raise the global range budget past the point where it reaches the
   path ceiling. Beyond that, extra connections only add per-connection
   overhead.
5. Keep background download tasks off bare timers. The download stage joins
   them, so a task that sleeps and only then reads its stop flag quantizes the
   whole stage to its own period and charges it to download time.

Expected retry-after-failure path:

1. Read pending scope from the previous failed or cancelled run.
2. Validate only files/addons in that remaining scope.
3. Reuse valid patch plans whose source checksum and target checksum still
   match.
4. Discard only invalid patch plans, not the whole queue.
5. Continue from the remaining files after rollback has restored touched files.

### Journal mode (WAL vs MVCC)

Sync wall clock is not a reason to turn MVCC on. Force-redownload and
download `elapsed_s` are dominated by transfer, not by `db_write_time_ms`.
On the 2026-09-09 test-kit pair (Foxy 1.2.0, Turso 0.7.2, write-gate 4, NVMe):

- Small (`perf-redownload-small-ssd`, 217 files, warm): 51.17 s WAL vs 51.35 s
  MVCC; write time 125 ms vs 210 ms (+68%).
- Big (`perf-redownload-big-ssd`, 3738 files, ~92 GB, cold): 801 s WAL
  vs 805 s MVCC; `db_write_time_ms` 11.6 s vs 37.4 s (about 3x worse). Recheck
  after a successful download is ~0.45 s on both.

Do not set `FOXY_DB_MVCC=1` to make a sync, download, or recheck faster. WAL
is the shipping journal. The measured matrix, engine benches, and how to
re-run the pair live in `conventions/CORE_CONVENTIONS.md` (WAL vs MVCC) and
`conventions/SPEED_OF_LIGHT.md` O7.

## Logging Requirements

Every major early exit must log:

- repository URL
- mode
- reason
- elapsed time
- whether remote metadata was fetched
- whether tree hashing ran
- whether download targets were built

Every escalation must log:

- source layer
- target layer
- scope count, such as addons/files/parts
- reason for escalation
- whether the scope widened from pending, addon-list diff, quick scan, tree
  verify, or fallback repair

Patch fallback must log:

- file ID
- reason
- whether artifacts were preserved
- whether full download was attempted

The logs should make it possible to answer:

1. Did we fetch only `repo.json` or all manifests?
2. Did quick scan read only folders/files or did tree hashing run?
3. Which files caused part-level verification?
4. Why was a patch plan accepted or rejected?
5. Why did a patch fall back to full download?
6. Why was a repository marked clean or dirty?
7. Was tree loading full-repository, addon-scoped, or file-scoped?
8. How many addons/files/parts were included in the scope?
9. Why did the planner widen or keep the current scope?
10. Did remote refresh fetch addon lists only, addon manifests, or part
    manifests?

## Forbidden Behaviors

- Do not compare `local_content_hash` to remote checksums.
- Do not clear or withhold the content hash of a tree-mismatched file or addon;
  that forces a full re-hash of every outdated file on every scan.
- Withhold an addon content baseline only for a missing file whose tree state
  says it is verified (`local_checksum == remote_checksum`). A missing file a
  pending update adds is already reported by its tree checksum; withholding
  for it deep-scans every pending addon in every sibling repository on every
  scan.
- Do not run an unscoped content-hash refresh after a targeted hash pass.
- Do not sample a file for its content hash in the same operation that just
  tree-hashed it; consume the fingerprint the hash pass recorded.
- Do not use stale download target rows as proof that a file still needs update.
- Do not fetch all mod manifests when `repo.json.checksum == local_checksum`.
- Do not run full tree hashing for ordinary no-change startup.
- Do not load the full repository file/part tree for targeted pending-addon
  update work.
- Do not fetch per-addon file manifests before proving the addon changed,
  was forced, or has incomplete DB graph state.
- Do not clean temp files, patch artifacts, or unexpected files outside the
  current work scope unless running explicit maintenance.
- Do not use part hashing as the first local drift detector.
- Do not mark clean after a failed tree hash, failed download, or failed rollback.
- Do not leave patch artifacts or patch DB rows as authoritative state after
  fallback.
- Do not let a clean scoped pending-cache check clear updates without full quick
  verification when cached targets exist.
- Do not size a ranged file's chunk grid so its chunk count leaves a partly
  populated final wave; that straggler wave is the tail of the whole run.
- Do not let a background task in the download path wait on a bare `sleep` and
  read its stop flag afterwards. Use an interruptible wait, or the stage pays
  the full period on every download.
- Do not read a resuming ranged download on the current chunk grid; use the
  grid recorded in its sidecar.
- Do not aggregate over part rows to answer a readiness boolean, and do not run
  a readiness probe whose answer a higher level has already decided.
- Do not walk an addon folder twice to produce two digests of the same metadata.
- Do not let one repository's remote probe gate every other repository's startup
  verdict.
- Do not upsert or prune part rows without carrying local part state across a
  re-key (Regression Guardrail 1).
- Do not give up on a delta plan silently; every skip logs its reason, and a
  zero-length part is never a reason (Regression Guardrail 3).
- Do not clear a sibling's pending update or mark it synced from propagation
  (Regression Guardrail 4).
- Do not skip a remote refresh on the repository checksum while a published
  addon checksum differs from the stored one (Layer 1, Regression Guardrail 5).
- Do not add a verification trigger that stays true after the read it
  schedules (Regression Guardrail 7).

## Diagnosing False Redownloads

A file that no known addon or repository publishes keeps its addon pending, with
zero transfer bytes, until an approved Update removes it or the user keeps it.
That is cleanup and not a redownload: the log shows `Quick scan detected files to
remove`, and the update view lists every file.
Older builds could save a zero-file, zero-byte cleanup-only notice. Startup must
hold that ambiguous hint as Unknown and run an ordinary local-only check rather
than restore an Update prompt or infer a clean verdict. Missing addons with no
known files have the same legacy shape, so a complete new check stamps cached
payloads with `update_basis=managed_files`; do not reinterpret those again. Real
per-file zero-byte repairs remain pending. Incomplete checks preserve durable
work and unconfirmed selection state. Resume saved unchecked selections after
restart, and locally revalidate historical pending preset evidence when its
payload is absent. The diagnostic ZIP includes the cached
last prepared cleanup plan as `cleanup_plan.json`; a count alone cannot prove
that the candidates are managed files, internal artifacts, or genuine extras.
`Cleanup candidate evidence` records the normalized-path ownership decision,
known-path count, operation id and at most eight addon-relative samples. Keep
absolute roots out of these samples and preserve the full list only in the
explicit diagnostic export.
Remote refresh and integrity checks preserve candidates until cleanup is approved.

For untracked versioned `.bisign` and `.bikey` candidates, compare the sampled names with
the accepted manifest before diagnosing ownership failure. A current published
signature can verify successfully while an older, differently named signature
remains unowned beside it. Those old signatures are leftovers and are offered
for removal like any other extra file. Repeated checks report them from the
folder listing, without file reads or tree hashing. Installing a new Foxy build
does not remove payload files by itself.

The UI's `Starting repository sync` line precedes linked-target inspection and
does not prove an update worker started. Correlate it with the core `Starting
sync` record and terminal action. Repeated Update clicks without a Download
action can be waiting for `Review update targets`. That review can display a
Workshop destination when a repository link resolves there; ordinary Workshop
discovery alone does not make repository files shared. Confirm the displayed
target before attributing cleanup candidates to Steam or approving shared writes.

When a user reports "Foxy wants to redownload addons that are already present," it is one of these distinct causes - identify which before changing code:

- **Partial install in a shared folder.** Missing-file and missing-addon ratios alone do not prove a wrong local path. For a partially present repository, the preflight requires saved local checksum or content-hash evidence on an unresolved file or an absent addon folder before pausing on the ratios. Present shared addons and a repository rollup can acquire local state through sibling propagation while the missing addons have never been installed. Missing-root and confirmed layout-mismatch checks remain independent. Guarded by `mostly_missing_shared_install_is_allowed_despite_present_local_state` and the `mostly_missing_install_with_prior_missing_*` tests. When every addon folder exists and every expected file is missing, require prior local state on a missing file before flagging a wrong folder.

- **Layout / path mismatch (within a folder).** Files can be on disk under different relative paths or casing than the manifest declares (for example, a nested Steam Workshop ID folder inside an addon directory). Every presence check uses the raw stored `file.local_path` string (`quick_scan/local_path_preflight.rs`, `quick_scan/file_state.rs`, the hashers under `tasks/calculate_hashes/`). `content_hash::normalize_path` lowercases the cache key on Windows. Preflight still detects and logs `AddonPathProblem::LayoutMismatch` diagnostics when no expected files resolve at their manifest paths and a bounded scan matches at least half of their names and sizes elsewhere in the same addon folder, but lets those addons continue into diff as incomplete/damaged so the update view can present their unexpected files in the per-addon `CleanupPlan` for approval or per-addon opt-out. Approved removals prune now-empty subdirectories strictly beneath the addon root after rollback commit. Folders are not part of the addon baseline, so pruning needs no baseline refresh.

- **Repository-space member with an override folder.** This is distinct from standalone cross-folder installs. If a manifest addon directory already exists in the repository space's configured shared root, that member resolves the addon to the shared root. Only addons absent there resolve under the member's override folder and require one-time population. Sibling propagation remains path-scoped; the shared-root choice is made explicitly while building the repository-space member's metadata graph.

- **Non-convergent re-bootstrap (genuinely missing files).** `local_tree_hash_file_is_incomplete` in `quick_scan/readiness.rs` returns false for missing files, so they enter `ready_file_ids`, get sent to `calculate_hashes_for_files` every recheck, can't be hashed, `local_checksum` stays empty, and bootstrap repeats forever. Wasted work, not a false flag.

To confirm a *real* wrong-flag bug (addons flagged while physically present at the folder), capture a diagnostics export taken while the files are present-on-disk-yet-flagged; the bug would live in hashing/readiness convergence, not in sibling logic.

- **Lost part state after a manifest update.** Updated files are planned as full downloads (`Delta plan skipped ... no local part metadata available`, or `File queued for download ... changed_parts=N/N (100.00%)` with `local_checksum=` empty on most `Part mismatch` lines). See Regression Guardrails 1 and 2.
- **Empty PBO entries.** A file with only a few percent of changed bytes is still downloaded whole, with no `Delta plan built` or `Delta plan skipped` line for it at all. The manifest has `"length":0` parts. See Regression Guardrail 3.
- **Stale sibling metadata.** A download fails with `Download size mismatch ... expected X bytes, received Y` while the server's manifest already says `Y`, and every recheck of that repository logs `Up-to-date` or `remote graph unchanged`. See Regression Guardrail 5.

## Regression Guardrails

Each rule below comes from a real user-visible regression in hashing, delta
patching, or pending state. Each one is cheap to break while optimizing, and
the breakage is invisible on a fresh install: it needs a populated database
that has lived through a server republish. Keep every rule, and keep the test
that guards it.

1. **Part identity is positional, so a manifest update re-keys rows.** A part
   row's key is `part_storage_path(display_path, data_order)`. Inserting or
   removing one entry shifts the key of every later part, and the stale rows
   are pruned. Any code that upserts or prunes part rows must carry local part
   state across that re-key (Part stage step 2), including the state a clean
   file only has implicitly (`files.local_checksum == files.remote_checksum`).
   Losing it does not fail loudly: the next update silently becomes a full
   download of every changed file. Carry matches by storage path, then by
   display path, then by checksum and length for anything left: plain-file
   parts are named after their end offset, so content that moved inside a
   file keeps only its checksum. Guarded by
   `manifest_update_of_a_clean_file_keeps_a_delta_plan_possible` and the
   `carried_state_*` tests in `remote_file_parts/batch.rs`
   (`carried_state_follows_content_when_plain_file_parts_shift` for moved
   content).
2. **Damaged part state must recover once, and only once.** A tree hash gives
   every part that fits inside the local file a local checksum (read at the
   entry's local span, else at the remote one); only parts past the end of
   the file stay empty. So an outdated file present on disk with an unhashed
   part that fits inside it has lost state, and quick scan re-reads it once
   (invariant 6). Never widen this to "any part lacks state": a file the
   update grew keeps its tail parts empty after every hash and would be
   re-read on every launch. Never narrow it to "every part lacks state": a
   file whose first rows kept their key would never recover. Guarded by
   `partly_lost_part_state_is_recovered_and_a_grown_file_is_not_reread`.
3. **Zero-length parts are normal.** PBOs carry empty entries (often
   obfuscation entries such as `*.*`), with the digest of no bytes as their
   checksum. The planner keeps them as ops that transfer nothing, so the
   ordered checksum rollups still match; transfer and apply skip them; the
   final rollup and the patched segments put them back in `data_order` place.
   Any early return in `plan_file_patch` that is not logged is a regression
   waiting to happen: every "give up on this file" path must log
   `Delta plan skipped ... reason`. Guarded by
   `plan_file_patch_keeps_empty_entries_and_patches_the_rest` and the
   empty-entry tests in `delta_patch/tests.rs`.
4. **Sibling propagation settles only shared addons.** After a sync,
   propagation copies verified state to repositories sharing the same local
   addon paths. It must never clear a sibling's pending update or mark the
   sibling synced: the sibling can have outdated addons of its own. The UI
   queues a quick scan for each propagated sibling instead (post-download
   step 8). Guarded by `shared_addon_propagation_keeps_sibling_quick_scan_clean`.
5. **A clean repository rollup does not prove the stored remote graph is
   current.** See Layer 1: the skip gates also compare the published addon
   checksums with the stored ones. Guarded by
   `addon_list_checksum_change_is_detected_against_stored_checksums`; the
   live reproduction is a remote refresh of a repository whose shared addon a
   sibling already downloaded.
6. **The update summary must describe the same work the plan does.** Pending
   update rows rebuilt from download targets carry each file's changed-part
   count and whether it is new (`attach_part_change_details`). A summary of
   whole-file rows with zero parts reads as "no delta patching" even when the
   plan patches. Guarded by `part_change_details_count_unmatched_parts_and_flag_new_files`.
7. **A correctness fix must not add per-launch disk reads.** Every recovery
   or verification trigger needs a convergence argument: after the one read
   it schedules, the same trigger must be false. Check it on a seeded live
   profile over at least two consecutive startups (`tree_verify_runs` and
   `hash_work_bytes` must be 0 on the second). A deep scan or tree verify
   that repeats on every launch is a regression even when the result is
   correct.
8. **Estimates are user-facing correctness.** `planned_transfer_bytes`,
   `patch_files` and the per-file rows are what the user decides on. A change
   that leaves downloads correct but inflates the estimate (for example to
   the full size because a plan was skipped) is a regression.
9. **Cleanup ownership follows normalized file paths.** Quick scans,
   content-baseline refreshes and approved cleanup must use the same set of
   files linked to known repository addons. An addon root string is not an
   ownership key: Windows case/slash aliases and nested addon roots can refer
   to files inside the folder being scanned. Protect those managed files,
   including another addon in the same repository. Extras do not hide
   managed-file mismatches. Never let an unowned file into a folder baseline or
   call it harmless drift: a baseline that absorbs it hides it for good, which
   is how leftovers of older versions survived every later check and update.
   Load ownership once per scan and only when a folder lists files its addon
   does not publish; clean folder-cache hits need no ownership query. A failed
   read of the ownership, the keep choices or the directory leaves the check
   incomplete and cannot replace a folder baseline. A saved false cleanup-only
   update must clear through an ordinary complete check, repair
   its folder baseline, and leave the next check clean without tree hashing,
   downloads or a database wipe. Guarded by the `extra_files` and
   `shared_cleanup` API tests.
10. **Target review follows selected addon ownership.** Inspect links along and
    below selected managed addon roots, including ancestor links, without walking
    unrelated folders in a repository-space shared root. Preview captures the
    selection; dispatch resolves the exact instance's fresh manifest paths and
    checks the same link/target identities. Accepted empty publications do not
    authorize writes. Keep installation/shared-root storage identities separate
    from addon write permission. Pinned resolution must reject excluded siblings,
    even when their links resolve within an owned root, and validate only the
    scoped link set. Selected links still require explicit approval and fail on
    retargeting; broad retained-file maintenance keeps its separate review scope.
11. **Ordinary local state never blocks an update.** 1.2.1 updated these
    installs; 1.2.2 and 1.2.3 added fail-closed gates that turned benign
    states into "Verification is incomplete", withheld update diffs, prior-
    recovery failures on every click, and updates that needed a second click.
    Each state below is repair work or recovery bookkeeping, never a reason to
    stop. A gate may fail closed only on real evidence: an I/O error, a root
    that disappeared or is unreachable, recovery data that still exists and
    cannot be applied.
    - A local file shorter or longer than the manifest, with or without parts,
      is a mismatch to download, not an unreadable file. Guarded by
      `shorter_local_file_hashes_readable_parts_for_delta_planning` and
      `whole_file_length_change_is_a_mismatch_not_an_unreadable_file`.
    - Missing files are absent, not read problems, and stay out of the
      integrity notice (`integrity_notice_shows_only_verification_blockers`).
    - Foxy's own artifacts (`.foxy-write.lock`, `*.foxy.part`, `*.foxy.part.meta`,
      `*.foxy.tmp`, `*.foxy.bak`) are never layout, cleanup, or user-content
      evidence (`interrupted_install_artifacts_do_not_block_repository_check`).
    - A layout mismatch needs matching names and sizes elsewhere in the folder
      (`unrelated_files_do_not_block_an_addon_download`).
    - A newly enabled addon without stored file rows asks for Refresh, and an
      addon the server publishes empty stays eligible in every context, startup
      included (`local_check_requires_file_metadata_for_newly_enabled_addon`).
    - Rollback recovery always converges through its ladder: designed route
      (revert on restore intent, otherwise forward recovery), then the
      tolerant rungs, then, before a download, the last resort that archives
      what is still unresolved, keeps those backups and downloads the files
      again (see the rollback rule in `CORE_CONVENTIONS.md`). Guarded by
      `rollback_sidecars_survive_download_cleanup`,
      `rollback_sidecars_lost_for_approved_removals_are_archived_on_recovery`,
      `forward_recovery_tolerates_an_addon_folder_deleted_after_the_kill`,
      `requested_restore_completes_after_a_kill_between_rename_and_journal`,
      `unrestorable_record_is_kept_at_startup_and_settled_before_a_download`,
      `unavailable_backup_keeps_evidence_at_startup_and_requeues_the_target_before_a_download`,
      `unreadable_header_is_rebuilt_from_the_journal_for_forward_recovery`,
      `an_unreadable_record_is_set_aside_unchanged_without_blocking_the_update`
      and `unreadable_session_that_registered_nothing_is_set_aside`.
    - Leftover `.foxy.bak` files never fail an update: a redundant one beside
      its original is swept, one that may be the last copy is kept, and an
      occupied backup name gets a separate name
      (`leftover_backups_are_swept_only_beside_their_original`,
      `a_leftover_backup_that_cannot_be_removed_gets_a_separate_backup_name`).
    - An empty download queue with updates still pending falls back to a
      whole-file download of the pending addons' files that are not proven
      clean, or of every file of those addons when none stands out
      (`queue_fallback::queue_pending_addons`, guarded by
      `pending_addon_fallback_queues_only_files_not_proven_clean` and
      `pending_addon_fallback_redownloads_the_whole_addon_when_nothing_stands_out`).
      Pending removals the cleanup planner did not approve finish as
      `completed-cleanup-skipped` and stay pending. If the fallback still has no
      files, log `retrying-empty-queue` and rebuild the repository metadata once
      in the same action. Exhaustion reports `failed-empty-queue` and keeps pending work.
    - An unexpected file that cannot be removed stays in place and pending; the
      rest of the update completes, and the next Download removes it. The final
      diff lists it and the UI says how many files are left, also when the same
      addon downloaded files. Guarded by
      `an_update_that_could_not_remove_a_file_reports_it_again`.
    - An update never forgets which addons the user unchecked. Local changes seen
      by the watcher, the plan listed while the update runs, a retry and a paused
      update resumed after a restart must all leave the kept files in place.
      Guarded by `a_running_update_never_forgets_a_declined_addon` and
      `kept_files_stay_quiet_while_new_ones_are_offered_alone`.
    - Post-download checksum mismatches trigger selective whole-file repair
      without patch or resume state, then single-stream repair without ranges.
      An interrupted single stream starts over from byte zero with bounded
      retries so recovery keeps bypassing the server's range responses.
      If both fail, the one fresh attempt (H13) rebuilds metadata and transfers
      whole files even after an incomplete rollback. Cancellation stops retries.
      A partial file resumes only with a sidecar bound to the current manifest
      size and remote checksum. Legacy partials without that evidence restart.
      The ranged downloader must fetch from byte zero when an older, shorter
      part survives with missing or incompatible metadata, even if whole chunks
      fit in that prefix. The loopback regression
      `ranged_download_replaces_an_older_short_part_with_legacy_metadata`
      checks the requested ranges, promoted bytes, and sidecar cleanup.
    - New recovery records fall back to the default data folder when the
      configured temporary folder is not writable; recovery scans both.
    - CLI destinations require `--approve-linked-targets` for junctions and
      symlinks or `--approve-storage-change` for changed devices. The error
      lists each destination still missing approval.
    - Offline overlapping siblings use their pre-refresh file expectations.
      Compatible shared writes proceed with a notice. Retain stale-owned
      cleanup paths and block mismatching or unproven repository-space writes.
    - The first Download click does the work: a retry with no state change must
      not succeed where the first attempt failed.

    A run may still stop, with an actionable message, only for a condition the
    user can change and that an unchanged retry would hit again: a target held
    open by another program (`TargetsInUse`), unreachable storage, unapproved
    linked targets, server files that fail the bounded repair sequence, or no
    writable folder for recovery records.

    The user flows are replayed by the testkit cases
    `testkit/examples/state-u01-grown-files-one-click.example.json` through
    `state-u10-stale-download-part.example.json`. U06 replays a bootstrap Refresh
    over older, shorter files after a database rebuild, the shape that failed
    on 1.2.3 with `failed-cleanup-preflight`. U07 seeds an interrupted update
    whose revert cannot finish (one backup held open, one lost), the chain that
    left every 1.2.3 Download stopping with `failed-prior-recovery`. U08 places
    leftover backups, U09 holds a dropped file open during the Download, and U10
    seeds unchecked partials across a same-size republication.
    Each asserts `failed_pipelines`, `incomplete_pipelines` and `failed_syncs`
    are 0, because a Download that fails before transfer writes no `Pipeline
    summary` line, only `Repository sync finished: ... success=false`. Grep a
    user log for `Verification is incomplete`, `Withholding incomplete update
    diff`, `is shorter than the remote layout`, `Read failed for`,
    `failed-prior-recovery`, `Previous update recovery is unreadable`,
    `rollback failed for`, `Downloaded-file verification evidence`, `contain
    files on disk, but the expected files were not found`, and, from this
    build on, `Retired an interrupted update's recovery record`, `Kept the
    recovery record of an interrupted update`, `Download queue was empty`,
    `Skipped removing`, `leftover rollback backups` and `Rollback also failed`.

    `state-u11-verification-retry.example.json` serves a same-length file with
    bytes that disagree with its manifest. Verify the failed outcome and prior
    payload after the bounded repairs, then switch to the matching bytes and
    require a clean update with the independent oracle.

    `state-u12-single-stream-repair.example.json` alters the bytes in ranged
    responses while preserving their lengths and headers, then truncates the
    first two whole responses. A single Download must restart from byte zero,
    verify against the same publication, and clear the pending update.

Diagnostic lines to grep first in a user log for these cases:
`Carried local part state across manifest update`, `Delta plan skipped`,
`Delta plan built`, `File queued for download` (its `changed_parts` and
`changed_bytes`), `Download-target pending estimate applied` (its
`new_files`, `changed_parts`, `patch_files` and `planned_transfer_bytes`),
`addon checksums differ from the remote addon list`, `Up-to-date: Repository`,
`remote graph unchanged`, `Quick scan triggering targeted tree-hash verify`,
`Delta patch fallback`, and `Download size mismatch`. Also check the build
line (`Foxy app version ... commit=`): a fix only shows in a log produced by
a build that contains it.

Regression lanes (developer machine, SSD, `foxy-testkit`; see
`skills/foxy-testkit/SKILL.md`): a republish lane (`origin-switch` between two
generated versions of the same repository over a clean install) for part
carry-over, empty entries, and patch savings; the sibling shared-folder lane
for propagation; a delta-patch lane and a clean-check lane for patch
and quick-scan cost; and a seeded live-profile startup with a remote refresh
for recovery convergence and stale sibling metadata. Compare patched file
counts, downloaded bytes, `tree_verify_runs`, `hash_work_bytes`, and the
oracle result against the previous run, not only pass or fail.

## Current Implementation Notes

The current code already contains pieces of this design:

- `models::model_tree::Tree` provides full, addon-scoped, and file-scoped load
  paths. Targeted update paths should use the scoped variants.
- `quick_scan::content_hash` computes file and addon content hashes for stable
  tree-hashed bytes, including files whose tree differs from remote.
- `quick_scan::diff_addon_hash` uses shared and persistent addon folder hash
  caches.
- `quick_scan::diff_file_resolution` escalates addon folder mismatches to
  file-level checks and targeted tree verification.
- `quick_scan::folder_review` turns the walk of a changed folder into removals
  and proven-unchanged addons without reading a file.
- `quick_scan::unexpected_files` lists the files an update removes, scoped to
  pending addons, with the same rules (`quick_scan::removal_rules`).
- `remote_repository` has a repository fast path using `repo.json.checksum`.
- `remote_mods` can force refresh of specific pending addon names without
  treating every addon as locally dirty.
- `remote_file_parts::batch` prunes stale file parts from `subfiles` and builds
  patch plans.
- `delta_patch` validates plan coverage and falls back to full download.
- `download_files` adjusts expected transfer bytes for patchable files and uses
  patch-first execution.
- `download_files::range_scheduler::range_chunk_size_for` sizes the per-file
  chunk grid into whole waves of the per-file worker ceiling.

Known risk areas to keep aligned with this document:

- Remote refresh must consistently compare `repo.json.checksum` to
  `repositories.local_checksum` for early exit.
- Download mode must avoid `force_refresh` causing unnecessary full remote graph
  rebuilds when only local drift exists.
- Quick scan must remain folder/file based and must not become part based.
- Content baseline refresh must describe the same stable bytes as its tree
  evidence; an outdated but unchanged file keeps its fingerprint baseline.
- Queue rebuild must be scoped to final pending addons/files, not stale target
  rows from previous runs.
- Scoped content-hash refresh must not update repository content hash unless the
  rollup has complete addon content state.
- Full tree loads in download mode should be treated as fallback or integrity
  behavior, not the normal pending-addon path.
- Remote refresh should grow a first-class addon-list diff stage so unchanged
  addons never fetch file manifests just because the repository checksum
  changed.
- Pending update payloads should carry addon/file scope metadata so retries and
  subsequent update clicks do not rediscover the same work from scratch.
- Cleanup and preflight should stay scoped to the current queue; broad cleanup
  belongs in explicit maintenance.
- Patch plans must be treated as optional and transient.

## Acceptance Criteria for Future Changes

A change touching this system is not complete unless these cases are considered:

1. Fresh repository with no DB state.
2. Fully up-to-date repository on startup.
3. Remote `repo.json` changed but local files untouched.
4. Local file changed while remote unchanged.
5. Local addon has unexpected file while expected files are clean: every check
   offers its removal without a content read, on a fresh database and over a
   baseline of an older version alike, and Update ends clean.
6. File missing locally.
7. File size changed locally.
8. Remote manifest removed parts from a file.
9. Delta patch plan succeeds.
10. Delta patch plan fails preflight and full download succeeds.
11. Download fails and rollback restores touched files.
12. Cancel during patch/download restores touched files.
13. Pending update cache is stale but local repo is clean.
14. Sibling repository shares already verified local addon files.
15. Server republishes changed addons over a clean install whose part state is
    only derived (entries inserted or removed, so part keys shift): the update
    patches instead of downloading whole files.
16. A database left with partly lost part state recovers it with one read, and
    the next startup reads nothing.
17. A PBO with zero-length entries patches.
18. A sync settles shared addons in siblings, and each sibling keeps or
    rediscovers its own pending addons.
19. A sibling download brings a shared addon to the new version before this
    repository refreshed its metadata: the next recheck rebuilds that addon's
    metadata and ends clean, with nothing to download.
20. The pending update summary shows changed parts and new files for patched
    and fully downloaded files alike.

For code changes, validate with the normal repo checks:

```text
cargo fmt
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```
