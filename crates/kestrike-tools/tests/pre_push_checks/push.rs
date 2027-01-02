//! The fixture of the cases that start the tool: the scratch repository of the hook's self-test, a stand-in
//! `check-runner` first on `PATH`, and a push that starts the built binary as `pre-push-checks origin url` with
//! one ref line per pair of commits on standard input.
//!
//! The stand-in is a POSIX `sh` program named `check-runner`, which the fixture's launcher stub starts
//! on a check's script. A script
//! missing in the working directory exits 2. A script that holds a line
//! `# exit N` exits `N` and logs nothing. Any other script appends `NAME ARGUMENT...` to the file
//! `STUB_LOG` names, `NAME` being the script's file name, and exits with the value of `STUB_<NAME>`,
//! the name upper-cased
//! without `.py` and with each `-` as `_`, or 0. A script that holds the line `# hang` first starts a
//! child that writes its process id to `STUB_LOG.child` and sleeps, writes its own process id to
//! `STUB_LOG.leader`, and waits for the child; one that holds `# linger` starts the same child, writing
//! its child’s PID to `STUB_LOG.lingering`, and exits 0 after the write. A script that holds `# env` writes its environment to
//! `STUB_LOG.env`, the output of `holds_lock` to `STUB_LOG.fds`, its working directory and that
//! directory's mode to `STUB_LOG.where`, and `error output of NAME` to standard error. A `# hang` script
//! sends its own two output streams and its child's to `/dev/null` first. A script that holds `# deaf`
//! ignores SIGINT, SIGTERM, SIGHUP and SIGQUIT and then hangs as `# hang` does; one that holds
//! `# release` hangs, then exits 0 once `STUB_LOG.release` stands or 60 seconds pass; one that holds
//! `# locked` makes the directory `locked` in its working directory, holding the empty file `kept`, with
//! mode 0500. A script that holds `# argv` also appends the count of its arguments and each argument on
//! a line of its own to `STUB_LOG.argv`.
//!
//! A stand-in `cargo`, first on `PATH` beside it, appends `cargo ARGUMENT...` to the file `STUB_LOG`
//! names, `CARGO_TARGET_DIR` to `STUB_LOG.target` and `KESTRIKE_TOOLS_IMAGE` to `STUB_LOG.image`
//! (`unset` for either absent variable), the values of `CARGO_BUILD_BUILD_DIR`
//! and `CARGO_CACHE_RUSTC_INFO` with the state of its working directory's `Cargo.lock` (`absent`,
//! `checkout` for the bytes of the lock under `STUB_TOP`, the checkout's top, or `own`) to
//! `STUB_LOG.build`, the count of its arguments and each argument on a line of its own to
//! `STUB_LOG.args`, its dev profile and capture settings to `STUB_LOG.profile`,
//! its physical working directory to `STUB_LOG.cwd`, and its process id to
//! `STUB_LOG.leaders`, and exits with the value of `STUB_CARGO`, or 0. Started as the judges' row, it
//! first appends the process state that `/proc` gives for the first process id of `STUB_LOG.leaders`
//! to `STUB_LOG.first`, or `gone` where `/proc` holds no such process. With `STUB_LEAVE_AT` set to a
//! number, only the stand-in that writes the line of that number to `STUB_LOG.leaders` acts on
//! `STUB_LEAVE`. For the word `thread` of `STUB_LEAVE` it starts the program `role` in the directory
//! `STUB_THREAD` names and waits until `/proc` gives that process the state of a zombie or 1000 sleeps
//! of 0.01 seconds pass.
//!
//! A second directory of the fixture follows the stand-ins' directory on `PATH`. Its `check-runner` appends its
//! arguments to `STUB_LOG.unguarded` and exits 126. Unless the thread is already panicking,
//! [`Fixture::drop`] panics if it finds an entry at that name.
//!
//! The hook starts its own image for the receipt admission at a tip that holds [`ADMISSION`], and the
//! hook's output records the admission. [`Run::admitted`] checks the hook's announcement, the crash
//! document the image writes for the fixture's tree and the hook's failure line.
//!
//! [`records`] and [`cases`] supply the contents of the record file and of the cases' text file for
//! `tests/agent_hooks.rs`.
//! [`hunks`] returns the worktree and staged text of both files.
//! [`split_hunks`] sets up those [`Hunks`] in a repository, adds an untracked file, and sets
//! two index flags. [`index_and_worktree`] returns a [`State`], each part's name mapped to its bytes:
//! `HEAD`, the index and its flags, the staged and the unstaged diff, the status, the stashes, the
//! refs, and through [`entries`] each entry beneath the worktree root. [`changed`] returns the names of the parts
//! that differ between two states.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::chaos_checks::{CONTROLS, JUDGES};

pub const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
pub const ZERO: &str = "0000000000000000000000000000000000000000";

/// The stub every check script of the fixtures holds: one line of plain words, which is no marker line
/// of the stand-in.
pub const STUB: &str = "A check script of the fixtures, which the stand-in logs by its name.\n";

/// The file of the receipt verifier's argument rules. A tip that holds it runs the receipt admission,
/// and the admission of a tip whose file holds `--base` between double quotes takes a base.
pub const ADMISSION: &str = "crates/kestrike-tools/src/tools/verify_receipts.rs";

/// [`Fixture::admitting`] commits this text at [`ADMISSION`]. The hook announces the admission of a
/// tip that holds it as [`ADMIT`] alone.
pub const ARGUMENTS: &str = "// The receipt verifier's argument rules.\n";

/// The receipt admission's command, as the hook announces it and lists it among a push's failures.
pub const ADMIT: &str = "bash scripts/tool.sh verify-receipts admit";

/// The contract check's stand-in script, which [`LAUNCHER_STUB`] starts through `check-runner`. A tip that
/// holds it as [`STUB`] logs the check's line, and any change under `chaos/` selects the check.
pub const VALIDATOR: &str = "chaos/tools/chaos-validate-contract";

/// The `scripts/tool.sh` of [`Fixture::checking`]: the stand-in `check-runner` on the file of
/// `chaos/tools/` that its first argument names, with its other arguments.
pub const LAUNCHER_STUB: &str = "name=$1\nshift\nexec check-runner \"chaos/tools/$name\" \"$@\"\n";

/// The changed files that select both checks at a tip that holds [`VALIDATOR`] and [`JUDGES`]: the
/// first selects the contract check and the second the judges' cases.
pub const SELECTED: [(&str, &str); 2] = [("chaos/notes.md", "n\n"), (CONTROLS, "edited\n")];

/// The Verus source that [`VERUS_DECLARATION`] declares and [`verus_inventory`] digests.
pub const VERUS_SOURCE: &str = "crates/v.rs";
pub const VERUS_INVENTORY: &str = "verification/verus/inventory.json";

/// The package root of the fixture's Verus tree. [`verus_inventory`] hashes only [`VERUS_SOURCE`], so a
/// commit that rewrites the root as a comment line changes one path under `verification/verus/` and
/// keeps every digest the inventory holds.
pub const VERUS_PACKAGE: &str = "verification/verus/src/lib.rs";

/// The smallest declaration the Verus reconciliation accepts, naming [`VERUS_SOURCE`] as its one
/// production source.
pub const VERUS_DECLARATION: &str = r#"{"verus": {"install": "i", "version": "v", "commit": "c", "toolchain": "t", "platform": "p", "z3": "z"}, "command": ["verus", "--no-cheating", "src/lib.rs"], "verified": 1, "sources": ["crates/v.rs"], "tests": {}}"#;

pub fn verus_inventory(source: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(source)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        r#"{{"sources": {{"{VERUS_SOURCE}": "{digest}"}}, "rows": [{{"item": "v", "class": "excluded", "source": "{VERUS_SOURCE}"}}]}}"#
    )
}

/// A links registry the check accepts: it enrolls `tla/Lifecycle.tla`, whose one action `A` has a row
/// with one anchor in `crates/cited.rs`.
pub const LINKS_REGISTRY: &str = r#"{"models": [{"path": "tla/Lifecycle.tla", "kinds": ["action"]}], "rows": [{"model": "tla/Lifecycle.tla", "kind": "action", "name": "A", "note": "n", "anchors": [{"path": "crates/cited.rs", "quote": "fn a("}]}]}"#;

/// The longest wait for a file a stand-in writes and for a stopped process group to end.
pub const LIMIT: Duration = Duration::from_secs(10);

