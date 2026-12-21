use super::metadata_cache::{FileStamp, MissionMetadataCache, MissionStamp};
use super::{EditorMission, MissionMetadata, read_mission_metadata};
use crate::core::tasks::calculate_hashes::{HashStorageClass, detect_storage_class_for_path};
use crate::core::utils::cpu_threads::cpu_threads;
use log::{debug, info, warn};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime};

const MAX_SCAN_WORKERS: usize = 16;

pub struct MissionScan {
    pub missions: Vec<EditorMission>,
    pub metadata_cache: MissionMetadataCache,
}

struct MissionRoot {
    folder_name: &'static str,
    is_multiplayer: bool,
}

const MISSION_ROOTS: [MissionRoot; 2] = [
    MissionRoot {
        folder_name: "missions",
        is_multiplayer: false,
    },
    MissionRoot {
        folder_name: "mpmissions",
        is_multiplayer: true,
    },
];

struct FoundMission {
    root: &'static MissionRoot,
    path: PathBuf,
    sqm_path: PathBuf,
    folder_name: String,
    world_name: String,
    last_modified: SystemTime,
    stamp: MissionStamp,
}

enum VisitedDirectory {
    Mission(FoundMission),
    Nested(Vec<PathBuf>),
    Unusable,
}

/// `space_dir` holds the metadata cache. The caller decides when to pay for saving it.
pub fn scan_profile_missions(profile_path: &Path, space_dir: &Path) -> MissionScan {
    let started = Instant::now();
    let workers = cpu_threads().unwrap_or(1).clamp(1, MAX_SCAN_WORKERS);
    let mut metadata_cache = MissionMetadataCache::load(space_dir, profile_path);

    let found = discover_missions(profile_path, workers);
    let mut metadata: Vec<_> = found
        .iter()
        .map(|mission| metadata_cache.get(&mission.path, &mission.stamp).cloned())
        .collect();

    let unread: Vec<usize> = (0..found.len())
        .filter(|&index| metadata[index].is_none())
        .collect();
    let mut uncacheable = HashSet::new();
    if !unread.is_empty() {
        let read_workers = if unread.len() == 1 || is_rotational(profile_path) {
            1
        } else {
            workers
        };
        let reads = parallel_map(&unread, read_workers, |&index| {
            let mission = &found[index];
            let description_ext = mission
                .stamp
                .description_ext
                .map(|_| mission.path.join("description.ext"));
            read_mission_metadata(&mission.sqm_path, description_ext.as_deref())
        });
        for (&index, read) in unread.iter().zip(reads) {
            if !read.complete {
                uncacheable.insert(index);
            }
            metadata[index] = Some(read.metadata);
        }
    }

    let metadata: Vec<MissionMetadata> = metadata
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect();
    let shared_titles = shared_titles(&metadata);
    let mut missions = Vec::with_capacity(found.len());
    for (index, (mission, metadata)) in found.into_iter().zip(metadata).enumerate() {
        if !uncacheable.contains(&index) {
            metadata_cache.record(&mission.path, mission.stamp, metadata.clone());
        }
        missions.push(mission.into_editor_mission(profile_path, metadata, &shared_titles));
    }
    missions.sort_by(|a, b| {
        b.last_modified
            .cmp(&a.last_modified)
            .then_with(|| a.path.cmp(&b.path))
    });

    log_scan(profile_path, missions.len(), unread.len(), started);
    MissionScan {
        missions,
        metadata_cache,
    }
}

/// Missions built from one template or copied from each other often keep the same title.
fn shared_titles(metadata: &[MissionMetadata]) -> HashSet<String> {
    let mut seen = HashSet::new();
    metadata
        .iter()
        .filter_map(|metadata| metadata.title.as_ref())
        .filter(|title| !seen.insert(*title))
        .cloned()
        .collect()
}

