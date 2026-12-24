use super::super::fs_watcher::normalize_path_for_match;
use super::super::*;
use crate::core::api::check_contracts::exclude_accepted_empty_addons;
use crate::core::db::{DbErr, DbValue, FoxyDb, params};
use crate::core::models::repository::repository_url_match_key;
use crate::core::tasks::calculate_hashes::{HashIssue, HashIssueKind};
use crate::core::tasks::init_database::bulk_write_rows_for;
use crate::ui::types::{
    Repository, RepositorySpace, normalize_loaded_repositories, sanitize_repository_spaces_paths,
};

/// Files the operating system leaves in any folder it shows; alone they never prompt for an update.
pub(super) fn is_os_metadata_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with("._")
        || [".DS_Store", "Thumbs.db", "desktop.ini"]
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
}

/// Leaves the check incomplete: without this evidence nothing may be offered or removed.
pub(super) fn record_cleanup_evidence_gap(context: &FoxyContext, detail: &str) {
    context.hash_evidence.record_issue(HashIssue {
        file_path: String::new(),
        kind: HashIssueKind::Skipped,
        detail: Some(detail.into()),
    });
}

/// Which unowned files an update may remove. Detection and cleanup both ask here.
pub(super) struct RemovalRules {
    kept_files: HashSet<String>,
    /// Folders where an unknown file may belong to a game or to another repository.
    guarded_folders: HashSet<String>,
}

/// The rules for one addon folder.
pub(super) struct FolderRules<'a> {
    kept_files: &'a HashSet<String>,
    formerly_published: Option<&'a HashSet<String>>,
    only_formerly_published: bool,
}

impl FolderRules<'_> {
    pub(super) fn may_remove(&self, normalized_path: &str) -> bool {
        !self.kept_files.contains(normalized_path)
            && (!self.only_formerly_published || self.was_published(normalized_path))
    }

    pub(super) fn was_published(&self, normalized_path: &str) -> bool {
        self.formerly_published
            .is_some_and(|paths| paths.contains(normalized_path))
    }
}

impl RemovalRules {
    /// `addon_roots` are the addon folders to decide about.
    pub(super) async fn load(
        context: &FoxyContext,
        repo_url: &str,
        addon_roots: Vec<String>,
    ) -> Option<Self> {
        match Self::read(context, repo_url, addon_roots).await {
            Ok(rules) => Some(rules),
            Err(err) => {
                warn!("Extra files cannot be decided in this check: {}", err);
                record_cleanup_evidence_gap(context, "Could not read which extra files to keep");
                None
            }
        }
    }

    async fn read(
        context: &FoxyContext,
        repo_url: &str,
        addon_roots: Vec<String>,
    ) -> anyhow::Result<Self> {
        let space_dir = context
            .manifest_cache
            .as_ref()
            .context("the game space is unknown")?
            .space_dir()
            .to_path_buf();
        let db = context.db();
        let kept_files = db
            .query_all("SELECT local_path FROM kept_files", params![])
            .await
            .context("the kept files could not be loaded")?
            .iter()
            .map(|row| row.get_string("local_path"))
            .collect::<Result<_, _>>()
            .context("the kept files could not be loaded")?;
        let url = repo_url.to_string();
        let saved = tokio::task::spawn_blocking(move || {
            let folders = addon_roots.iter().map(|root| folder_key(root)).collect();
            SavedRepositories::read(&space_dir, &url, &folders)
        })
        .await
        .context("the saved repositories could not be read")??;
        let mut guarded_folders = undecided_folders(&db, saved.neighbours)
            .await
            .context("the file lists of the other repositories could not be checked")?;
        if !guarded_folders.is_empty() {
            info!(
                "Extra files stay undecided until every repository using the folder is checked: folders={} op_id={}",
                guarded_folders.len(),
                context.operation_id().unwrap_or("none"),
            );
        }
        guarded_folders.extend(saved.game_build_folders);
        Ok(Self {
            kept_files,
            guarded_folders,
        })
    }

    /// A custom game writes its saves and logs into its own folder, and a neighbour's files are
    /// unknown until its check. There, only files this repository once published may go.
    pub(super) fn for_folder<'a>(
        &'a self,
        addon_root: &str,
        formerly_published: Option<&'a HashSet<String>>,
    ) -> FolderRules<'a> {
        FolderRules {
            kept_files: &self.kept_files,
            formerly_published,
            only_formerly_published: self.guarded_folders.contains(&folder_key(addon_root)),
        }
    }
}

/// Saved settings can spell a folder in other letter case than the database does.
fn folder_key(path: &str) -> String {
    normalize_path_for_match(path.trim()).to_ascii_lowercase()
}