/// The longest run of the tool in a case.
pub const RUN_LIMIT: Duration = Duration::from_secs(120);

#[cfg(target_os = "linux")]
pub const ROW_LOCK: &str = "target/tools/pre-push.lock";

/// After a locked row's announcement the tool prints a line holding `ABOVE` for each toolchain file in
/// an ancestor directory of the row's worktree, and one holding `DIFFERS` for each toolchain file of the
/// working copy that differs from the tip's.
pub const ABOVE: &str =
    "stands above the tip's worktree, where the row's Cargo and rustup look for configuration";
pub const DIFFERS: &str = "differs from the tip's; the row's build reads the working copy's configuration beside the tip's";

/// `masked` replaces the ASCII digits in any line-ending `: <digits> s` with `N`.
pub fn masked(stderr: &str) -> String {
    stderr
        .split_inclusive('\n')
        .map(|line| {
            let body = line.strip_suffix('\n').unwrap_or(line);
            let counted = body
                .strip_suffix(" s")
                .and_then(|rest| rest.rsplit_once(": "))
                .filter(|(_, count)| {
                    !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit())
                });
            match counted {
                Some((head, _)) => format!("{head}: N s{}", &line[body.len()..]),
                None => line.to_owned(),
            }
        })
        .collect()
}

pub fn last_announced(stderr: &str, announced: &str) -> bool {
    let mut kept = stderr;
    while let Some(body) = kept.strip_suffix('\n') {
        let start = body.rfind('\n').map_or(0, |at| at + 1);
        if ![ABOVE, DIFFERS]
            .iter()
            .any(|words| body[start..].contains(words))
        {
            break;
        }
        kept = &kept[..start];
    }
    kept.ends_with(announced)
}

/// The stand-in creates `STUB_LOG.reached` to mark the point where the case can signal the tool, and
/// polls for `STUB_LOG.signalled` with at most 3000 sleeps of 0.01 seconds each. If the final check
/// finds the marker absent, the stand-in appends a diagnostic to `STUB_LOG.unsent`. The case sends the
/// signal.
pub fn signal_tool() -> &'static str {
    r#": > "$STUB_LOG.reached"; n=0; while [ ! -e "$STUB_LOG.signalled" ] && [ "$n" -lt 3000 ]; do : > "$STUB_LOG.waiting"; sleep 0.01; n=$((n + 1)); done; if [ ! -e "$STUB_LOG.signalled" ]; then printf 'the case sent no signal while the stand-in waited\n' >> "$STUB_LOG.unsent"; fi"#
}

pub const HOLDS_LOCK: &str = r#"holds_lock() {
  for d in /proc/$$/fd/*; do
    case "$(readlink "$d" 2>/dev/null)" in */pre-push.lock) echo yes; return;; esac
  done
  echo no
}
"#;

const LOCK: &str = "# the checkout's lock\nversion = 4\n";

/// The `check-runner` of the fixture's second `PATH` directory, which a search reaches where the first holds
/// no `check-runner` it can start. It appends its arguments to `STUB_LOG.unguarded` and exits 126.
const GUARD: &str = "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$STUB_LOG.unguarded\"\nexit 126\n";

const RUNNER: &str = r#"script=$1
shift
if [ ! -f "$script" ]; then
  printf "check-runner: the script '%s' is absent\n" "$script" >&2
  exit 2
fi
fixed=$(sed -n 's/^# exit \([0-9][0-9]*\)$/\1/p' "$script" | head -n 1)
if [ -n "$fixed" ]; then exit "$fixed"; fi
name=${script##*/}
line=$name
for arg; do line="$line $arg"; done
printf '%s\n' "$line" >> "$STUB_LOG"
if grep -qx '# argv' "$script"; then printf '%s\n' "$#" "$@" >> "$STUB_LOG.argv"; fi
child() {
  sh -c 'printf "%s\n" "$$" > "$1.tmp" && mv "$1.tmp" "$1" && exec sleep 600' sh "$1" > /dev/null 2>&1 < /dev/null &
}
hang() {
  exec > /dev/null 2>&1
  child "$STUB_LOG.child"
  printf '%s\n' "$$" > "$STUB_LOG.leader.tmp" && mv "$STUB_LOG.leader.tmp" "$STUB_LOG.leader"
}
if grep -qx '# locked' "$script"; then mkdir locked && : > locked/kept && chmod 500 locked; fi
if grep -qx '# linger' "$script"; then
  sleep 600 </dev/null >/dev/null 2>&1 &
  printf '%s\n' "$!" >> "$STUB_LOG.lingering"
  exit 0
fi
if grep -qx '# deaf' "$script"; then trap '' INT TERM HUP QUIT; hang; wait; fi
if grep -qx '# hang' "$script"; then hang; wait; fi
if grep -qx '# release' "$script"; then
  hang
  n=0
  while [ ! -e "$STUB_LOG.release" ] && [ "$n" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done
  exit 0
fi
if grep -qx '# env' "$script"; then
  holds_lock > "$STUB_LOG.fds"
  env > "$STUB_LOG.env"
  pwd > "$STUB_LOG.where"
  ls -ld . | cut -c1-10 >> "$STUB_LOG.where"
  printf 'error output of %s\n' "$name" >&2
fi
var=$(printf '%s' "${name%.py}" | tr 'abcdefghijklmnopqrstuvwxyz-' 'ABCDEFGHIJKLMNOPQRSTUVWXYZ_')
eval "code=\${STUB_$var:-0}"
exit "$code"
"#;

pub const CASE_PASSED: &str = r#"printf 'running 1 test\ntest chaos_case ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n'"#;

const CARGO: &str = r#"released() {
  n=0
  while [ ! -e "$STUB_LOG.release" ] && [ "$n" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done
}
if [ "${1-}" = --outside ]; then
  printf '%s %s\n' "$$" "$(holds_lock)" > "$STUB_LOG.outside.tmp" && mv "$STUB_LOG.outside.tmp" "$STUB_LOG.outside"
  released
  exit 0
fi
line=cargo
for arg; do line="$line $arg"; done
printf '%s\n' "$line" >> "$STUB_LOG"
printf '%s\n' "${CARGO_TARGET_DIR-unset}" >> "$STUB_LOG.target"
printf '%s %s %s %s\n' "$CARGO_PROFILE_DEV_OPT_LEVEL" "$CARGO_PROFILE_DEV_DEBUG" "$CARGO_TERM_QUIET" "${RUST_TEST_NOCAPTURE-unset}" >> "$STUB_LOG.profile"
printf '%s\n' "${KESTRIKE_TOOLS_IMAGE-unset}" >> "$STUB_LOG.image"
if [ ! -e Cargo.lock ]; then lock=absent
elif cmp -s Cargo.lock "$STUB_TOP/Cargo.lock"; then lock=checkout
else lock=own; fi
printf '%s %s %s\n' "${CARGO_BUILD_BUILD_DIR-unset}" "${CARGO_CACHE_RUSTC_INFO-unset}" "$lock" >> "$STUB_LOG.build"
printf '%s\n' "$#" "$@" >> "$STUB_LOG.args"
pwd -P >> "$STUB_LOG.cwd"
holds_lock >> "$STUB_LOG.lock"
printf '%s\n' "$$" >> "$STUB_LOG.leaders"
if [ -n "${STUB_LEAVE_AT-}" ] && [ "$(wc -l < "$STUB_LOG.leaders")" -ne "$STUB_LEAVE_AT" ]; then STUB_LEAVE=; fi
if [ -n "${STUB_RELOCK-}" ]; then printf '# relocked\n' >> Cargo.lock && cat Cargo.lock > "$STUB_LOG.relocked"; fi
for leave in ${STUB_LEAVE-}; do
  case "$leave" in
    group) ( released ) > /dev/null 2>&1 < /dev/null & ;;
    thread)
      "$STUB_THREAD/role" > /dev/null 2>&1 < /dev/null &
      n=0
      while [ "$n" -lt 1000 ]; do
        case "$(cut -d' ' -f3 "/proc/$!/stat" 2>/dev/null)" in Z) break ;; esac
        sleep 0.01; n=$((n + 1))
      done ;;
    orphan)
      ( sh -c 'printf "%s\n" "$$" > "$1.left.tmp" && mv "$1.left.tmp" "$1.left"; n=0; while [ ! -e "$1.release" ] && [ "$n" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done' sh "$STUB_LOG" > /dev/null 2>&1 < /dev/null & )
      n=0
      while [ ! -e "$STUB_LOG.left" ] && [ "$n" -lt 1000 ]; do sleep 0.01; n=$((n + 1)); done
      continue ;;
    ended)
      rm -f "$STUB_LOG.orphaned"
      ( sh -c 'printf "%s\n" "$$" > "$1.left.tmp" && mv "$1.left.tmp" "$1.left"; n=0; while [ ! -e "$1.orphaned" ] && [ "$n" -lt 1000 ]; do sleep 0.01; n=$((n + 1)); done' sh "$STUB_LOG" > /dev/null 2>&1 < /dev/null & )
      : > "$STUB_LOG.orphaned"
      n=0
      while [ "$n" -lt 1000 ]; do
        pid=$(cat "$STUB_LOG.left" 2>/dev/null) && case "$(cut -d' ' -f3 "/proc/$pid/stat" 2>/dev/null)" in Z) break ;; esac
        sleep 0.01; n=$((n + 1))
      done
      continue ;;
    session)
      setsid "$0" --outside > /dev/null 2>&1 < /dev/null &
      n=0
      while [ ! -e "$STUB_LOG.outside" ] && [ "$n" -lt 1000 ]; do sleep 0.01; n=$((n + 1)); done
      [ -e "$STUB_LOG.outside" ] || exit 97
      continue ;;
  esac
  printf '%s\n' "$!" > "$STUB_LOG.left.tmp" && mv "$STUB_LOG.left.tmp" "$STUB_LOG.left"
