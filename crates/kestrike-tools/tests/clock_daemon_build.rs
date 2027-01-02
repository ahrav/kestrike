#![cfg(target_os = "linux")]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::tools::clock_daemon_build::{
    AUDITED_SHA256, COMMIT, PATCH, PATCH_SHA256, SOURCE, TARGET, TREE,
};

use crate::chaos_receipt_replay::defaulted;
use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::{Tool, finished, signal, waited};
use crate::scratch_support::scratch_root;
use crate::stand_in::executable;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const README: &str = "crates/kestrike/clock-daemon/README.md";
const UNIT: &str = "crates/kestrike/clock-daemon/kestrike-clock.service";
const TABLE: &str = "crates/kestrike/src/storage/portable/clock_writer.rs";
const NO_ENTRY: &str =
    "clock-daemon-build: the executable's SHA-256 is no entry of the table: do not install it\n";

const GIT: &str = r#"#!/bin/bash
{
  printf 'git\t%s\t' "$(pwd -P)"
  printf '%s\x1f' "$@"
  printf '\n'
} >> "$STAND_IN_LOG"
for name in GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY; do
  if [ -n "${!name+set}" ]; then printf '%s\t%s\n' "$1" "$name" >> "$STAND_IN_LOG.redirected"; fi
done
if [ "$1" = "${STAND_IN_FAIL-}" ]; then
  echo "stand-in git: $1 fails" >&2
  exit 7
fi
if [ "$1" = "${STAND_IN_HANG-}" ]; then
  echo "$$" > "$STAND_IN_LOG.hung"
  exec /bin/sleep 120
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
if [ "${STAND_IN_FAIL-}" = cargo ]; then
  echo "stand-in cargo: the build fails" >&2
  exit 7
fi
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

    fn settled(&self, mut command: Command, log: &str, settings: &[(&str, &str)]) -> Command {
        let path = format!("{}/bin:/usr/bin:/bin", self.root.display());
        command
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

    fn command(&self, program: &str, log: &str, settings: &[(&str, &str)]) -> Command {
        let mut command = Command::new("/usr/bin/timeout");
        command.args(["-k", "5", "120", program]);
        self.settled(command, log, settings)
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

    fn readme(&self, dir: &str, log: &str, settings: &[(&str, &str)]) -> Ran {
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
        let mut command = self.command("/bin/bash", log, settings);
        command.arg("-c").arg(typed);
        self.ran(command, log)
    }

    /// `pre_start` runs the one `ExecStartPre=` line of the daemon's unit that holds `word`, as the service
    /// manager hands it to a shell, with the host's paths below the case's root, where the shell starts.
    fn pre_start(&self, word: &str) -> Ran {
        let text = fs::read_to_string(top().join(UNIT)).expect("the unit reads");
        let mut lines = (text.lines())
            .filter_map(|line| line.strip_prefix("ExecStartPre=+"))
            .filter(|line| line.contains(word));
        let line = lines.next().expect("the unit holds the line");
        assert_eq!(lines.next(), None, "one line of the unit holds {word}");
        let typed = (line.replace("$$", "$").replace("%%", "%"))
            .replace("/run/", "run/")
            .replace("/usr/sbin/", "bin/");
        let mut command = self.command("/bin/sh", "unit.log", &[]);
        command.arg("-c").arg(typed);
        self.ran(command, "unit.log")
    }

    fn named(&self, log: &str, dir: &str, patch: &Path) -> String {
        let dir = self.root.join(dir);
        log.replace(patch.to_str().expect("text"), "<patch>")
            .replace(dir.to_str().expect("text"), "<dir>")
    }
}

fn programs(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|line| !line.starts_with("env\t"))
        .map(|line| line.split('\t').next().expect("a program"))
        .collect()
}

#[test]
fn the_tool_and_the_readme_s_commands_start_the_same_programs() {
    let case = Case::new();
    let typed = case.readme("typed", "typed.log", &[]);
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
        (tool.code, tool.stdout, tool.stderr),
        (
            Some(1),
            format!("built {built} {}\n", executable.display()),
            format!("table {AUDITED_SHA256}\n{NO_ENTRY}")
        ),
        "the stand-in's executable has another digest than the table's"
    );

    let typed = case.named(&typed.log, "typed", &top().join(PATCH));
    let tool = case.named(&tool.log, "tool", &case.root.join("tool/patch"));
    assert_eq!(
        programs(&typed),
        ["git", "git", "git", "git", "git", "cargo"]
    );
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
fn the_tool_s_git_starts_without_the_variables_that_name_another_repository() {
    let case = Case::new();
    let elsewhere = case.root.join("elsewhere");
    let elsewhere = elsewhere.to_str().expect("text");
    let named = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
    ]
    .map(|name| (name, elsewhere));

    let typed = case.readme("typed", "typed.log", &named);
    assert_eq!((typed.code, typed.stderr.as_str()), (Some(0), ""));
    let passed = fs::read_to_string(case.root.join("typed.log.redirected")).unwrap_or_default();
    assert_eq!(
        passed.lines().count(),
        25,
        "control: a shell passes the five variables to each of its five starts of git: {passed}"
    );

    let tool = case.tool(&top(), "tool", "tool.log", &named);
    assert_eq!(tool.code, Some(1), "{}", tool.stderr);
    assert_eq!(
        programs(&tool.log),
        ["git", "git", "git", "git", "git", "cargo"]
    );
    assert_eq!(
        fs::read_to_string(case.root.join("tool.log.redirected")).map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound),
        "the stand-in writes a line for each variable a start of git holds"
    );
}