/// A missing file means nothing was saved. A damaged one must not read the same way.
fn read_saved_list<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<Vec<T>> {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw).context("the saved repositories are damaged"),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).context("the saved repositories could not be read"),
    }
}

/// URL and folder, the identity of an installed repository.
type InstanceKey = (String, String);

/// What the saved repositories say about the folders in question.
#[derive(Default)]
struct SavedRepositories {
    game_build_folders: HashSet<String>,
    /// Folders that another repository installs into as well.
    neighbours: HashSet<(InstanceKey, String)>,
}

impl SavedRepositories {
    fn read(space_dir: &Path, repo_url: &str, folders: &HashSet<String>) -> anyhow::Result<Self> {
        let mut repositories: Vec<Repository> =
            read_saved_list(&space_dir.join("repositories.json"))?;
        normalize_loaded_repositories(&mut repositories);
        let mut spaces: Vec<RepositorySpace> =
            read_saved_list(&space_dir.join("repository_spaces.json"))?;
        sanitize_repository_spaces_paths(&mut spaces);

        let own_url = repository_url_match_key(repo_url);
        let mut saved = Self::default();
        for repo in &repositories {
            // A member of a repository space can keep its own path and still use addons that are
            // installed in the shared folder.
            let shared_path = repo
                .repository_space_id
                .as_ref()
                .and_then(|id| spaces.iter().find(|space| &space.id == id))
                .map_or("", |space| space.shared_path.as_str());
            let roots = [folder_key(&repo.path), folder_key(shared_path)];
            let in_question = |addon: &str| -> Vec<String> {
                roots
                    .iter()
                    .filter(|root| !root.is_empty())
                    .map(|root| folder_key(&format!("{root}/{addon}")))
                    .filter(|folder| folders.contains(folder))
                    .collect()
            };
            let game_build = repo.game_build.as_ref().map(|build| build.addon.as_str());
            if let Some(addon) = game_build {
                saved.game_build_folders.extend(in_question(addon));
            }

            let instance = (repository_url_match_key(&repo.address), roots[0].clone());
            // Adding a repository loads only its addon names. Until its first check or download it
            // has put nothing into the folder, so it must not hold other files back forever.
            let never_used = repo.last_updated_at.is_none() && repo.last_check_at.is_none();
            if instance.0 == own_url || instance.1.is_empty() || never_used {
                continue;
            }
            // An addon accepted as published empty has no file list to wait for.
            let mut addons = selected_addons(repo);
            exclude_accepted_empty_addons(space_dir, &repo.address, &repo.path, &mut addons)
                .map_err(anyhow::Error::msg)?;
            saved.neighbours.extend(
                addons
                    .iter()
                    .filter(|(_, enabled)| *enabled)
                    .map(|(name, _)| name.as_str())
                    .chain(game_build)
                    .flat_map(in_question)
                    .map(|folder| (instance.clone(), folder)),
            );
        }
        Ok(saved)
    }
}

fn selected_addons(repo: &Repository) -> Vec<(String, bool)> {
    let profile = repo
        .selected_profile
        .as_ref()
        .and_then(|name| repo.profiles.iter().find(|profile| &profile.name == name));
    let (required, optional) = match profile {
        Some(profile) => (&profile.addons, &profile.optional_addons),
        None => (&repo.addons, &repo.optional_addons),
    };
    required.iter().chain(optional).cloned().collect()
}

/// Folders where a neighbour may own files Foxy cannot name yet. Only that repository's own check
/// loads its file list, so a rebuilt database knows each repository only after its first check.
async fn undecided_folders(
    db: &FoxyDb,
    neighbours: HashSet<(InstanceKey, String)>,
) -> Result<HashSet<String>, DbErr> {
    if neighbours.is_empty() {
        return Ok(HashSet::new());
    }
    let rows = db
        .query_all(
            "SELECT r.remote_url, r.local_path AS root, a.local_path AS folder, a.enabled, \
             EXISTS(SELECT 1 FROM addon_files af WHERE af.addon_id = a.id) AS listed \
             FROM repository_addons ra \
             JOIN repositories r ON r.id = ra.repository_id \
             JOIN addons a ON a.id = ra.addon_id",
            params![],
        )
        .await?;
    let mut unlisted_by_instance: HashMap<InstanceKey, HashSet<String>> = HashMap::new();
    for row in rows {
        let instance = (
            repository_url_match_key(&row.get_string("remote_url")?),
            folder_key(&row.get_string("root")?),
        );
        let unlisted = unlisted_by_instance.entry(instance).or_default();
        if row.get_bool("enabled")? && !row.get_bool("listed")? {
            unlisted.insert(folder_key(&row.get_string("folder")?));
        }
    }
    Ok(neighbours
        .into_iter()
        .filter(|(instance, folder)| {
            unlisted_by_instance
                .get(instance)
                .is_none_or(|unlisted| unlisted.contains(folder))
        })
        .map(|(_, folder)| folder)
        .collect())
}

