//! The cases of `scripts/rust-lane.sh`. Each case builds a [`Lane`]: a scratch directory of mode
//! 0700 under [`scratch_root`], with the stand-ins `bin/cargo` and `bin/rustc`, and the environment
//! a lane starts in. [`Lane::command`] gives a program that environment, and [`Lane::lane`] gives
//! it to `bash` with a script, its words and a starting directory. [`Lane::run`] starts the
//! command as the leader of a process group of its own and sends that group `SIGKILL` past
//! [`LIMIT`] from a clock reading taken before the start; [`Lane::start`] returns it running, and
//! the limit a case passes to its `wait` counts from that call.
//!
//! The lane's environment is the test process's own, with `PATH` led by `bin/`, the twelve pins,
//! `EVIDENCE`, `GITHUB_STEP_SUMMARY` and `STUB_PIDS` inside the scratch directory, a
//! `RUNNER_TRACKING_ID` drawn for each [`Lane`], and `WEAKEN_BUILD_RECORD`, `BASH_ENV`,
//! `PYTHONPYCACHEPREFIX` and each `CARGO_TARGET_<TRIPLE>_RUNNER` removed. These settings
//! replace the values a case inherits from the workspace lane's suite, so each lane a case starts
//! writes its evidence and summary below the case's scratch directory.

#![cfg(target_os = "linux")]

mod lock;
mod records;

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::fis_support::process::{Running, spawn};
use crate::pre_push_checks::push::{Run, fresh};
use crate::process_support::{Pinned, Stat};
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

/// [`Lane::run`] and the stop path of the lock cases measure this timeout on the monotonic clock.
pub(crate) const LIMIT: Duration = Duration::from_secs(60);

/// The `bin/cargo` stand-in. A call that no arm of its `case` answers exits with `STUB_EXIT` when
/// that value is nonempty; otherwise the stand-in appends its PID to `STUB_PIDS` and runs until a
/// signal ends it. A `TERM` there appends its PID to `STUB_PIDS.stopped` and ends it with 143.
pub(crate) const STUB_CARGO: &str = r#"#!/usr/bin/env bash
[ -z "${STUB_ENV_DUMP:-}" ] || env > "$STUB_ENV_DUMP"

if [ -n "${STUB_ENV:-}" ]; then
  if [ -n "${CARGO_ENCODED_RUSTFLAGS+set}" ]; then
    echo "encoded=[$CARGO_ENCODED_RUSTFLAGS] $*"
  else
    echo "encoded unset $*"
  fi >> "$STUB_ENV"
fi
case " $* " in
  *" config get "*) echo "${STUB_CARGO_CONFIG:-{\}}"; exit 0 ;;
  *" kani list "*) [ -z "${STUB_LISTING:-}" ] || { cp "$STUB_LISTING" kani-list.json; exit 0; } ;;&
  *" tree "*) echo "loom v$LOOM"; exit 0 ;;
  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
  *" miri setup "*) exit 0 ;;
  *" miri --version "*) echo "miri 0.1.0 (stub)"; exit 0 ;;
  *" --no-run --message-format=json-render-diagnostics "*) [ -z "${STUB_BUILD:-}" ] || { cat "$STUB_BUILD"; exit 0; } ;;
  *" -Zbuild-std "*" --no-run ") [ -z "${STUB_RUN:-}" ] || exit 0 ;;
  *" --list --ignored "*) [ -z "${STUB_IGNORED:-}" ] || { cat "$STUB_IGNORED"; exit 0; } ;;
  *" --list "*) [ -z "${STUB_LIST:-}" ] || { cat "$STUB_LIST"; exit 0; } ;;
  *" --exact "*"::negative_control_"*) [ -z "${STUB_CONTROL:-}" ] || { cat "$STUB_CONTROL"; exit "${STUB_CONTROL_EXIT:-1}"; } ;;&
  *) [ -z "${STUB_RUN:-}" ] || { cat "$STUB_RUN"; exit "${STUB_RUN_EXIT:-0}"; } ;;
esac
[ -z "${STUB_EXIT:-}" ] || exit "$STUB_EXIT"
trap 'echo "$$" >> "$STUB_PIDS.stopped"; sleep 1; exit 143' TERM
echo "$$" >> "$STUB_PIDS"
while :; do sleep 0.1; done
"#;

