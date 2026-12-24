use crate::core::tasks::calculate_hashes::HashStorageClass;
use crate::ui::types::HashIoProfilePreference;
use md5::{Digest, Md5};
use std::path::{Path, PathBuf};

/// BLAKE3's documented threshold where `update_rayon` starts to win over `update`.
pub(crate) const BLAKE3_RAYON_MIN_LEN: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blake3ReadStrategy {
    Buffered,
    Mmap,
    MmapRayon,
}

/// Finalize a BLAKE3 hasher and return the first 32 hex characters (128 bits),
/// matching the length of MD5 hex output for DB column compatibility.
pub(crate) fn blake3_hex(hasher: blake3::Hasher) -> String {
    hasher.finalize().to_hex()[..32].to_uppercase()
}

pub(crate) fn is_blake3_checksum(hex_checksum: &str) -> bool {
    hex_checksum.trim().len() == 64
}

pub(crate) enum FlexHasher {
    Md5(Md5),
    Blake3(Box<blake3::Hasher>),
}

impl FlexHasher {
    pub fn new_md5() -> Self {
        FlexHasher::Md5(Md5::new())
    }

    pub fn new_blake3() -> Self {
        FlexHasher::Blake3(Box::new(blake3::Hasher::new()))
    }

    pub fn from_checksum(expected_hex: &str) -> Self {
        if is_blake3_checksum(expected_hex) {
            Self::new_blake3()
        } else {
            Self::new_md5()
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        match self {
            FlexHasher::Md5(h) => h.update(data),
            FlexHasher::Blake3(h) => {
                h.update(data);
            }
        }
    }

    pub fn finalize_hex(self) -> String {
        match self {
            FlexHasher::Md5(h) => hex::encode_upper(h.finalize()),
            FlexHasher::Blake3(h) => h.finalize().to_hex().to_uppercase(),
        }
    }
}

pub(crate) fn normalize_path(path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    normalized = normalized.trim_end_matches('/').to_string();
    if cfg!(windows) {
        normalized = normalized.to_lowercase();
    }
    normalized
}

pub(crate) const ADDON_WRITE_LOCK_FILE: &str = ".foxy-write.lock";

pub(crate) fn is_foxy_temp_artifact_path(path: &str) -> bool {
    path.ends_with(".foxy.part")
        || path.ends_with(".foxy.part.meta")
        || path.ends_with(".foxy.part.meta.tmp")
        || path.ends_with(".foxy.tmp")
        || path.ends_with(".foxy.bak")
        || path.rsplit(['/', '\\']).next() == Some(ADDON_WRITE_LOCK_FILE)
}

/// This sampled fingerprint detects local drift, never remote integrity.
/// Exclude creation time because copies/restores change it without changing content.
pub(crate) fn fast_file_content_hash(path: &str) -> std::io::Result<String> {
    let metadata = std::fs::metadata(path)?;
    if metadata.len() == 0 {
        return fast_file_content_hash_from_reader(&mut std::io::empty(), &metadata);
    }
    let mut file = std::fs::File::open(path)?;
    fast_file_content_hash_from_reader(&mut file, &metadata)
}

/// Reuse the open reader's warm cache for sampling; metadata must describe that same handle.
pub(crate) fn fast_file_content_hash_from_reader<R: std::io::Read + std::io::Seek>(
    reader: &mut R,
    metadata: &std::fs::Metadata,
) -> std::io::Result<String> {
    let file_len = metadata.len();
    let mut hasher = fingerprint_hasher(metadata);
    if file_len == 0 {
        return Ok(blake3_hex(hasher));
    }

    let mut sample_buf = vec![0u8; FINGERPRINT_SAMPLE_BYTES];
    if fingerprint_hashes_whole_file(file_len) {
        reader.seek(std::io::SeekFrom::Start(0))?;
        loop {
            let read = reader.read(&mut sample_buf)?;
            if read == 0 {
                break;
            }
            hasher.update(&(read as u64).to_le_bytes());
            hasher.update(&sample_buf[..read]);
        }
        return Ok(blake3_hex(hasher));
    }

    for offset in fingerprint_sample_offsets(file_len) {
        reader.seek(std::io::SeekFrom::Start(offset))?;
        let read = reader.read(&mut sample_buf)?;
        hasher.update(&offset.to_le_bytes());
        hasher.update(&(read as u64).to_le_bytes());
        hasher.update(&sample_buf[..read]);
    }

    Ok(blake3_hex(hasher))
}

const FINGERPRINT_SAMPLE_BYTES: usize = 16 * 1024;
const FINGERPRINT_SLOTS: u64 = 8;

fn fingerprint_hasher(metadata: &std::fs::Metadata) -> blake3::Hasher {
    let modified_ns = metadata
        .modified()
        .ok()
        .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"FOXY_FILE_CONTENT_HASH_V2");
    hasher.update(&metadata.len().to_le_bytes());
    hasher.update(&modified_ns.to_le_bytes());
    hasher
}

fn fingerprint_hashes_whole_file(file_len: u64) -> bool {
    file_len <= (FINGERPRINT_SAMPLE_BYTES as u64).saturating_mul(FINGERPRINT_SLOTS)
}

