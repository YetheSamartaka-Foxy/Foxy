# AGENTS.md
## Foxy repo guide for Codex, Antigravity, Gemini 3, Claude

This repo is a Rust edition 2024 desktop app named `Foxy` (a multi-game mod updater; Arma 3 is the reference game, with Total War: WARHAMMER III and Arma Reforger modules alongside it). Use the Rust release pinned in `rust-toolchain.toml`. It uses egui/eframe for UI and **Turso** (pure-Rust, async-native, SQLite-compatible engine) for core storage, accessed through the `src/core/db/` seam.

Keep this file as the compact root router. Put detailed conventions in `conventions/` or nested `AGENTS.md` files so agents load them only when relevant. When workflows, commands, schemas, or conventions change, update the matching agent docs in the same change.

---

## Always follow
- Make small, reviewable changes that compile and pass the relevant checks.
- Match existing style and local patterns; avoid large refactors unless explicitly requested.
- Prefer existing helpers and clear code over new abstractions. Add an abstraction only when it removes real duplication or matches an established local pattern.
- Keep files focused; split growing modules into well-named directory modules before they become hard to review.
- Do not reformat unrelated code, rename unrelated items, or change dependencies unless the task requires it.
- Do not log secrets, tokens, or user file paths.
- Never commit real-world identifiers taken from user logs, bug-report bundles, or testkit runs: live repository hosts and URLs, server addresses or ports, credentials, machine drive layouts and paths, or real repository and mod names. This covers test fixtures, log corpora, snapshots, testkit baselines and examples, docs, and commit messages. Replace them with the established placeholders (`repo.example.invalid:8080`, `127.0.0.1`, `R:/Mods/...`, `MainRepo`/`RepoAlpha`, `@mod_NN`), keeping counts, bytes, and timings intact. Before committing anything derived from a real log or run, grep the staged diff for hosts, URLs, and drive paths, and audit files force-tracked inside ignored directories (such as `testkit/ledger/`) the same way. Public credit links in `README.md` are the only exception.
- Never use em dashes (—) or en dashes (–) in any text (code, comments, docs, UI strings, commit messages, changelog). Use a plain hyphen `-` instead.
- Never add AI attribution or co-author trailers to commit messages, PR descriptions, or changelog entries. No `Co-Authored-By: Claude ...`, no `Generated with Claude Code`, and no equivalent line for any other assistant or tool, even when a harness default asks for one.
- Rust only. Never write Python or any other scripting-language helper, scratch script, audit, or batch tool for this repo, not even as a throwaway. Extend the Rust tools in `tools/` (for example `tools/i18n-checker/`) when a capability is missing, and never leave scratch files in the repository root.
- Keep private reviews, implementation plans, audit notes, and other local working documents under the git-ignored `.local/` directory. Never stage or commit them unless the user explicitly asks to publish a specific document.
- Minimize comments. Do not explain what code does; only document non-obvious business constraints or external API limits. Retain necessary safety and ordering invariants, concise public API/type contracts, legal notices and documentation consumed by macros such as CLI help. Keep rationale to one or two lines. Remove commented-out code, stale or speculative TODOs, decorative separators, narrative bug history and benchmark anecdotes; put operational context in tests, logs or conventions docs. Prefer clearer names and types when code is opaque.
- Do not edit runtime `database.db`, logs, caches, backups, temp patch artifacts, or user config files unless explicitly requested.
- Use `rg`/`rg --files` for discovery, inspect the nearest `mod.rs`, and confirm behavior in code before changing it.
- Check for nested `AGENTS.md` files before editing a subtree; more-specific instructions apply to files under that directory.
- When editing locale or other non-ASCII text, do not paste Unicode through PowerShell here-strings or other paths that may replace characters with literal `?`. Use UTF-8-safe edits and audit changed strings for `?` corruption before handoff.

---