impl FoundMission {
    fn into_editor_mission(
        self,
        profile_path: &Path,
        metadata: MissionMetadata,
        shared_titles: &HashSet<String>,
    ) -> EditorMission {
        let folder_prefix = self
            .folder_name
            .rsplit_once('.')
            .map_or(self.folder_name.as_str(), |(prefix, _)| prefix);
        let (display_name, shared_title) = match metadata.title {
            Some(title) if shared_titles.contains(&title) => (
                folder_prefix.to_string(),
                Some(title).filter(|title| title != folder_prefix),
            ),
            Some(title) => (title, None),
            None => (folder_prefix.to_string(), None),
        };
        EditorMission {
            display_name,
            shared_title,
            world_name: self.world_name,
            folder_name: self.folder_name,
            root_folder_name: self.root.folder_name.to_string(),
            relative_parent: self
                .path
                .parent()
                .and_then(|parent| {
                    parent
                        .strip_prefix(profile_path.join(self.root.folder_name))
                        .ok()
                })
                .unwrap_or(Path::new(""))
                .to_path_buf(),
            path: self.path,
            sqm_path: self.sqm_path,
            is_multiplayer: self.root.is_multiplayer,
            author: metadata.author,
            game_type: metadata.game_type,
            max_players: metadata.max_players,
            last_modified: self.last_modified,
        }
    }
}

/// Reads file attributes only, level by level, so finding missions never opens their content.
fn discover_missions(profile_path: &Path, workers: usize) -> Vec<FoundMission> {
    let mut found = Vec::new();
    let mut level: Vec<(&'static MissionRoot, PathBuf)> = Vec::new();
    for root in &MISSION_ROOTS {
        let dir = profile_path.join(root.folder_name);
        if dir.is_dir() {
            level.extend(child_directories(&dir).into_iter().map(|dir| (root, dir)));
        }
    }

    while !level.is_empty() {
        let visited = parallel_map(&level, workers, |(root, dir)| visit_directory(root, dir));
        let mut next = Vec::new();
        for ((root, _), visited) in level.iter().zip(visited) {
            match visited {
                VisitedDirectory::Mission(mission) => found.push(mission),
                VisitedDirectory::Nested(dirs) => {
                    next.extend(dirs.into_iter().map(|dir| (*root, dir)));
                }
                VisitedDirectory::Unusable => {}
            }
        }
        level = next;
    }
    found
}

fn visit_directory(root: &'static MissionRoot, dir: &Path) -> VisitedDirectory {
    let sqm_path = dir.join("mission.sqm");
    let Some(sqm) = file_metadata(&sqm_path) else {
        return VisitedDirectory::Nested(child_directories(dir));
    };

    let folder_name = dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let world_name = match folder_name.rsplit_once('.') {
        Some((_, world)) if !world.is_empty() => world.to_string(),
        _ => {
            debug!(
                "Skipping {} - cannot determine world from folder name",
                folder_name
            );
            return VisitedDirectory::Unusable;
        }
    };

    VisitedDirectory::Mission(FoundMission {
        root,
        path: dir.to_path_buf(),
        sqm_path,
        folder_name,
        world_name,
        last_modified: sqm.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        stamp: MissionStamp {
            sqm: FileStamp::new(&sqm),
            description_ext: file_metadata(&dir.join("description.ext"))
                .as_ref()
                .map(FileStamp::new),
        },
    })
}

fn file_metadata(path: &Path) -> Option<fs::Metadata> {
    fs::metadata(path).ok().filter(fs::Metadata::is_file)
}

fn child_directories(dir: &Path) -> Vec<PathBuf> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            warn!(
                "Failed to read mission directory {}: {}",
                dir.display(),
                err
            );
            return Vec::new();
        }
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let is_dir = match entry.file_type() {
                Ok(kind) if !kind.is_symlink() => kind.is_dir(),
                _ => path.is_dir(),
            };
            is_dir.then_some(path)
        })
        .collect()
}

fn is_rotational(path: &Path) -> bool {
    matches!(
        detect_storage_class_for_path(&path.to_string_lossy()),
        HashStorageClass::Hdd | HashStorageClass::Removable
    )
}

