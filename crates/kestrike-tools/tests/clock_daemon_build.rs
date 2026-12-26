#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::tools::clock_daemon_build::{
    AUDITED_SHA256, COMMIT, PATCH, PATCH_SHA256, SOURCE, TARGET, TREE,
};

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;
use crate::stand_in::executable;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const README: &str = "crates/kestrike/clock-daemon/README.md";
const TABLE: &str = "crates/kestrike/src/storage/portable/clock_writer.rs";
const NO_ENTRY: &str =
    "clock-daemon-build: the executable's SHA-256 is no entry of the table: do not install it\n";

const GIT: &str = r#"#!/bin/bash
{
  printf 'git\t%s\t' "$(pwd -P)"
  printf '%s\x1f' "$@"
  printf '\n'
} >> "$STAND_IN_LOG"
if [ "$1" = "${STAND_IN_FAIL-}" ]; then
  echo "stand-in git: $1 fails" >&2
  exit 7
fi
case "$1" in
  init) mkdir -- "$3" ;;
  rev-parse) printf '%s\n' "$STAND_IN_TREE" ;;
esac
"#;

const CARGO: &str = r#"#!/bin/bash
{
  printf 'cargo\t%s\t' "$(pwd -P)"
  printf '%s\x1f' "$@"
  printf '\n'
  for name in RUSTUP_HOME PATH CARGO_HOME CARGO_INCREMENTAL CARGO_TARGET_DIR \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER RUSTFLAGS; do
    printf 'env\t%s=%s\n' "$name" "${!name-}"
  done
} >> "$STAND_IN_LOG"
while [ "$#" -gt 0 ]; do
  if [ "$1" = --target ]; then target=$2; fi
  shift
done
mkdir -p -- "$CARGO_TARGET_DIR/$target/release"
printf 'a stand-in for the clock daemon\n' > "$CARGO_TARGET_DIR/$target/release/clockbound"
"#;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

struct Case {
    scratch: Scratch,
    root: PathBuf,
}

struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    log: String,
}

impl Case {
    fn new() -> Self {
        let scratch = Scratch::within(scratch_root(), "clock-daemon-build");
        let root = scratch.0.canonicalize().expect("the scratch resolves");
        for name in ["bin", "home"] {
            fs::create_dir(root.join(name)).expect("a directory of the case is made");
        }
        executable(&root.join("bin/git"), GIT);
        executable(&root.join("bin/cargo"), CARGO);
        Self { scratch, root }
    }

    fn command(&self, program: &str, log: &str, settings: &[(&str, &str)]) -> Command {
        let path = format!("{}/bin:/usr/bin:/bin", self.root.display());
        let mut command = Command::new("/usr/bin/timeout");
        command
            .args(["-k", "5", "120", program])
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.root.join("home"))
            .env("STAND_IN_LOG", self.root.join(log))
            .env("STAND_IN_TREE", TREE)
            .envs(settings.iter().copied())
            .current_dir(&self.root)
            .stdin(Stdio::null());
        command
    }

    fn ran(&self, mut command: Command, log: &str) -> Ran {
        let output = command.output().expect("the run starts and ends");
        Ran {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            log: fs::read_to_string(self.root.join(log)).unwrap_or_default(),
        }
    }

    fn tool(&self, top: &Path, dir: &str, log: &str, settings: &[(&str, &str)]) -> Ran {
        let mut command = self.command(BINARY, log, settings);
        command.arg(top).arg("clock-daemon-build").arg(dir);
        self.ran(command, log)
    }

    fn readme(&self, dir: &str, log: &str) -> Ran {
        let text = fs::read_to_string(top().join(README)).expect("the readme reads");
        let section = text
            .split_once("\n## The build\n")
            .expect("the readme holds the section")
            .1;
        let block = section
            .split_once("```sh\n")
            .and_then(|(_, rest)| rest.split_once("\n```"))
            .expect("the section holds its commands")
            .0;
        let patch = top().join(PATCH);
        let typed = block
            .replace("<patch>", patch.to_str().expect("the patch's path is text"))
            .replace("<dir>", dir);
        assert!(!typed.contains('<'), "every placeholder is given: {typed}");
        let mut command = self.command("/bin/bash", log, &[]);
        command.arg("-c").arg(typed);
        self.ran(command, log)
    }

    fn named(&self, log: &str, dir: &str, patch: &Path) -> String {
        let dir = self.root.join(dir);
        log.replace(patch.to_str().expect("text"), "<patch>")
            .replace(dir.to_str().expect("text"), "<dir>")
    }
}

