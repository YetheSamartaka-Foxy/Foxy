use super::target_binding::path_starts_with;
use crate::core::api::ProgressEvent;
use crate::core::utils::content_hash::normalize_path as path_key;
use crate::core::utils::format::sanitize_log_path;
use anyhow::{Context, anyhow};
use log::{info, warn};
use rand::{RngExt, distr::Alphanumeric, rng};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;
use tokio::sync::broadcast::Sender;

pub(crate) type SharedRollbackSession = Arc<Mutex<UpdateRollbackSession>>;

const ROLLBACK_DIR_NAME: &str = "update-rollback";
const MANIFEST_FILE_NAME: &str = "manifest.json";
const JOURNAL_FILE_NAME: &str = "journal.jsonl";
const OWNER_LOCK_FILE_NAME: &str = "owner.lock";
const RESTORE_REQUEST_FILE_NAME: &str = "restore-requested";
const SIDECAR_BAK_SUFFIX: &str = ".foxy.bak";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RollbackManifest {
    repository_url: String,
    #[serde(default)]
    owner_pid: u32,
    #[serde(default)]
    local_path: String,
    #[serde(default)]
    owner_space_dir: Option<PathBuf>,
    committed: bool,
    entries: Vec<RollbackEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RollbackEntry {
    file_id: u64,
    target_path: PathBuf,
    backup_path: Option<PathBuf>,
    original_existed: bool,
    original_size: Option<u64>,
    promoted: bool,
    restored: bool,
}

/// One appended line of the session journal. The manifest file is written
/// once as the header; every later change is one line here, so a session of
/// tens of thousands of files never rewrites its whole state per file.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum JournalEvent {
    Register { entry: RollbackEntry },
    Promoted { target_path: PathBuf },
    Restored { target_path: PathBuf },
    Committed,
}

pub(crate) struct UpdateRollbackSession {
    session_dir: PathBuf,
    manifest_path: PathBuf,
    manifest: RollbackManifest,
    /// Position of each target path in `manifest.entries`.
    index: HashMap<PathBuf, usize>,
    journal: Option<fs::File>,
    /// Exclusive lock held for the session's life, so a Foxy started for another
    /// game space (sessions share the temp folder) leaves a live session alone.
    owner_lock: Option<std::fs::File>,
}

fn apply_event(
    manifest: &mut RollbackManifest,
    index: &mut HashMap<PathBuf, usize>,
    event: JournalEvent,
) {
    match event {
        JournalEvent::Register { entry } => match index.get(&entry.target_path) {
            // Re-registered after a restore: the new sidecar replaces the consumed one.
            Some(&position) => manifest.entries[position] = entry,
            None => {
                index.insert(entry.target_path.clone(), manifest.entries.len());
                manifest.entries.push(entry);
            }
        },
        JournalEvent::Promoted { target_path } => {
            if let Some(entry) = index
                .get(&target_path)
                .map(|&position| &mut manifest.entries[position])
            {
                entry.promoted = true;
                entry.restored = false;
            }
        }
        JournalEvent::Restored { target_path } => {
            if let Some(entry) = index
                .get(&target_path)
                .map(|&position| &mut manifest.entries[position])
            {
                entry.restored = true;
            }
        }
        JournalEvent::Committed => manifest.committed = true,
    }
}

fn session_overlaps_targets(manifest: &RollbackManifest, targets: &[PathBuf]) -> bool {
    manifest.entries.iter().any(|entry| {
        let target =
            crate::core::utils::content_hash::normalize_path(&entry.target_path.to_string_lossy());
        targets.iter().any(|root| {
            let root = crate::core::utils::content_hash::normalize_path(&root.to_string_lossy());
            target == root
                || target
                    .strip_prefix(&root)
                    .is_some_and(|suffix| suffix.starts_with('/'))
                || root
                    .strip_prefix(&target)
                    .is_some_and(|suffix| suffix.starts_with('/'))
        })
    })
}

/// Read a session back: the manifest header, then every complete journal
/// line (a torn last line from a crash is ignored).
async fn load_session(session_dir: PathBuf) -> Option<UpdateRollbackSession> {
    let manifest_path = session_dir.join(MANIFEST_FILE_NAME);
    let manifest_bytes = fs::read(&manifest_path).await.ok()?;
    let mut manifest = match serde_json::from_slice::<RollbackManifest>(&manifest_bytes) {
        Ok(manifest) => manifest,
        Err(_) => {
            warn!(
                "Leaving unreadable rollback manifest in place: {}",
                sanitize_log_path(&manifest_path)
            );
            return None;
        }
    };
    let mut index: HashMap<PathBuf, usize> = manifest
        .entries
        .iter()
        .enumerate()
        .map(|(position, entry)| (entry.target_path.clone(), position))
        .collect();
    if let Ok(journal) = fs::read(session_dir.join(JOURNAL_FILE_NAME)).await {
        for line in journal.split(|byte| *byte == b'\n') {
            if line.is_empty() {
                continue;
            }
            match serde_json::from_slice::<JournalEvent>(line) {
                Ok(event) => apply_event(&mut manifest, &mut index, event),
                Err(_) => break,
            }
        }
    }
    Some(UpdateRollbackSession {
        session_dir,
        manifest_path,
        manifest,
        index,
        journal: None,
        owner_lock: None,
    })
}