fn fingerprint_sample_offsets(file_len: u64) -> Vec<u64> {
    let max_offset = file_len.saturating_sub(FINGERPRINT_SAMPLE_BYTES as u64);
    let mut offsets: Vec<u64> = (0..FINGERPRINT_SLOTS)
        .map(|slot| max_offset.saturating_mul(slot) / (FINGERPRINT_SLOTS - 1))
        .collect();
    offsets.dedup();
    offsets
}

/// Collect fingerprint samples during the caller's stream so no second read or cache residency is required.
pub(crate) struct FingerprintTap {
    hasher: blake3::Hasher,
    whole_file: bool,
    slots: Vec<TapSlot>,
}

struct TapSlot {
    offset: u64,
    bytes: Vec<u8>,

    covered: Vec<(usize, usize)>,
}

impl TapSlot {
    fn cover(&mut self, start: usize, end: usize) {
        self.covered.push((start, end));
        self.covered.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(self.covered.len());
        for (start, end) in self.covered.drain(..) {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        self.covered = merged;
    }

    fn complete(&self) -> bool {
        self.covered == [(0, self.bytes.len())]
    }
}

impl FingerprintTap {
    pub(crate) fn new(metadata: &std::fs::Metadata) -> Self {
        let file_len = metadata.len();
        let whole_file = fingerprint_hashes_whole_file(file_len);
        let slots = if file_len == 0 {
            Vec::new()
        } else if whole_file {
            vec![TapSlot {
                offset: 0,
                bytes: vec![0; file_len as usize],
                covered: Vec::new(),
            }]
        } else {
            fingerprint_sample_offsets(file_len)
                .into_iter()
                .map(|offset| TapSlot {
                    offset,
                    bytes: vec![0; FINGERPRINT_SAMPLE_BYTES],
                    covered: Vec::new(),
                })
                .collect()
        };
        Self {
            hasher: fingerprint_hasher(metadata),
            whole_file,
            slots,
        }
    }

    pub(crate) fn observe(&mut self, offset: u64, data: &[u8]) {
        let data_end = offset.saturating_add(data.len() as u64);
        for slot in &mut self.slots {
            let slot_end = slot.offset + slot.bytes.len() as u64;
            let start = offset.max(slot.offset);
            let end = data_end.min(slot_end);
            if start >= end {
                continue;
            }
            let into = (start - slot.offset) as usize;
            let from = (start - offset) as usize;
            let len = (end - start) as usize;
            slot.bytes[into..into + len].copy_from_slice(&data[from..from + len]);
            slot.cover(into, into + len);
        }
    }

    /// The fingerprint, or `None` when some sampled byte was never observed
    /// and the caller has to read the samples itself.
    pub(crate) fn finish(self) -> Option<String> {
        if !self.slots.iter().all(TapSlot::complete) {
            return None;
        }
        let mut hasher = self.hasher;
        for slot in &self.slots {
            if self.whole_file {
                for chunk in slot.bytes.chunks(FINGERPRINT_SAMPLE_BYTES) {
                    hasher.update(&(chunk.len() as u64).to_le_bytes());
                    hasher.update(chunk);
                }
            } else {
                hasher.update(&slot.offset.to_le_bytes());
                hasher.update(&(slot.bytes.len() as u64).to_le_bytes());
                hasher.update(&slot.bytes);
            }
        }
        Some(blake3_hex(hasher))
    }
}

/// Seek the inner handle: sampling through BufReader would refill its entire buffer for each small block.
pub(crate) fn fast_file_content_hash_from_buffered<R: std::io::Read + std::io::Seek>(
    reader: &mut std::io::BufReader<R>,
    metadata: &std::fs::Metadata,
) -> std::io::Result<String> {
    fast_file_content_hash_from_reader(reader.get_mut(), metadata)
}

/// Windows sequential-scan hints release pages behind long scans, protecting the rest of the machine's cache.
pub(crate) fn open_for_sequential_read(path: impl AsRef<Path>) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
        options.custom_flags(FILE_FLAG_SEQUENTIAL_SCAN);
    }
    options.open(path)
}

/// Compute a whole-file BLAKE3 hash (synchronous, for use inside `spawn_blocking`).
/// Returns the first 32 hex characters for DB column compatibility.
pub(crate) fn blake3_file_hash(path: &Path) -> std::io::Result<String> {
    let profiled = crate::core::utils::profiling::FsTimer::start();
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 512 * 1024];
    let mut read_bytes = 0u64;
    loop {
        let bytes = std::io::Read::read(&mut file, &mut buffer)?;
        if bytes == 0 {
            break;
        }
        read_bytes += bytes as u64;
        hasher.update(&buffer[..bytes]);
        crate::core::utils::cpu_governor::checkpoint();
    }
    profiled.stop("hash_read", read_bytes);
    Ok(blake3_hex(hasher))
}