done
if [ -n "${STUB_BUILT-}" ]; then
  own=$(git rev-parse HEAD)
  printf '%s\n' "$own" > "$STUB_BUILT"
  : > "$STUB_LOG.unit.$$"
  n=0
  while [ "$(ls "$STUB_LOG".unit.* 2>/dev/null | wc -l)" -lt 2 ] && [ ! -e "$STUB_LOG.release" ] && [ "$n" -lt 3000 ]; do sleep 0.01; n=$((n + 1)); done
  printf '%s %s\n' "$own" "$(cat "$STUB_BUILT")" >> "$STUB_LOG.units"
fi
if [ -f row-output ]; then n=0; while [ "$n" -lt "${STUB_PRINTS:-1}" ]; do cat row-output || exit 98; n=$((n + 1)); done; fi
if [ "${STUB_HOLD-}" = fifo ]; then
  mkfifo "$STUB_LOG.fifo" && printf '%s\n' "$$" > "$STUB_LOG.leader.tmp" && mv "$STUB_LOG.leader.tmp" "$STUB_LOG.leader"
  read -r held < "$STUB_LOG.fifo"
elif [ -n "${STUB_HOLD-}" ]; then
  printf '%s\n' "$$" > "$STUB_LOG.leader.tmp" && mv "$STUB_LOG.leader.tmp" "$STUB_LOG.leader"
  n=0
  while [ ! -e "$STUB_LOG.hold" ] && [ ! -e "$STUB_LOG.release" ] && [ "$n" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done
fi
if [ "$line" = 'cargo test --locked --package kestrike-tools --lib -- chaos_' ]; then
  state=$(cut -d' ' -f3 "/proc/$(head -n 1 "$STUB_LOG.leaders")/stat" 2>/dev/null)
  printf '%s\n' "${state:-gone}" >> "$STUB_LOG.first"
  if [ -f case-results ]; then cat case-results; exit "$(cat case-exit)"; fi
  report_pass
fi
exit "${STUB_CARGO:-0}"
"#;

/// `fresh` makes a new directory of mode 0700 under `parent`, named `prefix` and eight random letters,
/// drawing again while a name is taken.
pub fn fresh(parent: &Path, prefix: &str) -> PathBuf {
    let mut random = File::open("/dev/urandom").expect("the random device opens");
    loop {
        let mut bytes = [0u8; 8];
        random
            .read_exact(&mut bytes)
            .expect("the random device reads");
        let name: String = bytes
            .iter()
            .map(|byte| char::from(b"abcdefghijklmnopqrstuvwxyz012345"[usize::from(byte % 32)]))
            .collect();
        let path = parent.join(format!("{prefix}{name}"));
        match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("{}: {error}", path.display()),
        }
    }
}

pub use crate::restart::executable;

/// `unpacked` turns Git's automatic maintenance off in the repository at `top`, ahead of its first
/// commit, so each object a commit writes stays a loose file that a case can move away and back.
pub fn unpacked(top: &Path) {
    let mut config = fs::OpenOptions::new()
        .append(true)
        .open(top.join(".git/config"))
        .expect("the repository's configuration opens");
    config
        .write_all(b"[gc]\n\tauto = 0\n[maintenance]\n\tauto = false\n")
        .expect("the configuration is written");
}

/// The process umask masks `mode` at creation, so `set_permissions` applies `mode` itself to each
/// directory `directory` made.
pub fn directory(path: &Path, mode: u32) {
    let mut missing = Vec::new();
    let mut at = Some(path);
    while let Some(step) = at.filter(|step| !step.exists()) {
        missing.push(step);
        at = step.parent();
    }
    for step in missing.into_iter().rev() {
        match DirBuilder::new().mode(mode).create(step) {
            Ok(()) => fs::set_permissions(step, fs::Permissions::from_mode(mode))
                .unwrap_or_else(|error| panic!("{}: {error}", step.display())),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && step.is_dir() => {}
            Err(error) => panic!("{}: {error}", step.display()),
        }
    }
}

/// `probe` is [`probe_to`] with an empty remote name. With that name and an empty list of ref lines the
/// tool judges the scratch directory, reads standard input and exits before its first Git command, so
/// the run is the same in a checkout and in a directory outside a repository.
pub fn probe(root: &Path) -> Run {
    probe_to(root, "")
}

/// `probe_to` starts the built tool for a push to `remote` with an empty list of ref lines and returns
/// the tool's run. The tool's working directory, its `TMPDIR` and its whole `PATH` are one new, empty
/// directory below `root`. If the tool starts `git`, the lookup searches that directory alone and fails.
pub fn probe_to(root: &Path, remote: &str) -> Run {
    let probe = fresh(root, "scratch-root-");
    let mut tool = Command::new(BINARY);
    tool.arg(&probe)
        .args(["pre-push-checks", remote, "url"])
        .env("TMPDIR", &probe)
        .env("PATH", &probe)
        .current_dir(&probe);
    let ran = finished(spawn_with_input(&mut tool, ""));
    fs::remove_dir_all(&probe).expect("the probe's directory is removed");
    ran
}

/// `probed_root()` probes once whether the built tool accepts a `TMPDIR` under `CARGO_TARGET_TMPDIR`.
/// The probe identifies a refusal by the `pre-push: the scratch directory ` prefix in stderr and panics
/// with a message that includes the matching line.
pub fn probed_root() -> &'static Path {
    static CHECKED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    let root = crate::scratch_support::scratch_root();
    CHECKED.get_or_init(|| {
        let ran = probe(root);
        let refusal = ran
            .stderr
            .lines()
            .find(|line| line.starts_with("pre-push: the scratch directory "));
        if let Some(refusal) = refusal {
            panic!(
                "the tool refuses every scratch directory below the cases' root {}, so no started \
                 case can run: {refusal}",
                root.display()
            );
        }
    });
    root
}

