use super::*;
use crate::core::api::quick_scan::{
    collect_unexpected_files_for_repo_mods, delete_unexpected_local_files, keep_unowned_files,
    persist_pending_updates, prune_empty_cleanup_dirs,
};
use crate::core::utils::content_hash::calculate_addon_folder_content_hash;

const REPO_URL: &str = "https://repo.example.invalid/RepoAlpha/";

/// One verified addon that publishes `addons/core.pbo`, with a saved folder baseline.
struct Install {
    temp: tempfile::TempDir,
    db: Arc<turso::Database>,
    fdb: FoxyDb,
    repo_root: PathBuf,
    addon: PathBuf,
}

impl Install {
    async fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp dir");
        let db = build_db().await;
        let fdb = FoxyDb::from_turso(db.clone());
        let repo_root = temp.path().join("MainRepo");
        let addon = repo_root.join("@mod_01");
        std::fs::create_dir_all(addon.join("addons")).expect("create addon");
        seed_repository(
            &fdb,
            1,
            "RepoAlpha",
            REPO_URL,
            &repo_root.to_string_lossy(),
            "REPO",
            "REPO",
            "",
        )
        .await;
        seed_addon(
            &fdb,
            11,
            "@mod_01",
            &format!("{REPO_URL}@mod_01/"),
            &addon.to_string_lossy(),
            "ADDON",
            "ADDON",
            "",
            true,
        )
        .await;
        seed_repository_addon(&fdb, 1, 11).await;
        let install = Self {
            temp,
            db,
            fdb,
            repo_root,
            addon,
        };
        install.write("addons/core.pbo", b"published bytes");
        install.publish(21, "addons/core.pbo").await;
        install.save_baseline().await;
        install
    }

    fn context(&self) -> Arc<FoxyContext> {
        Arc::new(
            FoxyContext::new(self.db.clone(), reqwest::Client::new())
                .with_manifest_cache(ManifestCache::in_space(self.temp.path()))
                .with_target_local_path(self.repo_root.to_string_lossy()),
        )
    }

    fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = self.addon.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create folder");
        std::fs::write(&path, bytes).expect("write file");
        path
    }

    async fn publish(&self, id: i64, relative: &str) {
        let path = self.addon.join(relative);
        seed_file(
            &self.fdb,
            id,
            relative,
            &format!("{REPO_URL}@mod_01/{relative}"),
            &path.to_string_lossy(),
            "FILE",
            "FILE",
            "",
            std::fs::metadata(&path).expect("file metadata").len() as i64,
            id,
        )
        .await;
        seed_addon_file(&self.fdb, 11, id).await;
    }

    async fn unpublish(&self, id: i64) {
        self.fdb
            .execute("DELETE FROM addon_files WHERE file_id = ?", params![id])
            .await
            .expect("drop manifest link");
    }

    async fn save_baseline(&self) {
        assert!(refresh_content_hashes_for_repository(self.context(), REPO_URL, None).await);
    }

    async fn baseline(&self) -> String {
        checksums(&self.fdb, "addons", 11).await.2
    }

    async fn set_baseline(&self, hash: &str) {
        self.fdb
            .execute(
                "UPDATE addons SET local_content_hash = ? WHERE id = 11",
                params![hash],
            )
            .await
            .expect("store baseline");
    }

    /// Returns the diff and how many published files the check had to open.
    async fn check(&self) -> (Vec<ModDiffSummary>, usize) {
        let context = self.context();
        let (tx, mut rx) = tokio::sync::broadcast::channel(256);
        let diff = quick_local_change_diff(
            context.clone(),
            REPO_URL,
            None,
            None,
            Some(&tx),
            false,
            true,
            false,
            None,
        )
        .await;
        assert!(context.hash_evidence.issues_snapshot().is_empty());
        let mut opened = 0;
        while let Ok(event) = rx.try_recv() {
            if let ProgressEvent::RecheckHashProgress { checked_files, .. } = event {
                opened = opened.max(checked_files);
            }
        }
        (diff, opened)
    }

    async fn planned_removals(&self) -> HashMap<String, Vec<String>> {
        let context = self.context();
        let plan = collect_unexpected_files_for_repo_mods(
            context.clone(),
            REPO_URL,
            &HashSet::from(["@mod_01".to_string()]),
            None,
        )
        .await;
        assert!(!context.hash_evidence.is_incomplete());
        plan
    }

    async fn assert_settled(&self) {
        let (diff, opened) = self.check().await;
        assert!(
            diff.iter().all(|addon| !addon.needs_update),
            "nothing may be offered: {diff:?}"
        );
        assert_eq!(opened, 0, "a settled check must not open published files");
    }
}