#[test]
fn the_tool_and_the_readme_s_commands_start_the_same_programs() {
    let case = Case::new();
    let typed = case.readme("typed", "typed.log");
    assert_eq!((typed.code, typed.stderr.as_str()), (Some(0), ""));
    let built = typed
        .stdout
        .split_whitespace()
        .next()
        .expect("the readme's last command prints the digest")
        .to_owned();

    let tool = case.tool(&top(), "tool", "tool.log", &[]);
    let executable = case
        .root
        .join(format!("tool/target/{TARGET}/release/clockbound"));
    assert_eq!(
        (tool.code, tool.stdout, tool.stderr.as_str()),
        (
            Some(1),
            format!(
                "built {built} {}\ntable {AUDITED_SHA256}\n",
                executable.display()
            ),
            NO_ENTRY
        ),
        "the stand-in's executable has another digest than the table's"
    );

    let typed = case.named(&typed.log, "typed", &top().join(PATCH));
    let tool = case.named(&tool.log, "tool", &case.root.join("tool/patch"));
    let starts: Vec<&str> = typed
        .lines()
        .filter(|line| !line.starts_with("env\t"))
        .map(|line| line.split('\t').next().expect("a program"))
        .collect();
    assert_eq!(starts, ["git", "git", "git", "git", "git", "cargo"]);
    for word in [
        SOURCE,
        COMMIT,
        TARGET,
        "RUSTFLAGS=--remap-path-prefix=<dir>/src=/clock-bound",
    ] {
        assert!(typed.contains(word), "{word} in {typed}");
    }
    assert_eq!(tool, typed);
    assert_eq!(
        fs::read(case.root.join("tool/patch")).expect("the tool's copy of the patch reads"),
        fs::read(top().join(PATCH)).expect("the patch reads")
    );
    drop(case.scratch);
}

#[test]
fn another_tree_a_failed_step_another_patch_and_a_taken_name_each_end_1_and_start_nothing_more() {
    let case = Case::new();
    let other = "0000000000000000000000000000000000000000";
    let tree = case.tool(&top(), "tree", "tree.log", &[("STAND_IN_TREE", other)]);
    assert_eq!((tree.code, tree.stdout.as_str()), (Some(1), ""));
    assert!(
        tree.stderr.contains("another source tree") && tree.stderr.contains(other),
        "{}",
        tree.stderr
    );
    assert_eq!(tree.log.lines().count(), 4, "{}", tree.log);

    let failed = case.tool(
        &top(),
        "failed",
        "failed.log",
        &[("STAND_IN_FAIL", "fetch")],
    );
    assert_eq!(
        (failed.code, failed.stdout.as_str(), failed.stderr.as_str()),
        (
            Some(1),
            "",
            "stand-in git: fetch fails\nclock-daemon-build: git fetch exited 7\n"
        )
    );
    assert_eq!(failed.log.lines().count(), 2, "{}", failed.log);

    let changed = case.root.join("changed");
    let patch = changed.join(PATCH);
    fs::create_dir_all(patch.parent().expect("a directory")).expect("the directory is made");
    let mut bytes = fs::read(top().join(PATCH)).expect("the patch reads");
    bytes.push(b'\n');
    fs::write(&patch, bytes).expect("the changed patch is written");
    let patched = case.tool(&changed, "patched", "patched.log", &[]);
    assert_eq!((patched.code, patched.stdout.as_str()), (Some(1), ""));
    assert!(
        patched
            .stderr
            .contains(&format!("and the build takes {PATCH_SHA256}")),
        "{}",
        patched.stderr
    );
    assert_eq!(patched.log, "");
    assert!(!case.root.join("patched").exists());

    fs::write(case.root.join("taken"), "kept").expect("the entry is written");
    let taken = case.tool(&top(), "taken", "taken.log", &[]);
    assert_eq!((taken.code, taken.stdout.as_str()), (Some(1), ""));
    assert!(taken.stderr.contains("is not made"), "{}", taken.stderr);
    assert_eq!(taken.log, "");
    assert_eq!(
        fs::read_to_string(case.root.join("taken")).expect("the entry reads"),
        "kept"
    );
}

#[test]
fn the_audited_digest_and_the_commit_stand_in_one_entry_of_the_reader_s_table() {
    let text = fs::read_to_string(top().join(TABLE)).expect("the table's source reads");
    let table = text
        .split_once("pub const AUDITED_WRITERS: &[AuditedWriter] = &[")
        .and_then(|(_, rest)| rest.split_once("}];"))
        .expect("the source holds the table")
        .0;
    let entry = table
        .split("AuditedWriter {")
        .find(|entry| entry.contains(&format!("sha256: \"{AUDITED_SHA256}\"")))
        .expect("the table holds the audited digest");
    assert!(entry.contains(&format!("commit: \"{COMMIT}\"")), "{entry}");
}