/// Execution stays single-threaded per mmap because hashing already fans out across files.
pub(crate) fn select_blake3_read_strategy(
    preference: HashIoProfilePreference,
    storage: HashStorageClass,
    file_len: u64,
    path: &Path,
) -> Blake3ReadStrategy {
    if !blake3_mmap_path_allowed(path) {
        return Blake3ReadStrategy::Buffered;
    }

    match preference {
        HashIoProfilePreference::Conservative => Blake3ReadStrategy::Buffered,
        HashIoProfilePreference::Auto | HashIoProfilePreference::Balanced => match storage {
            HashStorageClass::Ssd => Blake3ReadStrategy::Mmap,
            HashStorageClass::Hdd | HashStorageClass::Removable | HashStorageClass::Unknown => {
                Blake3ReadStrategy::Buffered
            }
        },
        HashIoProfilePreference::Aggressive => {
            if file_len >= BLAKE3_RAYON_MIN_LEN {
                Blake3ReadStrategy::MmapRayon
            } else {
                Blake3ReadStrategy::Mmap
            }
        }
    }
}

pub(crate) fn blake3_file_hash_with(
    path: &Path,
    strategy: Blake3ReadStrategy,
) -> std::io::Result<String> {
    match strategy {
        Blake3ReadStrategy::Buffered => blake3_file_hash(path),
        Blake3ReadStrategy::Mmap | Blake3ReadStrategy::MmapRayon => {
            match blake3_mmap_file_hash(path) {
                Ok(hex) => Ok(hex),
                Err(_) => blake3_file_hash(path),
            }
        }
    }
}

fn blake3_mmap_file_hash(path: &Path) -> std::io::Result<String> {
    let profiled = crate::core::utils::profiling::FsTimer::start();
    let mut hasher = blake3::Hasher::new();
    hasher.update_mmap(path)?;
    profiled.stop("hash_mmap", hasher.count());
    crate::core::utils::cpu_governor::checkpoint();
    Ok(blake3_hex(hasher))
}

fn blake3_mmap_path_allowed(path: &Path) -> bool {
    if path_is_network_share(path) {
        return false;
    }
    let lossy = path.to_string_lossy();
    !is_foxy_temp_artifact_path(&lossy)
}

pub(crate) fn path_is_network_share(path: &Path) -> bool {
    path_string_is_network_share(&path.to_string_lossy())
}

fn path_string_is_network_share(raw: &str) -> bool {
    let normalized = raw.replace('/', "\\");
    let upper = normalized.to_ascii_uppercase();
    if upper.starts_with(r"\\?\UNC\") {
        return true;
    }
    if normalized.starts_with(r"\\?\") {
        return false;
    }
    normalized.starts_with(r"\\")
}

/// The root fingerprint and content hash share metadata; one walk avoids a duplicate traversal on cache misses.
pub struct AddonFolderScan {
    pub dir_entries: Vec<String>,

    pub file_entries: Vec<AddonFileEntry>,
}

pub struct AddonFileEntry {
    /// Relative to the addon root and normalized like every ownership comparison.
    pub path: String,
    /// The on-disk spelling, kept only where normalizing changed it.
    pub spelling: Option<String>,
    pub len: u64,
    pub modified_ns: u128,
}

impl AddonFileEntry {
    pub fn disk_path(&self) -> &str {
        self.spelling.as_deref().unwrap_or(&self.path)
    }

    pub fn local_path(&self, root: &Path) -> String {
        let mut path = root.to_path_buf();
        path.extend(self.disk_path().split('/'));
        path.to_string_lossy().into_owned()
    }
}

pub fn scan_addon_folder(path: &Path) -> Result<AddonFolderScan, std::io::Error> {
    let profiled = crate::core::utils::profiling::FsTimer::start();
    let mut file_entries: Vec<AddonFileEntry> = Vec::new();
    let mut dir_entries: Vec<String> = Vec::new();
    let mut pending_dirs: Vec<PathBuf> = vec![path.to_path_buf()];

    while let Some(dir_path) = pending_dirs.pop() {
        for entry in std::fs::read_dir(&dir_path)? {
            let entry = entry?;
            let entry_path = entry.path();
            let file_type = entry.file_type()?;
            let entry_meta = entry.metadata()?;
            let relative = match entry_path.strip_prefix(path) {
                Ok(relative) => relative.to_string_lossy(),
                Err(_) => continue,
            };
            let relative_path = normalize_path(&relative);

            if file_type.is_dir() {
                pending_dirs.push(entry_path);
                dir_entries.push(relative_path);
            } else if file_type.is_file() && !is_foxy_temp_artifact_path(&relative_path) {
                let modified_ns = entry_meta
                    .modified()
                    .ok()
                    .and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_nanos())
                    .unwrap_or(0);
                let spelling = if cfg!(windows) {
                    relative.replace('\\', "/")
                } else {
                    relative.into_owned()
                };
                file_entries.push(AddonFileEntry {
                    spelling: (spelling != relative_path).then_some(spelling),
                    path: relative_path,
                    len: entry_meta.len(),
                    modified_ns,
                });
            }
        }
    }

    dir_entries.sort();
    file_entries.sort_by(|a, b| a.path.cmp(&b.path));
    profiled.stop("dir_scan", (dir_entries.len() + file_entries.len()) as u64);
    Ok(AddonFolderScan {
        dir_entries,
        file_entries,
    })
}