## Quick map
- App starts in `src/main.rs`; GUI flow is `src/ui/window.rs` -> `src/ui/launcher.rs` -> `src/ui/app/mod.rs` (`Foxy`).
- CLI flow is `src/cli/args.rs` -> `src/cli/mod.rs` -> `src/cli/commands/`; output contracts live in `src/cli/output.rs` and `src/cli/exit_codes.rs`.
- UI code is split between state/behavior in `src/ui/app/`, screens in `src/ui/views/`, shared types in `src/ui/types/`, and shared presentation helpers in `src/ui/palette.rs`, `src/ui/fonts.rs`, `src/ui/i18n.rs`, and `src/ui/app/ui_helpers/`.
- Core code lives in `src/core/`: API/sync orchestration in `src/core/api/`, the Turso DB seam in `src/core/db/` (engine init/bootstrap in `src/core/tasks/db_turso.rs`), query/domain models in `src/core/models/`, task pipelines in `src/core/tasks/`, shared utilities in `src/core/utils/`, and saved benchmarks (record format, folder store, DB index, log slicing, ZIP export) in `src/core/benchmarks/`; the UI half (capture, save prompt, Benchmarks settings tab with charts) is `src/ui/app/benchmarks/` and `src/ui/views/settings/benchmarks/`.
- Game modules live in `src/core/game/`: the `GameModule` trait and `GameCapabilities` in `mod.rs`, the static `GameRegistry` in `registry.rs`, per-game modules (`arma3/`, `twwh3.rs`, `reforger.rs`, `generic.rs`), the Steam Workshop backend in `workshop/`, managed extra files in `extra_files.rs`, `.foxypack` config packs in `foxypack.rs`, and the game-space layout/settings-split/migration in `spaces/`.
- Content-format parsers (PBO, PAC1) live in the shared `foxy-formats` workspace crate behind `ContentFormat`/`FormatRegistry`, consumed by both `Foxy` and `foxy-server-backend-cli`. Shared speed-of-light aggregation lives in `foxy-sol`, consumed by the app and `foxy-testkit` so their service time, interval coverage, makespan, work, reference and outcome semantics stay identical.
- Game-independent foreground process containment, physical-installation leases, persistent consumer barriers and generation-scoped session events live in `foxy-supervisor/`; read its `AGENTS.md` before editing it. These primitives do not enable dedicated-game Start/Stop, detached ownership or automatic orphan recovery.
- The authoritative schema is the folded bootstrap file `sql/turso_schema.sql`; `migrations/` holds the historical SQLite migrations (no longer applied). Data/manifest references live in `sql/` and `examples/`.
- Server-side repository generator lives in `foxy-server-backend-cli/`; standalone helper tools live in `tools/`.
- The developer-machine test kit lives in `testkit/`: three Rust workspace members (`runner/` = `foxy-testkit`, `oracle/` = `foxy-testkit-oracle`, `mutator/` = `foxy-testkit-mutate`) plus `cases/`, `ledger/`, `runs/`, and `origin/data/` (those four git-ignored; the crates, docs, and examples are tracked). The kit crates are covered by workspace clippy and `cargo test`, but the *cases* never run from `cargo test`, CI, or a hook.
- User-facing documentation is `README.md`, `wiki/User-Guide.md` (desktop app and client CLI), `wiki/Server-Admin-Guide.md` (`foxy-server-backend-cli`, hosting, app update manifests), and the in-app Help page (`src/ui/views/help.rs`, strings in `src/ui/locales/`).
- Shareable agent workflows live in `skills/`; Codex discovery loaders in `.agents/skills/` and Claude Code loaders in `.claude/skills/` point back there. Paired roles live in `.codex/agents/`, `.claude/agents/` and `.cursor/agents/`; `cargo agent-check sync-antigravity` generates their Antigravity form in `.agents/`.
- Runtime data defaults to `%APPDATA%\Foxy` on Windows and can be overridden with `FOXY_CONFIG_DIR` or CLI `--config-dir`. Only app-global files (`app_settings.json`, `games.json`, logs, backups, window state) live at that root; everything else is per game space under `games/<space_id>/`.

