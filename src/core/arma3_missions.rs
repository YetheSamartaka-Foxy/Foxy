mod metadata_cache;
mod scan;

pub use scan::scan_profile_missions;

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorMission {
    /// The mission title, or the folder name when the title is missing or shared.
    pub display_name: String,

    /// A title that other missions in the profile carry too.
    pub shared_title: Option<String>,

    pub world_name: String,

    pub folder_name: String,

    pub root_folder_name: String,

    pub relative_parent: PathBuf,

    pub path: PathBuf,

    pub sqm_path: PathBuf,

    pub is_multiplayer: bool,

    pub author: Option<String>,

    pub game_type: Option<String>,

    pub max_players: Option<u32>,

    pub last_modified: SystemTime,
}

pub fn remove_mission_addon_dependencies(sqm_path: &Path) -> Result<bool, String> {
    let content =
        fs::read_to_string(sqm_path).map_err(|err| format!("Failed to read mission.sqm: {err}"))?;

    let updated = remove_addon_dependencies_from_sqm(&content)?;
    let Some(updated) = updated else {
        return Err("addons[] array was not found in mission.sqm.".to_string());
    };

    if updated == content {
        return Ok(false);
    }

    fs::write(sqm_path, updated).map_err(|err| format!("Failed to write mission.sqm: {err}"))?;

    Ok(true)
}

fn remove_addon_dependencies_from_sqm(content: &str) -> Result<Option<String>, String> {
    let Some(range) = find_addons_array_assignment(content)? else {
        return Ok(None);
    };

    let indent = line_indent_before(content, range.start);
    let line_ending = preferred_line_ending(content);
    let replacement = format!("addons[]={line_ending}{indent}{{{line_ending}{indent}}};");

    let mut updated = String::with_capacity(content.len());
    updated.push_str(&content[..range.start]);
    updated.push_str(&replacement);
    updated.push_str(&content[range.end..]);

    Ok(Some(updated))
}

fn find_addons_array_assignment(content: &str) -> Result<Option<Range<usize>>, String> {
    let bytes = content.as_bytes();
    let mut search_from = 0;

    while let Some(start) = find_next_addons_identifier(content, search_from) {
        search_from = start + "addons".len();

        if !is_identifier_boundary(bytes.get(start.wrapping_sub(1)).copied())
            || !is_identifier_boundary(bytes.get(search_from).copied())
        {
            continue;
        }

        let mut cursor = skip_ascii_whitespace(bytes, search_from);
        if bytes.get(cursor) != Some(&b'[') {
            continue;
        }
        cursor = skip_ascii_whitespace(bytes, cursor + 1);
        if bytes.get(cursor) != Some(&b']') {
            continue;
        }
        cursor = skip_ascii_whitespace(bytes, cursor + 1);
        if bytes.get(cursor) != Some(&b'=') {
            continue;
        }
        cursor = skip_ascii_whitespace(bytes, cursor + 1);
        if bytes.get(cursor) != Some(&b'{') {
            continue;
        }

        let close_brace = find_matching_brace(content, cursor)
            .ok_or_else(|| "addons[] array is missing a closing brace.".to_string())?;
        let semicolon = skip_ascii_whitespace(bytes, close_brace + 1);
        if bytes.get(semicolon) != Some(&b';') {
            return Err("addons[] array is missing a trailing semicolon.".to_string());
        }

        return Ok(Some(start..semicolon + 1));
    }

    Ok(None)
}