impl UpdateRollbackSession {
    pub(crate) async fn new(
        rollback_root: impl AsRef<Path>,
        repository_url: &str,
    ) -> anyhow::Result<Self> {
        let base_dir = rollback_root.as_ref().join(ROLLBACK_DIR_NAME);
        fs::create_dir_all(&base_dir).await.with_context(|| {
            format!(
                "failed to create rollback root {}",
                sanitize_log_path(&base_dir)
            )
        })?;

        let session_id = unique_session_id();
        let session_dir = base_dir.join(session_id);
        fs::create_dir_all(&session_dir).await.with_context(|| {
            format!(
                "failed to create rollback session directory {}",
                sanitize_log_path(&session_dir)
            )
        })?;

        let manifest_path = session_dir.join(MANIFEST_FILE_NAME);
        let manifest = RollbackManifest {
            repository_url: repository_url.to_string(),
            owner_pid: std::process::id(),
            local_path: String::new(),
            owner_space_dir: None,
            committed: false,
            entries: Vec::new(),
        };
        let journal = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(session_dir.join(JOURNAL_FILE_NAME))
            .await
            .with_context(|| {
                format!(
                    "failed to create rollback journal in {}",
                    sanitize_log_path(&session_dir)
                )
            })?;
        let owner_lock = acquire_owner_lock(&session_dir);
        let session = Self {
            session_dir,
            manifest_path,
            manifest,
            index: HashMap::new(),
            journal: Some(journal),
            owner_lock,
        };
        session.persist_manifest().await?;
        Ok(session)
    }

    pub(crate) async fn new_for_instance(
        root: &Path,
        url: &str,
        local_path: &str,
    ) -> anyhow::Result<Self> {
        let mut session = Self::new(root, url).await?;
        session.manifest.local_path = local_path.to_string();
        session.manifest.owner_space_dir = Some(crate::core::game::spaces::active_game_space_dir());
        session.persist_manifest().await?;
        Ok(session)
    }