/// A directory made below a setgid directory takes that directory's group and its setgid bit.
/// `own_group` sets `path`'s group to the process's effective group and its mode to 0700, which clears
/// the setgid bit.
pub fn own_group(path: &Path) {
    // SAFETY: `getegid` always succeeds.
    let group = unsafe { libc::getegid() };
    let reported = fs::metadata(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .gid();
    if reported != group {
        std::os::unix::fs::chown(path, None, Some(group))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// One run of the tool: its exit code and both streams.
#[derive(Debug)]
pub struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The head of the document the tool's image writes to standard output for an `admit` that exits 2.
pub const CRASHED: &str = r#"{"command": "admit", "code": 2, "#;

pub const RECONCILE_FAILED: &str = "failed: bash scripts/tool.sh judge-verus reconcile";

pub fn reconcile_line(tip: &str) -> String {
    format!(
        "pre-push: {}: bash scripts/tool.sh judge-verus reconcile\n",
        &tip[..12]
    )
}

pub const RECONCILE_PASSED: &str = "judge-verus: the trust inventory matches its sources\n";

pub fn links_line(tip: &str) -> String {
    format!(
        "pre-push: {}: bash scripts/tool.sh model-links check\n",
        &tip[..12]
    )
}

impl Run {
    /// `admissions` lists the receipt admission's commands the hook announced, in order. Each is the
    /// text behind `pre-push: TIP: ` of a line of standard error whose `TIP` is twelve hexadecimal
    /// digits and whose command equals [`ADMIT`] or starts with [`ADMIT`] followed by a space.
    pub fn admissions(&self) -> Vec<&str> {
        self.stderr
            .lines()
            .filter(|line| masked(line) == **line)
            .filter_map(|line| {
                let (tip, command) = line.strip_prefix("pre-push: ")?.split_once(": ")?;
                let named = tip.len() == 12 && tip.bytes().all(|byte| byte.is_ascii_hexdigit());
                let admits = command
                    .strip_prefix(ADMIT)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
                (named && admits).then_some(command)
            })
            .collect()
    }

    pub fn failures(&self) -> Vec<&str> {
        self.stderr
            .lines()
            .filter_map(|line| line.strip_prefix("pre-push: failed: "))
            .collect()
    }

    /// `answers` counts the lines of standard output that start with [`CRASHED`], the head of the
    /// document the tool's image writes when its `admit` ends in a crash, as it does at a tree whose
    /// test inventory it cannot read.
    pub fn answers(&self) -> usize {
        self.stdout
            .lines()
            .filter(|line| line.starts_with(CRASHED))
            .count()
    }

    /// `admitted` asserts that the hook announced the receipt admissions `commands`, in order, that
    /// [`Run::answers`] equals their count, and that `commands` are the failure lines that name the
    /// admission. A case asserts the exit code and the other failures itself.
    #[track_caller]
    pub fn admitted(&self, commands: &[&str]) {
        assert_eq!(self.admissions(), commands, "{}", self.stderr);
        assert_eq!(self.answers(), commands.len(), "{}", self.stdout);
        let mut failed = self.failures();
        failed.retain(|command| command.starts_with(ADMIT));
        assert_eq!(failed, commands, "{}", self.stderr);
    }

    pub fn linked(&self, tip: &str) -> bool {
        self.stderr.contains(&links_line(tip))
    }

    pub fn reconciled(&self, tip: &str) -> bool {
        let announced = self.stderr.contains(&reconcile_line(tip));
        if !announced || !cfg!(target_os = "linux") {
            return announced;
        }
        let both = format!("{}{}", self.stdout, self.stderr);
        let starts = self
            .stderr
            .lines()
            .filter(|line| line.ends_with(": bash scripts/tool.sh judge-verus reconcile"))
            .filter(|line| !line.contains(RECONCILE_FAILED))
            .count();
        let passed = both.matches(RECONCILE_PASSED).count();
        passed == starts || (passed + 1 == starts && both.contains(RECONCILE_FAILED))
    }
}

/// The scratch directory, removed on drop, with the repository `repo`, the stand-in's `bin`, the tool's
/// `TMPDIR` and the log, and the environment each child starts in.
pub struct Fixture {
    pub temp: PathBuf,
    pub repo: PathBuf,
    pub log: PathBuf,
    pub tmp: PathBuf,
    pub bin: PathBuf,
    pub top: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub base: String,
    pub umask: libc::mode_t,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let unsent = fs::read_to_string(self.logged(".unsent")).ok();
        let unguarded = match fs::symlink_metadata(self.logged(".unguarded")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Ok(status) if status.is_file() => Some(
                String::from_utf8_lossy(&fs::read(self.logged(".unguarded")).unwrap_or_default())
                    .into_owned(),
            ),
            Ok(_) => Some("the record is no regular file".to_owned()),
            Err(error) => Some(format!("the record cannot be read: {error}")),
        };
        let removed = fs::remove_dir_all(&self.temp);
        if std::thread::panicking() {
            return;
        }
        if let Some(unsent) = unsent {
            panic!("a stand-in waited for a signal the case did not send: {unsent}");
        }
        if let Some(unguarded) = unguarded {
            panic!("check-runner started with no stand-in first on PATH: {unguarded}");
        }
        if let Err(error) = removed {
            panic!("{}: {error}", self.temp.display());
        }
    }
}

impl Fixture {
    /// `new` builds the self-test's repository: `scripts/judge-verus.py` as a stub, a Verus declaration
    /// and an inventory whose digest matches `crates/v.rs`, and a plain Rust file, with `origin/main`
    /// at that commit. This tree holds no script of a check that starts `check-runner`. No check reads the
    /// stub's words; its path matches the selection pattern, so a tip that removes it, as a link at
    /// `scripts` does, selects the selection checks. The tool's own
    /// image runs the Verus reconciliation on this tree, the test selection's check only at a tip to
    /// which a case commits a test inventory, and the receipt admission only at a tip that holds
    /// [`ADMISSION`].
    pub fn new() -> Self {
        Self::with(&[])
    }

    /// `admitting` is [`Fixture::new`] with [`ADMISSION`] in the base commit, holding [`ARGUMENTS`], so
    /// each tip a case commits above the base holds the receipt admission's row.
    pub fn admitting() -> Self {
        Self::based(&[], &[(ADMISSION, ARGUMENTS)])
    }

    /// `checking` is [`Fixture::new`] with [`LAUNCHER_STUB`] as `scripts/tool.sh`, [`VALIDATOR`]
    /// holding [`STUB`] and [`JUDGES`] in the base commit. At a tip above the base a change of
    /// `chaos/notes.md` selects the contract check, and a change of [`CONTROLS`] the judges' cases.
    pub fn checking() -> Self {
        Self::based(
            &[],
            &[
                ("scripts/tool.sh", LAUNCHER_STUB),
                (VALIDATOR, STUB),
                (JUDGES, "j\n"),
            ],
        )
    }

    /// `with` is [`Fixture::new`] with `extra` added to the caller's environment before the fixture drops
    /// its `GIT_` and `GITHUB_` variables.
    pub fn with(extra: &[(&str, &str)]) -> Self {
        Self::based(extra, &[])
    }

    /// `based` is [`Fixture::with`] with each file of `held` added to the base commit.
    fn based(extra: &[(&str, &str)], held: &[(&str, &str)]) -> Self {
        subreaper();
        let temp = fresh(probed_root(), "pre-push-tool-");
        assert!(
            !temp.as_os_str().as_bytes().contains(&b':'),
            "{} holds a colon, so its directories are no single PATH entries",
            temp.display()
        );
        own_group(&temp);
        let (repo, tmp, bin) = (temp.join("repo"), temp.join("tmp"), temp.join("bin"));
        let (top, guard) = (temp.join("top"), temp.join("guard"));
        for dir in [&repo, &tmp, &bin, &top, &guard] {
            DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("the directory is made");
        }
        executable(&guard.join("check-runner"), GUARD);
        executable(
            &bin.join("check-runner"),
            &format!("#!/bin/sh\n{HOLDS_LOCK}{RUNNER}"),
        );
        executable(
            &bin.join("cargo"),
            &format!("#!/bin/sh\n{HOLDS_LOCK}report_pass() {{ {CASE_PASSED}; }}\n{CARGO}"),
        );
        fs::write(top.join("Cargo.lock"), LOCK).expect("the checkout's lock is written");
        let log = temp.join("stub.log");
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .chain(
                extra
                    .iter()
                    .map(|(key, value)| (OsString::from(key), OsString::from(value))),
            )
            .filter(|(key, _)| {
                let key = key.to_string_lossy();
                !key.starts_with("GIT_") && !key.starts_with("GITHUB_") && !key.starts_with("STUB_")
            })
            .collect();
        let path = extra
            .iter()
            .rev()
            .find(|(key, _)| *key == "PATH")
            .map_or_else(
                || std::env::var_os("PATH").unwrap_or_default(),
                |(_, value)| OsString::from(value),
            );
        let mut searched = bin.clone().into_os_string();
        for dir in [guard.into_os_string(), path] {
            searched.push(":");
            searched.push(dir);
        }
        env.retain(|(key, _)| key != "PATH" && key != "TMPDIR");
        for (key, value) in [
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            ("GIT_ATTR_NOSYSTEM", OsString::from("1")),
            ("GIT_CONFIG_GLOBAL", temp.join("global").into_os_string()),
            ("GIT_CEILING_DIRECTORIES", temp.clone().into_os_string()),
            ("XDG_CONFIG_HOME", temp.join("config").into_os_string()),
            ("GIT_AUTHOR_NAME", "t".into()),
            ("GIT_AUTHOR_EMAIL", "t@example.com".into()),
            ("GIT_COMMITTER_NAME", "t".into()),
            ("GIT_COMMITTER_EMAIL", "t@example.com".into()),
            ("STUB_LOG", log.clone().into_os_string()),
            ("STUB_TOP", top.clone().into_os_string()),
            ("PATH", searched),
            ("TMPDIR", tmp.clone().into_os_string()),
        ] {
            env.push((OsString::from(key), value));
        }
        let mut fixture = Self {
            temp,
            repo,
            log,
            tmp,
            bin,
            top,
            env,
            base: String::new(),
            umask: 0o022,
        };
        fixture.git(&["init", "-q", "-b", "main", "--template="]);
        unpacked(&fixture.repo);
        let inventory = verus_inventory(b"v\n");
        let mut files = vec![
            ("scripts/judge-verus.py", STUB),
            ("verification/verus/expected.json", VERUS_DECLARATION),
            (VERUS_INVENTORY, inventory.as_str()),
            (VERUS_PACKAGE, ""),
            ("crates/v.rs", "v\n"),
            ("crates/plain.rs", "p\n"),
            ("Cargo.toml", "[workspace]\n"),
        ];
        files.extend_from_slice(held);
        fixture.base = fixture.commit(&files);
        let base = fixture.base.clone();
        fixture.git(&["update-ref", "refs/remotes/origin/main", &base]);
        fixture
    }

    /// `command` prepares `program` in the repository with the fixture's environment alone. A
    /// program named without a slash is started by the path of the first file that the fixture's
    /// own `PATH` holds for the name and that this process may execute, with the name as the
    /// child's first word: the file a search in the child would start. A name for which that
    /// `PATH` holds no such file stays as given. The child's umask is the fixture's. Where the
    /// calling thread's own mask is that mask, the command carries no hook; elsewhere, and on a
    /// target other than Linux, a `pre_exec` hook sets it.
    ///
    /// The standard library forks this process for a command that carries a hook, and for one
    /// that names its program without a slash beside an environment of its own. A command with
    /// neither starts through `posix_spawn` where the C library gives that call a working
    /// directory.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let program = program.as_ref();
        let found = self.searched(program);
        let mut command = Command::new(found.as_deref().map_or(program, Path::as_os_str));
        if found.is_some() {
            command.arg0(program);
        }
        command
            .env_clear()
            .envs(self.env.iter().cloned())
            .current_dir(&self.repo);
        let umask = self.umask;
        #[cfg(target_os = "linux")]
        if kestrike_tools::plants::umask().ok() == Some(umask) {
            return command;
        }
        // SAFETY: the closure runs in the child before `execve` and calls `umask` alone, which is
        // async-signal-safe and always succeeds.
        unsafe {
            command.pre_exec(move || {
                libc::umask(umask);
                Ok(())
            });
        }
        command
    }

    /// `searched` is the file that the fixture's `PATH` gives for `program`, a name without a
    /// slash, read from the repository, the child's working directory: the first entry that
    /// holds a regular file of that name which this process may execute. It is `None` for a
    /// program named with a slash, for an empty name and where no entry holds such a file.
    fn searched(&self, program: &std::ffi::OsStr) -> Option<PathBuf> {
        if program.is_empty() || program.as_bytes().contains(&b'/') {
            return None;
        }
        let (_, path) = self.env.iter().rev().find(|(key, _)| key == "PATH")?;
        let entries = std::env::split_paths(path).map(|entry| self.repo.join(entry));
        let path = std::env::join_paths(entries).ok()?;
        crate::scratch_support::searched(program, &path)
    }

    /// `git` runs `git args`, fails the case unless it passes, and returns its trimmed standard output.
    pub fn git(&self, args: &[&str]) -> String {
        let stdout = git_passes(&|| self.command("git"), args);
        String::from_utf8(stdout)
            .expect("git writes UTF-8")
            .trim()
            .to_owned()
    }

    /// `commit` writes and stages each file, commits, and returns the commit.
    pub fn commit(&self, files: &[(&str, &str)]) -> String {
        self.commit_with(files, "change")
    }

    /// `checks` commits [`LAUNCHER_STUB`], the contract check's script holding `first`, a marker line
    /// before the stub, and [`JUDGES`], then the files of [`SELECTED`]. It returns the two commits:
    /// the remote side and the tip of a push whose changed files select both checks, the contract
    /// check first.
    pub fn checks(&self, first: &str) -> (String, String) {
        let held = self.commit(&[
            ("scripts/tool.sh", LAUNCHER_STUB),
            (VALIDATOR, &format!("{first}\n{STUB}")),
            (JUDGES, "j\n"),
        ]);
        (held, self.commit(&SELECTED))
    }

    /// `commit_with` is [`Fixture::commit`] with `message` as the commit message.
    pub fn commit_with(&self, files: &[(&str, &str)], message: &str) -> String {
        for (name, content) in files {
            let path = self.repo.join(name);
            directory(path.parent().expect("a file has a parent"), 0o755);
            fs::write(path, content).expect("the file is written");
            self.git(&["add", "--", name]);
        }
        self.git(&["commit", "-q", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// `link` commits a symlink at `name` pointing to `target`, replacing any tracked entry there, and
    /// returns the commit ID.
    pub fn link(&self, name: &str, target: &str) -> String {
        let path = self.repo.join(name);
        if path.symlink_metadata().is_ok() {
            self.git(&["rm", "-rq", "--", name]);
        }
        directory(path.parent().expect("a link has a parent"), 0o755);
        std::os::unix::fs::symlink(target, &path).expect("the link is made");
        self.git(&["add", "--", name]);
        self.git(&["commit", "-q", "-m", "link"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// `set` gives the environment `name` with `value`.
    pub fn set(&mut self, name: &str, value: impl Into<OsString>) {
        self.env.retain(|(key, _)| key != name);
        self.env.push((OsString::from(name), value.into()));
    }

    /// `unset` removes `name` from the environment.
    pub fn unset(&mut self, name: &str) {
        self.env.retain(|(key, _)| key != name);
    }

    /// `clear` removes the log, the stand-ins' process ID files, the stand-in `cargo`'s
    /// target-directory log, and the `git` wrapper's log.
    pub fn clear(&self) {
        for suffix in [
            "",
            ".argv",
            ".child",
            ".leader",
            ".leaders",
            ".lingering",
            ".git",
            ".env",
            ".where",
            ".release",
            ".target",
            ".profile",
            ".image",
            ".build",
            ".args",
            ".cwd",
            ".lock",
            ".relocked",
            ".fds",
            ".left",
            ".outside",
            ".hold",
            ".fifo",
            ".orphaned",
            ".reached",
            ".waiting",
            ".signalled",
        ] {
            let _ = fs::remove_file(self.logged(suffix));
        }
    }

    /// `logged` is the log's path with `suffix` appended.
    pub fn logged(&self, suffix: &str) -> PathBuf {
        let mut path = self.log.clone().into_os_string();
        path.push(suffix);
        PathBuf::from(path)
    }

    /// `ran` lists the log's lines, none when it was never written.
    pub fn ran(&self) -> Vec<String> {
        self.lines("")
    }

    /// `targets` lists the target directories the stand-in `cargo` was given, one for each of its runs.
    #[cfg(target_os = "linux")]
    pub fn targets(&self) -> Vec<String> {
        self.lines(".target")
    }

    /// `builds` lists the build directory, the rustc cache setting and the lock's state the stand-in
    /// `cargo` logged, one line for each of its runs.
    #[cfg(target_os = "linux")]
    pub fn builds(&self) -> Vec<String> {
        self.lines(".build")
    }

    /// `cargo_args` lists the stand-in `cargo`'s argument counts and arguments, a line each.
    #[cfg(target_os = "linux")]
    pub fn cargo_args(&self) -> Vec<String> {
        self.lines(".args")
    }

    /// `cargo_dirs` lists the physical working directories of the stand-in `cargo`'s runs.
    #[cfg(target_os = "linux")]
    pub fn cargo_dirs(&self) -> Vec<String> {
        self.lines(".cwd")
    }

    pub fn lines(&self, suffix: &str) -> Vec<String> {
        match fs::read_to_string(self.logged(suffix)) {
            Ok(text) => text.lines().map(str::to_owned).collect(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("the log reads: {error}"),
        }
    }

    /// `input` is one ref line `refs/heads/x LOCAL refs/heads/x REMOTE` for each pair of `pairs`.
    pub fn input(pairs: &[(&str, &str)]) -> String {
        pairs
            .iter()
            .map(|(local, remote)| format!("refs/heads/x {local} refs/heads/x {remote}\n"))
            .collect()
    }

    /// `start` starts the tool in the repository as `pre-push-checks origin url` with `input` on standard
    /// input and both output streams piped.
    pub fn start(&self, input: &str) -> Tool {
        self.start_in(&self.repo, input, &[])
    }

    /// `tool` prepares the built binary as `pre-push-checks origin url` in the repository, with the
    /// fixture's environment alone.
    pub fn tool(&self) -> Command {
        self.tool_at(&self.top)
    }

    pub fn tool_at(&self, top: &Path) -> Command {
        let mut command = self.command(BINARY);
        command.arg(top).args(["pre-push-checks", "origin", "url"]);
        command
    }

    /// The tool must remain unreaped through `signal` so its PID cannot be reassigned before SIGTERM is
    /// sent.
    pub fn signalled(&self, tool: Tool) -> Run {
        if !waited(|| self.logged(".reached").exists()) {
            let run = finished(tool);
            panic!("no stand-in reached its step: {run:?}");
        }
        signal(tool.id(), libc::SIGTERM);
        fs::write(self.logged(".signalled"), "").expect("the stand-in is told to go on");
        finished(tool)
    }

    pub fn push_signalled(&self, pairs: &[(&str, &str)]) -> Run {
        self.signalled(self.start(&Self::input(pairs)))
    }

    /// `start_in` is [`Fixture::start`] in `dir`, with each `STUB_<NAME>` of `codes` set for this run.
    pub fn start_in(&self, dir: &Path, input: &str, codes: &[(&str, i32)]) -> Tool {
        let mut command = self.tool();
        for (name, code) in codes {
            command.env(
                format!("STUB_{}", name.replace('-', "_").to_uppercase()),
                code.to_string(),
            );
        }
        command.current_dir(dir);
        spawn_with_input(&mut command, input)
    }

    /// `push` runs the tool on the ref lines of `pairs` and returns the run.
    pub fn push(&self, pairs: &[(&str, &str)]) -> Run {
        self.push_with(pairs, &[])
    }

    /// `push_with` is [`Fixture::push`] with each `STUB_<NAME>` of `codes` set for this run.
    pub fn push_with(&self, pairs: &[(&str, &str)], codes: &[(&str, i32)]) -> Run {
        finished(self.start_in(&self.repo, &Self::input(pairs), codes))
    }

    /// `worktrees` counts the worktrees `git worktree list` names, the repository's own included.
    pub fn worktrees(&self) -> usize {
        self.git(&["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count()
    }

    /// `left` lists the entries the tool left under its `TMPDIR`.
    pub fn left(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.tmp)
            .expect("the tool's TMPDIR lists")
            .map(|entry| entry.expect("the tool's TMPDIR lists").path())
            .collect()
    }

    /// `wrap_git_around` puts a `git` first on `PATH` that runs the shell text `before` with Git's
    /// arguments as `$@`, then Git's own program with the arguments.
    pub fn wrap_git_around(&self, before: &str) {
        self.wrap_around(&which("git"), before);
    }

    /// `wrap_around` is [`Fixture::wrap_git_around`] with `program` in the place of Git's own program.
    fn wrap_around(&self, program: &Path, before: &str) {
        self.delegate(program);
        executable(
            &self.bin.join("git"),
            &format!("#!/bin/sh\n{before}\nexec {DELEGATE} \"$@\"\n"),
        );
    }

    /// The wrapper adds `--lock` when Git's third and fourth arguments are `worktree add`, behind
    /// the option that the tool gives the add, runs Git's own
    /// program, then executes the command generated by [`signal_tool`] for that add even if Git fails.
    pub fn wrap_git(&self) {
        self.wrap(&which("git"));
    }

    /// `wrap` is [`Fixture::wrap_git`] with `program` in the place of Git's own program.
    fn wrap(&self, program: &Path) {
        self.delegate(program);
        executable(
            &self.bin.join("git"),
            &format!(
                "#!/bin/sh\nadd=no\n\
                 if [ \"$3\" = worktree ] && [ \"$4\" = add ]; then add=yes; option=$2; shift 4; set -- -c \"$option\" worktree add --lock \"$@\"; fi\n\
                 {DELEGATE} \"$@\"\nstatus=$?\nif [ \"$add\" = yes ]; then {}; fi\nexit \"$status\"\n",
                signal_tool()
            ),
        );
    }

    /// `delegate` makes `delegate/git` in the fixture's directory a link to `program` by its
    /// absolute path, replacing any existing link.
    fn delegate(&self, program: &Path) {
        let directory = self.temp.join("delegate");
        match DirBuilder::new().mode(0o700).create(&directory) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                panic!("{}: {error}", directory.display())
            }
            _ => {}
        }
        let link = directory.join("git");
        match fs::remove_file(&link) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                panic!("{}: {error}", link.display())
            }
            _ => {}
        }
        let program = std::path::absolute(program).expect("the program's path is made absolute");
        std::os::unix::fs::symlink(program, &link).expect("the link is made");
    }
}

/// Wrappers in the fixture's `bin` invoke the symlink that [`Fixture::delegate`] creates. The symlink
/// preserves the program's path bytes.
const DELEGATE: &str = r#""${0%/*}/../delegate/git""#;

/// `top` is the checkout the executable was built from, two levels above the package.
pub fn top() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the package stands two levels below the checkout's top")
}

/// A started tool that a case has not yet passed to [`finished`]. Dropping it, as a failing case does when
/// it unwinds, sends the tool SIGKILL, which also ends a stopped tool, and reaps it, so no tool outlives
/// its case.
pub struct Tool(Option<Child>);

impl Tool {
    /// `id` is the tool's process id.
    pub fn id(&self) -> u32 {
        self.0.as_ref().expect("the tool is held").id()
    }

    /// `pinned` is a pidfd of the tool, which this value holds unreaped.
    #[cfg(target_os = "linux")]
    pub fn pinned(&self) -> crate::process_support::Pinned {
        crate::process_support::Pinned::child(self.0.as_ref().expect("the tool is held"))
    }
}

impl From<Child> for Tool {
    fn from(child: Child) -> Self {
        Self(Some(child))
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// `spawn_with_input` starts `command` with both output streams piped, writes the bytes of `input` to its
/// standard input and closes it. A tool that ends before it reads its input closes the pipe, so a write
/// that ends in `BrokenPipe` is left to the case, which reads the tool's exit code and streams.
pub fn spawn_with_input(command: &mut Command, input: impl AsRef<[u8]>) -> Tool {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let mut stdin = child.stdin.take().expect("standard input is piped");
    let tool = Tool(Some(child));
    match stdin.write_all(input.as_ref()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
        written => written.expect("the ref lines are written"),
    }
    tool
}

/// `finished` closes the child's standard input, reads both output streams and waits for the child against
/// [`RUN_LIMIT`]; a child still running then gets SIGKILL while it is held unreaped, and the case fails.
pub fn finished(mut tool: Tool) -> Run {
    let mut child = tool.0.take().expect("the tool is held");
    drop(child.stdin.take());
    let reader = |stream: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream {
                stream.read_to_end(&mut bytes).expect("the stream reads");
            }
            String::from_utf8(bytes).expect("the stream is UTF-8")
        })
    };
    let stdout = reader(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let stderr = reader(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the tool is polled") {
            break Some(status);
        }
        if start.elapsed() >= RUN_LIMIT {
            child.kill().expect("the tool is killed");
            child.wait().expect("the tool is reaped");
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let streams = Instant::now();
    while !(stdout.is_finished() && stderr.is_finished()) {
        assert!(
            status.is_some() || streams.elapsed() < Duration::from_secs(1),
            "the tool ran past {RUN_LIMIT:?} and a process it started holds its output streams"
        );
        assert!(
            status.is_none() || start.elapsed() < RUN_LIMIT,
            "a process the tool started holds its output streams past {RUN_LIMIT:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let stdout = stdout.join().expect("standard output is read");
    let stderr = stderr.join().expect("standard error is read");
    let status = status.unwrap_or_else(|| panic!("the tool ran past {RUN_LIMIT:?}: {stderr}"));
    Run {
        code: status.code(),
        stdout,
        stderr,
    }
}

/// `which` panics if `PATH` is unset or `scratch_support::executable_on` finds no executable for
/// `program`.
pub fn which(program: &str) -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    crate::scratch_support::executable_on(program, &path)
}

#[test]
fn a_search_passes_a_file_this_process_may_not_execute() {
    use crate::scratch_support::executable_on;

    let scratch = fresh(probed_root(), "pre-push-along-");
    let (plain, runs) = (scratch.join("plain"), scratch.join("runs"));
    for dir in [&plain, &runs] {
        DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .expect("the directory is made");
        executable(&dir.join("tool"), "#!/bin/sh\n");
    }
    let path = std::env::join_paths([&plain, &runs]).expect("the directories join");
    assert_eq!(executable_on("tool", &path), plain.join("tool"));
    fs::set_permissions(plain.join("tool"), fs::Permissions::from_mode(0o644))
        .expect("the mode is set");
    assert_eq!(executable_on("tool", &path), runs.join("tool"));
    fs::set_permissions(runs.join("tool"), fs::Permissions::from_mode(0o644))
        .expect("the mode is set");
    let none = std::panic::catch_unwind(|| executable_on("tool", &path));
    assert!(none.is_err(), "{none:?}");
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
}

#[test]
fn each_git_wrapper_starts_the_program_its_link_names_with_its_arguments() {
    use std::ffi::OsStr;

    let fx = Fixture::new();
    let name: &[u8] = if cfg!(target_os = "linux") {
        b"a b\"c'd$HOME`e`\\f\xff"
    } else {
        b"a b\"c'd$HOME`e`\\f"
    };
    let odd = fx.temp.join(OsStr::from_bytes(name));
    DirBuilder::new()
        .mode(0o700)
        .create(&odd)
        .expect("the directory is made");
    let program = odd.join("tool");
    executable(
        &program,
        "#!/bin/sh\nprintf '<%s>' \"$@\" > \"$STUB_LOG.delegate\"\nexit 7\n",
    );
    for around in [true, false] {
        if around {
            fx.wrap_around(&program, r#"printf 'before\n' > "$STUB_LOG.before""#);
        } else {
            fx.wrap(&program);
        }
        let output = fx
            .command("git")
            .args(["status", "a b", ""])
            .stdin(Stdio::null())
            .output()
            .expect("the wrapper starts");
        assert_eq!(output.status.code(), Some(7), "{around}: {output:?}");
        assert_eq!(fx.lines(".delegate"), ["<status><a b><>"], "{around}");
        assert_eq!(fx.lines(".before").len(), usize::from(around), "{around}");
        for suffix in [".delegate", ".before"] {
            let _ = fs::remove_file(fx.logged(suffix));
        }
    }
}

/// A command of a fixture whose umask is the calling thread's adds to the executable's count of
/// forks what a start with a working directory and no hook adds. It starts the file that the
/// fixture's own `PATH` holds for a name without a slash, and that name is the child's first word.
/// Under a umask of its own the command adds one fork, and its child holds that mask. The case runs
/// in a process of its own, where no other thread forks. It rejects a fixture that registers its
/// hook on every command, one that leaves a name without a slash to a search in a forked child,
/// one that searches this process's `PATH`, which holds no such file, one that names the file's
/// path as the child's first word and one that registers no hook under a umask of its own.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_command_of_the_fixture_forks_this_process_only_for_a_umask_of_its_own() {
    use std::sync::atomic::Ordering;

    use crate::restart::{Start, bounded, started_again};

    const AT: &str = "KESTRIKE_TOOLS_FIXTURE_FORKS";
    if started_again(AT).is_none() {
        let case = crate::case_id(
            module_path!(),
            "a_command_of_the_fixture_forks_this_process_only_for_a_umask_of_its_own",
        );
        let mut own = Command::new(std::env::current_exe().expect("the test executable"));
        own.args(["--exact", &case, "--nocapture", "--test-threads", "1"]);
        let start = Start::of(&mut own, AT);
        let run = bounded(own, Duration::from_secs(120));
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            start.taken(),
            "the restarted process left its token: {shown}"
        );
        assert_eq!(run.status.code(), Some(0), "{shown}");
        assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
        return;
    }
    let forks = |start: &mut dyn FnMut()| {
        let before = crate::FORKS.load(Ordering::Relaxed);
        start();
        crate::FORKS.load(Ordering::Relaxed) - before
    };
    let own = kestrike_tools::plants::umask().expect("the thread's umask reads");
    let other = if own == 0o027 { 0o022 } else { 0o027 };
    let mut fx = Fixture::new();
    let mut plain = Command::new("/bin/true");
    plain.current_dir(&fx.repo);
    let unhooked = forks(&mut || assert!(plain.status().expect("true starts").success()));
    executable(&fx.bin.join("masked"), "#!/bin/sh\necho masked\numask\n");
    std::os::unix::fs::symlink("/bin/sh", fx.bin.join("named")).expect("the link is made");
    // The hook moves a start onto `fork` and adds no second fork to a start that forks without it.
    for (umask, forked) in [(own, unhooked), (other, 1)] {
        fx.umask = umask;
        let mut output = None;
        let added = forks(&mut || output = fx.command("masked").output().ok());
        let output = output.expect("the stand-in starts");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("masked\n{umask:04o}\n"),
            "{umask:o}: {output:?}"
        );
        assert_eq!(added, forked, "{umask:o}");
        let mut reader = fx
            .command("named")
            .args(["-c", "read line"])
            .stdin(Stdio::piped())
            .spawn()
            .expect("the shell starts");
        // A start returns ahead of the new program's words, which the record shows once the
        // kernel has placed them.
        let record = format!("/proc/{}/cmdline", reader.id());
        let mut words = Vec::new();
        let shown = waited(|| {
            words = fs::read(&record).unwrap_or_default();
            !words.is_empty()
        });
        reader.kill().expect("the shell is killed");
        reader.wait().expect("the shell is reaped");
        assert!(shown, "{umask:o}: the shell's record shows no words");
        assert_eq!(words, b"named\0-c\0read line\0", "{umask:o}");
    }
}

/// `waited` polls `ready` until it holds or [`LIMIT`] passes, and returns whether it held.
pub fn waited(mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    while !ready() {
        if start.elapsed() >= LIMIT {
            return false;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    }
    true
}

/// `filled` writes zero bytes through `filler`, a nonblocking writing end of a pipe, until the pipe takes
/// no further byte, and returns their count. A blocking write to the pipe then waits for a read.
#[cfg(target_os = "linux")]
pub fn filled(mut filler: &File) -> usize {
    let mut filled = 0;
    for size in [4096, 1] {
        let chunk = vec![0u8; size];
        loop {
            match filler.write(&chunk) {
                Ok(count) => filled += count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the pipe is filled: {error}"),
            }
        }
    }
    filled
}

/// `process_id` waits for the file at `path`, which a stand-in publishes by a rename, and reads the process
/// id it holds.
pub fn process_id(path: &Path) -> libc::pid_t {
    assert!(waited(|| path.exists()), "{} is written", path.display());
    let pid: libc::pid_t = fs::read_to_string(path)
        .expect("the process id file reads")
        .trim()
        .parse()
        .expect("the file holds a process id");
    assert!(pid > 0, "{} holds a positive process id", path.display());
    pid
}

/// `subreaper` marks the test process a subreaper. When the test process is the nearest living subreaper
/// ancestor, it adopts a check's child that outlives its leader, and [`group_alive`] reads and reaps it.
pub fn subreaper() {
    static SET: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    SET.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
            // SAFETY: `prctl` with `PR_SET_CHILD_SUBREAPER` reads its four variadic operands as
            // `unsigned long` values, which these are, and touches no memory of the caller.
            let status =
                unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) };
            assert_eq!(status, 0, "{}", io::Error::last_os_error());
        }
    });
}

