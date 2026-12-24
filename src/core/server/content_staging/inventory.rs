use std::time::UNIX_EPOCH;

use super::super::reforger_addons::ReforgerAddonLock;
use super::super::{
    Arma3MissionSource, ContentBindingsDocument, ContentBindingsSnapshot, ServerInstance,
    ServerInstanceId, ServerStore, ServerStoreError,
};
use super::validation::expected_sources;
use super::{ContentStageControl, StageEntry, StageEntryKind, tree};

/// Metadata-only view of the files a stage would read. It proves no content.
#[derive(Clone, Debug)]
pub(in crate::core::server) struct StageSourceInventory {
    pub entries: Vec<StageEntry>,
    pub files: u64,
    pub bytes: u64,
    pub fingerprint: String,
}

impl StageSourceInventory {
    pub(in crate::core::server) fn matches(&self, entries: &[StageEntry]) -> bool {
        self.entries.len() == entries.len()
            && self.entries.iter().zip(entries).all(|(listed, staged)| {
                listed.path == staged.path
                    && listed.kind == staged.kind
                    && listed.bytes == staged.bytes
            })
    }
}

impl ServerStore {
    /// Finds a retained stage that already holds the downloads for the saved addon selection.
    pub(in crate::core::server) fn downloaded_stage(
        &self,
        id: &ServerInstanceId,
        instance: &ServerInstance,
        saved: &ContentBindingsSnapshot,
        control: &ContentStageControl,
    ) -> Result<Option<(String, StageSourceInventory)>, ServerStoreError> {
        if !saved.review_current {
            return Ok(None);
        }
        let missions = super::super::missions::cycle_library_sources(&instance.definition);
        for stage_id in self.content_stages(id)?.stage_ids {
            control.checkpoint()?;
            let Ok(stage) = self.read_stage_manifest(id, &stage_id, control) else {
                continue;
            };
            if stage.acquisitions.is_empty()
                || Some(&stage.bindings_fingerprint) != saved.fingerprint.as_ref()
                || stage.missions != missions
            {
                continue;
            }
            return Ok(Some((
                stage_id.clone(),
                StageSourceInventory {
                    files: stage
                        .entries
                        .iter()
                        .filter(|entry| entry.kind == StageEntryKind::File)
                        .count() as u64,
                    bytes: stage.total_bytes,
                    entries: stage.entries,
                    fingerprint: stage_id,
                },
            )));
        }
        Ok(None)
    }

    pub(in crate::core::server) fn stage_source_inventory(
        &self,
        id: &ServerInstanceId,
        bindings: &ContentBindingsDocument,
        missions: &[Arma3MissionSource],
        reforger_addons: Option<&ReforgerAddonLock>,
        control: &ContentStageControl,
    ) -> Result<StageSourceInventory, ServerStoreError> {
        let mut sources = expected_sources(bindings)?;
        self.append_reforger_stage_sources(id, reforger_addons, &mut sources)?;
        self.append_mission_stage_sources(&mut sources, missions)?;
        self.check_stage_separation(id, &sources)?;
        let (entries, modified) = tree::list_sources(&sources, control)?;
        let mut files = 0u64;
        let mut bytes = 0u64;
        for entry in entries
            .iter()
            .filter(|entry| entry.kind == StageEntryKind::File)
        {
            files += 1;
            bytes = bytes
                .checked_add(entry.bytes)
                .ok_or(ServerStoreError::Corrupt)?;
        }
        let stamps: Vec<_> = modified
            .iter()
            .map(|(path, time)| {
                let nanos = time
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|elapsed| elapsed.as_nanos().to_string());
                (path, nanos)
            })
            .collect();
        let identity = serde_json::to_vec(&(&sources, &entries, &stamps))
            .map_err(|_| ServerStoreError::Corrupt)?;
        Ok(StageSourceInventory {
            entries,
            files,
            bytes,
            fingerprint: blake3::hash(&identity).to_hex().to_string(),
        })
    }
}