    pub(crate) fn recovery_notices(space_dir: &Path) -> Vec<(String, String)> {
        let Ok(entries) = std::fs::read_dir(space_dir.join("interrupted_updates")) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let bytes = std::fs::read(entry.path()).ok()?;
                serde_json::from_slice(&bytes).ok()
            })
            .collect()
    }

    pub(crate) fn clear_recovery_notice(url: &str, local_path: &str) {
        let path = recovery_notice_path(
            &crate::core::game::spaces::active_game_space_dir(),
            url,
            local_path,
        );
        if let Err(err) = std::fs::remove_file(path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            warn!("Could not remove verified update recovery notice: {err}");
        }
    }

    pub(crate) async fn cleanup_stale_sessions(
        rollback_root: impl AsRef<Path>,
        _progress_tx: Option<&Sender<ProgressEvent>>,
    ) -> anyhow::Result<()> {
        Self::cleanup_stale_sessions_for_targets(rollback_root, &[], _progress_tx, true).await
    }

    pub(crate) async fn cleanup_stale_sessions_for_targets(
        rollback_root: impl AsRef<Path>,
        targets: &[PathBuf],
        progress_tx: Option<&Sender<ProgressEvent>>,
        all_sessions: bool,
    ) -> anyhow::Result<()> {
        let base_dir = rollback_root.as_ref().join(ROLLBACK_DIR_NAME);
        let mut sessions = match fs::read_dir(&base_dir).await {
            Ok(sessions) => sessions,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error).context("Could not inspect previous update recovery"),
        };

        while let Some(entry) = sessions.next_entry().await? {
            if session_owned_by_live_process(&entry.path()) {
                continue;
            }
            let Some(mut session) = load_session(entry.path()).await else {
                anyhow::bail!(
                    "Previous update recovery is unreadable; affected targets cannot be determined. Restore access or recover the preserved journal before updating."
                );
            };
            let manifest = &session.manifest;
            if !all_sessions && !session_overlaps_targets(manifest, targets) {
                continue;
            }
            if manifest.committed || manifest.entries.iter().all(|entry| entry.restored) {
                discard_sidecars(&manifest.entries).await?;
                remove_dir_if_exists(&session.session_dir).await?;
                continue;
            }
            if let Some(space_dir) = manifest.owner_space_dir.as_ref() {
                let notice =
                    recovery_notice_path(space_dir, &manifest.repository_url, &manifest.local_path);
                if let Some(parent) = notice.parent() {
                    fs::create_dir_all(parent).await?;
                }
                let data = serde_json::to_vec(&(&manifest.repository_url, &manifest.local_path))?;
                crate::core::utils::fs_safety::atomic_write(&notice, &data)?;
            }
            if session.session_dir.join(RESTORE_REQUEST_FILE_NAME).exists() {
                session.owner_lock = acquire_owner_lock(&session.session_dir);
                if session.owner_lock.is_none() {
                    continue;
                }
                session.journal = Some(
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(session.session_dir.join(JOURNAL_FILE_NAME))
                        .await?,
                );
                session
                    .finish_requested_recovery(targets, progress_tx.cloned())
                    .await?;
                continue;
            }
            warn!(
                "Discarding stale rollback session for repository {} and preserving promoted files for resume",
                session.manifest.repository_url
            );
            discard_stale_session(&session).await.with_context(|| {
                format!(
                    "failed to clean stale rollback session for repository {}",
                    session.manifest.repository_url
                )
            })?;
        }

        Ok(())
    }

    pub(crate) fn request_process_restore(rollback_root: &Path) -> anyhow::Result<()> {
        let base = rollback_root.join(ROLLBACK_DIR_NAME);
        let sessions = match std::fs::read_dir(base) {
            Ok(sessions) => sessions,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err.into()),
        };
        for entry in sessions {
            let path = entry?.path();
            if !std::fs::metadata(&path)?.is_dir() {
                continue;
            }
            let manifest_path = path.join(MANIFEST_FILE_NAME);
            let bytes = std::fs::read(&manifest_path).with_context(|| {
                format!(
                    "could not read rollback manifest {} before force quit",
                    sanitize_log_path(&manifest_path)
                )
            })?;
            let manifest =
                serde_json::from_slice::<RollbackManifest>(&bytes).with_context(|| {
                    format!(
                        "could not parse rollback manifest {} before force quit",
                        sanitize_log_path(&manifest_path)
                    )
                })?;
            if manifest.owner_pid == std::process::id() && !manifest.committed {
                let marker_path = path.join(RESTORE_REQUEST_FILE_NAME);
                let marker = std::fs::File::create(&marker_path).with_context(|| {
                    format!(
                        "could not record rollback intent {} before force quit",
                        sanitize_log_path(&marker_path)
                    )
                })?;
                marker.sync_all().with_context(|| {
                    format!(
                        "could not flush rollback intent {} before force quit",
                        sanitize_log_path(&marker_path)
                    )
                })?;
            }
        }
        Ok(())
    }

    pub(crate) async fn promote_file(
        &mut self,
        file_id: u64,
        staged_path: impl AsRef<Path>,
        target_path: impl AsRef<Path>,
    ) -> anyhow::Result<()> {
        let target_path = normalize_path(target_path.as_ref());
        self.prepare_replace(file_id, &target_path).await?;

        #[cfg(target_os = "windows")]
        if self
            .entry_for_target(&target_path)
            .map(|entry| entry.original_existed)
            .unwrap_or(false)
        {
            remove_file_if_exists(&target_path).await.with_context(|| {
                format!(
                    "failed to remove existing target before promote {}",
                    sanitize_log_path(&target_path)
                )
            })?;
        }

        let staged_path = staged_path.as_ref();
        if let Err(err) = fs::rename(staged_path, &target_path).await {
            if let Err(restore_err) = self.restore_entry(file_id, &target_path).await {
                warn!(
                    "Failed to restore target after promote failure for {}: {}",
                    sanitize_log_path(&target_path),
                    restore_err
                );
            }
            return Err(anyhow!(err)).with_context(|| {
                format!(
                    "failed to promote staged file {} -> {}",
                    sanitize_log_path(staged_path),
                    sanitize_log_path(&target_path)
                )
            });
        }

        self.record(JournalEvent::Promoted { target_path }).await
    }

    pub(crate) async fn restore_entry(
        &mut self,
        file_id: u64,
        target_path: impl AsRef<Path>,
    ) -> anyhow::Result<()> {
        let target_path = normalize_path(target_path.as_ref());
        let Some(idx) = self
            .manifest
            .entries
            .iter()
            .position(|entry| entry.file_id == file_id && entry.target_path == target_path)
        else {
            return Ok(());
        };

        let entry = self.manifest.entries[idx].clone();
        restore_entry_filesystem(&entry).await?;
        self.record(JournalEvent::Restored {
            target_path: entry.target_path,
        })
        .await
    }

    pub(crate) async fn request_restore(&self) -> anyhow::Result<()> {
        let marker = fs::File::create(self.session_dir.join(RESTORE_REQUEST_FILE_NAME)).await?;
        marker.sync_all().await?;
        Ok(())
    }

    pub(crate) async fn restore_all(
        &mut self,
        progress_tx: Option<Sender<ProgressEvent>>,
    ) -> anyhow::Result<()> {
        self.restore_entries(progress_tx, &[]).await.map(|_| ())
    }

    async fn finish_requested_recovery(
        &mut self,
        targets: &[PathBuf],
        progress_tx: Option<Sender<ProgressEvent>>,
    ) -> anyhow::Result<()> {
        let space_dir = self.manifest.owner_space_dir.clone();
        let mut archive_roots = Vec::new();
        if space_dir.is_some() && !self.manifest.local_path.is_empty() {
            archive_roots.extend_from_slice(targets);
            if let Ok(root) = fs::canonicalize(&self.manifest.local_path).await {
                archive_roots.push(root);
            }
        }
        let unavailable_removals = self.restore_entries(progress_tx, &archive_roots).await?;
        if let Some(space_dir) = space_dir
            && !unavailable_removals.is_empty()
        {
            let count = unavailable_removals.len();
            let archive_dir = space_dir.join("interrupted_updates").join("unrestorable");
            fs::create_dir_all(&archive_dir).await?;
            let session_name = self
                .session_dir
                .file_name()
                .context("missing rollback session name")?;
            let archive_path = archive_dir.join(session_name).with_extension("json");
            let archive = RollbackManifest {
                entries: unavailable_removals,
                ..self.manifest.clone()
            };
            let data = serde_json::to_vec_pretty(&archive)?;
            tokio::task::spawn_blocking(move || {
                crate::core::utils::fs_safety::atomic_write(&archive_path, &data)
            })
            .await
            .context("recovery archive worker stopped")?
            .context("could not save the recovery archive")?;
            warn!(
                "Archived recovery records for {count} approved removals whose original files and backups were already missing; repository verification is still required"
            );
        }
        self.commit().await
    }

    async fn restore_entries(
        &mut self,
        progress_tx: Option<Sender<ProgressEvent>>,
        archive_roots: &[PathBuf],
    ) -> anyhow::Result<Vec<RollbackEntry>> {
        self.request_restore().await?;
        let mut restore_errors = 0;
        let mut unavailable_removals = Vec::new();
        let total = self
            .manifest
            .entries
            .iter()
            .filter(|entry| !entry.restored)
            .count();
        let entries = self.manifest.entries.clone();
        for (restored_count, entry) in entries
            .into_iter()
            .filter(|entry| !entry.restored)
            .enumerate()
        {
            if let Some(tx) = progress_tx.as_ref() {
                let percent = if total == 0 {
                    0.0
                } else {
                    restored_count as f32 / total as f32
                };
                let _ = tx.send(ProgressEvent::Stage {
                    label: "Reverting changes".to_string(),
                    percent,
                });
            }

            if !archive_roots.is_empty()
                && approved_removal_is_unrestorable(&entry, archive_roots).await
            {
                unavailable_removals.push(entry);
                continue;
            }

            let result = match restore_entry_filesystem(&entry).await {
                Ok(()) => {
                    self.record(JournalEvent::Restored {
                        target_path: entry.target_path,
                    })
                    .await
                }
                Err(err) => Err(err),
            };
            if let Err(err) = result {
                restore_errors += 1;
                let io_error = err.downcast_ref::<std::io::Error>();
                warn!(
                    "Could not restore rollback entry file_id={} kind={:?} os_error={:?}",
                    entry.file_id,
                    io_error.map(std::io::Error::kind),
                    io_error.and_then(std::io::Error::raw_os_error)
                );
            }
        }

        if let Some(tx) = progress_tx.as_ref() {
            let _ = tx.send(ProgressEvent::Stage {
                label: "Reverting changes".to_string(),
                percent: 1.0,
            });
        }

        if restore_errors == 0 {
            Ok(unavailable_removals)
        } else {
            Err(anyhow!(
                "rollback failed for {restore_errors} file(s); remaining recovery data was preserved"
            ))
        }
    }

    pub(crate) async fn commit(&mut self) -> anyhow::Result<()> {
        // Windows cannot remove the folder while the lock file is open.
        self.owner_lock = None;
        self.record(JournalEvent::Committed).await?;
        discard_sidecars(&self.manifest.entries).await?;
        remove_dir_if_exists(&self.session_dir)
            .await
            .with_context(|| {
                format!(
                    "failed to remove rollback session {}",
                    sanitize_log_path(&self.session_dir)
                )
            })
    }

    pub(crate) fn touched_file_ids(&self) -> HashSet<u64> {
        self.manifest
            .entries
            .iter()
            .map(|entry| entry.file_id)
            .collect()
    }

    fn entry_for_target(&self, target_path: &Path) -> Option<&RollbackEntry> {
        self.index
            .get(target_path)
            .map(|&position| &self.manifest.entries[position])
    }

    /// Apply one change to the in-memory state and append it to the journal.
    async fn record(&mut self, event: JournalEvent) -> anyhow::Result<()> {
        let mut line = serde_json::to_vec(&event).context("failed to serialize journal event")?;
        line.push(b'\n');
        apply_event(&mut self.manifest, &mut self.index, event);
        if let Some(journal) = self.journal.as_mut() {
            journal.write_all(&line).await.with_context(|| {
                format!(
                    "failed to append the rollback journal in {}",
                    sanitize_log_path(&self.session_dir)
                )
            })?;
            journal.flush().await?;
        }
        Ok(())
    }

    pub(crate) async fn remove_file(
        &mut self,
        file_id: u64,
        target_path: &Path,
    ) -> anyhow::Result<()> {
        let target_path = normalize_path(target_path);
        self.prepare_replace(file_id, &target_path).await?;
        remove_file_if_exists(&target_path).await?;
        self.record(JournalEvent::Promoted { target_path }).await
    }

    async fn prepare_replace(&mut self, file_id: u64, target_path: &Path) -> anyhow::Result<()> {
        // A restored entry put the original back and consumed its sidecar (a
        // patch that failed verification, a promote retried after a failure),
        // so the next replace needs a fresh sidecar or a later revert loses the file.
        if self
            .entry_for_target(target_path)
            .is_some_and(|entry| !entry.restored)
        {
            return Ok(());
        }

        let metadata = fs::metadata(target_path).await;
        let (original_existed, original_size, backup_path) = match metadata {
            Ok(meta) => {
                let backup_path = sidecar_bak_path(target_path);
                if fs::metadata(&backup_path).await.is_ok() {
                    remove_file_if_exists(&backup_path).await.with_context(|| {
                        format!(
                            "failed to remove stale rollback sidecar {}",
                            sanitize_log_path(&backup_path)
                        )
                    })?;
                }
                fs::rename(target_path, &backup_path)
                    .await
                    .with_context(|| {
                        format!(
                            "failed to rename {} aside to {}",
                            sanitize_log_path(target_path),
                            sanitize_log_path(&backup_path)
                        )
                    })?;
                let backup_meta = fs::metadata(&backup_path).await.with_context(|| {
                    format!(
                        "failed to verify rollback sidecar {}",
                        sanitize_log_path(&backup_path)
                    )
                })?;
                if backup_meta.len() != meta.len() {
                    return Err(anyhow!(
                        "rollback sidecar size mismatch for {}: expected {}, got {}",
                        sanitize_log_path(target_path),
                        meta.len(),
                        backup_meta.len()
                    ));
                }
                (true, Some(meta.len()), Some(backup_path))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (false, None, None),
            Err(err) => {
                return Err(anyhow!(err)).with_context(|| {
                    format!(
                        "failed to inspect target before rollback registration {}",
                        sanitize_log_path(target_path)
                    )
                });
            }
        };

        self.record(JournalEvent::Register {
            entry: RollbackEntry {
                file_id,
                target_path: target_path.to_path_buf(),
                backup_path,
                original_existed,
                original_size,
                promoted: false,
                restored: false,
            },
        })
        .await
    }

    async fn persist_manifest(&self) -> anyhow::Result<()> {
        let json =
            serde_json::to_vec_pretty(&self.manifest).context("failed to serialize manifest")?;
        fs::write(&self.manifest_path, json).await.with_context(|| {
            format!(
                "failed to write rollback manifest {}",
                sanitize_log_path(&self.manifest_path)
            )
        })
    }
}