/// Remembers extra files the user chose to keep, so later checks and updates leave them alone.
pub(crate) async fn keep_unowned_files(context: &FoxyContext, local_paths: &[String]) -> bool {
    let paths: Arc<Vec<String>> = Arc::new(
        local_paths
            .iter()
            .map(|path| normalize_path_for_match(path))
            .collect(),
    );
    let saved = context
        .db()
        .transaction("keep unowned addon files", move |txn| {
            let paths = Arc::clone(&paths);
            Box::pin(async move {
                for batch in paths.chunks(bulk_write_rows_for(1)) {
                    let placeholders = vec!["(?)"; batch.len()].join(", ");
                    txn.execute(
                        &format!(
                            "INSERT INTO kept_files (local_path) VALUES {placeholders} \
                             ON CONFLICT(local_path) DO NOTHING"
                        ),
                        batch.iter().cloned().map(DbValue::from).collect::<Vec<_>>(),
                    )
                    .await?;
                }
                Ok(())
            })
        })
        .await;
    match saved {
        Ok(()) => {
            info!(
                "Remembered extra files the user keeps: files={} op_id={}",
                local_paths.len(),
                context.operation_id().unwrap_or("none"),
            );
            true
        }
        Err(err) => {
            warn!("Failed to remember extra files the user keeps: {}", err);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::types::{RepositoryGameBuild, RepositoryProfile};

    const OWN_URL: &str = "https://repo.example.invalid/RepoAlpha/";
    const OTHER_URL: &str = "https://repo.example.invalid/RepoBeta";
    const SPACE_ID: &str = "space-1";

    fn game_build(addon: &str) -> Option<RepositoryGameBuild> {
        Some(RepositoryGameBuild {
            addon: addon.into(),
            executable: "game.exe".into(),
        })
    }

    /// Repositories linked to `SPACE_ID` share the folder `R:/Mods/Shared`.
    fn read_saved(repositories: &[Repository], folders: &[&str]) -> SavedRepositories {
        let space = tempfile::tempdir().unwrap();
        std::fs::write(
            space.path().join("repositories.json"),
            serde_json::to_vec(repositories).unwrap(),
        )
        .unwrap();
        std::fs::write(
            space.path().join("repository_spaces.json"),
            serde_json::json!([
                {"id": SPACE_ID, "name": "Space", "shared_path": "R:/Mods/Shared/"}
            ])
            .to_string(),
        )
        .unwrap();
        let folders = folders.iter().map(|path| folder_key(path)).collect();
        SavedRepositories::read(space.path(), OWN_URL, &folders).unwrap()
    }

    #[test]
    fn only_files_an_operating_system_writes_by_itself_count_as_metadata() {
        for path in [
            "Thumbs.db",
            "addons/thumbs.DB",
            "addons/desktop.ini",
            ".DS_Store",
            "keys/._mod_01.bikey",
        ] {
            assert!(is_os_metadata_file(path), "{path}");
        }
        for path in ["addons/core.pbo", "thumbs.db/core.pbo", "my_desktop.ini"] {
            assert!(!is_os_metadata_file(path), "{path}");
        }
    }

    #[test]
    fn kept_files_and_unknown_files_in_guarded_folders_are_never_removed() {
        let published = HashSet::from([
            "r:/mods/build/old.pak".to_string(),
            "r:/mods/@mod_01/mine.cfg".to_string(),
        ]);
        let rules = RemovalRules {
            kept_files: HashSet::from(["r:/mods/@mod_01/mine.cfg".to_string()]),
            guarded_folders: HashSet::from(["r:/mods/build".to_string()]),
        };
        let may_remove = |addon_root: &str, file: &str, formerly_published| {
            rules
                .for_folder(addon_root, formerly_published)
                .may_remove(&format!("{}/{file}", folder_key(addon_root)))
        };
        assert!(may_remove("R:/Mods/@mod_01", "extra.pbo", None));
        assert!(!may_remove("R:/Mods/@mod_01", "mine.cfg", Some(&published)));
        for addon_root in ["r:/mods/build", "R:\\Mods\\Build\\"] {
            assert!(!may_remove(addon_root, "unknown.dat", None));
            assert!(!may_remove(addon_root, "unknown.dat", Some(&published)));
            assert!(may_remove(addon_root, "old.pak", Some(&published)));
        }
    }

    #[test]
    fn every_folder_a_saved_repository_launches_its_game_from_is_guarded() {
        let repository = |address: &str, path: &str, addon: &str| Repository {
            address: address.into(),
            path: path.into(),
            game_build: game_build(addon),
            ..Default::default()
        };
        let member = Repository {
            repository_space_id: Some(SPACE_ID.into()),
            ..repository(OTHER_URL, "R:/Mods/Apart", "Member_Build")
        };
        let saved = read_saved(
            &[
                repository(OTHER_URL, "R:/Mods/Apart", "Elsewhere"),
                repository(OWN_URL, "R:/Mods/Copy", "Copied_Build"),
                repository(OWN_URL, "R:/Mods/Shared", "BUILD"),
                repository(OTHER_URL, "R:/Mods/Shared", "Other_Build"),
                member,
            ],
            &[
                "R:/Mods/Shared/@mod_01",
                "R:/Mods/Shared/Elsewhere",
                "R:/Mods/Shared/Copied_Build",
                "R:/Mods/Shared/Build",
                "R:/Mods/Shared/Other_Build",
                "R:/Mods/Shared/Member_Build",
            ],
        );
        assert_eq!(
            saved.game_build_folders,
            HashSet::from([
                "r:/mods/shared/build".to_string(),
                "r:/mods/shared/other_build".to_string(),
                "r:/mods/shared/member_build".to_string(),
            ])
        );
    }

    #[test]
    fn neighbours_are_the_other_repositories_installing_into_the_same_folder() {
        let selection = |names: &[(&str, bool)]| -> Vec<(String, bool)> {
            names
                .iter()
                .map(|(name, enabled)| (name.to_string(), *enabled))
                .collect()
        };
        let own = Repository {
            address: OWN_URL.into(),
            path: "R:/Mods/Shared".into(),
            addons: selection(&[("@mod_01", true)]),
            ..Default::default()
        };
        let other = Repository {
            address: OTHER_URL.into(),
            path: "R:\\Mods\\Shared\\".into(),
            addons: selection(&[("@mod_01", true), ("@elsewhere", true)]),
            optional_addons: selection(&[("@mod_02", false), ("@mod_03", true)]),
            game_build: game_build("Build"),
            last_updated_at: Some(1),
            ..Default::default()
        };
        let apart = Repository {
            path: "R:/Mods/Apart".into(),
            ..other.clone()
        };
        let never_used = Repository {
            optional_addons: selection(&[("@mod_02", true)]),
            last_updated_at: None,
            ..other.clone()
        };
        let not_installed = Repository {
            path: String::new(),
            ..other.clone()
        };
        let folders = [
            "R:/Mods/Shared/@mod_01",
            "R:/Mods/Shared/@mod_02",
            "R:/Mods/Shared/@mod_03",
            "R:/Mods/Shared/Build",
        ];
        let neighbours = |repositories: &[Repository], expected_root: &str| {
            let mut found: Vec<String> = read_saved(repositories, &folders)
                .neighbours
                .into_iter()
                .map(|((url, root), folder)| {
                    assert_eq!(url, repository_url_match_key(OTHER_URL));
                    assert_eq!(root, folder_key(expected_root));
                    folder.rsplit('/').next().unwrap().to_string()
                })
                .collect();
            found.sort_unstable();
            found
        };
        assert_eq!(
            neighbours(
                &[own, other.clone(), apart.clone(), not_installed, never_used],
                "R:/Mods/Shared"
            ),
            ["@mod_01", "@mod_03", "build"]
        );

        let member_with_its_own_path = Repository {
            repository_space_id: Some(SPACE_ID.into()),
            ..apart
        };
        assert_eq!(
            neighbours(&[member_with_its_own_path], "R:/Mods/Apart"),
            ["@mod_01", "@mod_03", "build"]
        );

        // Saved profiles list disabled required addons and enabled optional ones.
        let with_profile = Repository {
            selected_profile: Some("Night".into()),
            profiles: vec![RepositoryProfile {
                name: "Night".into(),
                addons: selection(&[("@mod_01", false)]),
                optional_addons: selection(&[("@mod_02", true)]),
                ..Default::default()
            }],
            ..other
        };
        assert_eq!(
            neighbours(&[with_profile], "R:/Mods/Shared"),
            ["@mod_02", "build"]
        );
    }

    #[test]
    fn missing_lists_are_empty_but_damaged_ones_are_errors() {
        for name in ["repositories.json", "repository_spaces.json"] {
            let space = tempfile::tempdir().unwrap();
            let read = || SavedRepositories::read(space.path(), OWN_URL, &HashSet::new());
            assert!(read().unwrap().neighbours.is_empty());
            std::fs::write(space.path().join(name), b"[{").unwrap();
            assert!(read().is_err(), "{name}");
        }
    }
}
