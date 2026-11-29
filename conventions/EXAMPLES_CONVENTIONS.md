# Examples conventions

- Use `examples/` for reference data, test fixtures, and reproducible sample configs.
- Current JSON examples live in:
  - `examples/json/appdata/` (`app_settings.json`, `games.json`, `window_state.json`)
  - `examples/json/appdata/games/arma3/` (`game_settings.json`, `repositories.json`, `repository_spaces.json`, `repository_visual_folders.json`, `extra_files.json`, `workshop.json`)
  - `examples/json/appdata/games/twwh3/` (`game_settings.json`, `repositories.json`, `repository_spaces.json`, `extra_files.json`, `workshop.json`)
  - `examples/json/appdata/games/reforger/` (`game_settings.json`, `repositories.json`, `repository_spaces.json`, `extra_files.json`, `workshop.json`, `reforger_addons.json`)
  - `examples/json/appdata/games/generic/` (`game_settings.json`, `repositories.json`, `repository_spaces.json`, `extra_files.json`, `workshop.json`)
  - `examples/json/remote_repositories/` (`repository_space.json`, `repo.json`, `foxy_addons.json`)
  - `examples/json/server_backend/` (`space.json`, the `foxy-server-backend-cli create-space` input; `reforger_config.json`, a `create` config with `"game": "reforger"`; `generic_config.json`, a custom game `create` config with `"game": "generic"`, `"chunking": "content"`, and a `gameBuild`; `reforger_server_mods.json`, an exported `game.mods` fragment)
  - `examples/json/foxyshare_manifest.json` (the `share.json` inside a `.foxyshare` bundle)
  - `examples/json/active_update_session.json` (one entry in a space's `game_settings.json` `active_update_sessions`; both sessions and `update_summary_notices` carry `local_path` alongside `repository_url` to preserve installation identity)
- Runtime reads/writes app-global files (`app_settings.json`, `games.json`, `window_state.json`) in the Foxy config dir (default `%APPDATA%\\Foxy` on Windows) and per-game-space files (`game_settings.json`, `repositories.json`, `repository_spaces.json`, `repository_visual_folders.json`, `extra_files.json`, `workshop.json`, `reforger_addons.json`, `database.db`) in `games/<space_id>/` under it; keep those examples schema-accurate.
- A legacy flat `settings.json`/`repositories.json` layout is migrated on startup into the split layout above (`src/core/game/spaces/migration.rs`, rules in `conventions/GAME_SPACES_CONVENTIONS.md`). `agent-gui fixture` files keep the flat layout on purpose and rely on that migration.
- Keep `examples/` aligned with real runtime formats used by `%APPDATA%\\Foxy` files and remote `repository_space.json` / `repo.json` manifests.
- When adding or changing config schemas, manifest schemas, or generated repository JSON, update relevant files in `examples/` in the same change.
- `games/arma3/storage_targets.json` illustrates the space-local normalized-path to device-identity map. `extra_file_activations.json` records successful destination evidence and reviewed layer signatures; these machine-local records are not portable config-pack contents.
- The settings examples must match the partition in `GAME_SPACE_SETTINGS_KEYS` (`src/core/game/spaces/settings_split.rs`): a key listed there belongs in a space's `game_settings.json`, never in `app_settings.json`. Moving a key between halves means moving it in the examples too.
- Treat examples as non-production data: do not store secrets, tokens, or personal local paths.