impl AddonFolderScan {
    /// Exclude creation time so copies/restores preserve identity.
    /// The domain prefix versions persisted addon hashes; changing it changes their format.
    pub fn content_hash(&self, path: &Path) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"FOXY_ADDON_FOLDER_HASH_V3");
        hasher.update(normalize_path(&path.to_string_lossy()).as_bytes());

        hasher.update(&(self.dir_entries.len() as u64).to_le_bytes());
        for relative_path in &self.dir_entries {
            hasher.update(relative_path.as_bytes());
        }

        hasher.update(&(self.file_entries.len() as u64).to_le_bytes());
        for entry in &self.file_entries {
            hasher.update(entry.path.as_bytes());
            hasher.update(&entry.len.to_le_bytes());
            hasher.update(&entry.modified_ns.to_le_bytes());
        }

        blake3_hex(hasher)
    }

    pub fn lists_file(&self, relative_path: &str) -> bool {
        self.file_entries
            .binary_search_by(|entry| entry.path.as_str().cmp(relative_path))
            .is_ok()
    }

    /// Fingerprint of the files `include` accepts, stored as the quick-scan addon baseline.
    /// Folders are left out: removing a file and its emptied folder restores the previous value.
    pub fn files_hash(&self, root: &Path, include: impl Fn(&AddonFileEntry) -> bool) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"FOXY_ADDON_FOLDER_HASH_V4");
        hasher.update(normalize_path(&root.to_string_lossy()).as_bytes());

        let mut files = 0u64;
        for entry in self.file_entries.iter().filter(|entry| include(entry)) {
            files += 1;
            hasher.update(&(entry.path.len() as u64).to_le_bytes());
            hasher.update(entry.path.as_bytes());
            hasher.update(&entry.len.to_le_bytes());
            hasher.update(&entry.modified_ns.to_le_bytes());
        }
        hasher.update(&files.to_le_bytes());

        blake3_hex(hasher)
    }
}