---

## Load when needed
- Product-intent gap reviews or questionnaires: `conventions/BEHAVIOR_CONTRACTS.md`, the Q contracts in `conventions/CORE_CONVENTIONS.md`, and `conventions/HASH_CHECK_CONTRACTS.md`. Treat settled choices as requirements; target new areas and failure boundaries instead of repeating their questions.
- Rust implementation and compiler feedback: `skills/foxy-rust-change/SKILL.md`, then the domain conventions below.
- Multi-step feature delivery or an existing milestone: `skills/foxy-milestone-execution/SKILL.md` for scope, acceptance mapping and bounded iteration. Small fixes do not need a milestone workflow.
- Test expectation, snapshot, fixture or acceptance-claim review: `skills/foxy-test-oracle-review/SKILL.md`. Native external-process/platform acceptance: `skills/foxy-native-acceptance/SKILL.md`.
- Agent instructions, skill discovery, subagent roles, or their structural checker: `skills/foxy-agent-maintenance/SKILL.md` and `conventions/AGENT_WORKFLOWS.md`. Checking model availability or updating pins follows `skills/foxy-agent-model-check/SKILL.md`.
- Specialized workflows are indexed by category in `skills/README.md`: diagnosis/reproduction, sync/database integrity, performance, desktop interaction, and platform/release work. Select the matching skill for its evidence and verification contract; keep the shared driver and testkit mechanics in their existing skills.
- UI layout, app state, widgets, palette, fonts, or egui interaction: `conventions/UI_CONVENTIONS.md` and `src/ui/AGENTS.md`.
- Agentic GUI automation, semantic UI snapshots, screenshots, FPS probes, simulated scroll/click/key input, or Codex/Claude desktop driver work: `skills/foxy-gui-driver/SKILL.md`, then `conventions/UI_CONVENTIONS.md` and `src/ui/AGENTS.md` if UI code changes are needed.
- User-facing text, contextual translations and one-off locale audits, pluralization, RTL, or i18n checker changes: `skills/foxy-locale-translator/SKILL.md` and `conventions/i18n_CONVENTIONS.md`.
- Accessibility, keyboard flow, focus, status/error clarity, contrast, or CLI readability: `conventions/ACCESSIBILITY_CONVENTIONS.md`.
- CLI commands, flags, output contracts, `--json`, `--dry-run`, or destructive actions: `conventions/CLI_CONVENTIONS.md`.
- Core, the Turso data layer (the `src/core/db/` seam, `tasks/db_turso.rs`), schema, transactions, filesystem/network safety, or sync tasks: `conventions/CORE_CONVENTIONS.md` and `src/core/AGENTS.md`.
- Game modules, game spaces, capabilities, the app/game settings split, runtime space switching, Steam Workshop, managed extra files, or `.foxypack` config packs: `conventions/GAME_SPACES_CONVENTIONS.md`.
- Sync algorithm, quick scan, remote refresh, tree hashing, download queue, delta patch, pending updates, or sync performance: `conventions/SYNC_ALGO_CONVENTION.md`, including its "Regression Guardrails" section before any optimization in that area.
- Performance budgets, speed-of-light ratios, `SOL` log lines, action records (`sync_action`, `remote_refresh`, `db_persist`), `op_id` ownership, reference kinds, the memory-for-speed resource trade policy, or the benchmark presentation contract: `conventions/SPEED_OF_LIGHT.md`; measured values, the baseline registry, dated experiments, and the archived tracking table: `conventions/SPEED_OF_LIGHT_MEASUREMENTS.md`.
- Tests, validation commands, pure helper coverage, or regression tests: `conventions/TESTING_CONVENTIONS.md`.
- Running the on-demand UX click-through or downloader/checker/database performance cases against a real build, the perf ledger and baselines, the calibration lanes (`foxy-testkit calibrate`) behind calibrated ratios, the local repository origin, or a WAL vs MVCC comparison: `skills/foxy-testkit/SKILL.md`, then `testkit/README.md`.
- Config examples, manifest examples, generated repository JSON, or sample fixtures: `conventions/EXAMPLES_CONVENTIONS.md`.
- Changelog entries: `conventions/CHANGELOG_CONVENTIONS.md`.
- User-facing documentation: a change to what users see or run updates `wiki/User-Guide.md` (app and client CLI) or `wiki/Server-Admin-Guide.md` (server CLI) in the same change, and the README feature, CLI, and data-layout sections when they are affected. In-app Help text follows `conventions/i18n_CONVENTIONS.md`.
- `foxy-server-backend-cli/` changes: `foxy-server-backend-cli/AGENTS.md`.
- `tools/` changes: `tools/AGENTS.md`.
- `skills/` changes: `skills/AGENTS.md`.