fn offered(diff: &[ModDiffSummary]) -> Vec<&str> {
    let mut files: Vec<&str> = diff
        .iter()
        .flat_map(|addon| &addon.files)
        .filter(|file| file.needs_update && file.change_kind == FileDiffKind::Deleted)
        .map(|file| file.name.as_str())
        .collect();
    files.sort_unstable();
    files
}

#[tokio::test]
async fn added_files_are_offered_until_the_update_removes_them() {
    let install = Install::new().await;
    let baseline = install.baseline().await;
    install.assert_settled().await;

    let mut expected = vec!["Notes/My Readme.txt".to_string()];
    install.write("Notes/My Readme.txt", b"user data");
    for index in 0..455 {
        let name = format!("keys/old_{index:03}.pbo.key_01_v1.bisign");
        install.write(&name, b"old signature");
        expected.push(name);
    }
    expected.sort_unstable();
    for _ in 0..2 {
        let (diff, opened) = install.check().await;
        assert_eq!(diff.len(), 1);
        assert!(diff[0].needs_update && diff[0].only_removes_files());
        assert_eq!(diff[0].total_bytes, 0);
        assert_eq!(offered(&diff), expected);
        assert_eq!(opened, 0, "extra files must not cause a content check");
        persist_pending_updates(install.context(), REPO_URL, &diff).await;
    }
    assert_eq!(install.baseline().await, baseline);
    install.save_baseline().await;
    assert_eq!(
        install.baseline().await,
        baseline,
        "saving a baseline must not absorb extra files"
    );

    let disabled = HashMap::from([("@mod_01".to_string(), false)]);
    let disabled_diff = quick_local_change_diff(
        install.context(),
        REPO_URL,
        None,
        Some(&disabled),
        None,
        false,
        true,
        false,
        None,
    )
    .await;
    assert!(offered(&disabled_diff).is_empty());

    let plan = install.planned_removals().await;
    assert_eq!(plan["@mod_01"].len(), expected.len());
    assert!(
        plan["@mod_01"].iter().all(|path| Path::new(path).is_file()),
        "checks and previews must not delete anything"
    );
    assert_eq!(
        delete_unexpected_local_files(&plan).await,
        (expected.len(), 0)
    );
    let roots = HashMap::from([(
        "@mod_01".to_string(),
        install.addon.to_string_lossy().into_owned(),
    )]);
    prune_empty_cleanup_dirs(&roots, &plan).await;
    install.assert_settled().await;
    assert_eq!(install.baseline().await, baseline);
    assert!(!install.addon.join("Notes").exists());
}

#[tokio::test]
async fn a_changed_published_file_is_reported_next_to_the_extra_one() {
    let install = Install::new().await;
    install.write("extra.pbo", b"extra");
    install.write("addons/core.pbo", b"locally changed bytes");
    let (diff, opened) = install.check().await;
    assert_eq!(diff.len(), 1);
    assert!(!diff[0].only_removes_files());
    assert!(diff[0].files.iter().any(|file| {
        file.name == "addons/core.pbo"
            && file.needs_update
            && file.change_kind != FileDiffKind::Deleted
    }));
    assert_eq!(offered(&diff), ["extra.pbo"]);
    assert_eq!(opened, 1);
}

#[tokio::test]
async fn leftovers_absorbed_by_an_older_baseline_are_offered() {
    let install = Install::new().await;
    let managed_only = install.baseline().await;
    // The rows of a dropped file are gone after a database rebuild, so only the folder shows it.
    install.write("addons/dropped_in_v2.pbo", b"stale");
    let whole_folder = calculate_addon_folder_content_hash(&install.addon).expect("released hash");
    assert_ne!(whole_folder, managed_only);
    install.set_baseline(&whole_folder).await;

    let (diff, opened) = install.check().await;
    assert_eq!(offered(&diff), ["addons/dropped_in_v2.pbo"]);
    assert_eq!(
        opened, 0,
        "an older baseline still proves the published files"
    );
    assert_eq!(install.baseline().await, managed_only);
}

