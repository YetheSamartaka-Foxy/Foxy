use super::*;
use crate::core::api::FileDiffSummary;
use crate::core::db::params;

const URL: &str = "https://repo.example.invalid/";

async fn context_for(local_path: &str) -> Arc<FoxyContext> {
    Arc::new(
        FoxyContext::new(
            crate::core::tasks::db_turso::build_test_database().await,
            reqwest::Client::new(),
        )
        .with_target_local_path(local_path),
    )
}

async fn add_repository(context: &FoxyContext, id: i64, path: &str) {
    context
        .db()
        .execute(
            "INSERT INTO repositories (id, name, remote_url, local_path) VALUES (?, ?, ?, ?)",
            params![id, format!("Repo{id}"), URL, path],
        )
        .await
        .unwrap();
}

async fn add_addon(context: &FoxyContext, repository_id: i64, addon_id: i64, name: &str) {
    context
        .db()
        .execute(
            "INSERT INTO addons (id, name, enabled, required) VALUES (?, ?, 1, 1)",
            params![addon_id, name],
        )
        .await
        .unwrap();
    context
        .db()
        .execute(
            "INSERT INTO repository_addons (repository_id, addon_id) VALUES (?, ?)",
            params![repository_id, addon_id],
        )
        .await
        .unwrap();
}

#[allow(clippy::too_many_arguments)]
async fn add_file(
    context: &FoxyContext,
    addon_id: i64,
    file_id: i64,
    name: &str,
    local_path: &std::path::Path,
    length: i64,
    local: &str,
    remote: &str,
) {
    context
        .db()
        .execute(
            "INSERT INTO files (id, name, remote_path, local_path, local_checksum, remote_checksum, length) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                file_id,
                name,
                format!("{URL}@mod_01/{name}"),
                local_path.to_string_lossy().to_string(),
                local,
                remote,
                length
            ],
        )
        .await
        .unwrap();
    context
        .db()
        .execute(
            "INSERT INTO addon_files (addon_id, file_id) VALUES (?, ?)",
            params![addon_id, file_id],
        )
        .await
        .unwrap();
}

async fn queued_ids(context: &FoxyContext) -> HashSet<i64> {
    context
        .db()
        .query_all("SELECT file_id FROM download_target_file", vec![])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get_i64("file_id").unwrap())
        .collect()
}

fn pending(name: &str, files: Vec<FileDiffSummary>) -> ModDiffSummary {
    ModDiffSummary {
        name: name.to_string(),
        needs_update: true,
        total_bytes: 0,
        files,
    }
}

fn changed(name: &str, kind: FileDiffKind) -> FileDiffSummary {
    FileDiffSummary {
        name: name.to_string(),
        needs_update: true,
        total_bytes: 1,
        changed_parts: 0,
        change_kind: kind,
    }
}

#[tokio::test]
async fn pending_addon_fallback_queues_only_files_not_proven_clean() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("RepoAlpha");
    let addon = root.join("@mod_01");
    std::fs::create_dir_all(&addon).unwrap();
    std::fs::write(addon.join("clean.pbo"), b"1234").unwrap();
    std::fs::write(addon.join("short.pbo"), b"12").unwrap();
    std::fs::write(addon.join("drift.pbo"), b"1234").unwrap();
    let context = context_for(root.to_str().unwrap()).await;
    add_repository(&context, 1, root.to_str().unwrap()).await;
    add_addon(&context, 1, 1, "@mod_01").await;
    add_file(
        &context,
        1,
        10,
        "clean.pbo",
        &addon.join("clean.pbo"),
        4,
        "A",
        "a",
    )
    .await;
    add_file(
        &context,
        1,
        11,
        "short.pbo",
        &addon.join("short.pbo"),
        4,
        "B",
        "B",
    )
    .await;
    add_file(
        &context,
        1,
        12,
        "drift.pbo",
        &addon.join("drift.pbo"),
        4,
        "OLD",
        "NEW",
    )
    .await;
    add_file(
        &context,
        1,
        13,
        "missing.pbo",
        &addon.join("missing.pbo"),
        4,
        "C",
        "C",
    )
    .await;
    context
        .db()
        .execute(
            "INSERT INTO download_patch_file (file_id, patch_json_path, patch_blob_path) VALUES (12, 'p.json', 'p.bin')",
            vec![],
        )
        .await
        .unwrap();

    let outcome =
        queue_pending_addons(&context, URL, &[pending("@MOD_01", Vec::new())], None).await;

    let PendingFallback::Queued(queue) = outcome else {
        panic!("expected a fallback queue, got {outcome:?}");
    };
    assert_eq!(queue.file_ids, HashSet::from([11, 12, 13]));
    assert_eq!(queue.mod_ids, HashSet::from([1]));
    assert_eq!(queued_ids(&context).await, HashSet::from([11, 12, 13]));
    let plans = context
        .db()
        .query_all("SELECT file_id FROM download_patch_file", vec![])
        .await
        .unwrap();
    assert!(
        plans.is_empty(),
        "a fallback download transfers whole files"
    );
}