---

## Project invariants
- Foxy is one binary with GUI and CLI modes. Debug no-arg launches favor the UI; release terminal no-arg launches print CLI help.
- UI is immediate-mode egui driven by `Foxy::update`; long-running work should run through background tasks and state/progress events.
- CLI and UI operate on the same config/data root.
- Exactly one *game space* is active per process. App-global state lives at the data root; everything space-scoped (settings half, repositories, spaces, visual folders, `database.db`, caches, workshop/extra-file stores) resolves through `spaces::active_game_space_dir()`. New per-game data goes there, never at the root. A space can be switched at runtime, so nothing space-derived may be cached in a process-wide `OnceLock`; key it by database path or space id, and reset it in `reset_space_scoped_state` (guarded by a test that fails on any unaccounted `Foxy` field).
- Game-varying behavior is gated on `GameCapabilities`, never on `module.id() == "arma3"`. A game that lacks a feature must not render the control at all. Adding a game means adding a module plus capability flags, not editing shared `if` chains.
- Repository URLs are normalized with a trailing slash; preserve that invariant in new code.
- Sync correctness depends on two checksum systems: remote tree hashes use ordered rollups, while local quick checks use BLAKE3 content rollups before tree-hash verification. See `conventions/SYNC_ALGO_CONVENTION.md`.
- Download execution is patch-first when a persisted patch plan exists, with automatic fallback to full-file download if patch validation or apply fails.
- Exactly one process may own a game space's `database.db`. Turso has no multi-process access, so `tasks/db_process_lock.rs` takes an advisory lock before the database is opened; the GUI refuses to continue and the CLI exits `DATABASE_BUSY` when another Foxy holds it. Never open the database on a path this process has not claimed.
- The schema sidecar is a record of intent, not a check. `tasks/db_schema_check.rs` probes the live database on open (columns parsed from the bootstrap schema, plus a parse-only prepare of the real upserts) because the bootstrap is `CREATE ... IF NOT EXISTS` and silently no-ops on an older database. An outdated or incompatible database remains repair-required until a successful wipe, even when the startup warning is dismissed. Foxy and game Launch/Join remain usable; mod checks and updates are blocked in the UI and CLI. Each final UI Launch/Join shows a separate database reminder after the readiness warnings; see the core and UI conventions for its actions, continuation and accessibility rules.
- Schema changes edit the bootstrap `sql/turso_schema.sql` and, when an existing local DB cannot keep using it, bump `DB_SCHEMA_VERSION` (`src/core/tasks/db_schema_version.rs`) to trigger the startup wipe-and-rebuild prompt; config or manifest schema changes require updated examples in the same change.
- App update metadata can come from repository-space or repository manifests; empty settings may be auto-filled, but non-empty settings are treated as user override.
- Arma 3, Arma 3 profile management, Steam Workshop, TeamSpeak 3, editor missions, repo-provided launch parameters, and DLC metadata are user-facing integration areas; inspect the relevant UI/core code before changing them.
- A repository *instance* is identified by `(remote_url, local_path)`, never by URL alone. The same URL installed to a different folder (a standalone install, or the same repo joined to a repository space) is an independent instance with its own addons/files/pending-update state. URL is only a within-folder tiebreaker (repos in one space share `space.shared_path` as their folder, so URL distinguishes distinct repos there). DB key is the composite UNIQUE on `repositories (remote_url, local_path)` in `sql/turso_schema.sql`. Any code that purges, wipes, dedups, or keys repo status by URL alone is a bug - scope it by `(url, local_path)`. See `conventions/CORE_CONVENTIONS.md` (core/DB) and `conventions/UI_CONVENTIONS.md` (status maps).
- Windows builds use `build.rs` plus `windres` icon resources, and `src/main.rs` handles console attachment for CLI/debug output. The embedded resource object `app_icon.o` is committed to git; `build.rs` only re-runs `windres` when `BUILD_ICON=1` but always links `app_icon.o`. CI does not set `BUILD_ICON`, so editing `app_icon.rc` alone has no effect on release builds - regenerate and commit `app_icon.o`, or prefer the Inno Setup installer (`installer/windows/foxy-setup.iss`) for things like elevation/AppCompat flags.
- The `steamworks` dependency makes `steam_api64.dll` a load-time dependency of the whole binary. It is delay-loaded on MSVC (`build.rs`) so a missing copy does not prevent startup, staged beside the exe by `build.rs` and the CI packaging step, and shipped by the installer. Delay-loading only defers the fault (the first Steamworks call would raise `0xC06D007E`), so only the `foxy steam-helper` subprocess may call Steamworks, and `workshop::run_steam_helper_command` checks the library exists before spawning it. Any change to how the binary is packaged must keep the redistributable next to `Foxy.exe`; CI runs `Foxy.exe version` as a launch smoke.
- Every release installer artifact ships with a sibling `<asset>.sha256` (`shasum -a 256` format) generated from its final bytes, including local builds. A request to "build macOS" (or the macOS installer/build) always means every macOS target: `Foxy-<version>-macos-arm64.dmg` and `Foxy-<version>-macos-x86_64.dmg`, each with its `.sha256`, in `dist/macos/`. See `skills/foxy-release-readiness/SKILL.md`.
- Foxy never needs or requests administrator rights, and it must not hand an elevated token to the game. Game, Eden Editor, and Steam launches go through `core::utils::deelevate::spawn_unelevated`; see `conventions/CORE_CONVENTIONS.md` (Process launching).
- A UI launch that dies inside the graphics driver stack or early presentation leaves no Rust panic, so `src/ui/launcher.rs` writes a launch-attempt marker before eframe starts and keeps it armed (and defers pinning the wgpu backend) until startup frames stabilize or the app exits cleanly; Windows native graphics crashes also forget the pinned backend and re-arm the marker. Each launch that finds the marker starts one rung lower (all wgpu backends, one safe backend, then Glow persisted into the renderer setting). See `conventions/UI_CONVENTIONS.md` (Renderer startup).
- Dev rebuild time is dominated by rustc re-processing the single ~180k-line binary crate, not codegen or linking. `[profile.dev] debug = "line-tables-only"` is the mitigation; `rust-lld` and `sccache` measured no net benefit. The lever is splitting the binary into library crates - do not re-litigate toolchain/linker tweaks.