#[tokio::test]
async fn an_older_baseline_without_extras_is_accepted_once_without_a_content_check() {
    let install = Install::new().await;
    let managed_only = install.baseline().await;
    let whole_folder = calculate_addon_folder_content_hash(&install.addon).expect("released hash");
    install.set_baseline(&whole_folder).await;
    install.assert_settled().await;
    assert_eq!(install.baseline().await, managed_only);

    install.set_baseline("UNRELATED").await;
    let (_, opened) = install.check().await;
    assert_eq!(opened, 1, "an unknown baseline proves nothing");
}

#[tokio::test]
async fn a_new_or_emptied_folder_alone_is_not_a_change() {
    let install = Install::new().await;
    std::fs::create_dir_all(install.addon.join("empty/nested")).expect("create folder");
    install.assert_settled().await;
}

#[tokio::test]
async fn kept_files_stay_quiet_while_new_ones_are_offered_alone() {
    let install = Install::new().await;
    let kept = install.write("Custom/Tweaks.cfg", b"mine");
    let plan = install.planned_removals().await;
    assert!(keep_unowned_files(&install.context(), &plan["@mod_01"]).await);

    install.assert_settled().await;
    assert!(install.planned_removals().await.is_empty());
    std::fs::write(&kept, b"mine, edited later").expect("edit kept file");
    install.assert_settled().await;
    install.set_baseline("").await;
    let (diff, _) = install.check().await;
    assert!(offered(&diff).is_empty());
    install.save_baseline().await;
    install.assert_settled().await;

    let added = install.write("Custom/Other.cfg", b"new");
    let (diff, opened) = install.check().await;
    assert_eq!(offered(&diff), ["Custom/Other.cfg"]);
    assert_eq!(opened, 0);
    let plan = install.planned_removals().await;
    let planned: Vec<&Path> = plan["@mod_01"].iter().map(Path::new).collect();
    assert_eq!(planned, [added.as_path()]);
    assert_eq!(delete_unexpected_local_files(&plan).await, (1, 0));
    install.assert_settled().await;
    assert!(kept.is_file());
}

#[tokio::test]
async fn declining_a_dropped_file_keeps_it_for_good() {
    let install = Install::new().await;
    install.write("addons/old.pbo", b"dropped by the server");
    install.publish(22, "addons/old.pbo").await;
    install.save_baseline().await;
    install.assert_settled().await;
    install.unpublish(22).await;

    let (diff, opened) = install.check().await;
    assert_eq!(offered(&diff), ["addons/old.pbo"]);
    assert_eq!(opened, 0);
    let plan = install.planned_removals().await;
    assert!(keep_unowned_files(&install.context(), &plan["@mod_01"]).await);
    install.assert_settled().await;
    assert!(install.planned_removals().await.is_empty());
}

#[tokio::test]
async fn operating_system_files_only_go_along_with_other_leftovers() {
    let install = Install::new().await;
    install.write("Thumbs.db", b"cache");
    install.write("addons/desktop.ini", b"view");
    install.assert_settled().await;

    install.write("extra.pbo", b"extra");
    let (diff, _) = install.check().await;
    assert_eq!(
        offered(&diff),
        ["Thumbs.db", "addons/desktop.ini", "extra.pbo"]
    );
}

#[tokio::test]
async fn a_custom_game_folder_only_loses_files_the_repository_published() {
    let install = Install::new().await;
    install.write("saves/slot1.sav", b"progress");
    install.write("old_level.pak", b"dropped by the server");
    install.publish(22, "old_level.pak").await;
    install.save_baseline().await;
    install.unpublish(22).await;
    // Another repository may start its game from this folder as well.
    for address in [NEIGHBOUR_URL, REPO_URL.trim_end_matches('/')] {
        let repository = crate::ui::types::Repository {
            address: address.into(),
            path: install.repo_root.to_string_lossy().into_owned(),
            game_build: Some(crate::ui::types::RepositoryGameBuild {
                addon: "@Mod_01".into(),
                executable: "game.exe".into(),
            }),
            ..Default::default()
        };
        std::fs::write(
            install.temp.path().join("repositories.json"),
            serde_json::to_vec(&[repository]).expect("serialize repository"),
        )
        .expect("write repositories");
        let (diff, _) = install.check().await;
        assert_eq!(offered(&diff), ["old_level.pak"]);
    }
    let plan = install.planned_removals().await;
    assert_eq!(delete_unexpected_local_files(&plan).await, (1, 0));
    install.assert_settled().await;
    assert!(install.addon.join("saves/slot1.sav").is_file());
}

