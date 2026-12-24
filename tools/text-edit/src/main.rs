use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use text_edit::{ApplyOptions, EditPlan, EditSpec, MatchExpectation, apply_plan, parse_plan};

const USAGE: &str = "\
Usage:
  cargo text-edit apply (<plan.toml> | -) [--root <dir>] [--dry-run] [--exact-eol]
      Apply a TOML batch of exact text replacements atomically across one or more UTF-8 files.
  cargo text-edit replace (--old <text> | --old-file <path>) (--new <text> | --new-file <path>)
                          [--all | --count <n>] [--exact-eol] [--dry-run] [--root <dir>] [--] <file>...
      Apply one exact text replacement to one or more UTF-8 files.

TOML plan format:
  exact_eol = false          # optional default (default: false; adapts LF patterns to CRLF files)

  [[edit]]
  path = \"src/example.rs\"
  old = '''
  exact block to match
  '''
  new = '''
  replacement block
  '''
  # optional per edit: all = true | count = 2, exact_eol = true";

fn usage_error(message: &str) -> ! {
    eprintln!("text-edit: {message}");
    std::process::exit(2);
}

fn runtime_error(message: &str) -> ! {
    eprintln!("text-edit: {message}");
    std::process::exit(1);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        println!("{USAGE}");
        std::process::exit(2);
    };

    match command.as_str() {
        "--help" | "-h" => {
            println!("{USAGE}");
        }
        "apply" => run_apply(args),
        "replace" => run_replace(args),
        other => usage_error(&format!("unknown subcommand `{other}` (try --help)")),
    }
}

fn run_apply(mut args: impl Iterator<Item = String>) {
    let mut plan_source = None;
    let mut root = None;
    let mut dry_run = false;
    let mut exact_eol = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return;
            }
            "--root" => root = Some(PathBuf::from(require_value(&mut args, "--root"))),
            "--dry-run" => dry_run = true,
            "--exact-eol" => exact_eol = true,
            value if value.starts_with('-') && value != "-" => {
                usage_error(&format!("unknown flag `{value}` (try --help)"));
            }
            value => {
                if plan_source.is_some() {
                    usage_error(&format!("unexpected argument `{value}`"));
                }
                plan_source = Some(value.to_owned());
            }
        }
    }

    let Some(plan_source) = plan_source else {
        usage_error("`apply` requires a plan file path or `-` for stdin");
    };

    let plan_text = if plan_source == "-" {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .unwrap_or_else(|err| runtime_error(&format!("failed to read stdin: {err}")));
        buf
    } else {
        fs::read_to_string(&plan_source)
            .unwrap_or_else(|err| runtime_error(&format!("failed to read {plan_source}: {err}")))
    };

    let plan = parse_plan(&plan_text).unwrap_or_else(|err| runtime_error(&err));
    execute(plan, root, dry_run, exact_eol);
}

fn run_replace(mut args: impl Iterator<Item = String>) {
    let mut old = None;
    let mut new = None;
    let mut all = false;
    let mut count = None;
    let mut exact_eol = false;
    let mut dry_run = false;
    let mut root = None;
    let mut files = Vec::new();
    let mut positional_only = false;

    while let Some(arg) = args.next() {
        if positional_only {
            files.push(PathBuf::from(arg));
            continue;
        }
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return;
            }
            "--" => positional_only = true,
            "--old" => {
                if old.is_some() {
                    usage_error("specify only one of --old or --old-file");
                }
                old = Some(require_value(&mut args, "--old"));
            }
            "--old-file" => {
                if old.is_some() {
                    usage_error("specify only one of --old or --old-file");
                }
                let path = require_value(&mut args, "--old-file");
                old = Some(read_utf8_arg_file(&path, "--old-file"));
            }
            "--new" => {
                if new.is_some() {
                    usage_error("specify only one of --new or --new-file");
                }
                new = Some(require_value(&mut args, "--new"));
            }
            "--new-file" => {
                if new.is_some() {
                    usage_error("specify only one of --new or --new-file");
                }
                let path = require_value(&mut args, "--new-file");
                new = Some(read_utf8_arg_file(&path, "--new-file"));
            }
            "--all" => all = true,
            "--count" => {
                let raw = require_value(&mut args, "--count");
                let parsed: usize = raw
                    .parse()
                    .ok()
                    .filter(|n| *n >= 1)
                    .unwrap_or_else(|| usage_error("--count must be a positive integer"));
                count = Some(parsed);
            }
            "--exact-eol" => exact_eol = true,
            "--dry-run" => dry_run = true,
            "--root" => root = Some(PathBuf::from(require_value(&mut args, "--root"))),
            flag if flag.starts_with('-') => {
                usage_error(&format!("unknown flag `{flag}` (try --help)"));
            }
            path => files.push(PathBuf::from(path)),
        }
    }

    let Some(old) = old else {
        usage_error("`replace` requires --old or --old-file");
    };
    if old.is_empty() {
        usage_error("`--old` must not be empty");
    }
    let Some(new) = new else {
        usage_error("`replace` requires --new or --new-file");
    };
    if all && count.is_some() {
        usage_error("--all and --count cannot both be set");
    }
    if files.is_empty() {
        usage_error("`replace` requires at least one target file");
    }

    let expect = if all {
        MatchExpectation::All
    } else {
        MatchExpectation::Exact(count.unwrap_or(1))
    };

    let edits = files
        .into_iter()
        .map(|path| EditSpec {
            path,
            old: old.clone(),
            new: new.clone(),
            expect,
            exact_eol,
        })
        .collect();

    execute(EditPlan { edits }, root, dry_run, exact_eol);
}

fn execute(plan: EditPlan, root: Option<PathBuf>, dry_run: bool, exact_eol: bool) {
    let root = root.unwrap_or_else(|| {
        std::env::current_dir()
            .unwrap_or_else(|err| runtime_error(&format!("cannot read current directory: {err}")))
    });
    let summary = apply_plan(
        &plan,
        &ApplyOptions {
            root,
            dry_run,
            exact_eol,
        },
    )
    .unwrap_or_else(|err| runtime_error(&err));

    let verb = if dry_run { "would update" } else { "updated" };
    println!(
        "text-edit: {verb} {} file(s) ({} unchanged, {} replacement(s) across {} edit(s))",
        summary.files_changed, summary.files_unchanged, summary.replacements, summary.edits_applied
    );
}

fn require_value(args: &mut impl Iterator<Item = String>, flag: &str) -> String {
    args.next()
        .unwrap_or_else(|| usage_error(&format!("{flag} requires a value")))
}

fn read_utf8_arg_file(path: &str, flag: &str) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|err| runtime_error(&format!("failed to read {flag} `{path}`: {err}")))
}