fn find_next_addons_identifier(content: &str, start_from: usize) -> Option<usize> {
    let bytes = content.as_bytes();
    let mut cursor = start_from;
    let mut state = SqmScanState::Normal;

    while cursor < bytes.len() {
        match state {
            SqmScanState::Normal => {
                if bytes[cursor] == b'/' && bytes.get(cursor + 1) == Some(&b'/') {
                    state = SqmScanState::LineComment;
                    cursor += 2;
                    continue;
                }
                if bytes[cursor] == b'/' && bytes.get(cursor + 1) == Some(&b'*') {
                    state = SqmScanState::BlockComment;
                    cursor += 2;
                    continue;
                }
                if bytes[cursor] == b'"' {
                    state = SqmScanState::String;
                } else if bytes[cursor..].starts_with(b"addons")
                    && is_identifier_boundary(bytes.get(cursor.wrapping_sub(1)).copied())
                    && is_identifier_boundary(bytes.get(cursor + "addons".len()).copied())
                {
                    return Some(cursor);
                }
            }
            SqmScanState::String => match bytes[cursor] {
                b'\\' => {
                    cursor += 2;
                    continue;
                }
                b'"' if bytes.get(cursor + 1) == Some(&b'"') => {
                    cursor += 2;
                    continue;
                }
                b'"' => state = SqmScanState::Normal,
                _ => {}
            },
            SqmScanState::LineComment => {
                if bytes[cursor] == b'\n' {
                    state = SqmScanState::Normal;
                }
            }
            SqmScanState::BlockComment => {
                if bytes[cursor] == b'*' && bytes.get(cursor + 1) == Some(&b'/') {
                    state = SqmScanState::Normal;
                    cursor += 2;
                    continue;
                }
            }
        }

        cursor += 1;
    }

    None
}

fn find_matching_brace(content: &str, open_brace: usize) -> Option<usize> {
    let bytes = content.as_bytes();
    let mut cursor = open_brace;
    let mut depth = 0usize;
    let mut state = SqmScanState::Normal;

    while cursor < bytes.len() {
        match state {
            SqmScanState::Normal => match bytes[cursor] {
                b'/' if bytes.get(cursor + 1) == Some(&b'/') => {
                    state = SqmScanState::LineComment;
                    cursor += 2;
                    continue;
                }
                b'/' if bytes.get(cursor + 1) == Some(&b'*') => {
                    state = SqmScanState::BlockComment;
                    cursor += 2;
                    continue;
                }
                b'"' => state = SqmScanState::String,
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(cursor);
                    }
                }
                _ => {}
            },
            SqmScanState::String => match bytes[cursor] {
                b'\\' => {
                    cursor += 2;
                    continue;
                }
                b'"' if bytes.get(cursor + 1) == Some(&b'"') => {
                    cursor += 2;
                    continue;
                }
                b'"' => state = SqmScanState::Normal,
                _ => {}
            },
            SqmScanState::LineComment => {
                if bytes[cursor] == b'\n' {
                    state = SqmScanState::Normal;
                }
            }
            SqmScanState::BlockComment => {
                if bytes[cursor] == b'*' && bytes.get(cursor + 1) == Some(&b'/') {
                    state = SqmScanState::Normal;
                    cursor += 2;
                    continue;
                }
            }
        }

        cursor += 1;
    }

    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SqmScanState {
    Normal,
    String,
    LineComment,
    BlockComment,
}

fn skip_ascii_whitespace(bytes: &[u8], mut cursor: usize) -> usize {
    while bytes
        .get(cursor)
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        cursor += 1;
    }
    cursor
}