---

## Workflow
- Triage scope first: UI, core, CLI, DB/schema, examples, tooling, or build.
- Locate the source of truth before adding behavior or abstractions.
- For non-trivial work, keep a terse scratch plan with goal, files to touch, risks/invariants, and validation steps.
- Fix the observable acceptance criteria before implementation; preserve existing behavior during structural changes. Keep review and test expectations independent of the implementation where practical.
- Ship a thin end-to-end slice when possible, then iterate with focused follow-ups.
- Prefer targeted checks while developing; broaden to full checks before final handoff when feasible.
- Batch coherent edits before compiling, keep builds serial, and rerun checks for changed behavior or unresolved failures. Stop when acceptance and applicable checks pass; extra review rounds or test counts are not completion criteria.
- For docs-only changes, no build/test run is required; say that in the final response.

---

## Autonomous subagent workflows

Use the paired roles and brief/handoff contract in `conventions/AGENT_WORKFLOWS.md` when delegating. Every client exposes `explorer` (source mapping), `worker` (owned-file implementation), `reviewer` (correctness), and `async-safety-reviewer` (task/lock/cancellation safety).

- Delegate independent bounded work when parallel investigation or separate context materially helps. Keep small, sequential, and overlapping work in the main agent; do not spawn just to fill a quota.
- Give each child a self-contained brief with scope, relevant nested instructions/conventions, invariants, expected evidence, and a stopping condition. Launch details per client are in `conventions/AGENT_WORKFLOWS.md`: Codex `fork_turns: "none"`, Claude Code and Cursor `subagent_type` without `model`, Antigravity `cargo agent-check role <name> <brief>` on each role's Gemini model.
- Assign writes only across disjoint files and preserve user changes. Keep schema/DB changes, dependencies/lockfiles, shared module wiring, broad formatting, and runtime state in the main agent. Reuse agents for related follow-ups; avoid nested delegation by default.
- The main agent owns integration, primary-source verification of consequential findings, final checks once after integration, and the answer. Wait for required results. Say when a conclusion relies on unverified subagent findings.
- Follow the client's actual availability and session limits. If delegation is unavailable, complete the work single-agent and note the limitation only when relevant.