/// `alive` holds while `pid` names a process, a zombie included.
pub fn alive(pid: libc::pid_t) -> bool {
    // SAFETY: `kill` with signal 0 sends nothing and touches no memory of the caller.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// `group_ended` returns `true` when [`group_alive`] returns `false` for the group `group`. It returns
/// `false` when a poll finds the group alive and the elapsed-time check behind it reaches [`LIMIT`]. After
/// that timeout, the group's processes continue to the end of their stand-in-bounded waits.
///
/// A caller passes the number once the tool that led the group's row is reaped. On Linux,
/// `group_alive` returns `false` if the group contains no child of the test process, so `group_ended`
/// can return `true` while the tool's children are still running. The threads of the test
/// executable share the children of this process. Where the group's last process was reaped before the
/// call and the kernel has given the number to a group that holds a child of this process, `group_ended`
/// polls that replacement group and reaps its ended children.
pub fn group_ended(group: libc::pid_t) -> bool {
    waited(|| !group_alive(group))
}

/// `group_alive` reaps each waitable child of this process in the group `group` and returns `true` when
/// `waitpid` then returns 0: children of this process remain in the group and none is waitable.
/// [`Fixture::with`] makes the test process a subreaper, so a process of a check's group whose parent
/// ended becomes a child of this process if the test process is its nearest living subreaper ancestor.
/// `group_alive` takes the group's state from `waitpid` alone: a number that names no child of this
/// process reads as a group that ended, whatever other process the kernel gave it to.
#[cfg(target_os = "linux")]
pub fn group_alive(group: libc::pid_t) -> bool {
    assert!(group > 1, "{group} names no process group of a check");
    loop {
        // SAFETY: `waitpid` with a null status pointer and `WNOHANG` reaps an ended child of the group, if
        // any, and touches no memory of the caller.
        let reaped = unsafe { libc::waitpid(-group, std::ptr::null_mut(), libc::WNOHANG) };
        if reaped == 0 {
            return true;
        }
        if reaped < 0 {
            let error = io::Error::last_os_error();
            assert_eq!(
                error.raw_os_error(),
                Some(libc::ECHILD),
                "the wait for the group {group}: {error}"
            );
            return false;
        }
    }
}

/// `group_alive` reaps each waitable child of this process in the group `group`, then probes the group
/// with `killpg(group, 0)` and returns whether the probe found a process. The probe is by the group's
/// number, so it finds another group once the kernel has given the number away.
#[cfg(not(target_os = "linux"))]
pub fn group_alive(group: libc::pid_t) -> bool {
    assert!(group > 1, "{group} names no process group of a check");
    // SAFETY: `waitpid` with a null status pointer and `WNOHANG` reaps an ended child of the group, if any,
    // and touches no memory of the caller; `killpg` with signal 0 sends nothing.
    unsafe {
        while libc::waitpid(-group, std::ptr::null_mut(), libc::WNOHANG) > 0 {}
        libc::killpg(group, 0) == 0
    }
}

/// `overflow_id` is the id that `bytes`, the content of one of the kernel's overflow id files, hold,
/// read as the tool reads it: at most 16 bytes, decimal digits with no leading zero before one line
/// feed, below `u32::MAX`.
pub fn overflow_id(bytes: &[u8]) -> Option<u32> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|_| bytes.len() <= 16)
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .filter(|digits| *digits == "0" || !digits.starts_with('0'))
        .and_then(|digits| digits.parse::<u32>().ok())
        .filter(|id| *id != u32::MAX)
}

