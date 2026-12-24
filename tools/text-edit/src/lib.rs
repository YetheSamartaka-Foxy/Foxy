use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const UTF8_BOM: char = '\u{FEFF}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
    Mixed,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchExpectation {
    Exact(usize),
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSpec {
    pub path: PathBuf,
    pub old: String,
    pub new: String,
    pub expect: MatchExpectation,
    pub exact_eol: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPlan {
    pub edits: Vec<EditSpec>,
}

#[derive(Debug, Clone)]
pub struct ApplyOptions {
    pub root: PathBuf,
    pub dry_run: bool,
    pub exact_eol: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOutcome {
    pub path: PathBuf,
    pub replacements: usize,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplySummary {
    pub files: Vec<FileOutcome>,
    pub edits_applied: usize,
    pub replacements: usize,
    pub files_changed: usize,
    pub files_unchanged: usize,
}

pub fn detect_line_ending(text: &str) -> LineEnding {
    let bytes = text.as_bytes();
    let mut has_lf = false;
    let mut has_crlf = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            if i > 0 && bytes[i - 1] == b'\r' {
                has_crlf = true;
            } else {
                has_lf = true;
            }
        }
        i += 1;
    }
    match (has_lf, has_crlf) {
        (false, false) => LineEnding::None,
        (true, false) => LineEnding::Lf,
        (false, true) => LineEnding::Crlf,
        (true, true) => LineEnding::Mixed,
    }
}

pub fn parse_plan(source: &str) -> Result<EditPlan, String> {
    let stripped = source.strip_prefix(UTF8_BOM).unwrap_or(source);
    let table: toml::Table =
        toml::from_str(stripped).map_err(|err| format!("invalid TOML edit plan: {err}"))?;

    for key in table.keys() {
        if !matches!(key.as_str(), "exact_eol" | "edit") {
            return Err(format!("unknown top-level key `{key}` in edit plan"));
        }
    }

    let default_exact_eol = match table.get("exact_eol") {
        Some(toml::Value::Boolean(value)) => *value,
        Some(_) => return Err("top-level `exact_eol` must be a boolean".to_owned()),
        None => false,
    };

    let Some(raw_edits) = table.get("edit") else {
        return Err("edit plan must contain at least one `[[edit]]` entry".to_owned());
    };
    let Some(edit_array) = raw_edits.as_array() else {
        return Err("`edit` must be an array of tables (`[[edit]]`)".to_owned());
    };
    if edit_array.is_empty() {
        return Err("edit plan must contain at least one `[[edit]]` entry".to_owned());
    }

    let mut edits = Vec::with_capacity(edit_array.len());
    for (idx, value) in edit_array.iter().enumerate() {
        let edit_num = idx + 1;
        let Some(entry) = value.as_table() else {
            return Err(format!("edit #{edit_num}: entry must be a TOML table"));
        };
        for key in entry.keys() {
            if !matches!(
                key.as_str(),
                "path" | "old" | "new" | "all" | "count" | "exact_eol"
            ) {
                return Err(format!("edit #{edit_num}: unknown key `{key}`"));
            }
        }

        let path = required_string(entry, "path", edit_num)?;
        if path.trim().is_empty() {
            return Err(format!("edit #{edit_num}: `path` must not be empty"));
        }
        let old = required_string(entry, "old", edit_num)?;
        if old.is_empty() {
            return Err(format!("edit #{edit_num}: `old` must not be empty"));
        }
        let new = required_string(entry, "new", edit_num)?;

        let all = match entry.get("all") {
            Some(toml::Value::Boolean(value)) => Some(*value),
            Some(_) => return Err(format!("edit #{edit_num}: `all` must be a boolean")),
            None => None,
        };
        let count = match entry.get("count") {
            Some(toml::Value::Integer(value)) if *value >= 1 => Some(
                usize::try_from(*value)
                    .map_err(|_| format!("edit #{edit_num}: `count` is out of range"))?,
            ),
            Some(_) => {
                return Err(format!(
                    "edit #{edit_num}: `count` must be a positive integer"
                ));
            }
            None => None,
        };
        let expect = match (all, count) {
            (Some(true), Some(_)) => {
                return Err(format!(
                    "edit #{edit_num}: `all = true` and `count` cannot both be set"
                ));
            }
            (Some(true), None) => MatchExpectation::All,
            (_, Some(n)) => MatchExpectation::Exact(n),
            (_, None) => MatchExpectation::Exact(1),
        };

        let exact_eol = match entry.get("exact_eol") {
            Some(toml::Value::Boolean(value)) => *value,
            Some(_) => return Err(format!("edit #{edit_num}: `exact_eol` must be a boolean")),
            None => default_exact_eol,
        };

        edits.push(EditSpec {
            path: PathBuf::from(path),
            old,
            new,
            expect,
            exact_eol,
        });
    }

    Ok(EditPlan { edits })
}

fn required_string(entry: &toml::Table, key: &str, edit_num: usize) -> Result<String, String> {
    match entry.get(key) {
        Some(toml::Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(format!("edit #{edit_num}: `{key}` must be a string")),
        None => Err(format!("edit #{edit_num}: missing required key `{key}`")),
    }
}

pub fn apply_single_edit(
    content: &str,
    edit: &EditSpec,
    force_exact_eol: bool,
) -> Result<(String, usize), String> {
    if edit.old.is_empty() {
        return Err("`old` must not be empty".to_owned());
    }

    let exact_eol = edit.exact_eol || force_exact_eol;
    let exact_matches = content.matches(&edit.old).count();

    let (effective_old, effective_new, count) = if exact_matches > 0 {
        (edit.old.as_str(), edit.new.as_str(), exact_matches)
    } else if !exact_eol
        && !edit.old.contains('\r')
        && edit.old.contains('\n')
        && detect_line_ending(content) == LineEnding::Crlf
    {
        // TOML multiline strings normalize CRLF to LF, so adapt LF patterns for pure CRLF files.
        let adapted_old = edit.old.replace('\n', "\r\n");
        let adapted_new = if edit.new.contains('\r') {
            edit.new.clone()
        } else {
            edit.new.replace('\n', "\r\n")
        };
        let adapted_matches = content.matches(&adapted_old).count();
        return finalize_replace(
            content,
            &adapted_old,
            &adapted_new,
            adapted_matches,
            edit.expect,
        );
    } else {
        (edit.old.as_str(), edit.new.as_str(), 0)
    };

    finalize_replace(content, effective_old, effective_new, count, edit.expect)
}

fn finalize_replace(
    content: &str,
    old: &str,
    new: &str,
    actual: usize,
    expect: MatchExpectation,
) -> Result<(String, usize), String> {
    match expect {
        MatchExpectation::Exact(_) if actual == 0 => Err("pattern not found".to_owned()),
        MatchExpectation::Exact(expected) if actual != expected => Err(format!(
            "ambiguous match: expected {expected} occurrence(s), found {actual}"
        )),
        MatchExpectation::All if actual == 0 => Err("pattern not found".to_owned()),
        MatchExpectation::Exact(_) | MatchExpectation::All => {
            Ok((content.replace(old, new), actual))
        }
    }
}

struct FileBuffer {
    display_path: PathBuf,
    write_path: PathBuf,
    had_bom: bool,
    original: String,
    current: String,
    replacements: usize,
}

pub fn apply_plan(plan: &EditPlan, options: &ApplyOptions) -> Result<ApplySummary, String> {
    if plan.edits.is_empty() {
        return Err("edit plan contains no edits".to_owned());
    }

    let mut buffers: BTreeMap<PathBuf, FileBuffer> = BTreeMap::new();
    let mut failed_reads: HashMap<PathBuf, String> = HashMap::new();
    let mut order: Vec<PathBuf> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    for (idx, edit) in plan.edits.iter().enumerate() {
        let edit_num = idx + 1;
        let resolved = resolve_path(&options.root, &edit.path);
        let canonical = match fs::canonicalize(&resolved) {
            Ok(path) => path,
            Err(err) => {
                errors.push(format!(
                    "edit #{edit_num} ({}): cannot open file: {err}",
                    edit.path.display()
                ));
                continue;
            }
        };

        if failed_reads.contains_key(&canonical) {
            continue;
        }

        if !buffers.contains_key(&canonical) {
            match read_utf8_file(&resolved) {
                Ok((had_bom, text)) => {
                    order.push(canonical.clone());
                    buffers.insert(
                        canonical.clone(),
                        FileBuffer {
                            display_path: edit.path.clone(),
                            write_path: resolved,
                            had_bom,
                            original: text.clone(),
                            current: text,
                            replacements: 0,
                        },
                    );
                }
                Err(err) => {
                    let message = format!("edit #{edit_num} ({}): {err}", edit.path.display());
                    errors.push(message.clone());
                    failed_reads.insert(canonical, message);
                    continue;
                }
            }
        }

        let buffer = buffers.get_mut(&canonical).expect("buffer inserted above");
        match apply_single_edit(&buffer.current, edit, options.exact_eol) {
            Ok((updated, count)) => {
                buffer.current = updated;
                buffer.replacements += count;
            }
            Err(err) => {
                errors.push(format!("edit #{edit_num} ({}): {err}", edit.path.display()));
            }
        }
    }

    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }

    let mut outcomes = Vec::with_capacity(order.len());
    let mut files_changed = 0usize;
    let mut files_unchanged = 0usize;
    let mut total_replacements = 0usize;

    for key in &order {
        let buffer = &buffers[key];
        let changed = buffer.current != buffer.original;
        if changed {
            files_changed += 1;
            if !options.dry_run {
                write_utf8_file(&buffer.write_path, buffer.had_bom, &buffer.current)?;
            }
        } else {
            files_unchanged += 1;
        }
        total_replacements += buffer.replacements;
        outcomes.push(FileOutcome {
            path: buffer.display_path.clone(),
            replacements: buffer.replacements,
            changed,
        });
    }

    Ok(ApplySummary {
        files: outcomes,
        edits_applied: plan.edits.len(),
        replacements: total_replacements,
        files_changed,
        files_unchanged,
    })
}

fn resolve_path(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn read_utf8_file(path: &Path) -> Result<(bool, String), String> {
    let bytes = fs::read(path).map_err(|err| format!("failed to read file: {err}"))?;
    let text = String::from_utf8(bytes).map_err(|err| format!("file is not valid UTF-8: {err}"))?;
    if let Some(rest) = text.strip_prefix(UTF8_BOM) {
        Ok((true, rest.to_owned()))
    } else {
        Ok((false, text))
    }
}

fn write_utf8_file(path: &Path, had_bom: bool, content: &str) -> Result<(), String> {
    if had_bom {
        let mut with_bom = String::with_capacity(UTF8_BOM.len_utf8() + content.len());
        with_bom.push(UTF8_BOM);
        with_bom.push_str(content);
        fs::write(path, with_bom.as_bytes())
    } else {
        fs::write(path, content.as_bytes())
    }
    .map_err(|err| format!("failed to write {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "foxy_text_edit_{label}_{}_{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, rel: &str, bytes: &[u8]) {
            let full = self.0.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, bytes).unwrap();
        }

        fn read(&self, rel: &str) -> Vec<u8> {
            fs::read(self.0.join(rel)).unwrap()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn detect_line_ending_distinguishes_all_variants() {
        assert_eq!(detect_line_ending("single line"), LineEnding::None);
        assert_eq!(detect_line_ending("a\nb\n"), LineEnding::Lf);
        assert_eq!(detect_line_ending("a\r\nb\r\n"), LineEnding::Crlf);
        assert_eq!(detect_line_ending("a\r\nb\n"), LineEnding::Mixed);
    }

    #[test]
    fn parse_plan_handles_bom_multiline_strings_and_options() {
        let plan_text = "\u{FEFF}exact_eol = false\n\n[[edit]]\npath = 'a.rs'\nold = '''\nline1\nline2\n'''\nnew = '''\nline1\nchanged\n'''\n\n[[edit]]\npath = 'b.rs'\nold = 'foo'\nnew = 'bar'\nall = true\n";
        let plan = parse_plan(plan_text).unwrap();
        assert_eq!(plan.edits.len(), 2);
        assert_eq!(plan.edits[0].expect, MatchExpectation::Exact(1));
        assert_eq!(plan.edits[1].expect, MatchExpectation::All);
    }

    #[test]
    fn parse_plan_rejects_invalid_combinations_and_unknown_keys() {
        assert!(parse_plan("bogus = true\n[[edit]]\npath='a'\nold='x'\nnew='y'\n").is_err());
        assert!(parse_plan("[[edit]]\npath='a'\nold='x'\nnew='y'\nall=true\ncount=2\n").is_err());
        assert!(parse_plan("[[edit]]\npath='a'\nold=''\nnew='y'\n").is_err());
        assert!(parse_plan("[[edit]]\nfile='a'\nold='x'\nnew='y'\n").is_err());
    }

    #[test]
    fn crlf_file_adapts_lf_pattern_and_preserves_crlf() {
        let edit = EditSpec {
            path: PathBuf::from("a.rs"),
            old: "one\ntwo\n".to_owned(),
            new: "one\nTWO\n".to_owned(),
            expect: MatchExpectation::Exact(1),
            exact_eol: false,
        };
        let (out, count) =
            apply_single_edit("zero\r\none\r\ntwo\r\nthree\r\n", &edit, false).unwrap();
        assert_eq!(count, 1);
        assert_eq!(out, "zero\r\none\r\nTWO\r\nthree\r\n");

        let exact_err = apply_single_edit("zero\r\none\r\ntwo\r\n", &edit, true).unwrap_err();
        assert!(exact_err.contains("not found"));
    }

    #[test]
    fn mixed_line_endings_require_exact_match() {
        let edit = EditSpec {
            path: PathBuf::from("mixed.txt"),
            old: "a\nb\n".to_owned(),
            new: "a\nB\n".to_owned(),
            expect: MatchExpectation::Exact(1),
            exact_eol: false,
        };
        let err = apply_single_edit("a\r\nb\nc\n", &edit, false).unwrap_err();
        assert!(err.contains("not found"));
    }

    #[test]
    fn ambiguous_match_fails_unless_all_or_exact_count_is_requested() {
        let mut edit = EditSpec {
            path: PathBuf::from("a.txt"),
            old: "dup".to_owned(),
            new: "one".to_owned(),
            expect: MatchExpectation::Exact(1),
            exact_eol: false,
        };
        let err = apply_single_edit("dup and dup", &edit, false).unwrap_err();
        assert!(err.contains("found 2"));

        edit.expect = MatchExpectation::Exact(2);
        let (out, count) = apply_single_edit("dup and dup", &edit, false).unwrap();
        assert_eq!(count, 2);
        assert_eq!(out, "one and one");

        edit.expect = MatchExpectation::All;
        let (out_all, count_all) = apply_single_edit("dup dup dup", &edit, false).unwrap();
        assert_eq!(count_all, 3);
        assert_eq!(out_all, "one one one");
    }

    #[test]
    fn apply_plan_is_all_or_nothing_across_files() {
        let dir = TempDir::new("atomic");
        dir.write("first.txt", b"hello world\n");
        dir.write("second.txt", b"goodbye\n");

        let plan = EditPlan {
            edits: vec![
                EditSpec {
                    path: PathBuf::from("first.txt"),
                    old: "hello".to_owned(),
                    new: "hi".to_owned(),
                    expect: MatchExpectation::Exact(1),
                    exact_eol: false,
                },
                EditSpec {
                    path: PathBuf::from("second.txt"),
                    old: "missing".to_owned(),
                    new: "replaced".to_owned(),
                    expect: MatchExpectation::Exact(1),
                    exact_eol: false,
                },
            ],
        };

        let err = apply_plan(
            &plan,
            &ApplyOptions {
                root: dir.0.clone(),
                dry_run: false,
                exact_eol: false,
            },
        )
        .unwrap_err();
        assert!(err.contains("edit #2"));
        assert_eq!(dir.read("first.txt"), b"hello world\n");
        assert_eq!(dir.read("second.txt"), b"goodbye\n");
    }

    #[test]
    fn apply_plan_preserves_utf8_bom_and_non_ascii_and_chains_same_file_paths() {
        let dir = TempDir::new("utf8_bom");
        let original = "\u{FEFF}p\u{0159}\u{00ED}klad\r\nsecond\r\n";
        dir.write("notes.txt", original.as_bytes());

        let plan = EditPlan {
            edits: vec![
                EditSpec {
                    path: PathBuf::from("./notes.txt"),
                    old: "p\u{0159}\u{00ED}klad\nsecond\n".to_owned(),
                    new: "p\u{0159}\u{00ED}klad\n\u{010D}esk\u{00FD}\n".to_owned(),
                    expect: MatchExpectation::Exact(1),
                    exact_eol: false,
                },
                EditSpec {
                    path: PathBuf::from("notes.txt"),
                    old: "\u{010D}esk\u{00FD}".to_owned(),
                    new: "hotovo \u{2713}".to_owned(),
                    expect: MatchExpectation::Exact(1),
                    exact_eol: false,
                },
            ],
        };

        let summary = apply_plan(
            &plan,
            &ApplyOptions {
                root: dir.0.clone(),
                dry_run: false,
                exact_eol: false,
            },
        )
        .unwrap();
        assert_eq!(summary.files_changed, 1);
        assert_eq!(summary.replacements, 2);
        assert_eq!(
            dir.read("notes.txt"),
            "\u{FEFF}p\u{0159}\u{00ED}klad\r\nhotovo \u{2713}\r\n".as_bytes()
        );
    }

    #[test]
    fn apply_plan_rejects_non_utf8_files() {
        let dir = TempDir::new("invalid_utf8");
        dir.write("bin.dat", &[0xff, 0xfe, 0x00, 0x61]);

        let plan = EditPlan {
            edits: vec![EditSpec {
                path: PathBuf::from("bin.dat"),
                old: "a".to_owned(),
                new: "b".to_owned(),
                expect: MatchExpectation::Exact(1),
                exact_eol: false,
            }],
        };

        let err = apply_plan(
            &plan,
            &ApplyOptions {
                root: dir.0.clone(),
                dry_run: false,
                exact_eol: false,
            },
        )
        .unwrap_err();
        assert!(err.contains("not valid UTF-8"));
        assert_eq!(dir.read("bin.dat"), vec![0xff, 0xfe, 0x00, 0x61]);
    }
}