fn parallel_map<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    map: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let workers = workers.min(items.len());
    if workers <= 1 {
        return items.iter().map(map).collect();
    }

    let cursor = AtomicUsize::new(0);
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let index = cursor.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            break;
                        };
                        local.push((index, map(item)));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

fn log_scan(profile_path: &Path, count: usize, read: usize, started: Instant) {
    // Cache the last (profile, count) summary to suppress repeated scan logs without hiding count changes.
    static LOGGED_SCANS: OnceLock<Mutex<HashSet<(PathBuf, usize)>>> = OnceLock::new();
    let should_log = LOGGED_SCANS
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .map(|mut seen| seen.insert((profile_path.to_path_buf(), count)))
        .unwrap_or(true);
    let cached = count - read;
    let elapsed = started.elapsed();

    if should_log {
        info!(
            "Scanned {count} editor mission(s) from {}: cached={cached} read={read} elapsed={elapsed:.2?}",
            profile_path.display()
        );
    } else {
        debug!(
            "Scanned {count} editor mission(s) from {}: cached={cached} read={read} elapsed={elapsed:.2?} (suppressed duplicate)",
            profile_path.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::TempDir;

    struct Fixture {
        _root: TempDir,
        space: PathBuf,
        profile: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let space = root.path().join("space");
            let profile = root.path().join("profile");
            fs::create_dir_all(&space).unwrap();
            fs::create_dir_all(&profile).unwrap();
            Self {
                _root: root,
                space,
                profile,
            }
        }

        fn write(&self, relative: &str, content: impl AsRef<[u8]>, age_secs: u64) -> PathBuf {
            let path = self.profile.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 - age_secs);
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            path
        }

        fn scan(&self) -> Vec<EditorMission> {
            let scan = scan_profile_missions(&self.profile, &self.space);
            scan.metadata_cache.save_if_changed();
            scan.missions
        }

        fn names(&self) -> Vec<String> {
            self.scan()
                .into_iter()
                .map(|mission| mission.display_name)
                .collect()
        }
    }

    #[test]
    fn finds_nested_missions() {
        let fixture = Fixture::new();
        fixture.write(
            "missions/Campaign/chapter_one.Stratis/mission.sqm",
            r#"class ScenarioData { briefingName="Nested Mission"; };"#,
            0,
        );

        let missions = fixture.scan();

        assert_eq!(missions.len(), 1);
        assert_eq!(missions[0].display_name, "Nested Mission");
        assert_eq!(missions[0].folder_name, "chapter_one.Stratis");
        assert_eq!(missions[0].world_name, "Stratis");
        assert_eq!(missions[0].root_folder_name, "missions");
        assert_eq!(missions[0].relative_parent, PathBuf::from("Campaign"));
    }

    #[test]
    fn many_missions_keep_their_own_metadata_newest_first() {
        let fixture = Fixture::new();
        for index in 0..120u64 {
            let root = if index % 2 == 0 {
                "missions"
            } else {
                "mpmissions/pack"
            };
            fixture.write(
                &format!("{root}/m{index:03}.Altis/mission.sqm"),
                format!("briefingName=\"Mission {index}\";\nmaxPlayers={index};"),
                index,
            );
        }

        for _ in 0..2 {
            let missions = fixture.scan();
            assert_eq!(missions.len(), 120);
            for (index, mission) in missions.iter().enumerate() {
                assert_eq!(mission.display_name, format!("Mission {index}"));
                assert_eq!(mission.folder_name, format!("m{index:03}.Altis"));
                assert_eq!(mission.max_players, Some(index as u32));
                assert_eq!(mission.is_multiplayer, index % 2 == 1);
            }
        }
    }

    #[test]
    fn equal_modification_times_sort_by_path() {
        let fixture = Fixture::new();
        for name in ["b", "a", "c"] {
            fixture.write(&format!("missions/{name}.Altis/mission.sqm"), "", 0);
        }

        assert_eq!(fixture.names(), ["a", "b", "c"]);
    }

    #[test]
    fn unchanged_files_are_served_from_the_cache_until_size_or_time_changes() {
        let fixture = Fixture::new();
        let sqm = "missions/patrol.Altis/mission.sqm";
        fixture.write(sqm, r#"briefingName="First";"#, 10);
        assert_eq!(fixture.names(), ["First"]);

        // Same size and time: only a cached result can still answer "First".
        fixture.write(sqm, r#"briefingName="Other";"#, 10);
        assert_eq!(fixture.names(), ["First"]);

        fixture.write(sqm, r#"briefingName="Other";"#, 9);
        assert_eq!(fixture.names(), ["Other"]);

        fixture.write(sqm, r#"briefingName="Longer name";"#, 9);
        assert_eq!(fixture.names(), ["Longer name"]);
    }

    #[test]
    fn description_ext_changes_refresh_a_cached_mission() {
        let fixture = Fixture::new();
        fixture.write(
            "missions/patrol.Altis/mission.sqm",
            r#"briefingName="From sqm";"#,
            0,
        );
        assert_eq!(fixture.names(), ["From sqm"]);

        let ext = fixture.write(
            "missions/patrol.Altis/description.ext",
            r#"onLoadName = "From ext";"#,
            0,
        );
        assert_eq!(fixture.names(), ["From ext"]);

        fs::remove_file(ext).unwrap();
        assert_eq!(fixture.names(), ["From sqm"]);
    }

    #[test]
    fn saving_drops_deleted_missions_and_missing_profiles_only() {
        let fixture = Fixture::new();
        let cache_text = || fs::read_to_string(fixture.space.join("editor_missions.json")).unwrap();
        for name in ["kept", "removed"] {
            fixture.write(&format!("missions/{name}.Altis/mission.sqm"), "", 0);
        }
        let other = Fixture::new();
        other.write("missions/elsewhere.Altis/mission.sqm", "", 0);
        fixture.scan();
        scan_profile_missions(&other.profile, &fixture.space)
            .metadata_cache
            .save_if_changed();

        fs::remove_dir_all(fixture.profile.join("missions/removed.Altis")).unwrap();
        fixture.scan();
        let text = cache_text();
        assert!(text.contains("kept.Altis"));
        assert!(!text.contains("removed.Altis"));
        assert!(text.contains("elsewhere.Altis"));

        drop(other);
        fixture.write("missions/new.Altis/mission.sqm", "", 0);
        fixture.scan();
        let text = cache_text();
        assert!(text.contains("new.Altis"));
        assert!(!text.contains("elsewhere.Altis"));
    }

    #[test]
    fn unusable_cache_is_rebuilt() {
        let fixture = Fixture::new();
        let cache = fixture.space.join("editor_missions.json");
        fixture.write(
            "missions/patrol.Altis/mission.sqm",
            r#"briefingName="Patrol";"#,
            0,
        );
        fixture.scan();
        let altered = fs::read_to_string(&cache)
            .unwrap()
            .replace("Patrol", "Stale");

        fs::write(&cache, &altered).unwrap();
        assert_eq!(fixture.names(), ["Stale"]);

        let other_format = altered.replace("\"format\":2", "\"format\":1");
        assert_ne!(other_format, altered);
        for payload in [other_format.as_str(), &altered[..altered.len() / 2]] {
            fs::write(&cache, payload).unwrap();
            assert_eq!(fixture.names(), ["Patrol"]);
        }
    }

    /// The layout Eden writes: the addon list comes first and each addon names its own author.
    fn eden_sqm(title: &str) -> String {
        let addon = "\t\tclass Item0\n\t\t{\n\t\t\tname=\"Addon \u{e1}\";\n\t\t\tauthor=\"Addon Author\";\n\t\t};\n";
        format!(
            "version=54;\nclass AddonsMetaData\n{{\n\tclass List\n\t{{\n{}\t}};\n}};\n\
             class ScenarioData\n{{\n\tauthor=\"Mission Maker\";\n\tclass Header\n\t{{\n\t\tgameType=\"Coop\";\n\t\tmaxPlayers=24;\n\t}};\n}};\n\
             class Intro\n{{\n\tclass Entities\n\t{{\n\t\titems=0;\n\t}};\n}};\n\
             class Mission\n{{\n\tclass Intel\n\t{{\n\t\tbriefingName=\"{title}\";\n\t}};\n\
             \tclass Entities\n\t{{\n\t\tmaxPlayers=1;\n\t}};\n}};\n",
            addon.repeat(4000)
        )
    }

    #[test]
    fn reads_the_title_behind_a_long_addon_list() {
        let fixture = Fixture::new();
        fixture.write(
            "missions/night.Altis/mission.sqm",
            eden_sqm("Z\u{e1}hor"),
            0,
        );

        for _ in 0..2 {
            let mission = fixture.scan().remove(0);
            assert_eq!(mission.display_name, "Z\u{e1}hor");
            assert_eq!(mission.shared_title, None);
            assert_eq!(mission.author.as_deref(), Some("Mission Maker"));
            assert_eq!(mission.game_type.as_deref(), Some("Coop"));
            assert_eq!(mission.max_players, Some(24));
        }
    }

    #[test]
    fn missions_sharing_a_title_keep_their_folder_names() {
        let fixture = Fixture::new();
        let names = |fixture: &Fixture| {
            fixture
                .scan()
                .into_iter()
                .map(|mission| (mission.display_name, mission.shared_title))
                .collect::<Vec<_>>()
        };
        fixture.write(
            "missions/strike_1.Altis/mission.sqm",
            eden_sqm("Template"),
            1,
        );
        fixture.write("missions/other.Altis/mission.sqm", eden_sqm("Own title"), 2);
        assert_eq!(
            names(&fixture),
            [
                ("Template".to_string(), None),
                ("Own title".to_string(), None)
            ]
        );

        fixture.write(
            "missions/strike_2.Altis/mission.sqm",
            eden_sqm("Template"),
            0,
        );
        fixture.write(
            "missions/Template.Tanoa/mission.sqm",
            eden_sqm("Template"),
            3,
        );
        let shared = Some("Template".to_string());
        assert_eq!(
            names(&fixture),
            [
                ("strike_2".to_string(), shared.clone()),
                ("strike_1".to_string(), shared),
                ("Own title".to_string(), None),
                ("Template".to_string(), None),
            ]
        );
    }

    #[test]
    fn unusable_titles_fall_back() {
        let fixture = Fixture::new();
        for (age, (name, sqm)) in [
            ("dollar_key", b"briefingName=\"$STR_title\";".as_slice()),
            ("at_key", b"briefingName=\"@str_title\";"),
            ("blank", b"briefingName=\"  \";"),
            ("legacy_text", b"briefingName=\"Z\xe1hor\";"),
            ("binarized", b"\0raP\nbriefingName=\"Not text\";"),
        ]
        .into_iter()
        .enumerate()
        {
            fixture.write(
                &format!("missions/{name}.Altis/mission.sqm"),
                sqm,
                age as u64,
            );
        }
        assert_eq!(
            fixture.names(),
            ["dollar_key", "at_key", "blank", "legacy_text", "binarized"]
        );

        fixture.write(
            "missions/dollar_key.Altis/mission.sqm",
            b"text=\"\xe1\";\nbriefingName=\"Operation \"\"Storm\"\"\";\n",
            0,
        );
        fixture.write(
            "missions/dollar_key.Altis/description.ext",
            "onLoadName = \"$STR_title\";",
            0,
        );
        assert_eq!(fixture.names()[0], "Operation \"Storm\"");
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_mission_is_read_again_once_released() {
        use std::os::windows::fs::OpenOptionsExt;

        let fixture = Fixture::new();
        let sqm = fixture.write(
            "missions/patrol.Altis/mission.sqm",
            r#"briefingName="Patrol";"#,
            0,
        );
        let lock = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(sqm)
            .unwrap();
        assert_eq!(fixture.names(), ["patrol"]);

        drop(lock);
        assert_eq!(fixture.names(), ["Patrol"]);
    }
}