#[tokio::test]
async fn pending_addon_fallback_redownloads_the_whole_addon_when_nothing_stands_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("RepoAlpha");
    let addon = root.join("@mod_01");
    std::fs::create_dir_all(&addon).unwrap();
    std::fs::write(addon.join("a.pbo"), b"1234").unwrap();
    std::fs::write(addon.join("b.pbo"), b"1234").unwrap();
    let context = context_for(root.to_str().unwrap()).await;
    add_repository(&context, 1, root.to_str().unwrap()).await;
    add_addon(&context, 1, 1, "@mod_01").await;
    add_addon(&context, 1, 2, "@mod_02").await;
    add_file(&context, 1, 10, "a.pbo", &addon.join("a.pbo"), 4, "A", "A").await;
    add_file(&context, 1, 11, "b.pbo", &addon.join("b.pbo"), 4, "B", "B").await;
    add_file(
        &context,
        2,
        20,
        "c.pbo",
        &root.join("@mod_02/c.pbo"),
        4,
        "C",
        "C",
    )
    .await;

    let outcome =
        queue_pending_addons(&context, URL, &[pending("@mod_01", Vec::new())], None).await;

    let PendingFallback::Queued(queue) = outcome else {
        panic!("expected a fallback queue, got {outcome:?}");
    };
    assert_eq!(queue.file_ids, HashSet::from([10, 11]));
}

#[tokio::test]
async fn pending_addon_fallback_keeps_an_existing_queue_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("RepoAlpha");
    let context = context_for(root.to_str().unwrap()).await;
    add_repository(&context, 1, root.to_str().unwrap()).await;
    add_addon(&context, 1, 1, "@mod_01").await;
    add_file(
        &context,
        1,
        10,
        "a.pbo",
        &root.join("@mod_01/a.pbo"),
        4,
        "",
        "A",
    )
    .await;
    context
        .db()
        .execute(
            "INSERT INTO download_target_file (file_id, download_remote_url, download_local_path, size, download_total) \
             VALUES (10, 'kept-url', 'kept-path', 4, 3)",
            vec![],
        )
        .await
        .unwrap();
    context
        .db()
        .execute(
            "INSERT INTO download_patch_file (file_id, patch_json_path, patch_blob_path) VALUES (10, 'p.json', 'p.bin')",
            vec![],
        )
        .await
        .unwrap();

    let outcome = queue_pending_addons(
        &context,
        URL,
        &[pending(
            "@mod_01",
            vec![changed("a.pbo", FileDiffKind::Modified)],
        )],
        None,
    )
    .await;

    assert!(matches!(outcome, PendingFallback::Queued(_)));
    let row = context
        .db()
        .query_one(
            "SELECT download_remote_url, download_total FROM download_target_file WHERE file_id = 10",
            vec![],
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_string("download_remote_url").unwrap(), "kept-url");
    assert_eq!(row.get_i64("download_total").unwrap(), 3);
    let plans = context
        .db()
        .query_all("SELECT file_id FROM download_patch_file", vec![])
        .await
        .unwrap();
    assert_eq!(plans.len(), 1, "an existing plan stays patch-first");
}

