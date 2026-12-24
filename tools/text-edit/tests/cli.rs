use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "foxy_text_edit_cli_{label}_{}_{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let full = self.0.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full, content.as_bytes()).unwrap();
        full
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_cli(args: &[&str], stdin_data: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_text-edit"));
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(data) = stdin_data {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(data.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}

#[test]
fn apply_reads_plan_from_stdin_and_respects_dry_run() {
    let fx = Fixture::new("stdin_dry_run");
    fx.write("a.rs", "fn old() {}\r\n");
    fx.write("b.rs", "let x = 1;\nlet y = 2;\n");

    let plan = r#"
[[edit]]
path = "a.rs"
old = "fn old() {}"
new = "fn new() {}"

[[edit]]
path = "b.rs"
old = '''
let x = 1;
let y = 2;
'''
new = '''
let x = 10;
let y = 20;
'''
"#;

    let root = fx.0.to_str().unwrap();
    let dry = run_cli(&["apply", "-", "--root", root, "--dry-run"], Some(plan));
    assert!(
        dry.status.success(),
        "{:?}",
        String::from_utf8_lossy(&dry.stderr)
    );
    assert!(String::from_utf8_lossy(&dry.stdout).contains("would update 2 file(s)"));
    assert_eq!(fx.read("a.rs"), "fn old() {}\r\n");

    let applied = run_cli(&["apply", "-", "--root", root], Some(plan));
    assert!(
        applied.status.success(),
        "{:?}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert!(String::from_utf8_lossy(&applied.stdout).contains("updated 2 file(s)"));
    assert_eq!(fx.read("a.rs"), "fn new() {}\r\n");
    assert_eq!(fx.read("b.rs"), "let x = 10;\nlet y = 20;\n");
}

#[test]
fn replace_subcommand_supports_file_arguments_and_all_flag() {
    let fx = Fixture::new("replace_files");
    fx.write("one.txt", "alpha\nbeta\nalpha\n");
    fx.write("two.txt", "alpha\n");
    let old_file = fx.write("old.txt", "alpha");
    let new_file = fx.write("new.txt", "omega");

    let root = fx.0.to_str().unwrap();
    let output = run_cli(
        &[
            "replace",
            "--old-file",
            old_file.to_str().unwrap(),
            "--new-file",
            new_file.to_str().unwrap(),
            "--all",
            "--root",
            root,
            "one.txt",
            "two.txt",
        ],
        None,
    );
    assert!(
        output.status.success(),
        "{:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fx.read("one.txt"), "omega\nbeta\nomega\n");
    assert_eq!(fx.read("two.txt"), "omega\n");
}

#[test]
fn apply_exits_nonzero_and_leaves_files_unchanged_on_mismatch() {
    let fx = Fixture::new("atomic_cli");
    fx.write("a.txt", "keep me\n");
    fx.write("b.txt", "nope\n");
    let plan = fx.write(
        "plan.toml",
        "[[edit]]\npath = 'a.txt'\nold = 'keep me'\nnew = 'changed'\n\n[[edit]]\npath = 'b.txt'\nold = 'absent'\nnew = 'x'\n",
    );

    let output = run_cli(
        &[
            "apply",
            plan.to_str().unwrap(),
            "--root",
            fx.0.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("pattern not found"));
    assert_eq!(fx.read("a.txt"), "keep me\n");
}