fn is_identifier_boundary(byte: Option<u8>) -> bool {
    !byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn line_indent_before(content: &str, index: usize) -> &str {
    let line_start = content[..index].rfind('\n').map_or(0, |pos| pos + 1);
    let indent_end = content[line_start..index]
        .find(|ch: char| !ch.is_ascii_whitespace() || ch == '\r' || ch == '\n')
        .map_or(index, |offset| line_start + offset);
    &content[line_start..indent_end]
}

fn preferred_line_ending(content: &str) -> &'static str {
    if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct MissionMetadata {
    title: Option<String>,
    author: Option<String>,
    game_type: Option<String>,
    max_players: Option<u32>,
}

struct MissionMetadataRead {
    metadata: MissionMetadata,
    /// False after a failure that may clear up on its own, such as a locked file.
    complete: bool,
}

fn read_mission_metadata(sqm_path: &Path, description_ext: Option<&Path>) -> MissionMetadataRead {
    let mut complete = true;
    let mut metadata = fs::File::open(sqm_path)
        .and_then(|file| parse_mission_sqm_metadata(BufReader::new(file)))
        .unwrap_or_else(|_| {
            complete = false;
            MissionMetadata::default()
        });

    let description = description_ext.map(fs::read_to_string).transpose();
    if let Err(err) = &description {
        complete &= err.kind() == io::ErrorKind::InvalidData;
    }
    if let Ok(Some(content)) = description
        && let Some(title) = parse_description_ext_name(&content)
    {
        metadata.title = Some(title);
    }
    MissionMetadataRead { metadata, complete }
}

/// The title follows an addon list that can reach hundreds of KB, so the read ends where the mission's objects begin.
fn parse_mission_sqm_metadata(mut reader: impl BufRead) -> io::Result<MissionMetadata> {
    const BINARIZED_MAGIC: &[u8] = b"\0raP";

    let mut meta = MissionMetadata::default();
    let mut in_addon_list = false;
    let mut in_mission = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 || line.starts_with(BINARIZED_MAGIC) {
            break;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            continue;
        };
        if let Some(top_level_class) = class_name(text) {
            in_addon_list = top_level_class == "AddonsMetaData";
            in_mission = top_level_class == "Mission";
        }
        if in_addon_list {
            continue;
        }

        let trimmed = text.trim();
        if in_mission && matches!(class_name(trimmed), Some("Entities" | "Groups")) {
            break;
        }

        if meta.title.is_none() {
            meta.title = extract_quoted_value(trimmed, "briefingName")
                .filter(|title| is_readable_title(title));
        }

        if meta.author.is_none()
            && let Some(val) = extract_quoted_value(trimmed, "author")
        {
            meta.author = Some(val);
        }

        if let Some(val) = extract_quoted_value(trimmed, "gameType") {
            meta.game_type = Some(val);
        }

        if let Some(val) = extract_numeric_value(trimmed, "maxPlayers") {
            meta.max_players = Some(val);
        }
    }

    Ok(meta)
}

fn class_name(line: &str) -> Option<&str> {
    line.strip_prefix("class ")?
        .trim_start()
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .next()
}

/// A stringtable key such as `$STR_title` or `@STR_title` only means something inside the game.
fn is_readable_title(title: &str) -> bool {
    !title.trim().is_empty()
        && !title.get(..4).is_some_and(|start| {
            ["$STR", "@STR"]
                .iter()
                .any(|key| start.eq_ignore_ascii_case(key))
        })
}

fn value_after<'a>(line: &'a str, key: &str, separator: &str) -> Option<&'a str> {
    line.match_indices(key)
        .find_map(|(start, _)| line[start + key.len()..].strip_prefix(separator))
}

fn extract_quoted_value(line: &str, key: &str) -> Option<String> {
    read_quoted(value_after(line, key, "=\"")?)
}

/// Reads up to the closing quote; a doubled quote stands for a literal one.
fn read_quoted(rest: &str) -> Option<String> {
    let mut value = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' && chars.next_if_eq(&'"').is_none() {
            return (!value.is_empty()).then_some(value);
        }
        value.push(ch);
    }
    None
}

fn extract_numeric_value(line: &str, key: &str) -> Option<u32> {
    let rest = value_after(line, key, "=")?;
    let digits = rest
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..digits].parse().ok()
}

fn parse_description_ext_name(content: &str) -> Option<String> {
    ["onLoadName", "briefingName"]
        .iter()
        .find_map(|key| extract_quoted_value_ext(content, key))
}

fn extract_quoted_value_ext(content: &str, key: &str) -> Option<String> {
    content.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(key)?.trim_start();
        let rest = rest.strip_prefix('=')?.trim_start();
        read_quoted(rest.strip_prefix('"')?).filter(|title| is_readable_title(title))
    })
}