#[test]
fn a_sigterm_while_a_step_runs_ends_that_step_and_the_tool_exits_1_with_the_signal_named() {
    let case = Case::new();
    let hang = [("STAND_IN_HANG", "fetch")];
    let mut command = case.settled(Command::new(BINARY), "hung.log", &hang);
    command
        .arg(top())
        .arg("clock-daemon-build")
        .arg("hung")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    defaulted(&mut command, &[libc::SIGTERM]);
    let tool = Tool::from(command.spawn().expect("the tool starts"));
    let hung = case.root.join("hung.log.hung");
    let step = || {
        let text = fs::read_to_string(&hung).ok()?;
        text.strip_suffix('\n')?.parse::<u32>().ok()
    };
    assert!(waited(|| step().is_some()), "the stand-in's fetch starts");
    let step = step().expect("the stand-in's process id");
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    let lives = Path::new("/proc")
        .join(step.to_string())
        .try_exists()
        .expect("the process directory answers");
    if lives {
        signal(step, libc::SIGKILL);
    }
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str(), lives),
        (
            Some(1),
            "",
            "clock-daemon-build: git fetch was interrupted by signal 15\n",
            false
        )
    );
}

#[test]
fn another_tree_a_failed_step_another_patch_a_taken_name_and_a_name_with_a_blank_each_end_1_and_start_nothing_more()
 {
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

    for (before, word) in ["init", "fetch", "checkout", "rev-parse", "apply"]
        .into_iter()
        .enumerate()
    {
        let log = format!("failed-{word}.log");
        let fail = [("STAND_IN_FAIL", word)];
        let failed = case.tool(&top(), &format!("failed-{word}"), &log, &fail);
        assert_eq!(
            (failed.code, failed.stdout.as_str(), failed.stderr),
            (
                Some(1),
                "",
                format!("stand-in git: {word} fails\nclock-daemon-build: git {word} exited 7\n")
            )
        );
        assert_eq!(failed.log.lines().count(), before + 1, "{}", failed.log);
    }

    let fail = [("STAND_IN_FAIL", "cargo")];
    let failed = case.tool(&top(), "failed-cargo", "failed-cargo.log", &fail);
    assert_eq!(
        (failed.code, failed.stdout.as_str(), failed.stderr.as_str()),
        (
            Some(1),
            "",
            "stand-in cargo: the build fails\nclock-daemon-build: cargo build exited 7\n"
        )
    );
    assert_eq!(
        programs(&failed.log),
        ["git", "git", "git", "git", "git", "cargo"]
    );

    let blank = case.tool(&top(), "a name", "blank.log", &[]);
    assert_eq!((blank.code, blank.stdout.as_str()), (Some(1), ""));
    assert!(
        blank.stderr.contains("holds white space"),
        "{}",
        blank.stderr
    );
    assert_eq!(blank.log, "");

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
fn the_daemon_s_unit_withdraws_a_record_and_an_empty_directory_and_keeps_a_directory_that_holds_a_file()
 {
    let case = Case::new();
    fs::create_dir(case.root.join("run")).expect("the directory is made");
    let record = case.root.join("run/kestrike-clock-writer");
    let withdrawn = || {
        (
            case.pre_start("kestrike-clock-writer").code,
            record.exists(),
        )
    };
    assert_eq!(withdrawn(), (Some(0), false), "no record stands");
    fs::write(&record, "a record").expect("the record is written");
    assert_eq!(withdrawn(), (Some(0), false), "a record stands");
    fs::create_dir(&record).expect("the directory is made");
    assert_eq!(withdrawn(), (Some(0), false), "an empty directory stands");

    fs::create_dir(&record).expect("the directory is made");
    fs::write(record.join("another"), "kept").expect("the file is written");
    assert_eq!(withdrawn(), (Some(1), true));
    assert_eq!(
        fs::read_to_string(record.join("another")).expect("the file stands"),
        "kept"
    );
}

/// The stand-in of chronyd prints the file `took`.
#[test]
fn the_daemon_s_unit_starts_beside_a_chronyd_of_50_ppm_with_no_refclock() {
    let case = Case::new();
    let at = |name: &str| case.root.join(name);
    executable(
        &at("bin/chronyd"),
        "#!/bin/sh\n[ \"$*\" = -p ] && cat took\n",
    );
    let admitted = |text: &str| {
        fs::write(at("took"), text).expect("the file is written");
        case.pre_start("chronyd -p").code == Some(0)
    };
    let took = "driftfile /var/lib/chrony/drift\nmaxclockerror 1\nmaxclockerror 50\n";
    assert!(admitted(took), "control: the last line counts");
    for more in [
        "maxclockerror 1",
        "refclock PHC /dev/ptp0",
        "refclock SOCK /run/chrony/card.sock",
        "RefClock SHM 0",
    ] {
        assert!(!admitted(&format!("{took}{more}\n")), "{more}");
    }
    assert!(!admitted(""), "chronyd prints nothing");

    // The one search for a refclock line fails as grep does on an error, and prints nothing.
    executable(
        &at("bin/grep"),
        "#!/bin/sh\ncase $* in *refclock*) exit 2 ;; esac\nexec /usr/bin/grep \"$@\"\n",
    );
    assert!(!admitted(took), "the search failed");
    executable(&at("bin/grep"), "#!/bin/sh\nexec /usr/bin/grep \"$@\"\n");
    assert!(admitted(took), "control: the search ends");

    fs::remove_file(at("took")).expect("the file is removed");
    assert_ne!(case.pre_start("chronyd -p").code, Some(0), "chronyd failed");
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