#[tokio::test]
async fn pending_removals_alone_are_reported_instead_of_queued() {
    let context = context_for("R:/Mods/RepoAlpha").await;
    add_repository(&context, 1, "R:/Mods/RepoAlpha").await;

    let outcome = queue_pending_addons(
        &context,
        URL,
        &[pending(
            "@mod_01",
            vec![changed("old.pbo", FileDiffKind::Deleted)],
        )],
        None,
    )
    .await;

    let PendingFallback::DeletionOnly(addons) = outcome else {
        panic!("expected deletion-only, got {outcome:?}");
    };
    assert_eq!(addons, vec!["@mod_01".to_string()]);
    assert!(queued_ids(&context).await.is_empty());
}

#[tokio::test]
async fn recovered_paths_queue_only_this_instances_managed_files() {
    let dir = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("RepoAlpha");
    let copy = dir.path().join("RepoCopy");
    let context = context_for(alpha.to_str().unwrap()).await;
    add_repository(&context, 1, alpha.to_str().unwrap()).await;
    add_repository(&context, 2, copy.to_str().unwrap()).await;
    add_addon(&context, 1, 1, "@mod_01").await;
    add_addon(&context, 2, 2, "@mod_01").await;
    let alpha_file = alpha.join("@mod_01").join("a.pbo");
    let copy_file = copy.join("@mod_01").join("a.pbo");
    add_file(&context, 1, 10, "a.pbo", &alpha_file, 4, "A", "A").await;
    add_file(&context, 2, 20, "a.pbo", &copy_file, 4, "A", "A").await;

    let requested = if cfg!(windows) {
        PathBuf::from(format!(
            r"\\?\{}",
            alpha_file.to_string_lossy().to_uppercase()
        ))
    } else {
        alpha_file.clone()
    };
    let queue = queue_whole_files_at_paths(
        &context,
        URL,
        &[requested, copy_file.clone(), alpha.join("not-managed.txt")],
        &[alpha.join("@mod_01"), copy.join("@mod_01")],
    )
    .await;

    assert_eq!(queue.file_ids, HashSet::from([10]));
    assert_eq!(queued_ids(&context).await, HashSet::from([10]));
}

#[tokio::test]
async fn recovered_paths_outside_the_selected_addons_are_not_queued() {
    let dir = tempfile::tempdir().unwrap();
    let alpha = dir.path().join("RepoAlpha");
    let context = context_for(alpha.to_str().unwrap()).await;
    add_repository(&context, 1, alpha.to_str().unwrap()).await;
    add_addon(&context, 1, 1, "@mod_01").await;
    add_addon(&context, 1, 2, "@mod_02").await;
    let selected = alpha.join("@mod_01").join("a.pbo");
    let disabled = alpha.join("@mod_02").join("b.pbo");
    add_file(&context, 1, 10, "a.pbo", &selected, 4, "A", "A").await;
    add_file(&context, 2, 20, "b.pbo", &disabled, 4, "B", "B").await;

    let queue = queue_whole_files_at_paths(
        &context,
        URL,
        &[selected, disabled],
        &[alpha.join("@mod_01")],
    )
    .await;

    assert_eq!(queue.file_ids, HashSet::from([10]));
}

#[test]
fn path_identity_matches_canonical_and_stored_forms() {
    if cfg!(windows) {
        assert_eq!(
            path_identity(r"\\?\R:\Mods\RepoAlpha\a.pbo"),
            path_identity("r:/mods/repoalpha/a.pbo")
        );
        assert_eq!(
            path_identity(r"\\?\UNC\host\share\a.pbo"),
            path_identity(r"\\host\share\a.pbo")
        );
    }
    assert!(within_roots(
        "R:/Mods/RepoAlpha/@mod_01/a.pbo",
        Some(&[PathBuf::from("R:/Mods/RepoAlpha/@mod_01")])
    ));
    assert!(!within_roots(
        "R:/Mods/RepoAlpha/@mod_011/a.pbo",
        Some(&[PathBuf::from("R:/Mods/RepoAlpha/@mod_01")])
    ));
    assert!(within_roots("R:/anything", None));
}