pub fn format_mission_date(time: SystemTime) -> String {
    let now = SystemTime::now();
    let duration = match now.duration_since(time) {
        Ok(d) => d,
        Err(_) => return "just now".to_string(),
    };

    let secs = duration.as_secs();
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86400 {
        format!("{}h ago", secs / 3600)
    } else if secs < 86400 * 30 {
        format!("{}d ago", secs / 86400)
    } else {
        let days = secs / 86400;
        if days < 365 {
            format!("{}mo ago", days / 30)
        } else {
            format!("{}y ago", days / 365)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_world_from_folder_name() {
        assert_eq!(
            "patrol_mission.Altis".rsplit_once('.').map(|(_, w)| w),
            Some("Altis")
        );
        assert_eq!(
            "co08_rescue.Tanoa".rsplit_once('.').map(|(_, w)| w),
            Some("Tanoa")
        );
        assert_eq!(
            "my.complex.name.Stratis".rsplit_once('.').map(|(_, w)| w),
            Some("Stratis")
        );
    }

    #[test]
    fn remove_addon_dependencies_clears_populated_array() {
        let content = r#"version=54;
addons[]=
{
    "ace_main",
    "rhs_main"
};
addonsAuto[]=
{
    "keep_this"
};
"#;

        let updated = remove_addon_dependencies_from_sqm(content)
            .unwrap()
            .unwrap();

        assert!(updated.contains("addons[]=\n{\n};"));
        assert!(!updated.contains("ace_main"));
        assert!(!updated.contains("rhs_main"));
        assert!(updated.contains("addonsAuto[]="));
        assert!(updated.contains("keep_this"));
    }

    #[test]
    fn remove_addon_dependencies_preserves_indent_and_line_endings() {
        let content =
            "class Mission\r\n{\r\n\taddons[]=\r\n\t{\r\n\t\t\"ace_main\"\r\n\t};\r\n};\r\n";

        let updated = remove_addon_dependencies_from_sqm(content)
            .unwrap()
            .unwrap();

        assert!(updated.contains("\taddons[]=\r\n\t{\r\n\t};"));
        assert!(updated.ends_with("};\r\n"));
    }

    #[test]
    fn remove_addon_dependencies_handles_already_empty_array() {
        let content = "addons[]=\n{\n};\n";

        let updated = remove_addon_dependencies_from_sqm(content)
            .unwrap()
            .unwrap();

        assert_eq!(updated, content);
    }

    #[test]
    fn remove_addon_dependencies_ignores_comments_and_strings() {
        let content = r#"// addons[]={"commented"};
class Note
{
    text="addons[]={""quoted""};";
};
addons[]=
{
    "real_dependency"
};
"#;

        let updated = remove_addon_dependencies_from_sqm(content)
            .unwrap()
            .unwrap();

        assert!(updated.contains("// addons[]={\"commented\"};"));
        assert!(updated.contains("text=\"addons[]={\"\"quoted\"\"};\";"));
        assert!(!updated.contains("real_dependency"));
        assert!(updated.ends_with("addons[]=\n{\n};\n"));
    }

    #[test]
    fn remove_mission_addon_dependencies_updates_file() {
        let dir = tempfile::tempdir().unwrap();
        let sqm_path = dir.path().join("mission.sqm");
        fs::write(
            &sqm_path,
            "addons[]=\n{\n    \"ace_main\"\n};\nclass ScenarioData {};",
        )
        .unwrap();

        assert!(remove_mission_addon_dependencies(&sqm_path).unwrap());

        let updated = fs::read_to_string(sqm_path).unwrap();
        assert_eq!(updated, "addons[]=\n{\n};\nclass ScenarioData {};");
    }

    #[test]
    fn remove_addon_dependencies_reports_missing_array() {
        let content = "addonsAuto[]={\"keep\"};";

        assert!(
            remove_addon_dependencies_from_sqm(content)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn extract_quoted_value_basic() {
        assert_eq!(
            extract_quoted_value("briefingName=\"Operation Thunderstrike\";", "briefingName"),
            Some("Operation Thunderstrike".to_string())
        );
    }

    #[test]
    fn extract_quoted_value_empty() {
        assert_eq!(
            extract_quoted_value("briefingName=\"\";", "briefingName"),
            None
        );
    }

    #[test]
    fn extract_numeric_value_basic() {
        assert_eq!(
            extract_numeric_value("maxPlayers=8;", "maxPlayers"),
            Some(8)
        );
    }

    #[test]
    fn extract_numeric_value_missing() {
        assert_eq!(extract_numeric_value("minPlayers=1;", "maxPlayers"), None);
    }

    #[test]
    fn extract_quoted_value_ext_with_spaces() {
        let content = "onLoadName = \"My Mission\";";
        assert_eq!(
            extract_quoted_value_ext(content, "onLoadName"),
            Some("My Mission".to_string())
        );
    }

    #[test]
    fn format_mission_date_recent() {
        let now = SystemTime::now();
        assert_eq!(format_mission_date(now), "just now");
    }
}