/// The `bin/rustc` stand-in prints `${STUB_SYSROOT:-/stub-sysroot}` for `--print sysroot`, and
/// for any other call a version line built from its first argument.
const STUB_RUSTC: &str = concat!(
    "#!/usr/bin/env bash\ncase \" $* \" in\n",
    "  *\" --print sysroot \"*) echo \"${STUB_SYSROOT:-/stub-sysroot}\" ;;\n",
    "  *\" -vV \"*) echo \"rustc ${1#+} (stub)\"; echo \"LLVM version: 22.1.8\" ;;\n",
    "  *) echo \"rustc ${1#+} (stub)\" ;;\nesac\n",
);

/// Eleven of the twelve pins the lane script reads. [`Lane::new`] sets the twelfth,
/// `SPDK_PKG_CONFIG_PATH`, to `pkgconfig` in the scratch directory.
const PINS: [(&str, &str); 11] = [
    ("STABLE", "1.99.0"),
    ("NIGHTLY", "nightly-2026-07-27"),
    ("CARGO_FUZZ", "0.13.2"),
    ("LOOM", "0.7.2"),
    ("HERDTOOLS7", "7.58"),
    ("LLVM", "22.1.8"),
    ("SPDK_COMMIT", "spdk-commit"),
    ("SPDK_VERSION", "25.5.1"),
    ("DPDK_COMMIT", "dpdk-commit"),
    ("DPDK_VERSION", "25.03.0"),
    ("KESTRIKE_HARDWARE_PLATFORM", "x86_64-nitro-ebs"),
];

/// A case's scratch directory and the environment of each lane it starts. Dropping a `Lane`
/// removes the directory.
pub(crate) struct Lane {
    dir: PathBuf,
    env: Vec<(OsString, OsString)>,
    marker: String,
}

impl Lane {
    /// `new` makes the scratch directory with `bin/cargo` and `bin/rustc` in it and builds the
    /// lane's environment.
    ///
    /// # Panics
    ///
    /// `new` panics where a directory or a stand-in cannot be made, where the test process has no
    /// `PATH`, and where `/dev/urandom` cannot be read.
    pub(crate) fn new() -> Self {
        let mut lane = Self {
            dir: fresh(scratch_root(), "rust-lane-"),
            env: Vec::new(),
            marker: String::new(),
        };
        let dir = lane.dir.clone();
        let bin = lane.bin();
        made(&bin);
        executable(&bin.join("cargo"), STUB_CARGO);
        executable(&bin.join("rustc"), STUB_RUSTC);
        let mut env = vec![(OsString::from("PATH"), led_by(&bin))];
        env.extend(PINS.map(|(name, value)| (name.into(), value.into())));
        let inside = [
            ("SPDK_PKG_CONFIG_PATH", "pkgconfig"),
            ("EVIDENCE", "evidence"),
            ("GITHUB_STEP_SUMMARY", "summary.md"),
            ("STUB_PIDS", "pids"),
        ];
        env.extend(inside.map(|(name, file)| (name.into(), dir.join(file).into())));
        lane.env = env;
        lane.marker = marker();
        lane
    }