---

## Communication
- Answer in the fewest words that fully address the request: lead with the answer, skip preamble and closing summaries, and default to a few sentences or a short list. Use headings only for large tasks the user asked to see laid out.
- Keep progress updates sparse: one short sentence when starting a phase, editing, waiting on a long command or hitting a blocker. No running summaries, narration of routine checks, or large pasted output; report the result and actionable failures.

---

## Validation
- Follow `conventions/TESTING_CONVENTIONS.md`: format changed code without unrelated churn, then `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` and `cargo test --locked --workspace` when feasible. Standalone tools use their own manifests and checks in `tools/AGENTS.md`.
- Agent instruction, skill, or role changes also run `cargo agent-check`; instruction-only changes do not need an application build.
- Start with targeted tests/checks close to the changed code, then run broader checks once the fix is stable.
- Run `cargo run` only when the change affects UI startup, CLI behavior, app bootstrapping, or user-facing runtime flows.
- If clippy reports warnings, fix safe straightforward ones. Skip only when fixing would change semantics or require risky refactoring, and note it explicitly.
- New or changed pure functions, parsers, helpers, and self-contained algorithms need focused unit tests. See `conventions/TESTING_CONVENTIONS.md`.
- Never weaken assertions, freshness checks, platform gates or compatibility baselines just to get green results. Correct a faulty fixture against independent evidence and record the reason; distinguish changed expectations from an implementation fix.

---

## Conditional gates
- UI or CLI user-facing changes need an accessibility impact note, or an explicit defer rationale.
- UI keyboard flow changes should validate `Arrow` navigation, `Tab`/`Shift+Tab` traversal, focus visibility, and `Enter` activation where applicable.
- DB changes must be migration-based; never manually edit runtime databases.
- Config/manifest schema changes must update `examples/`.
- CLI destructive actions must preserve `--yes`; machine-readable paths must preserve stable `--json`.
- Changelog changes happen only when explicitly requested.

---

## Final response
- State what changed and where in 1-3 bullets or a short paragraph; do not re-explain code you just wrote unless asked.
- List validation performed, or clearly say why it was not run.
- Mention only relevant skipped checks, pre-existing failures, or deferred accessibility/CLI parity notes.