async fn offer_survives_an_incomplete_check(install: &Install, context: Arc<FoxyContext>) {
    assert!(context.hash_evidence.is_incomplete());
    persist_pending_updates(context, REPO_URL, &[]).await;
    let local_path =
        crate::core::utils::content_hash::normalize_path(&install.repo_root.to_string_lossy());
    assert!(
        pending_update_exists(&install.fdb, REPO_URL, &local_path).await,
        "an incomplete check must not clear what was already offered"
    );
}

#[tokio::test]
async fn undecidable_extra_files_are_not_offered() {
    let install = Install::new().await;
    install.write("extra.pbo", b"extra");
    let (diff, _) = install.check().await;
    assert_eq!(offered(&diff), ["extra.pbo"]);
    persist_pending_updates(install.context(), REPO_URL, &diff).await;

    let space_unknown = || {
        Arc::new(
            FoxyContext::new(install.db.clone(), reqwest::Client::new())
                .with_target_local_path(install.repo_root.to_string_lossy()),
        )
    };
    offers_nothing(&install, space_unknown).await;

    let saved_repositories = install.temp.path().join("repositories.json");
    std::fs::write(&saved_repositories, b"[{").expect("damage the repository list");
    offers_nothing(&install, || install.context()).await;
    std::fs::remove_file(&saved_repositories).expect("restore the repository list");
    assert_eq!(offered(&install.check().await.0), ["extra.pbo"]);

    install
        .fdb
        .execute("DROP TABLE kept_files", params![])
        .await
        .expect("inject a read failure");
    offers_nothing(&install, || install.context()).await;
    assert!(!keep_unowned_files(&install.context(), &["R:/Mods/extra.pbo".into()]).await);
}

async fn offers_nothing(install: &Install, new_context: impl Fn() -> Arc<FoxyContext>) {
    let context = new_context();
    let diff = quick_local_change_diff(
        context.clone(),
        REPO_URL,
        None,
        None,
        None,
        false,
        true,
        false,
        None,
    )
    .await;
    assert!(diff.is_empty());
    offer_survives_an_incomplete_check(install, context).await;

    let context = new_context();
    let plan = collect_unexpected_files_for_repo_mods(
        context.clone(),
        REPO_URL,
        &HashSet::from(["@mod_01".to_string()]),
        None,
    )
    .await;
    assert!(plan.is_empty());
    offer_survives_an_incomplete_check(install, context).await;
}

#[tokio::test]
async fn unverified_ownership_leaves_the_baseline_and_the_offer_alone() {
    let install = Install::new().await;
    let baseline = install.baseline().await;
    install.write("extra.pbo", b"extra");
    let (diff, _) = install.check().await;
    persist_pending_updates(install.context(), REPO_URL, &diff).await;
    let context = install.context();
    let tree = Tree::load(context.clone(), REPO_URL).await.unwrap();
    install
        .fdb
        .execute("DROP TABLE repository_addons", params![])
        .await
        .expect("inject a read failure");

    assert!(!refresh_content_hashes_for_repository(context.clone(), REPO_URL, Some(tree)).await);
    assert_eq!(install.baseline().await, baseline);
    offer_survives_an_incomplete_check(&install, context).await;
}

const NEIGHBOUR_URL: &str = "https://repo.example.invalid/RepoBeta/";

impl Install {
    /// Saves a second repository that installs `@mod_01` into the same folder.
    fn save_neighbour(&self, addon_enabled: bool, last_updated_at: Option<u64>) {
        let repository = |address: &str, enabled| crate::ui::types::Repository {
            address: address.into(),
            path: self.repo_root.to_string_lossy().into_owned(),
            addons: vec![("@mod_01".into(), enabled)],
            last_updated_at,
            ..Default::default()
        };
        std::fs::write(
            self.temp.path().join("repositories.json"),
            serde_json::to_vec(&[
                repository(REPO_URL, true),
                repository(NEIGHBOUR_URL, addon_enabled),
            ])
            .expect("serialize repositories"),
        )
        .expect("write repositories");
    }