    /// `marker` is the `RUNNER_TRACKING_ID` of every command of this `Lane`: `lane-test-` and the
    /// lowercase hexadecimal digits encoding the 16 bytes [`Lane::new`] reads from `/dev/urandom`.
    pub(crate) fn marker(&self) -> &str {
        &self.marker
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn bin(&self) -> PathBuf {
        self.dir.join("bin")
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.dir.join(relative)
    }

    /// `read` resolves `relative` against the scratch directory.
    ///
    /// # Panics
    ///
    /// `read` panics where the file cannot be read or holds no UTF-8 text.
    pub(crate) fn read(&self, relative: &str) -> String {
        let path = self.path(relative);
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// `command` configures `program` with the lane's environment. A case can set `args`,
    /// `current_dir` and `env` on it before [`Lane::run`] or [`Lane::start`].
    pub(crate) fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .env("RUNNER_TRACKING_ID", self.marker())
            .env_remove("WEAKEN_BUILD_RECORD")
            .env_remove("BASH_ENV")
            .env_remove("PYTHONPYCACHEPREFIX");
        for name in std::env::vars_os().map(|(name, _)| name) {
            if runner(&name) {
                command.env_remove(name);
            }
        }
        command
    }

    pub(crate) fn lane(&self, cwd: &Path, script: &Path, words: &[&str]) -> Command {
        let mut command = self.command("bash");
        command.arg(script).args(words).current_dir(cwd);
        command
    }

    pub(crate) fn run(&self, command: Command) -> Run {
        self.run_within(command, LIMIT)
    }

    /// `run_within` waits for `command` under `limit`, counted from a monotonic clock reading
    /// taken before the start, and returns its exit and both streams.
    ///
    /// # Panics
    ///
    /// `run_within` panics where [`bounded`] does, past the limit among them, and where a stream
    /// contains invalid UTF-8.
    pub(crate) fn run_within(&self, command: Command, limit: Duration) -> Run {
        let output = bounded(command, limit);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the lane's stream is UTF-8");
        Run {
            code: output.status.code(),
            stdout: text(output.stdout),
            stderr: text(output.stderr),
        }
    }

    /// `start` starts `command` and returns it running; its `wait` returns the exit and both
    /// streams.
    pub(crate) fn start(&self, command: Command) -> Running {
        spawn(command)
    }
}

impl Drop for Lane {
    /// `drop` sends `SIGKILL`, each through a pidfd that [`Pinned::carrying`] opened and checked,
    /// to each successfully pinned process from [`scanned`] with this `Lane`'s marker, then
    /// attempts to remove the scratch directory. A step the lane runs under its `deadline` leads a
    /// session of its own, outside the group [`Lane::run`] and [`Lane::start`] end, so `drop`
    /// identifies the step by its marker. `drop` ignores a failed scan, a failed pin and a failed
    /// removal, since a second panic while a failing case unwinds would abort the test executable.
    fn drop(&mut self) {
        let found = scanned(&self.marker).unwrap_or_default();
        for (pid, _) in found {
            let held = Pinned::carrying(pid, "RUNNER_TRACKING_ID", OsStr::new(&self.marker));
            drop(held);
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// `scanned` scans `/proc` once and returns the id and the command line of each process whose
/// `environ` holds `RUNNER_TRACKING_ID=<marker>` followed by a NUL and whose `stat` state is no
/// `Z`. `scanned` skips processes with unreadable `environ` or `stat` records and returns an empty
/// command line when reading `cmdline` fails.
///
/// # Errors
///
/// `scanned` returns the error of a failed listing of `/proc`.
pub(crate) fn scanned(marker: &str) -> io::Result<Vec<(libc::pid_t, String)>> {
    let needle = format!("RUNNER_TRACKING_ID={marker}\0").into_bytes();
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|name| name.parse::<libc::pid_t>().ok())
        else {
            continue;
        };
        let Ok(environ) = fs::read(entry.path().join("environ")) else {
            continue;
        };
        if !environ.windows(needle.len()).any(|window| window == needle) {
            continue;
        }
        let Ok(Some(stat)) = Stat::read(pid) else {
            continue;
        };
        if stat.state == b'Z' {
            continue;
        }
        let line = fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let line = String::from_utf8_lossy(&line).replace('\0', " ");
        found.push((pid, line.trim().to_owned()));
    }
    Ok(found)
}

/// `made` creates the new directory `path`, requesting mode 0700; it panics where `path` exists.
fn made(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(crate) fn led_by(directory: &Path) -> OsString {
    let mut path = OsString::from(directory);
    path.push(":");
    path.push(own_path());
    path
}

/// `own_path` panics if the test process has no `PATH`.
pub(crate) fn own_path() -> OsString {
    std::env::var_os("PATH").expect("the test process has a PATH")
}

/// `runner` holds for a name `CARGO_TARGET_<TRIPLE>_RUNNER`, the runner Cargo reads for a target.
fn runner(name: &std::ffi::OsStr) -> bool {
    let name = name.as_encoded_bytes();
    name.strip_prefix(b"CARGO_TARGET_")
        .and_then(|rest| rest.strip_suffix(b"_RUNNER"))
        .is_some_and(|triple| !triple.is_empty())
}

fn marker() -> String {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .expect("the random device reads");
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("lane-test-{digits}")
}