/// `signal` sends `signal` to the one process `pid`. `kill` reads id 0 as the caller's process
/// group.
///
/// # Panics
///
/// `signal` panics before calling `kill` if `pid` is zero or exceeds `libc::pid_t::MAX`. It also
/// panics if `kill` returns an error.
pub fn signal(pid: u32, signal: i32) {
    assert_ne!(pid, 0, "id 0 names the caller's process group");
    let pid = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    // SAFETY: `kill` takes two integers and touches no memory of the caller.
    assert_eq!(unsafe { libc::kill(pid, signal) }, 0, "the signal is sent");
}

/// The records between the opening bracket and `last` keep an edit at each end of the file in a diff hunk
/// of its own.
pub fn records() -> String {
    let rows: String = (0..12)
        .map(|at| format!("  {{\"id\": \"r{at}\"}},\n"))
        .collect();
    format!("[\n{rows}  {{\"id\": \"last\"}}\n]\n")
}

/// Eight blocks of plain words keep the line [`hunks`] stages above them and the block it adds below
/// them in separate hunks.
pub fn cases() -> String {
    (0..8)
        .map(|at| format!("The case {at}.\nIt holds plain words.\n\n\n"))
        .collect()
}

/// Each entry holds a repository-relative path, its worktree text and its staged text, in that order.
pub struct Hunks([(&'static str, String, String); 2]);

/// `staged_line` opens the staged hunk of the cases' text file. Each worktree text differs from its staged text
/// at the file's end alone, so the staged and the unstaged diff are both non-empty and touch different
/// lines.
pub fn hunks(staged_line: &str) -> Hunks {
    let records = records().replacen("[\n", "[\n  {\"id\": \"staged\"},\n", 1);
    let cases = format!("{staged_line}\n{}", cases());
    Hunks([
        (
            "obligations.json",
            records.replace("{\"id\": \"last\"}", "{\"id\": \"unstaged\"}"),
            records,
        ),
        (
            "test_cases.txt",
            format!("{cases}The unstaged case.\nIt holds plain words.\n"),
            cases,
        ),
    ])
}

fn git_passes(git: &dyn Fn() -> Command, args: &[&str]) -> Vec<u8> {
    let output = git().args(args).output().expect("git starts");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// `git` prepares a Git command in the repository at `top`. Besides the two hunks, the untracked file and
/// both index flags of `flagged.txt` are parts of the state a refused hook leaves as it found them.
pub fn split_hunks(top: &Path, git: &dyn Fn() -> Command, hunks: &Hunks) {
    for (name, _, staged) in &hunks.0 {
        fs::write(top.join(name), staged).expect("the staged text is written");
    }
    let mut add = vec!["add", "--"];
    add.extend(hunks.0.iter().map(|(name, _, _)| *name));
    git_passes(git, &add);
    for (name, worktree, _) in &hunks.0 {
        fs::write(top.join(name), worktree).expect("the worktree text is written");
    }
    fs::write(top.join("untracked.txt"), "untracked\n").expect("the untracked file is written");
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        git_passes(git, &["update-index", flag, "--", "flagged.txt"]);
    }
}

/// Each part's name maps to its bytes in one reading.
pub type State = BTreeMap<String, Vec<u8>>;

pub fn index_and_worktree(top: &Path, git: &dyn Fn() -> Command) -> State {
    let mut state = State::new();
    for (part, args) in [
        ("HEAD", &["rev-parse", "HEAD"][..]),
        ("index", &["ls-files", "--stage", "-z"]),
        ("flags", &["ls-files", "-v", "-z"]),
        ("staged", &["diff", "--cached", "--binary"]),
        ("unstaged", &["diff", "--binary"]),
        (
            "status",
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=all",
            ],
        ),
        ("stashes", &["stash", "list"]),
        ("refs", &["for-each-ref"]),
    ] {
        state.insert(part.to_owned(), git_passes(git, args));
    }
    entries(top, ".", &mut state);
    state
}

/// `entries` adds each entry below `top` to `state` as the part `LABEL/RELATIVE`, leaving out the
/// top-level `.git`. A part's value is the entry's mode in octal and a space, followed by a regular
/// file's bytes or a link's target. `entries` panics if a relative path is not valid UTF-8.
pub fn entries(top: &Path, label: &str, state: &mut State) {
    let mut dirs = vec![top.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let listed =
            fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
        for entry in listed {
            let path = entry.expect("the directory lists").path();
            if dir == top && path.file_name() == Some(".git".as_ref()) {
                continue;
            }
            let status = fs::symlink_metadata(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let mut value = format!("{:o} ", status.mode()).into_bytes();
            let kind = status.file_type();
            if kind.is_symlink() {
                let target = fs::read_link(&path).expect("the link reads");
                value.extend_from_slice(target.as_os_str().as_bytes());
            } else if kind.is_file() {
                value.extend(fs::read(&path).expect("the file reads"));
            } else if kind.is_dir() {
                dirs.push(path.clone());
            }
            let name = path
                .strip_prefix(top)
                .expect("the walk stays below the top");
            let name = name.to_str().expect("each path is UTF-8");
            state.insert(format!("{label}/{name}"), value);
        }
    }
}

pub fn changed(before: &State, after: &State) -> Vec<String> {
    let parts: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    parts
        .into_iter()
        .filter(|part| before.get(*part) != after.get(*part))
        .cloned()
        .collect()
}