pub fn calculate_addon_folder_content_hash(path: &Path) -> Result<String, std::io::Error> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_dir() {
        return Ok(String::new());
    }
    Ok(scan_addon_folder(path)?.content_hash(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn blake3_hex_returns_32_uppercase_hex_chars() {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"hello world");
        let hex = blake3_hex(hasher);
        assert_eq!(hex, "D74981EFA70A0C880B8D8C1985D075DB");
    }

    #[test]
    fn blake3_hex_empty_input() {
        let hasher = blake3::Hasher::new();
        let hex = blake3_hex(hasher);
        assert_eq!(hex, "AF1349B9F5F9A1A6A0404DEA36DCC949");
    }

    #[test]
    fn is_blake3_checksum_64_chars() {
        let hex64 = "A".repeat(64);
        assert!(is_blake3_checksum(&hex64));
    }

    #[test]
    fn is_blake3_checksum_32_chars_is_false() {
        let hex32 = "B".repeat(32);
        assert!(!is_blake3_checksum(&hex32));
    }

    #[test]
    fn is_blake3_checksum_empty() {
        assert!(!is_blake3_checksum(""));
    }

    #[test]
    fn is_blake3_checksum_40_chars_sha1_is_false() {
        let hex40 = "D".repeat(40);
        assert!(!is_blake3_checksum(&hex40));
    }

    #[test]
    fn flex_hasher_md5_produces_32_hex() {
        let mut h = FlexHasher::new_md5();
        h.update(b"test");
        assert_eq!(h.finalize_hex(), "098F6BCD4621D373CADE4E832627B4F6");
    }

    #[test]
    fn flex_hasher_blake3_produces_64_hex() {
        let mut h = FlexHasher::new_blake3();
        h.update(b"test");
        assert_eq!(
            h.finalize_hex(),
            "4878CA0425C739FA427F7EDA20FE845F6B2E46BA5FE2A14DF5B1E32F50603215"
        );
    }

    #[test]
    fn flex_hasher_from_checksum_picks_blake3_for_64() {
        let mut h = FlexHasher::from_checksum(&"A".repeat(64));
        h.update(b"x");
        let hex = h.finalize_hex();
        assert_eq!(hex.len(), 64, "should use BLAKE3 for 64-char expected");
    }

    #[test]
    fn flex_hasher_from_checksum_picks_md5_for_32() {
        let mut h = FlexHasher::from_checksum(&"A".repeat(32));
        h.update(b"x");
        let hex = h.finalize_hex();
        assert_eq!(hex.len(), 32, "should use MD5 for 32-char expected");
    }

    #[test]
    fn flex_hasher_md5_empty_matches_known() {
        let h = FlexHasher::new_md5();
        assert_eq!(h.finalize_hex(), "D41D8CD98F00B204E9800998ECF8427E");
    }

    #[test]
    fn flex_hasher_md5_known_value() {
        let mut h = FlexHasher::new_md5();
        h.update(b"hello");
        assert_eq!(h.finalize_hex(), "5D41402ABC4B2A76B9719D911017C592");
    }

    #[test]
    fn normalize_path_backslashes_to_forward() {
        let result = normalize_path("foo\\bar\\baz");
        assert!(!result.contains('\\'));
        assert!(result.starts_with("foo/bar/baz") || result.starts_with("foo/bar/baz"));
    }

    #[test]
    fn normalize_path_strips_trailing_slash() {
        assert!(!normalize_path("foo/bar/").ends_with('/'));
    }

    #[test]
    fn normalize_path_strips_trailing_backslash() {
        assert!(!normalize_path("foo\\bar\\").ends_with('/'));
        assert!(!normalize_path("foo\\bar\\").ends_with('\\'));
    }

    #[test]
    fn normalize_path_empty() {
        assert_eq!(normalize_path(""), "");
    }

    #[test]
    fn temp_artifact_paths_are_detected() {
        assert!(is_foxy_temp_artifact_path("addons/file.pbo.foxy.part"));
        assert!(is_foxy_temp_artifact_path("addons/file.pbo.foxy.tmp"));
        assert!(is_foxy_temp_artifact_path("addons/file.pbo.foxy.bak"));
        assert!(!is_foxy_temp_artifact_path("addons/file.pbo"));
        assert!(is_foxy_temp_artifact_path("addons/.foxy-write.lock"));
        assert!(!is_foxy_temp_artifact_path("addons/other.foxy-write.lock"));
    }

    #[cfg(windows)]
    #[test]
    fn normalize_path_lowercases_on_windows() {
        assert_eq!(normalize_path("FOO\\BAR"), "foo/bar");
    }

    #[cfg(not(windows))]
    #[test]
    fn normalize_path_preserves_case_on_unix() {
        assert_eq!(normalize_path("FOO/BAR"), "FOO/BAR");
    }

    #[test]
    fn fast_file_content_hash_from_reader_matches_path_variant() {
        let dir = tempfile::tempdir().unwrap();
        for len in [0usize, 4096, 512 * 1024] {
            let path = dir.path().join(format!("{len}.bin"));
            let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            std::fs::write(&path, bytes).unwrap();
            let path = path.to_string_lossy().to_string();
            let from_path = fast_file_content_hash(&path).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let mut file = std::fs::File::open(&path).unwrap();

            std::io::Seek::seek(&mut file, std::io::SeekFrom::Start((len / 2) as u64)).unwrap();
            let from_reader = fast_file_content_hash_from_reader(&mut file, &metadata).unwrap();
            assert_eq!(from_path, from_reader, "len={len}");
        }
    }

    #[test]
    fn fast_file_content_hash_changes_with_sampled_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        std::fs::write(&path, vec![1u8; 512 * 1024]).unwrap();
        let path = path.to_string_lossy().to_string();
        let before = fast_file_content_hash(&path).unwrap();
        let mut bytes = vec![1u8; 512 * 1024];
        bytes[0] = 2;
        std::fs::write(&path, bytes).unwrap();
        assert_ne!(before, fast_file_content_hash(&path).unwrap());
    }

    #[test]
    fn blake3_file_hash_reads_file_correctly() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("test.bin");
        {
            let mut f = std::fs::File::create(&file_path).unwrap();
            f.write_all(b"hello world").unwrap();
        }
        let hash = blake3_file_hash(&file_path).unwrap();
        assert_eq!(hash.len(), 32);

        let hash2 = blake3_file_hash(&file_path).unwrap();
        assert_eq!(hash, hash2);
    }

    #[test]
    fn blake3_file_hash_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("empty.bin");
        std::fs::File::create(&file_path).unwrap();
        let hash = blake3_file_hash(&file_path).unwrap();
        assert_eq!(hash.len(), 32);
    }

    #[test]
    fn blake3_file_hash_missing_file_errors() {
        let result = blake3_file_hash(Path::new("/nonexistent/file.bin"));
        assert!(result.is_err());
    }

    #[test]
    fn blake3_file_hash_matches_manual_hash() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("known.bin");
        std::fs::write(&file_path, b"test data").unwrap();

        let file_hash = blake3_file_hash(&file_path).unwrap();

        let mut hasher = blake3::Hasher::new();
        hasher.update(b"test data");
        let expected = blake3_hex(hasher);

        assert_eq!(file_hash, expected);
    }

    #[test]
    fn addon_folder_hash_not_a_dir() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("file.txt");
        std::fs::File::create(&file_path).unwrap();
        let hash = calculate_addon_folder_content_hash(&file_path).unwrap();
        assert!(hash.is_empty(), "non-directory should return empty hash");
    }

    #[test]
    fn addon_folder_hash_empty_dir() {
        let dir = tempfile::tempdir().unwrap();
        let hash = calculate_addon_folder_content_hash(dir.path()).unwrap();
        assert_eq!(hash.len(), 32);
    }

    #[test]
    fn addon_folder_hash_deterministic() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("subdir");
        std::fs::create_dir(&sub).unwrap();
        let file = dir.path().join("file.txt");
        std::fs::write(&file, b"content").unwrap();

        let h1 = calculate_addon_folder_content_hash(dir.path()).unwrap();
        let h2 = calculate_addon_folder_content_hash(dir.path()).unwrap();
        assert_eq!(h1, h2);
    }

    #[test]
    fn addon_folder_hash_ignores_foxy_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file.pbo");
        std::fs::write(&file, b"content").unwrap();

        let baseline = calculate_addon_folder_content_hash(dir.path()).unwrap();

        std::fs::write(dir.path().join("file.pbo.foxy.part"), b"partial").unwrap();
        std::fs::write(dir.path().join("file.pbo.foxy.tmp"), b"patched").unwrap();
        std::fs::write(dir.path().join("file.pbo.foxy.bak"), b"backup").unwrap();

        assert_eq!(
            baseline,
            calculate_addon_folder_content_hash(dir.path()).unwrap()
        );
    }

    #[test]
    fn addon_folder_hash_missing_dir_errors() {
        let result = calculate_addon_folder_content_hash(Path::new("/nonexistent/addon"));
        assert!(result.is_err());
    }

    #[test]
    fn addon_folder_hash_nested_subdirectories() {
        let dir = tempfile::tempdir().unwrap();
        let sub1 = dir.path().join("a").join("b");
        std::fs::create_dir_all(&sub1).unwrap();
        std::fs::write(sub1.join("file.txt"), b"nested content").unwrap();

        let hash = calculate_addon_folder_content_hash(dir.path()).unwrap();
        assert_eq!(hash.len(), 32);
    }

    fn scan_of(files: &[(&str, u64, u128)]) -> AddonFolderScan {
        AddonFolderScan {
            dir_entries: vec!["addons".into(), "keys".into()],
            file_entries: files
                .iter()
                .map(|(path, len, modified_ns)| AddonFileEntry {
                    path: (*path).into(),
                    spelling: None,
                    len: *len,
                    modified_ns: *modified_ns,
                })
                .collect(),
        }
    }

    #[test]
    fn whole_folder_hash_still_matches_values_saved_by_released_versions() {
        let scan = scan_of(&[
            ("addons/core.pbo", 4096, 1_700_000_000_123_456_700),
            ("keys/mod_01.bikey", 17, 1_700_000_000_000_000_000),
        ]);
        // Computed outside this code from the byte layout of the 1.3.0 development builds.
        assert_eq!(
            scan.content_hash(Path::new("r:/mods/repoalpha/@mod_01")),
            "BB4AD8AF07ACF7591B3F8A64BB1C2145"
        );
    }

    #[test]
    fn files_hash_follows_only_the_accepted_files() {
        let root = Path::new("r:/mods/repoalpha/@mod_01");
        let published = scan_of(&[("addons/core.pbo", 4, 1)]).files_hash(root, |_| true);
        let mut with_extra = scan_of(&[("addons/core.pbo", 4, 1), ("extra.pbo", 9, 2)]);
        assert_ne!(with_extra.files_hash(root, |_| true), published);
        let accepts = |entry: &AddonFileEntry| entry.path != "extra.pbo";
        assert_eq!(with_extra.files_hash(root, accepts), published);
        with_extra.dir_entries.push("empty".into());
        assert_eq!(with_extra.files_hash(root, accepts), published);

        for changed in [
            ("addons/other.pbo", 4, 1),
            ("addons/core.pbo", 5, 1),
            ("addons/core.pbo", 4, 2),
        ] {
            assert_ne!(scan_of(&[changed]).files_hash(root, |_| true), published);
        }
        assert_ne!(
            scan_of(&[("addons/core.pbo", 4, 1)])
                .files_hash(Path::new("r:/mods/repoalpha/@mod_02"), |_| true),
            published
        );
    }

    #[test]
    fn folder_scan_keeps_the_spelling_needed_to_find_the_file_again() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Addons")).unwrap();
        let file = dir.path().join("Addons").join("Core.PBO");
        std::fs::write(&file, b"content").unwrap();
        std::fs::write(dir.path().join("plain.txt"), b"content").unwrap();

        let scan = scan_addon_folder(dir.path()).unwrap();
        let entry = scan
            .file_entries
            .iter()
            .find(|entry| entry.path.eq_ignore_ascii_case("addons/core.pbo"))
            .unwrap();
        assert_eq!(entry.path, normalize_path("Addons/Core.PBO"));
        assert_eq!(entry.disk_path(), "Addons/Core.PBO");
        assert_eq!(entry.local_path(dir.path()), file.to_string_lossy());
        assert!(scan.lists_file(&entry.path) && scan.lists_file("plain.txt"));
        assert!(!scan.lists_file("addons") && !scan.lists_file("missing.txt"));
    }

    #[test]
    fn flex_hasher_incremental_update() {
        let mut h1 = FlexHasher::new_md5();
        h1.update(b"hello ");
        h1.update(b"world");
        let hex1 = h1.finalize_hex();

        let mut h2 = FlexHasher::new_md5();
        h2.update(b"hello world");
        let hex2 = h2.finalize_hex();

        assert_eq!(hex1, hex2);
    }

    #[test]
    fn temp_artifact_path_mid_path_not_detected() {
        assert!(!is_foxy_temp_artifact_path("file.foxy.part.extra"));
    }

    #[test]
    fn temp_artifact_path_empty() {
        assert!(!is_foxy_temp_artifact_path(""));
    }

    #[test]
    fn temp_artifact_path_suffix_only() {
        assert!(is_foxy_temp_artifact_path(".foxy.part"));
        assert!(is_foxy_temp_artifact_path(".foxy.tmp"));
        assert!(is_foxy_temp_artifact_path(".foxy.bak"));
    }

    #[test]
    fn normalize_path_multiple_trailing_slashes() {
        let result = normalize_path("path///");
        assert!(!result.ends_with('/'));
    }

    #[test]
    fn normalize_path_only_backslashes() {
        let result = normalize_path("a\\b\\c");
        assert_eq!(result.matches('/').count(), 2);
        assert!(!result.contains('\\'));
    }

    #[test]
    fn flex_hasher_blake3_incremental_update() {
        let mut h1 = FlexHasher::new_blake3();
        h1.update(b"hello ");
        h1.update(b"world");
        let hex1 = h1.finalize_hex();

        let mut h2 = FlexHasher::new_blake3();
        h2.update(b"hello world");
        let hex2 = h2.finalize_hex();

        assert_eq!(hex1, hex2);
    }

    #[test]
    fn flex_hasher_from_checksum_empty_picks_md5() {
        let mut h = FlexHasher::from_checksum("");
        h.update(b"x");
        assert_eq!(h.finalize_hex().len(), 32);
    }

    #[test]
    fn flex_hasher_from_checksum_short_picks_md5() {
        let mut h = FlexHasher::from_checksum("ABC");
        h.update(b"x");
        assert_eq!(h.finalize_hex().len(), 32);
    }

    fn local_hash_path() -> &'static Path {
        Path::new("addons/file.pbo")
    }

    fn assert_strategy(
        preference: HashIoProfilePreference,
        storage: HashStorageClass,
        file_len: u64,
        expected: Blake3ReadStrategy,
    ) {
        assert_eq!(
            select_blake3_read_strategy(preference, storage, file_len, local_hash_path()),
            expected,
            "{preference:?} {storage:?} len={file_len}"
        );
    }

    #[test]
    fn blake3_strategy_auto_follows_storage_class() {
        assert_strategy(
            HashIoProfilePreference::Auto,
            HashStorageClass::Ssd,
            1,
            Blake3ReadStrategy::Mmap,
        );
        assert_strategy(
            HashIoProfilePreference::Auto,
            HashStorageClass::Ssd,
            BLAKE3_RAYON_MIN_LEN,
            Blake3ReadStrategy::Mmap,
        );
        assert_strategy(
            HashIoProfilePreference::Auto,
            HashStorageClass::Hdd,
            BLAKE3_RAYON_MIN_LEN,
            Blake3ReadStrategy::Buffered,
        );
        assert_strategy(
            HashIoProfilePreference::Auto,
            HashStorageClass::Removable,
            BLAKE3_RAYON_MIN_LEN,
            Blake3ReadStrategy::Buffered,
        );
        assert_strategy(
            HashIoProfilePreference::Auto,
            HashStorageClass::Unknown,
            BLAKE3_RAYON_MIN_LEN,
            Blake3ReadStrategy::Buffered,
        );
    }

    #[test]
    fn blake3_strategy_conservative_never_mmaps() {
        for storage in [
            HashStorageClass::Ssd,
            HashStorageClass::Hdd,
            HashStorageClass::Removable,
            HashStorageClass::Unknown,
        ] {
            assert_strategy(
                HashIoProfilePreference::Conservative,
                storage,
                BLAKE3_RAYON_MIN_LEN,
                Blake3ReadStrategy::Buffered,
            );
        }
    }

    #[test]
    fn blake3_strategy_balanced_mmaps_ssd_only() {
        assert_strategy(
            HashIoProfilePreference::Balanced,
            HashStorageClass::Ssd,
            BLAKE3_RAYON_MIN_LEN,
            Blake3ReadStrategy::Mmap,
        );
        assert_strategy(
            HashIoProfilePreference::Balanced,
            HashStorageClass::Hdd,
            BLAKE3_RAYON_MIN_LEN,
            Blake3ReadStrategy::Buffered,
        );
        assert_strategy(
            HashIoProfilePreference::Balanced,
            HashStorageClass::Removable,
            1,
            Blake3ReadStrategy::Buffered,
        );
        assert_strategy(
            HashIoProfilePreference::Balanced,
            HashStorageClass::Unknown,
            1,
            Blake3ReadStrategy::Buffered,
        );
    }

    #[test]
    fn blake3_strategy_aggressive_uses_size_threshold() {
        let below = BLAKE3_RAYON_MIN_LEN - 1;
        for storage in [
            HashStorageClass::Ssd,
            HashStorageClass::Hdd,
            HashStorageClass::Removable,
            HashStorageClass::Unknown,
        ] {
            assert_strategy(
                HashIoProfilePreference::Aggressive,
                storage,
                below,
                Blake3ReadStrategy::Mmap,
            );
            assert_strategy(
                HashIoProfilePreference::Aggressive,
                storage,
                BLAKE3_RAYON_MIN_LEN,
                Blake3ReadStrategy::MmapRayon,
            );
        }
    }

    #[test]
    fn blake3_strategy_unc_forces_buffered() {
        let unc = Path::new(r"\\server\share\mod.pbo");
        assert_eq!(
            select_blake3_read_strategy(
                HashIoProfilePreference::Aggressive,
                HashStorageClass::Ssd,
                BLAKE3_RAYON_MIN_LEN,
                unc,
            ),
            Blake3ReadStrategy::Buffered
        );
    }

    #[test]
    fn blake3_strategy_temp_artifact_forces_buffered() {
        let temp = Path::new("addons/file.pbo.foxy.part");
        assert_eq!(
            select_blake3_read_strategy(
                HashIoProfilePreference::Auto,
                HashStorageClass::Ssd,
                1,
                temp,
            ),
            Blake3ReadStrategy::Buffered
        );
    }

    #[test]
    fn path_string_detects_unc_and_extended_local() {
        assert!(path_string_is_network_share(r"\\server\share\file.pbo"));
        assert!(path_string_is_network_share(
            r"\\?\UNC\server\share\file.pbo"
        ));
        assert!(!path_string_is_network_share(r"\\?\C:\Mods\file.pbo"));
        assert!(!path_string_is_network_share(r"C:\Mods\file.pbo"));
        assert!(!path_string_is_network_share("/home/user/mods/file.pbo"));
    }

    struct CountingReader<R> {
        inner: R,
        read_bytes: u64,
    }

    impl<R: std::io::Read> std::io::Read for CountingReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let read = self.inner.read(buf)?;
            self.read_bytes += read as u64;
            Ok(read)
        }
    }

    impl<R: std::io::Seek> std::io::Seek for CountingReader<R> {
        fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    #[test]
    fn fingerprint_tap_matches_the_path_fingerprint_whatever_the_read_pattern() {
        let dir = tempfile::tempdir().unwrap();
        let sizes = [
            1usize,
            16 * 1024,
            128 * 1024,
            128 * 1024 + 1,
            700_001,
            5 * 1024 * 1024 + 7,
        ];
        for size in sizes {
            let path = dir.path().join(format!("tap-{size}.bin"));
            let bytes: Vec<u8> = (0..size).map(|i| (i * 7 % 253) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let expected = fast_file_content_hash(path.to_str().unwrap()).unwrap();

            for chunk in [1000usize, 64 * 1024, 5_000_000] {
                let mut tap = FingerprintTap::new(&metadata);
                for (index, piece) in bytes.chunks(chunk).enumerate() {
                    tap.observe((index * chunk) as u64, piece);
                }
                assert_eq!(
                    tap.finish().as_deref(),
                    Some(expected.as_str()),
                    "size {size} chunk {chunk}"
                );
            }

            let mut reversed = FingerprintTap::new(&metadata);
            let pieces: Vec<(usize, &[u8])> = bytes
                .chunks(3000)
                .enumerate()
                .map(|(index, piece)| (index * 3000, piece))
                .collect();
            for (offset, piece) in pieces.iter().rev() {
                reversed.observe(*offset as u64, piece);
            }
            reversed.observe(0, &bytes[..bytes.len().min(5000)]);
            assert_eq!(
                reversed.finish().as_deref(),
                Some(expected.as_str()),
                "size {size} reversed"
            );
        }
    }

    #[test]
    fn fingerprint_tap_gives_up_when_a_sample_was_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gap.bin");
        let bytes = vec![7u8; 1024 * 1024];
        std::fs::write(&path, &bytes).unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let mut tap = FingerprintTap::new(&metadata);
        tap.observe(0, &bytes[..450_000]);
        tap.observe(450_100, &bytes[450_100..]);
        assert!(tap.finish().is_none());
    }

    #[test]
    fn buffered_fingerprint_matches_the_path_fingerprint_and_reads_only_samples() {
        let dir = tempfile::tempdir().unwrap();
        let sizes = [0usize, 1, 128 * 1024, 128 * 1024 + 1, 5 * 1024 * 1024 + 7];
        for size in sizes {
            let path = dir.path().join(format!("file-{size}.bin"));
            let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let file = std::fs::File::open(&path).unwrap();
            let mut reader = std::io::BufReader::with_capacity(
                4 * 1024 * 1024,
                CountingReader {
                    inner: file,
                    read_bytes: 0,
                },
            );
            std::io::copy(&mut reader, &mut std::io::sink()).unwrap();
            let after_full_read = reader.get_ref().read_bytes;

            let buffered = fast_file_content_hash_from_buffered(&mut reader, &metadata).unwrap();

            assert_eq!(
                buffered,
                fast_file_content_hash(path.to_str().unwrap()).unwrap(),
                "size {size}"
            );
            let sample_reads = reader.get_ref().read_bytes - after_full_read;
            let whole_file_limit = 8 * 16 * 1024;
            assert!(
                sample_reads <= (size as u64).min(whole_file_limit),
                "size {size} read {sample_reads} bytes for its samples"
            );
        }
    }

    #[test]
    fn blake3_file_hash_with_mmap_matches_buffered() {
        let dir = tempfile::tempdir().unwrap();
        let cases: &[(&str, &[u8])] = &[
            ("empty.bin", b""),
            ("one.bin", b"x"),
            ("small.bin", &[0x11; 64 * 1024]),
            ("large.bin", &[0x22; 2 * 1024 * 1024]),
        ];
        for (name, bytes) in cases {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let buffered = blake3_file_hash(&path).unwrap();
            let mmap = blake3_file_hash_with(&path, Blake3ReadStrategy::Mmap).unwrap();
            let mmap_rayon = blake3_file_hash_with(&path, Blake3ReadStrategy::MmapRayon).unwrap();
            assert_eq!(buffered, mmap, "{name}");
            assert_eq!(buffered, mmap_rayon, "{name}");
        }
    }
}
