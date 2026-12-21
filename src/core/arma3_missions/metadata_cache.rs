//! Opening a mission file can cost an antivirus scan, so parsed metadata is kept per game space and reused while size and mtime match.

use super::MissionMetadata;
use log::{debug, warn};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const CACHE_FILE: &str = "editor_missions.json";

/// Bump when parsing changes what the same files produce.
const CACHE_FORMAT: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FileStamp {
    size: u64,
    modified_ns: u64,
}

impl FileStamp {
    pub(super) fn new(metadata: &fs::Metadata) -> Self {
        Self {
            size: metadata.len(),
            modified_ns: metadata
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .and_then(|elapsed| u64::try_from(elapsed.as_nanos()).ok())
                .unwrap_or(0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct MissionStamp {
    pub(super) sqm: FileStamp,
    pub(super) description_ext: Option<FileStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CachedMission {
    stamp: MissionStamp,
    metadata: MissionMetadata,
}

type CachedMissions = HashMap<String, CachedMission>;

#[derive(Debug, Serialize, Deserialize)]
struct CacheFile {
    format: u32,
    profiles: BTreeMap<String, CachedMissions>,
}

#[derive(Debug)]
pub struct MissionMetadataCache {
    path: PathBuf,
    profile_path: PathBuf,
    profiles: BTreeMap<String, CachedMissions>,
    scanned: CachedMissions,
}

impl MissionMetadataCache {
    pub(super) fn load(space_dir: &Path, profile_path: &Path) -> Self {
        let path = space_dir.join(CACHE_FILE);
        let profiles = match fs::read(&path) {
            Ok(payload) => match serde_json::from_slice::<CacheFile>(&payload) {
                Ok(file) if file.format == CACHE_FORMAT => file.profiles,
                Ok(file) => {
                    debug!(
                        "Discarding editor mission cache format {} (current {CACHE_FORMAT})",
                        file.format
                    );
                    BTreeMap::new()
                }
                Err(err) => {
                    warn!("Discarding unreadable editor mission cache: {err}");
                    BTreeMap::new()
                }
            },
            Err(err) => {
                if err.kind() != ErrorKind::NotFound {
                    warn!("Failed to read the editor mission cache: {err}");
                }
                BTreeMap::new()
            }
        };
        Self {
            path,
            profile_path: profile_path.to_path_buf(),
            profiles,
            scanned: HashMap::new(),
        }
    }

    fn profile_key(&self) -> Option<&str> {
        self.profile_path.to_str()
    }

    fn mission_key<'a>(&self, mission_path: &'a Path) -> Option<&'a str> {
        mission_path.strip_prefix(&self.profile_path).ok()?.to_str()
    }

    pub(super) fn get(
        &self,
        mission_path: &Path,
        stamp: &MissionStamp,
    ) -> Option<&MissionMetadata> {
        self.profiles
            .get(self.profile_key()?)?
            .get(self.mission_key(mission_path)?)
            .filter(|cached| cached.stamp == *stamp)
            .map(|cached| &cached.metadata)
    }

    /// Only recorded missions survive the next save, which drops deleted ones.
    pub(super) fn record(
        &mut self,
        mission_path: &Path,
        stamp: MissionStamp,
        metadata: MissionMetadata,
    ) {
        if let Some(key) = self.mission_key(mission_path) {
            let key = key.to_string();
            self.scanned.insert(key, CachedMission { stamp, metadata });
        }
    }

    /// Flushes to disk, so call it from a worker after delivering the scan.
    pub fn save_if_changed(mut self) {
        let Some(profile_key) = self.profile_key().map(str::to_string) else {
            return;
        };
        let unchanged = match self.profiles.get(&profile_key) {
            Some(previous) => *previous == self.scanned,
            None => self.scanned.is_empty(),
        };
        if unchanged {
            return;
        }

        self.profiles
            .retain(|profile, _| Path::new(profile).is_dir());
        self.profiles.insert(profile_key, self.scanned);
        let file = CacheFile {
            format: CACHE_FORMAT,
            profiles: self.profiles,
        };
        let saved = serde_json::to_vec(&file)
            .map_err(anyhow::Error::from)
            .and_then(|payload| crate::core::utils::fs_safety::atomic_write(&self.path, &payload));
        if let Err(err) = saved {
            warn!(
                "Failed to save the editor mission cache: {}",
                err.root_cause()
            );
        }
    }
}