    async fn load_neighbour_addon(&self) {
        seed_repository(
            &self.fdb,
            2,
            "RepoBeta",
            NEIGHBOUR_URL,
            &self.repo_root.to_string_lossy(),
            "REPO",
            "REPO",
            "",
        )
        .await;
        seed_addon(
            &self.fdb,
            12,
            "@mod_01",
            &format!("{NEIGHBOUR_URL}@mod_01/"),
            &self.addon.to_string_lossy(),
            "ADDON",
            "ADDON",
            "",
            true,
        )
        .await;
        seed_repository_addon(&self.fdb, 2, 12).await;
    }

    async fn publish_in_neighbour(&self, id: i64, relative: &str) {
        let path = self.addon.join(relative);
        seed_file(
            &self.fdb,
            id,
            relative,
            &format!("{NEIGHBOUR_URL}@mod_01/{relative}"),
            &path.to_string_lossy(),
            "FILE",
            "FILE",
            "",
            std::fs::metadata(&path).expect("file metadata").len() as i64,
            id,
        )
        .await;
        seed_addon_file(&self.fdb, 12, id).await;
    }
}

#[tokio::test]
async fn files_wait_until_every_repository_sharing_the_folder_is_known() {
    let install = Install::new().await;
    install.write("addons/neighbour.pbo", b"published by the other repository");
    install.write("extra.pbo", b"extra");
    install.write("addons/old.pbo", b"dropped by the server");
    install.publish(22, "addons/old.pbo").await;
    install.save_baseline().await;
    install.unpublish(22).await;
    install.save_neighbour(true, Some(1));

    // Neither a repository without any data nor one whose file list is still missing says which
    // of these files it needs. What this repository dropped itself is known either way.
    let (diff, opened) = install.check().await;
    assert_eq!(offered(&diff), ["addons/old.pbo"]);
    assert_eq!(opened, 0);
    install.load_neighbour_addon().await;
    let (diff, _) = install.check().await;
    assert_eq!(offered(&diff), ["addons/old.pbo"]);
    let plan = install.planned_removals().await;
    assert_eq!(delete_unexpected_local_files(&plan).await, (1, 0));
    install.assert_settled().await;

    install
        .publish_in_neighbour(31, "addons/neighbour.pbo")
        .await;
    let (diff, opened) = install.check().await;
    assert_eq!(offered(&diff), ["extra.pbo"]);
    assert_eq!(opened, 0);
    let plan = install.planned_removals().await;
    assert_eq!(delete_unexpected_local_files(&plan).await, (1, 0));
    assert!(install.addon.join("addons/neighbour.pbo").is_file());
    install.assert_settled().await;
}

#[tokio::test]
async fn a_repository_that_put_nothing_into_the_folder_holds_nothing_back() {
    let install = Install::new().await;
    install.write("extra.pbo", b"extra");
    // The addon is switched off there, or the repository was only added and never used.
    for (addon_enabled, last_updated_at) in [(false, Some(1)), (true, None)] {
        install.save_neighbour(addon_enabled, last_updated_at);
        let (diff, _) = install.check().await;
        assert_eq!(offered(&diff), ["extra.pbo"]);
    }

    // Once its data is loaded, a missing file list holds files back unless the server published
    // the addon empty or the database says it is switched off.
    install.save_neighbour(true, Some(1));
    install.load_neighbour_addon().await;
    assert!(offered(&install.check().await.0).is_empty());
    for published_empty in [true, false] {
        crate::core::api::check_contracts::record_empty_scope(
            &install.context(),
            NEIGHBOUR_URL,
            &install.repo_root.to_string_lossy(),
            false,
            Some(("@mod_01", published_empty)),
        )
        .expect("record what the server published");
        let (diff, _) = install.check().await;
        assert_eq!(offered(&diff).is_empty(), !published_empty);
    }
    install
        .fdb
        .execute("UPDATE addons SET enabled = 0 WHERE id = 12", params![])
        .await
        .expect("disable the neighbour's addon");
    let (diff, _) = install.check().await;
    assert_eq!(offered(&diff), ["extra.pbo"]);
}