fn recovery_notice_path(space_dir: &Path, url: &str, local_path: &str) -> PathBuf {
    let key = format!(
        "{}\u{1f}{}",
        crate::core::models::repository::normalize_repository_url(url),
        crate::core::utils::content_hash::normalize_path(local_path)
    );
    space_dir
        .join("interrupted_updates")
        .join(format!("{}.json", blake3::hash(key.as_bytes()).to_hex()))
}

fn acquire_owner_lock(session_dir: &Path) -> Option<std::fs::File> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(session_dir.join(OWNER_LOCK_FILE_NAME))
        .ok()?;
    lock.try_lock().ok()?;
    Some(lock)
}

/// A session folder whose owner lock another open handle still holds. Sessions
/// from before the lock existed have no lock file and count as stale.
fn session_owned_by_live_process(session_dir: &Path) -> bool {
    let Ok(lock) = std::fs::OpenOptions::new()
        .write(true)
        .open(session_dir.join(OWNER_LOCK_FILE_NAME))
    else {
        return false;
    };
    matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

fn sidecar_bak_path(target: &Path) -> PathBuf {
    let mut raw = target.as_os_str().to_os_string();
    raw.push(SIDECAR_BAK_SUFFIX);
    PathBuf::from(raw)
}

async fn discard_sidecars(entries: &[RollbackEntry]) -> anyhow::Result<()> {
    for entry in entries {
        if let Some(backup_path) = entry.backup_path.as_ref() {
            remove_file_if_exists(backup_path).await?;
        }
    }
    Ok(())
}

async fn discard_stale_session(session: &UpdateRollbackSession) -> anyhow::Result<()> {
    for entry in &session.manifest.entries {
        if entry.promoted {
            if let Some(backup_path) = entry.backup_path.as_ref() {
                remove_file_if_exists(backup_path).await?;
            }
        } else {
            restore_entry_filesystem(entry).await?;
        }
    }
    remove_dir_if_exists(&session.session_dir).await
}

async fn approved_removal_is_unrestorable(entry: &RollbackEntry, roots: &[PathBuf]) -> bool {
    let Some(backup) = entry.backup_path.as_ref() else {
        return false;
    };
    let Some(parent) = entry.target_path.parent() else {
        return false;
    };
    entry.file_id == 0
        && entry.promoted
        && entry.original_existed
        && backup == &sidecar_bak_path(&entry.target_path)
        && fs::symlink_metadata(backup)
            .await
            .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        && fs::symlink_metadata(&entry.target_path)
            .await
            .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        && missing_parent_has_accessible_root(parent, roots).await
}

async fn missing_parent_has_accessible_root(parent: &Path, roots: &[PathBuf]) -> bool {
    if !parent.is_absolute()
        || parent
            .components()
            .any(|component| component == std::path::Component::ParentDir)
    {
        return false;
    }
    for ancestor in parent.ancestors() {
        if !roots.iter().any(|root| path_starts_with(ancestor, root)) {
            return false;
        }
        match fs::symlink_metadata(ancestor).await {
            Ok(meta) => {
                return meta.is_dir()
                    && fs::canonicalize(ancestor).await.is_ok_and(|canonical| {
                        path_key(&canonical.to_string_lossy())
                            == path_key(&ancestor.to_string_lossy())
                    });
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    false
}

async fn restore_entry_filesystem(entry: &RollbackEntry) -> anyhow::Result<()> {
    if !entry.promoted
        && !entry.backup_path.as_ref().is_some_and(|path| path.exists())
        && entry.target_path.exists() == entry.original_existed
    {
        return Ok(());
    }

    if entry.original_existed {
        let Some(backup_path) = entry.backup_path.as_ref() else {
            return Err(anyhow!(
                "rollback manifest is missing sidecar path for {}",
                sanitize_log_path(&entry.target_path)
            ));
        };
        fs::metadata(backup_path)
            .await
            .context("could not access the rollback backup; the target was preserved")?;
        remove_file_if_exists(&entry.target_path).await?;
        if let Some(parent) = entry.target_path.parent() {
            fs::create_dir_all(parent).await.with_context(|| {
                format!(
                    "failed to create target parent during rollback {}",
                    sanitize_log_path(parent)
                )
            })?;
        }
        fs::rename(backup_path, &entry.target_path)
            .await
            .with_context(|| {
                format!(
                    "failed to restore rollback sidecar {} -> {}",
                    sanitize_log_path(backup_path),
                    sanitize_log_path(&entry.target_path)
                )
            })?;
    } else {
        remove_file_if_exists(&entry.target_path).await?;
    }

    info!(
        "Restored rollback entry file_id={} target={}",
        entry.file_id,
        sanitize_log_path(&entry.target_path)
    );
    Ok(())
}

async fn remove_file_if_exists(path: &Path) -> anyhow::Result<()> {
    crate::core::utils::file_io::retry_remove_file(path)
        .await
        .map_err(|err| {
            anyhow!(err).context(format!("failed to remove file {}", sanitize_log_path(path)))
        })
}

async fn remove_dir_if_exists(path: &Path) -> anyhow::Result<()> {
    match fs::remove_dir_all(path).await {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(anyhow!(err))
            .with_context(|| format!("failed to remove directory {}", sanitize_log_path(path))),
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn unique_session_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    let suffix: String = rng()
        .sample_iter(&Alphanumeric)
        .take(8)
        .map(char::from)
        .collect();
    format!("{millis}-{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use tokio::fs;

    #[test]
    fn force_restore_request_fails_closed_on_malformed_session_manifest() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("temporary");
        let session_dir = root.join(ROLLBACK_DIR_NAME).join("incomplete-session");
        std::fs::create_dir_all(&session_dir).unwrap();
        std::fs::write(session_dir.join(MANIFEST_FILE_NAME), b"{").unwrap();

        assert!(UpdateRollbackSession::request_process_restore(&root).is_err());
        assert!(!session_dir.join(RESTORE_REQUEST_FILE_NAME).exists());
    }

    #[tokio::test]
    async fn unreadable_recovery_cannot_authorize_an_unproven_independent_target() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("temporary");
        let session = root.join(ROLLBACK_DIR_NAME).join("incomplete-session");
        fs::create_dir_all(&session).await.unwrap();
        let manifest = session.join(MANIFEST_FILE_NAME);
        fs::write(&manifest, b"{").await.unwrap();
        assert!(
            UpdateRollbackSession::cleanup_stale_sessions_for_targets(
                &root,
                &[dir.path().join("independent")],
                None,
                false,
            )
            .await
            .is_err()
        );
        assert_eq!(fs::read(manifest).await.unwrap(), b"{");
    }

    #[tokio::test]
    async fn journal_replays_the_session_state_for_recovery() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let replaced = dir.path().join("replaced.pbo");
        let created = dir.path().join("created.pbo");
        fs::write(&replaced, b"original").await.unwrap();
        fs::write(dir.path().join("a.part"), b"updated")
            .await
            .unwrap();
        fs::write(dir.path().join("b.part"), b"new").await.unwrap();

        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        session
            .promote_file(1, dir.path().join("a.part"), &replaced)
            .await
            .unwrap();
        session
            .promote_file(2, dir.path().join("b.part"), &created)
            .await
            .unwrap();
        session.restore_all(None).await.unwrap();
        let session_dir = session.session_dir.clone();
        drop(session);

        let loaded = load_session(session_dir).await.unwrap();
        assert!(!loaded.manifest.committed);
        assert_eq!(loaded.manifest.entries.len(), 2);
        assert_eq!(loaded.index.len(), 2);
        let by_id = |id: u64| {
            loaded
                .manifest
                .entries
                .iter()
                .find(|entry| entry.file_id == id)
                .unwrap()
        };
        let entry = by_id(1);
        assert!(entry.promoted && entry.restored && entry.original_existed);
        assert!(loaded.entry_for_target(&entry.target_path).is_some());
        let entry = by_id(2);
        assert!(entry.promoted && entry.restored && !entry.original_existed);
        assert_eq!(fs::read(&replaced).await.unwrap(), b"original");
        assert!(!created.exists());
        assert_eq!(
            loaded.touched_file_ids(),
            [1, 2].into_iter().collect::<HashSet<u64>>()
        );
    }

    #[tokio::test]
    async fn rollback_restores_replaced_file() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let target = dir.path().join("addon.pbo");
        let staged = dir.path().join("addon.pbo.foxy.part");
        fs::write(&target, b"original").await.unwrap();
        fs::write(&staged, b"updated").await.unwrap();

        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        session.promote_file(7, &staged, &target).await.unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"updated");

        session.restore_all(None).await.unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"original");
        assert!(!sidecar_bak_path(&target).exists());
        assert!(session.touched_file_ids().contains(&7));
    }

    #[tokio::test]
    async fn cancellation_restores_original_even_after_an_external_edit_of_promoted_bytes() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("addon.pbo");
        let staged = dir.path().join("addon.pbo.foxy.part");
        fs::write(&target, b"original").await.unwrap();
        fs::write(&staged, b"updated").await.unwrap();
        let mut session =
            UpdateRollbackSession::new(&dir.path().join("tmp"), "https://repo.example.invalid/")
                .await
                .unwrap();
        session.promote_file(7, &staged, &target).await.unwrap();
        fs::write(&target, b"external edit during update")
            .await
            .unwrap();
        session.restore_all(None).await.unwrap();
        assert_eq!(fs::read(target).await.unwrap(), b"original");
        assert!(session.touched_file_ids().contains(&7));
    }

    #[tokio::test]
    async fn stale_cleanup_leaves_a_session_another_owner_still_holds() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let target = dir.path().join("addon.pbo");
        let staged = dir.path().join("addon.pbo.foxy.part");
        fs::write(&target, b"original").await.unwrap();
        fs::write(&staged, b"updated").await.unwrap();

        let mut live = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        live.promote_file(7, &staged, &target).await.unwrap();

        // Another game space's Foxy starting up runs the same cleanup.
        UpdateRollbackSession::cleanup_stale_sessions(&rollback_root, None)
            .await
            .unwrap();
        assert!(live.session_dir.exists());
        assert!(sidecar_bak_path(&target).exists());
        live.restore_all(None).await.unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"original");

        let session_dir = live.session_dir.clone();
        drop(live);
        UpdateRollbackSession::cleanup_stale_sessions(&rollback_root, None)
            .await
            .unwrap();
        assert!(!session_dir.exists());
    }

    #[tokio::test]
    async fn a_replace_after_a_restore_keeps_a_sidecar_for_the_final_revert() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let target = dir.path().join("addon.pbo");
        let patched = dir.path().join("addon.pbo.foxy.tmp");
        let downloaded = dir.path().join("addon.pbo.foxy.part");
        fs::write(&target, b"original").await.unwrap();
        fs::write(&patched, b"bad patch").await.unwrap();
        fs::write(&downloaded, b"full download").await.unwrap();

        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        // A patch that fails verification is restored, then the full download
        // of the same file replaces it again before the update is cancelled.
        session.promote_file(7, &patched, &target).await.unwrap();
        session.restore_entry(7, &target).await.unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"original");
        session.promote_file(7, &downloaded, &target).await.unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"full download");

        let replayed = load_session(session.session_dir.clone()).await.unwrap();
        assert_eq!(replayed.manifest.entries.len(), 1);
        assert!(replayed.manifest.entries[0].promoted);
        assert!(!replayed.manifest.entries[0].restored);

        session.restore_all(None).await.unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"original");
        assert!(!sidecar_bak_path(&target).exists());
    }

    #[tokio::test]
    async fn rollback_removes_created_file() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let target = dir.path().join("new-addon.pbo");
        let staged = dir.path().join("new-addon.pbo.foxy.part");
        fs::write(&staged, b"new").await.unwrap();

        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        session.promote_file(11, &staged, &target).await.unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"new");

        session.restore_all(None).await.unwrap();
        assert!(!target.exists());
    }

    #[tokio::test]
    async fn promote_renames_original_aside_instead_of_copying() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let target = dir.path().join("addon.pbo");
        let staged = dir.path().join("addon.pbo.foxy.part");
        fs::write(&target, b"original").await.unwrap();
        fs::write(&staged, b"updated").await.unwrap();

        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        session.promote_file(7, &staged, &target).await.unwrap();

        let bak = sidecar_bak_path(&target);
        assert_eq!(fs::read(&bak).await.unwrap(), b"original");
        assert_eq!(fs::read(&target).await.unwrap(), b"updated");
        assert_eq!(
            dir_size(&rollback_root).await,
            dir_size(&session.session_dir).await
        );

        session.commit().await.unwrap();
        assert!(!bak.exists());
        assert_eq!(fs::read(&target).await.unwrap(), b"updated");
    }

    #[tokio::test]
    async fn commit_deletes_session_directory() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let session_dir = {
            let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
                .await
                .unwrap();
            let session_dir = session.session_dir.clone();
            session.commit().await.unwrap();
            session_dir
        };

        assert!(!session_dir.exists());
    }

    #[tokio::test]
    async fn cleanup_stale_sessions_preserves_promoted_files() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let target = dir.path().join("addon.pbo");
        let staged = dir.path().join("addon.pbo.foxy.part");
        fs::write(&target, b"original").await.unwrap();
        fs::write(&staged, b"updated").await.unwrap();

        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        session.promote_file(7, &staged, &target).await.unwrap();
        drop(session);

        UpdateRollbackSession::cleanup_stale_sessions(&rollback_root, None)
            .await
            .unwrap();
        assert_eq!(fs::read(&target).await.unwrap(), b"updated");
        assert!(!sidecar_bak_path(&target).exists());
    }

    #[tokio::test]
    async fn stale_cleanup_keeps_session_when_unpromoted_backup_cannot_be_restored() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let target = dir.path().join("addon.pbo");
        fs::write(&target, b"original").await.unwrap();
        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        session.prepare_replace(7, &target).await.unwrap();
        let session_dir = session.session_dir.clone();
        let backup = sidecar_bak_path(&target);
        fs::remove_file(&backup).await.unwrap();
        drop(session);

        assert!(
            UpdateRollbackSession::cleanup_stale_sessions(&rollback_root, None)
                .await
                .is_err()
        );
        assert!(session_dir.join(MANIFEST_FILE_NAME).exists());
        assert!(!target.exists());
    }

    #[tokio::test]
    async fn unrelated_failed_recovery_does_not_block_target_scoped_cleanup() {
        let dir = tempdir().unwrap();
        let rollback_root = dir.path().join("tmp");
        let blocked = dir.path().join("blocked");
        let independent = dir.path().join("independent");
        fs::create_dir_all(&blocked).await.unwrap();
        fs::create_dir_all(&independent).await.unwrap();
        let target = blocked.join("old.pbo");
        fs::write(&target, b"original").await.unwrap();
        let mut session = UpdateRollbackSession::new(&rollback_root, "https://example.test/")
            .await
            .unwrap();
        session.prepare_replace(1, &target).await.unwrap();
        let session_dir = session.session_dir.clone();
        fs::remove_file(sidecar_bak_path(&target)).await.unwrap();
        drop(session);

        UpdateRollbackSession::cleanup_stale_sessions_for_targets(
            &rollback_root,
            &[independent],
            None,
            false,
        )
        .await
        .unwrap();
        assert!(session_dir.join(MANIFEST_FILE_NAME).exists());
        assert!(!target.exists());
    }

    #[tokio::test]
    async fn reopening_after_a_cancel_intent_restores_old_bytes_and_removes_new_files() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("temporary");
        let old = dir.path().join("old.pbo");
        let created = dir.path().join("new.pbo");
        fs::write(&old, b"original").await.unwrap();
        fs::write(dir.path().join("old.part"), b"updated")
            .await
            .unwrap();
        fs::write(dir.path().join("new.part"), b"created")
            .await
            .unwrap();
        let mut session = UpdateRollbackSession::new(&root, "https://repo.example.invalid/")
            .await
            .unwrap();
        session
            .promote_file(1, dir.path().join("old.part"), &old)
            .await
            .unwrap();
        session
            .promote_file(2, dir.path().join("new.part"), &created)
            .await
            .unwrap();
        UpdateRollbackSession::request_process_restore(&root).unwrap();
        drop(session);
        UpdateRollbackSession::cleanup_stale_sessions(&root, None)
            .await
            .unwrap();
        assert_eq!(fs::read(old).await.unwrap(), b"original");
        assert!(!created.exists());
        assert!(
            fs::read_dir(root.join(ROLLBACK_DIR_NAME))
                .await
                .unwrap()
                .next_entry()
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn unavailable_backup_keeps_target_and_recovery_evidence() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("temporary");
        let space = dir.path().join("space");
        let target = dir.path().join("old.pbo");
        fs::write(&target, b"original").await.unwrap();
        fs::write(dir.path().join("part"), b"updated")
            .await
            .unwrap();
        let mut session = UpdateRollbackSession::new(&root, "https://repo.example.invalid/")
            .await
            .unwrap();
        session.manifest.owner_space_dir = Some(space.clone());
        session.manifest.local_path = dir.path().to_str().unwrap().to_string();
        session.persist_manifest().await.unwrap();
        session
            .promote_file(1, dir.path().join("part"), &target)
            .await
            .unwrap();
        fs::remove_file(sidecar_bak_path(&target)).await.unwrap();
        assert!(session.restore_all(None).await.is_err());
        let session_dir = session.session_dir.clone();
        drop(session);
        assert!(
            UpdateRollbackSession::cleanup_stale_sessions(&root, None)
                .await
                .is_err()
        );
        assert_eq!(fs::read(target).await.unwrap(), b"updated");
        assert!(session_dir.join(RESTORE_REQUEST_FILE_NAME).exists());
        assert!(!space.join("interrupted_updates/unrestorable").exists());
    }

    #[tokio::test]
    async fn rollback_sidecars_lost_for_approved_removals_are_archived_on_recovery() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("temporary");
        let space = dir.path().join("space");
        let repository = dir.path().join("repository");
        let addon = repository.join("@mod_01");
        let removed_dir = addon.join("addons");
        fs::create_dir_all(&removed_dir).await.unwrap();
        let obsolete = removed_dir.join("obsolete.pbo");
        let target = repository.join("current.pbo");
        let staged = dir.path().join("current.pbo.foxy.part");
        fs::write(&obsolete, b"approved for removal").await.unwrap();
        fs::write(&target, b"original").await.unwrap();
        fs::write(&staged, b"updated").await.unwrap();
        let mut session = UpdateRollbackSession::new(&root, "https://repo.example.invalid/")
            .await
            .unwrap();
        session.manifest.owner_space_dir = Some(space.clone());
        session.manifest.local_path = repository.to_str().unwrap().to_string();
        session.persist_manifest().await.unwrap();
        session.remove_file(0, &obsolete).await.unwrap();
        session.promote_file(7, &staged, &target).await.unwrap();
        fs::remove_file(sidecar_bak_path(&obsolete)).await.unwrap();
        fs::remove_dir(&removed_dir).await.unwrap();
        fs::remove_dir(&addon).await.unwrap();
        assert!(session.restore_all(None).await.is_err());
        let session_dir = session.session_dir.clone();
        drop(session);

        let offline = dir.path().join("offline");
        fs::rename(&repository, &offline).await.unwrap();
        assert!(
            UpdateRollbackSession::cleanup_stale_sessions(&root, None)
                .await
                .is_err()
        );
        assert!(session_dir.exists());
        assert!(!space.join("interrupted_updates/unrestorable").exists());
        fs::rename(&offline, &repository).await.unwrap();

        for _ in 0..2 {
            UpdateRollbackSession::cleanup_stale_sessions(&root, None)
                .await
                .unwrap();
            assert!(!session_dir.exists());
            assert_eq!(fs::read(&target).await.unwrap(), b"original");
            assert!(!obsolete.exists());
            assert_eq!(UpdateRollbackSession::recovery_notices(&space).len(), 1);
        }
        let mut archives = fs::read_dir(space.join("interrupted_updates/unrestorable"))
            .await
            .unwrap();
        let archive = fs::read(archives.next_entry().await.unwrap().unwrap().path())
            .await
            .unwrap();
        let archived: RollbackManifest = serde_json::from_slice(&archive).unwrap();
        assert_eq!(archived.entries.len(), 1);
        assert_eq!(archived.entries[0].file_id, 0);
        assert!(!archived.entries[0].restored);
        assert!(archives.next_entry().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn approved_extra_removal_is_restored_on_cancel() {
        let root = tempdir().unwrap();
        let extra = root.path().join("personal.cfg");
        fs::write(&extra, b"user data").await.unwrap();
        let mut session = UpdateRollbackSession::new(
            root.path().join("recovery"),
            "https://repo.example.invalid/",
        )
        .await
        .unwrap();
        session.remove_file(0, &extra).await.unwrap();
        assert!(!extra.exists());
        session.restore_all(None).await.unwrap();
        assert_eq!(fs::read(&extra).await.unwrap(), b"user data");
        session.commit().await.unwrap();
        assert_eq!(fs::read(&extra).await.unwrap(), b"user data");
    }

    async fn dir_size(path: &Path) -> u64 {
        let mut total = 0;
        let mut dirs = vec![path.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            let mut entries = fs::read_dir(&dir).await.unwrap();
            while let Some(entry) = entries.next_entry().await.unwrap() {
                let meta = entry.metadata().await.unwrap();
                if meta.is_dir() {
                    dirs.push(entry.path());
                } else {
                    total += meta.len();
                }
            }
        }
        total
    }
}
