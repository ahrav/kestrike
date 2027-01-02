//! The cases of `scripts/rust-lane.sh`. Each case builds a [`Lane`]: a scratch directory of mode
//! 0700 under [`scratch_root`], with the stand-ins `bin/cargo` and `bin/rustc`, and the environment
//! a lane starts in. [`Lane::command`] gives a program that environment, and [`Lane::lane`] gives
//! it to `bash` with a script, its words and a starting directory. [`Lane::run`] starts the
//! command as the leader of a process group of its own and sends that group `SIGKILL` past
//! [`LIMIT`] from a clock reading taken before the start; [`Lane::start`] returns it running, and
//! the stop path of the lock cases passes its `wait` what remains of [`LIMIT`] from a reading
//! taken before the lane's start.
//!
//! The lane's environment is the test process's own, with `PATH` as `bin/` and then `shell/`, which
//! holds a link to each program of [`SHELL`], the twelve pins,
//! a `RUNNER_TRACKING_ID` drawn for each [`Lane`] and `PYTHONDONTWRITEBYTECODE` set to `1`.
//! `EVIDENCE`, `GITHUB_STEP_SUMMARY` and `STUB_PIDS` name the evidence directory, the summary file
//! and the pids file inside the scratch directory and `TMPDIR` its directory `tmp`, so a lane's
//! evidence, its summary, the stand-ins' process ids and the files Bash makes for its
//! here-documents land there, and `PYTHONDONTWRITEBYTECODE` suppresses `.pyc` writes during
//! imports by the lane's `python3`. [`Lane::command`] takes out `WEAKEN_BUILD_RECORD`,
//! `PYTHONPYCACHEPREFIX`, `COPY_PID`, the Bash controls `BASH_ENV`, `SHELLOPTS`, `BASHOPTS`,
//! `BASH_XTRACEFD` and `POSIXLY_CORRECT`, and each inherited name matching [`removed`], so the
//! lane's Bash starts with its default options and the functions its script defines, and a
//! stand-in reads the `STUB_` values of [`Lane::new`] and of the case alone.
//! Clearing `COPY_PID` restricts the lane's stop handler to a copier the lane itself starts.
//! Clearing `CDPATH` makes a `cd` to a relative name resolve against the shell's working directory.
//! [`Lane::command`] sets `GIT_CONFIG_NOSYSTEM` to `1` and `GIT_CONFIG_GLOBAL` to the empty file
//! `git-config` of the scratch directory, and [`removed`] takes out each inherited `GIT_*` name, so a
//! `git` the lane starts finds its repository from its working directory and reads no system or
//! user configuration.

#![cfg(target_os = "linux")]

pub(crate) mod cancel;
mod commit;
mod evidence;
pub(crate) mod fixture;
pub(crate) mod lock;
pub(crate) mod peak_attempt;
mod quarantine;
pub(crate) mod receipt;
mod records;
pub(crate) mod scan;
pub(crate) mod suite;
mod support;
pub(crate) mod tool;
pub(crate) mod tree;
mod verus;

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use kestrike_tools::genmc::configuration::shapes_as_variable;

use crate::fis_support::process::{Running, spawn};
use crate::pre_push_checks::push::{Run, signal, top, which};
use crate::process_support::{Pinned, Stat, marker as read_marker, probed};
use crate::restart::{bounded, bounded_by_work, executable};
use crate::rust_lane_workflows::workflow::checkout_lane_commands;
use crate::scratch_support::scratch_root;
use tree::{EVIDENCE_LIMIT, Tree};

/// [`Lane::run`] and the stop path of the lock cases measure this timeout on the monotonic clock,
/// each from a reading taken before the lane's start.
pub(crate) const LIMIT: Duration = Duration::from_secs(60);

/// The longest wait of [`Lane`]'s drop for the processes of its marker to end, on the monotonic
/// clock from the drop's first scan. A pass of the drop pins each process its scan found, and
/// [`Pinned::carrying`] waits up to 2 seconds on a process that shows no environment, so the drop
/// can outlast `ENDED` by that wait for each such process of its last pass.
const ENDED: Duration = Duration::from_secs(60);

const PASS: Duration = Duration::from_millis(10);

/// What a check of the mount list meets in a user and mount namespace of its own: the row's name, the
/// Bash lines that stand ahead of the check, what those lines print, and whether the check reads the
/// list. A failed mount ends the lines with 77.
///
/// The first two rows mount a tmpfs at `$HELD`, which stands throughout. In the second it is the
/// list's last mount, behind those of `$OLDER`, and a function takes the place of `read`. Behind the
/// read that takes the line two ahead of `$HELD`, by itself or with the rest of the list, the function
/// unmounts that line's mount. A loop that takes one line a `read` then gets the line between the two
/// right, and its seek to that line's end passes the shorter list's last line. The other rows cover
/// `/proc`, so the list is absent, is empty, or opens and fails its read.
pub(crate) const MOUNT_LISTS: [(&str, &str, &str, bool); 5] = [
    (
        "held",
        "mount -t tmpfs held \"$HELD\" || exit 77\n",
        "",
        true,
    ),
    (
        "an older mount goes",
        r#"older=("$OLDER"/*)
for at in "${older[@]}"; do mount -t tmpfs older "$at" || exit 77; done
mount -t tmpfs held "$HELD" || exit 77
taken=0 going=$(($(wc -l < /proc/self/mountinfo) - 2))
read() {
  local code=0
  builtin read "$@" || code=$?
  taken=$((taken + 1))
  if [ "$taken" -eq "$going" ] || { [ "$code" -ne 0 ] && [ "$taken" -lt "$going" ]; }; then
    umount "${older[-2]}"
    echo gone
  fi
  return "$code"
}
"#,
        "gone\n",
        true,
    ),
    (
        "absent",
        "mount -t tmpfs none /proc || exit 77\n",
        "",
        false,
    ),
    (
        "empty",
        "mount -t tmpfs none /proc || exit 77\nmkdir /proc/self\n: > /proc/self/mountinfo\n",
        "",
        false,
    ),
    (
        "a failed read",
        "mount -t tmpfs none /proc || exit 77\nmkdir -p /proc/self/mountinfo\n",
        "",
        false,
    ),
];

/// The words that ask `unshare` for a user and mount namespace of the caller's own. `unshare` then
/// makes the propagation of the mount tree private, which is a `mount` of its own.
pub(crate) const PRIVATE: [&str; 3] = ["--user", "--map-root-user", "--mount"];

/// [`PRIVATE`] with the propagation of the mount tree kept. `unshare` then calls no `mount` of its
/// own, so the first mount that a host refuses is the case's.
const UNCHANGED: [&str; 5] = [
    "--user",
    "--map-root-user",
    "--mount",
    "--propagation",
    "unchanged",
];

/// What the wrapper of [`Lane::over_mount`] writes once its bind stands: the mark by which
/// [`Lane::mount_kept`] knows a run whose bind stood. The mark shows the bind and its own write,
/// and not that the lane's command started behind it.
const MOUNTED: &str = "mounted\n";

/// The wrapper of [`Lane::over_mount`], which Bash runs with the number of the mark's descriptor
/// and then the lane's command as its words. It ends at 97, ahead of the bind, where `MOUNT_MARK`
/// is empty or holds a character that is no digit, since behind `>&` a word that is no number
/// can name a file and `-` asks for a close, and where `MOUNT_MARK` is not its first word, the
/// number that [`Lane::over_mount`] gave it. It ends at 77 where the bind fails, and at 97 where
/// it cannot write [`MOUNTED`] to the descriptor of that number or cannot close it. So the
/// command starts only behind a written mark and a closed descriptor.
const OVER_MOUNT: &str = r#"case $MOUNT_MARK in '' | *[!0-9]*) exit 97 ;; esac
[ "$MOUNT_MARK" = "$1" ] || exit 97
shift
mount --bind "$OUTSIDE" "$HELD" || exit 77
echo mounted >&"$MOUNT_MARK" || exit 97
exec {MOUNT_MARK}>&- || exit 97
unset MOUNT_MARK
exec "$@"
"#;

/// What [`unrun`] says of a host on which `unshare` makes no namespace and ends at 1.
const NO_NAMESPACE: &str = "`unshare` makes no user and mount namespace here";

/// What `unshare` says on standard error, under the locale `C`, of the `mount` by which it makes
/// the propagation of the mount tree private, where the host turns that `mount` down.
const PROPAGATION: &str = "cannot change root filesystem propagation";

/// The `bin/cargo` stand-in. With `STUB_RUN`, a call that reaches the last arm prints that file and
/// then sends SIGKILL to itself for `STUB_RUN_KILL=self`, or to its parent for
/// `STUB_RUN_KILL=supervisor`. A call that no arm of its `case` answers exits with `STUB_EXIT` when
/// that value is nonempty; otherwise the stand-in appends its PID to `STUB_PIDS` and runs until a
/// signal ends it. A `TERM` there appends its PID to `STUB_PIDS.stopped` and ends it with 143.
/// A doctest run (`--doc`) exits 0, so the first long command of a fuzz lane is its frame run.
/// With `STUB_CONTROL_DIR`, a command that names a `negative_control_` case is one control's run: it
/// has 11 words and prints that control's file, and any other form exits 97. With `STUB_RUN` as well, a
/// command of more than 11 words is the run of the inventory's whole list, which can hold cases of that
/// name too, and it reaches the last arm.
pub(crate) const STUB_CARGO: &str = r#"#!/usr/bin/env bash
[ -z "${STUB_ENV_DUMP:-}" ] || env > "$STUB_ENV_DUMP"
if [ -n "${STUB_WATCH:-}" ]; then
  for watched in $STUB_WATCH; do
    grep -qz -- "^$watched=" "/proc/$$/environ"
    case $? in
      0) echo "$watched set $*" ;;
      1) echo "$watched unset $*" ;;
      *) exit 98 ;;
    esac
  done >> "$STUB_WATCH_LOG"
fi

if [ -n "${STUB_ENV:-}" ]; then
  if [ -n "${CARGO_ENCODED_RUSTFLAGS+set}" ]; then
    echo "encoded=[$CARGO_ENCODED_RUSTFLAGS] $*"
  else
    echo "encoded unset $*"
  fi >> "$STUB_ENV"
fi
case " $* " in
  *" config get "*)
    [ -z "${STUB_CARGO_NOTE:-}" ] || printf '%s\n' "$STUB_CARGO_NOTE" >&2
    [ -z "${STUB_CARGO_CONFIG_EXIT:-}" ] || exit "$STUB_CARGO_CONFIG_EXIT"
    [ ! -f "${STUB_CARGO_CONFIG_FILE:-}" ] || { cat "$STUB_CARGO_CONFIG_FILE"; exit 0; }
    echo "${STUB_CARGO_CONFIG:-{\}}"; exit 0 ;;
  *" kani --lib list "*)
    [ -z "${STUB_LISTING:-}" ] || {
      cp "$STUB_LISTING" kani-list.json
      built="$CARGO_TARGET_DIR/kani/stub/debug"
      mkdir -p "$built"
      printf '%s/libkestrike.rlib: %s/src/lib.rs\n' "$built" "$PWD" >| "$built/libkestrike.d"
      exit 0
    } ;;&
  *" tree "*) echo "loom v$LOOM"; exit 0 ;;
  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
  *" --doc "* | *" fetch "*) exit 0 ;;
  *" miri setup "*) exit 0 ;;
  *" miri --version "*) echo "miri 0.1.0 (stub)"; exit 0 ;;
  *" --no-run --message-format=json-render-diagnostics "*) [ -z "${STUB_BUILD:-}" ] || { cat "$STUB_BUILD"; exit 0; } ;;
  *" -Zbuild-std "*" --no-run ") [ -z "${STUB_RUN:-}" ] || exit 0 ;;
  *" --list --ignored "*) [ -z "${STUB_IGNORED:-}" ] || { cat "$STUB_IGNORED"; exit 0; } ;;
  *" --list "*) [ -z "${STUB_LIST:-}" ] || { cat "$STUB_LIST"; exit 0; } ;;
  *"::negative_control_"*)
    if [ -n "${STUB_CONTROL_DIR:-}" ] && { [ "$#" -le 11 ] || [ -z "${STUB_RUN:-}" ]; }; then
        [ "$#" -eq 11 ] || exit 97
        case "${10}" in ''|*[!a-zA-Z0-9_:]*) exit 97 ;; esac
        [ "$*" = "+$NIGHTLY miri test --locked -p kestrike --lib -- --exact ${10} --test-threads=1" ] || exit 97
        cat "$STUB_CONTROL_DIR/${10}" || exit 97
        exit "${STUB_CONTROL_EXIT:-1}"
    fi ;;&
  *)
    if [ -n "${STUB_RUN:-}" ]; then
      cat "$STUB_RUN"
      case "${STUB_RUN_KILL:-}" in
        self) kill -KILL "$$" ;;
        supervisor) exec kill -KILL "$PPID" ;;
      esac
      exit "${STUB_RUN_EXIT:-0}"
    fi ;;
esac
[ -z "${STUB_EXIT:-}" ] || exit "$STUB_EXIT"
trap 'echo "$$" >> "$STUB_PIDS.stopped"; sleep 1; exit 143' TERM
echo "$$" >> "$STUB_PIDS"
while :; do sleep 0.1; done
"#;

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

/// A case's scratch directory and the environment of each lane it starts. Dropping a `Lane` sends
/// `SIGKILL` to each process it finds still carrying its marker and removes the directory.
pub(crate) struct Lane {
    dir: PathBuf,
    parent: Tree,
    tree: Tree,
    env: Vec<(OsString, OsString)>,
    marker: String,
    /// The file that the wrapper of the last [`Lane::over_mount`] marks, for [`Lane::mount_kept`].
    mounted: Mutex<Option<File>>,
}

fn ran(output: Output) -> Run {
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the lane's stream is UTF-8");
    Run {
        code: output.status.code(),
        stdout: text(output.stdout),
        stderr: text(output.stderr),
    }
}

const SHELL: &str = "ar as awk basename bash cat cc chmod cmp comm cp cut date diff dirname echo env expr \
    false find flock git grep head id install kill ld ln ls mkdir mkfifo mktemp mount \
    mountpoint mv nice nm nproc objdump od paste printf ps pwd readelf readlink realpath \
    rm rmdir rustup sed seq setsid sh sha256sum sleep sort stat tail tar tee timeout \
    touch tr true umount uname unshare wc xargs yes";

impl Lane {
    /// `new` makes the scratch directory with `bin/cargo` and `bin/rustc` in it and builds the
    /// lane's environment.
    ///
    /// # Panics
    ///
    /// `new` panics where a directory or a stand-in cannot be made, where the test process has no
    /// `PATH`, where `/dev/urandom` cannot be read, and where the path of `bin/`, which lies under
    /// `CARGO_TARGET_TMPDIR`, holds a `:` and so cannot stand as one entry of `PATH`.
    pub(crate) fn new() -> Self {
        Self::new_named("rust-lane-")
    }

    /// `new_named` is [`Lane::new`] with `prefix` leading the scratch directory's name in place of
    /// `rust-lane-`.
    ///
    /// # Panics
    ///
    /// `new_named` panics as [`Lane::new`] does, and where [`Lane::try_named`] returns an error, with
    /// `prefix` and the error.
    pub(crate) fn new_named(prefix: &str) -> Self {
        Self::try_named(prefix).unwrap_or_else(|error| panic!("a lane named {prefix:?}: {error}"))
    }

    /// `prefix` must leave the scratch directory's name one normal component. The lane script
    /// reads its declarations through tools the launcher builds, so `try_named` first waits for
    /// [`tool::warmed`]: the launcher's build of the tools' binary stands ahead of the case's own
    /// limits.
    pub(crate) fn try_named(prefix: &str) -> io::Result<Self> {
        tool::warmed();
        let marker = marker();
        let parent = Tree::hold(scratch_root())?;
        let (name, tree) = parent.fresh(prefix)?;
        let mut lane = Self {
            dir: scratch_root().join(name),
            parent,
            tree,
            env: Vec::new(),
            marker,
            mounted: Mutex::new(None),
        };
        let dir = lane.dir.clone();
        let bin = lane.bin();
        made(&bin);
        made(&dir.join("tmp"));
        lane.tree.create(Path::new("git-config"), b"")?;
        executable(&bin.join("cargo"), STUB_CARGO);
        executable(&bin.join("rustc"), STUB_RUSTC);
        let shell = dir.join("shell");
        made(&shell);
        for name in SHELL.split(' ') {
            symlink(which(name), shell.join(name))?;
        }
        let mut env = vec![(OsString::from("PATH"), lane.led_by(&bin))];
        env.extend(PINS.map(|(name, value)| (name.into(), value.into())));
        let inside = [
            ("SPDK_PKG_CONFIG_PATH", "pkgconfig"),
            ("EVIDENCE", "evidence"),
            ("GITHUB_STEP_SUMMARY", "summary.md"),
            ("STUB_PIDS", "pids"),
            ("TMPDIR", "tmp"),
        ];
        env.extend(inside.map(|(name, file)| (name.into(), dir.join(file).into())));
        lane.env = env;
        Ok(lane)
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

    pub(crate) fn led_by(&self, directory: &Path) -> OsString {
        led_over(directory, self.path("shell").into())
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.dir.join(relative)
    }

    /// `read` resolves `relative` against the scratch directory.
    ///
    /// # Panics
    ///
    /// `read` panics where the file cannot be read or holds no UTF-8 text.
    #[track_caller]
    pub(crate) fn read(&self, relative: &str) -> String {
        self.read_path(&self.path(relative))
    }

    pub(crate) fn tree(&self) -> &Tree {
        &self.tree
    }

    /// `read_path` reads `path`, which lies in the scratch directory, as UTF-8 text through
    /// [`Lane::bytes`].
    ///
    /// # Panics
    ///
    /// `read_path` panics where [`Lane::bytes`] panics and where the file holds no UTF-8 text.
    #[track_caller]
    pub(crate) fn read_path(&self, path: &Path) -> String {
        String::from_utf8(self.bytes(path))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// `bytes` reads `path` through the held scratch directory: the part of `path` below that
    /// directory resolves beneath it with no symbolic link and no mount boundary, and the file
    /// holds at most [`EVIDENCE_LIMIT`] bytes.
    ///
    /// # Panics
    ///
    /// `bytes` panics where `path` lies outside the scratch directory and where [`Tree::bytes`]
    /// panics, as its doc lists: among them a missing file, a link or mount boundary on the way, an
    /// entry other than a regular file, a file longer than the limit and a failed open or read.
    #[track_caller]
    pub(crate) fn bytes(&self, path: &Path) -> Vec<u8> {
        let relative = path
            .strip_prefix(&self.dir)
            .expect("evidence is in lane scratch");
        self.tree.bytes(relative, EVIDENCE_LIMIT)
    }

    /// `command` configures `program` with the lane's environment over the test process's own. A
    /// case can set `args`, `current_dir` and `env` on it before [`Lane::run`] or [`Lane::start`].
    pub(crate) fn command(&self, program: impl AsRef<OsStr>) -> Command {
        self.command_over(program, std::env::vars_os().map(|(name, _)| name))
    }

    /// `command_over` first removes each name of `inherited` that [`removed`] matches and then sets
    /// the lane's own values, so the lane's `STUB_PIDS` replaces an inherited one.
    fn command_over(
        &self,
        program: impl AsRef<OsStr>,
        inherited: impl IntoIterator<Item = OsString>,
    ) -> Command {
        let mut command = Command::new(program);
        for name in inherited {
            if removed(&name) {
                command.env_remove(name);
            }
        }
        command
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .env("RUNNER_TRACKING_ID", self.marker())
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path("git-config"))
            .env_remove("WEAKEN_BUILD_RECORD")
            .env_remove("BASH_ENV")
            .env_remove("CDPATH")
            .env_remove("SHELLOPTS")
            .env_remove("BASHOPTS")
            .env_remove("BASH_XTRACEFD")
            .env_remove("POSIXLY_CORRECT")
            .env_remove("PYTHONPYCACHEPREFIX")
            .env_remove("COPY_PID");
        command
    }

    /// `quoted` returns a single Bash word that parses back to `path`.
    ///
    /// # Panics
    ///
    /// `quoted` panics unless Bash exits with status 0.
    #[track_caller]
    pub(crate) fn quoted(&self, path: &Path) -> String {
        let mut command = self.command("bash");
        command.args(["-c", "printf %q \"$1\"", "bash"]).arg(path);
        let printed = self.run(command);
        assert_eq!(printed.code, Some(0), "{printed:?}");
        printed.stdout
    }

    pub(crate) fn lane(&self, cwd: &Path, script: &Path, words: &[&str]) -> Command {
        let mut command = self.command("bash");
        command.arg(script).args(words).current_dir(cwd);
        command
    }

    /// `over_mount` returns `command` behind a wrapper that starts it over a mount. In a user and
    /// mount namespace of its own, with the words [`UNCHANGED`], Bash runs [`OVER_MOUNT`]: it
    /// binds the lane's directory `outside`, which holds the entry `kept`, on `held`, and then
    /// `exec`s `command`'s program with its words, in its directory and its environment.
    ///
    /// The wrapper marks the run for [`Lane::mount_kept`] in a file that `over_mount` makes for
    /// this run. The file is no entry of a directory, so no removal of a tree reaches it. The
    /// `Lane` keeps one descriptor of it. The wrapper inherits another, whose number it gets
    /// twice, in `MOUNT_MARK` and as its first word, and the `mount` that the wrapper starts
    /// inherits that one too. The wrapper closes it ahead of the `exec`, so no process of the
    /// lane inherits a descriptor of the file. The wrapper's comparison holds the number and not
    /// the file behind it: a limit, since a descriptor that was closed and opened again on
    /// another file at that number on the way to the wrapper passes it.
    ///
    /// # Panics
    ///
    /// `over_mount` panics where a directory, the entry `kept` or the file of the mark cannot be
    /// made, and where `command` has no directory.
    pub(crate) fn over_mount(&self, command: &Command, held: &str) -> Command {
        for directory in ["outside", held] {
            fs::create_dir_all(self.path(directory))
                .unwrap_or_else(|error| panic!("{directory}: {error}"));
        }
        fs::write(self.path("outside/kept"), "kept\n").expect("the entry beyond the mount");
        let mark = rustix::fs::memfd_create("mounted", rustix::fs::MemfdFlags::CLOEXEC)
            .map(File::from)
            .expect("the file of the run's mark");
        let inherited = mark
            .try_clone()
            .expect("the wrapper's descriptor of the mark");
        let number = inherited.as_raw_fd().to_string();
        let mut mounted = self.command("unshare");
        mounted
            .args(UNCHANGED)
            .args(["bash", "-c", OVER_MOUNT, "bash", &number])
            .arg(command.get_program())
            .args(command.get_args())
            .current_dir(command.get_current_dir().expect("a lane has a directory"));
        for (name, value) in command.get_envs() {
            match value {
                Some(value) => mounted.env(name, value),
                None => mounted.env_remove(name),
            };
        }
        mounted
            .env("OUTSIDE", self.path("outside"))
            .env("HELD", self.path(held))
            .env("MOUNT_MARK", number);
        // SAFETY: between fork and exec the closure makes one `fcntl` call on an integer, which is
        // async-signal-safe, and its error path reads `errno` alone. The closure owns `inherited`,
        // so the number names the mark's file for as long as the command stands.
        unsafe {
            mounted.pre_exec(move || {
                if libc::fcntl(inherited.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        *self.mounted.lock().expect("no reader of the mark panicked") = Some(mark);
        mounted
    }

    /// `under_mounts` returns `bash` with `words` in a user and mount namespace of its own, with `HELD`
    /// as `held` and `OLDER` as a directory of mount points for [`MOUNT_LISTS`]. Their names take the
    /// line of the mount at `HELD` past the first 4,096 bytes of the list, which Bash reads at once.
    pub(crate) fn under_mounts(&self, held: &Path, words: &[&OsStr]) -> Command {
        let older = self.path("older");
        for at in 10..30 {
            fs::create_dir_all(older.join(format!("{at}-{}", "older".repeat(40))))
                .expect("an older mount point");
        }
        fs::create_dir_all(held).expect("the held mount point");
        let mut command = self.command("unshare");
        command
            .args(PRIVATE)
            .arg("bash")
            .args(words)
            .env("HELD", held)
            .env("OLDER", older);
        command
    }

    /// `unshared` is [`probed`] for the lane cases, and it stands ahead of the run it answers for.
    /// It runs `bash -p -c :` under `unshare` with `spaces`, the words a case gives `unshare` for
    /// the namespaces of its run, within [`LIMIT`], the bound of a lane's run, and returns the
    /// run. The run exits 0 where the host makes those namespaces for this user and starts in
    /// them the shell of a case's body, whose builtin `:` starts no further program. It exits 1,
    /// the status of `unshare`'s own failure, with a line of `unshare` alone, where the host
    /// turns `unshare` down ahead of the shell. The probe runs in the lane's environment, so a
    /// stand-in `unshare` on the lane's `PATH` answers it as it answers the run, with `LC_ALL`
    /// as `C`, under which `unshare` words its failure as [`namespaced`] reads it. A caller
    /// reports a probe that exited 1 through [`namespaced`] or with a line of its own.
    ///
    /// # Panics
    ///
    /// `unshared` panics where [`Lane::owned`] refuses the probe's command, before it starts,
    /// and where [`probed`] does: at an end that is neither 0 nor `unshare`'s own failure, as
    /// where `unshare` cannot start the shell or something else ended the probe at 1. That end
    /// shows neither a host that runs the body nor one that turns `unshare` down, so the case
    /// fails. It panics where a stream of the probe is no UTF-8.
    pub(crate) fn unshared(&self, spaces: &[&str]) -> Run {
        let mut probe = self.command("unshare");
        probe.args(spaces);
        self.owned(&probe);
        ran(probed(probe, LIMIT))
    }

    /// `mount_kept` reads `step`, the run of the lane's last [`Lane::over_mount`], by that run's
    /// own marks, and starts no process. It returns `true` for a lane that ended ahead of the
    /// removal: the lane exits 1 with the mount at `held` named in the failure file of
    /// `evidence`, and the entry beyond the mount stands. It returns `false`, and reads no file
    /// of the lane, for a run that the host ended ahead of the lane's command, and says so
    /// through [`unrun`]. It reads the wrapper's mark and the run's exit:
    ///
    /// - A run with the mark got its bind and the wrapper's write. The mark does not show that
    ///   the lane's command started, so the run is judged whole, and an exit of 77 behind the
    ///   mark fails as every exit but 1 does.
    /// - A run without the mark that ended at 77 met a host that makes the namespace and turns
    ///   the mount down.
    /// - A run without the mark that ended at 1 met a host on which `unshare` makes no
    ///   namespace: 1 is the status of `unshare`'s own failure, and also the lane's own exit.
    /// - A run without the mark that ended otherwise is explained by neither host, and fails the
    ///   case.
    ///
    /// # Panics
    ///
    /// `mount_kept` panics where no [`Lane::over_mount`] stands ahead of it, where the mark's file
    /// does not read or holds other bytes than [`MOUNTED`], where [`unrun`] does, for a run
    /// without the mark that ended at neither 1 nor 77, and, for a run with the mark, where the
    /// lane's exit, its failure file or the entry beyond the mount differs.
    pub(crate) fn mount_kept(&self, step: &Run, evidence: &str, held: &str, tree: &Path) -> bool {
        let mut mark = [0; 2 * MOUNTED.len()];
        let read = self
            .mounted
            .lock()
            .expect("no reader of the mark panicked")
            .as_ref()
            .expect("a run over a mount stands ahead of its reading")
            .read_at(&mut mark, 0)
            .expect("the run's mark reads");
        if read == 0 {
            let premise = match step.code {
                Some(77) => "no mount in a user namespace here",
                Some(1) => NO_NAMESPACE,
                _ => {
                    panic!("{held}: the run left no mark and ended at neither 1 nor 77: {step:?}")
                }
            };
            unrun(&format!("{premise}: {step:?}"));
            return false;
        }
        assert_eq!(&mark[..read], MOUNTED.as_bytes(), "the mark of {step:?}");
        assert_eq!(step.code, Some(1), "{held}: {step:?}");
        let root = fs::canonicalize(&self.dir).expect("the scratch directory resolves");
        assert_eq!(
            self.read(&format!("{evidence}/failure.txt")),
            format!(
                "{} is a mount point, and the lane removes {}\n",
                root.join(held).display(),
                tree.display()
            ),
            "{step:?}"
        );
        assert_eq!(self.read("outside/kept"), "kept\n", "{held}: {step:?}");
        true
    }

    pub(crate) fn run(&self, command: Command) -> Run {
        self.run_within(command, LIMIT)
    }

    /// `run_within` waits for `command` under `limit`, counted from a monotonic clock reading
    /// taken before the start, and returns its exit and both streams.
    ///
    /// # Panics
    ///
    /// `run_within` panics if [`Lane::owned`] rejects `command`, if [`bounded`] panics (including
    /// on timeout), or if either stream contains invalid UTF-8.
    pub(crate) fn run_within(&self, command: Command, limit: Duration) -> Run {
        self.owned(&command);
        ran(bounded(command, limit))
    }

    pub(crate) fn run_at_work(&self, command: Command, limit: Duration) -> Run {
        self.owned(&command);
        ran(bounded_by_work(command, limit))
    }

    /// `start` starts `command` and returns it running; its `wait` returns the exit and both
    /// streams.
    ///
    /// # Panics
    ///
    /// `start` panics where [`Lane::owned`] refuses `command`, before any process starts.
    pub(crate) fn start(&self, command: Command) -> Running {
        self.owned(&command);
        spawn(command)
    }

    /// `owned` panics unless `command` sets this `Lane`'s marker, by which the drop finds a lane's
    /// processes. A case sets its own `EVIDENCE` or other paths on the command where it needs
    /// them. A command that runs outside a `Lane`'s environment starts through [`bounded`] or
    /// [`spawn`] directly.
    fn owned(&self, command: &Command) {
        let marker = command
            .get_envs()
            .find(|(key, _)| *key == OsStr::new("RUNNER_TRACKING_ID"))
            .and_then(|(_, value)| value);
        assert_eq!(
            marker,
            Some(OsStr::new(&self.marker)),
            "the command carries the marker {}",
            self.marker
        );
    }

    /// `assert_no_remaining_processes` waits up to `limit` for [`scanned`] to find no process that
    /// carries this lane's marker, and panics with `step` and each survivor's ID and command line
    /// where the last scan still finds one. A process the check meets is in one of four states:
    ///
    /// - Running, or stopped by a signal: the scan lists it where the test may read its `environ`,
    ///   so the check waits for its end and fails where it outlasts `limit`.
    /// - Exited and unreaped: its `stat` reads `Z`, the scan passes over it, and the check counts
    ///   it as ended whoever reaps it later.
    /// - Reaped: its `/proc` entry is gone and the scan does not meet it.
    /// - In another PID namespace: a process of a namespace below the test's stands in the test's
    ///   `/proc` under its ID in the test's namespace, so the scan lists it by that ID; a
    ///   process of a namespace that the test's `/proc` does not show goes unseen.
    ///
    /// A running process whose `environ` reads empty, as inside `execve`, goes unseen as one whose
    /// `environ` the test may not read does. The check also panics where a scan of `/proc` fails.
    #[track_caller]
    pub(crate) fn assert_no_remaining_processes(&self, limit: Duration, step: &str) {
        let found = self.remaining_processes(limit);
        assert!(
            found.is_empty(),
            "{step} left processes: {}",
            described(&found)
        );
    }

    /// `remaining_processes` polls until a scan finds no survivors or `limit` elapses, then returns
    /// the surviving PIDs from a fresh scan.
    fn remaining_processes(&self, limit: Duration) -> Vec<libc::pid_t> {
        let scan = || scanned(self.marker()).expect("/proc lists the step's processes");
        let begun = Instant::now();
        while !scan().is_empty() && begun.elapsed() < limit {
            std::thread::sleep(PASS);
        }
        scan()
    }

    /// `ended` scans for the processes of this `Lane`'s marker and sends `SIGKILL` to each that
    /// [`Pinned::carrying`] pins and verifies against the marker, as soon as it is pinned. It then
    /// waits for the pinned processes to end, up to [`ENDED`], and scans again. Two empty scans in a
    /// row complete `ended`; a process inside `execve` during both shows an empty environment to
    /// each and goes unseen. A scan that fails in a pass that began before [`ENDED`] ends the row
    /// of empty scans, and `ended` scans again after [`PASS`]. On a nonempty scan in a pass that
    /// began at or after [`ENDED`], `ended` sends `SIGKILL` to each process it pins and then
    /// returns.
    ///
    /// # Errors
    ///
    /// `ended` returns the error of a scan that failed in a pass that began at or after
    /// [`ENDED`], and an error naming the processes of a nonempty scan in such a pass. The latter
    /// includes the most recent pin refusal, if any.
    fn ended(&self) -> io::Result<()> {
        let begun = Instant::now();
        let mut clear = 0;
        let mut refusal = None;
        loop {
            let last = begun.elapsed() >= ENDED;
            let found = match scanned(&self.marker) {
                Ok(found) => found,
                Err(error) if last => return Err(error),
                Err(_) => {
                    clear = 0;
                    std::thread::sleep(PASS);
                    continue;
                }
            };
            if found.is_empty() {
                clear += 1;
                if clear == 2 {
                    return Ok(());
                }
                std::thread::sleep(PASS);
                continue;
            }
            clear = 0;
            let mut pinned = Vec::new();
            for &pid in &found {
                match Pinned::carrying(pid, "RUNNER_TRACKING_ID", OsStr::new(&self.marker)) {
                    Ok(held) => {
                        let _ = held.signal(libc::SIGKILL);
                        pinned.push(held);
                    }
                    Err(error) => refusal = Some(error),
                }
            }
            if last {
                let refused = refusal.map_or_else(String::new, |error| format!("; {error}"));
                return Err(io::Error::other(format!(
                    "{} still carry it{refused}",
                    described(&found)
                )));
            }
            while pinned.iter().any(|held| !held.ended()) && begun.elapsed() < ENDED {
                std::thread::sleep(PASS);
            }
            if pinned.is_empty() {
                std::thread::sleep(PASS);
            }
        }
    }
}

impl Drop for Lane {
    /// `drop` ends the processes its scans find with this `Lane`'s marker through [`Lane::ended`],
    /// then removes the scratch directory. A step the lane runs under its `deadline` leads a
    /// session of its own, outside the group [`Lane::run`] and [`Lane::start`] end, so `drop`
    /// identifies the step by its marker. While a failing case unwinds, `drop` ignores the errors
    /// of both steps, since a second panic would abort the test executable; on any other drop it
    /// panics on either.
    fn drop(&mut self) {
        let ended = self.ended();
        let removal = self
            .tree
            .clear_and_detach(&self.parent, Path::new(self.dir.file_name().unwrap()));
        if std::thread::panicking() {
            return;
        }
        if let Err(error) = ended {
            panic!("the processes of {}: {error}", self.marker);
        }
        if let Err(error) = removal {
            panic!("{}: {error}", self.dir.display());
        }
    }
}

/// `namespaced` is whether `probe`, a run of [`Lane::unshared`], exited 0. Where it did not,
/// `unshare` failed and the case's body does not run: `namespaced` says so through [`unrun`]
/// with the run. A probe whose `unshare` names [`PROPAGATION`] met a host that makes the
/// namespace and turns down the `mount` of the private propagation, and is said as that. Each
/// other one is said as a host that makes no user and mount namespace.
///
/// # Panics
///
/// `namespaced` panics where [`unrun`] does.
pub(crate) fn namespaced(probe: &Run) -> bool {
    if probe.code == Some(0) {
        return true;
    }
    let premise = if probe.stderr.contains(PROPAGATION) {
        "no propagation mount in a user namespace here"
    } else {
        NO_NAMESPACE
    };
    unrun(&format!("{premise}: {probe:?}"));
    false
}

/// `unrun` says on standard error that a case did not run its body, for `reason`.
///
/// # Panics
///
/// `unrun` panics where `KESTRIKE_REQUIRE_BODY` is set, under which a case that does not run its
/// body fails.
pub(crate) fn unrun(reason: &str) {
    assert!(
        std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
    );
    eprintln!("not run: {reason}");
}

/// `pid_record` reads the PIDs that the lane's stand-ins append to the file `name` of the scratch
/// directory, split at white space, and returns `None` where that file is missing. It reads the
/// file alone, so each number stands as its writer wrote it whatever state the process holds at
/// the read:
///
/// - Running, or exited and unreaped: the number names that process, and `/proc` still holds it.
/// - Reaped: the number names no process, or a later one the kernel gave it, so the record alone
///   shows no process alive.
/// - In another PID namespace: a stand-in records `$$` of its own namespace, which names another
///   process or none in the test's namespace, so the record holds only for stand-ins that run in
///   the test's namespace.
///
/// # Panics
///
/// `pid_record` panics where the file cannot be read for another reason than its absence, where it
/// holds no UTF-8 text and where a word of it is no PID in the canonical form of a `/proc` name.
pub(crate) fn pid_record(lane: &Lane, name: &str) -> Option<Vec<libc::pid_t>> {
    let path = lane.path(name);
    let bytes = match read_marker(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let text =
        std::str::from_utf8(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    Some(
        text.split_whitespace()
            .map(|pid| {
                numbered(OsStr::new(pid))
                    .unwrap_or_else(|| panic!("{}: invalid PID {pid:?}", path.display()))
            })
            .collect(),
    )
}

/// `workflow_step` writes the workflow's lane command for `job` to `step.sh` in the lane's scratch
/// directory and returns a `bash` command that runs that file from the checkout's top, with
/// `RUNNER_TEMP` set to the lane's `tmp`. Each [`Lane`] takes one call, since `File::create_new`
/// requires a fresh `step.sh`.
///
/// # Panics
///
/// `workflow_step` panics where [`checkout_lane_commands`] panics, where the workflows hold no lane
/// command for `job`, and where `step.sh` cannot be created new or written.
pub(crate) fn workflow_step(lane: &Lane, job: &str) -> Command {
    let commands = checkout_lane_commands();
    let script = lane.path("step.sh");
    File::create_new(&script)
        .and_then(|mut file| writeln!(file, "{}", commands.get(job)))
        .unwrap_or_else(|error| panic!("{}: {error}", script.display()));
    let mut shell = lane.command("bash");
    shell
        .args(["--noprofile", "--norc", "-eo", "pipefail"])
        .arg(&script)
        .current_dir(top())
        .env("RUNNER_TEMP", lane.path("tmp"));
    shell
}

/// The first PID in `pids` marks the start of a long command and triggers SIGINT to the workflow step.
/// A PID already in `pids` at the call triggers SIGINT ahead of the step's long command, so each
/// [`Lane`] takes one call. The call returns the text of `evidence/pins.txt`.
///
/// # Panics
///
/// `cancelled_workflow_pins` panics when the step ends ahead of the first PID, when that PID or the
/// step's end takes longer than 120 seconds, when a PID of `pids` is missing from `pids.stopped`,
/// when a process still carries the lane's marker after a further 120 seconds, when the step's exit
/// status or `evidence/exit.txt` differs from 143, or when the pins lack `rustc 1.99.0`.
pub(crate) fn cancelled_workflow_pins(lane: &Lane, job: &str) -> String {
    const HANG: Duration = Duration::from_secs(120);
    let mut shell = workflow_step(lane, job);
    shell.env("MODULE", "credit_model");
    // Bash preserves inherited SIG_IGN dispositions.
    crate::chaos_receipt_replay::defaulted(&mut shell, &[libc::SIGINT, libc::SIGTERM]);
    let step = lane.start(shell);
    let begun = Instant::now();
    while pid_record(lane, "pids").as_ref().is_none_or(Vec::is_empty) {
        if step.ended() {
            let (status, stdout, stderr) = step.wait(HANG);
            panic!("{job} exited {status} before starting its long command: {stdout}\n{stderr}");
        }
        assert!(
            begun.elapsed() < HANG,
            "{job} did not start its long command"
        );
        std::thread::sleep(PASS);
    }
    signal(step.pid(), libc::SIGINT);
    let stopped = Instant::now();
    while !step.ended() {
        assert!(stopped.elapsed() < HANG, "{job} did not stop");
        std::thread::sleep(PASS);
    }
    let launched = pid_record(lane, "pids").expect("the start record still exists");
    assert!(!launched.is_empty(), "{job} lost its start record");
    let handled = pid_record(lane, "pids.stopped").unwrap_or_default();
    let missing: Vec<_> = launched
        .into_iter()
        .filter(|pid| !handled.contains(pid))
        .collect();
    assert!(
        missing.is_empty(),
        "{job} sent no TERM to its long commands {missing:?}"
    );
    lane.assert_no_remaining_processes(HANG, job);
    let (status, stdout, stderr) = step.wait(HANG);
    assert_eq!(status.code(), Some(143), "{job}: {stdout}\n{stderr}");
    assert_eq!(lane.read("evidence/exit.txt"), "143\n", "{job}");
    let pins = lane.read("evidence/pins.txt");
    assert!(pins.contains("rustc 1.99.0"), "{job}: {pins}");
    pins
}

/// `scanned` scans `/proc` once and returns the id of each process whose `environ` holds the whole
/// entry `RUNNER_TRACKING_ID=<marker>` and whose `stat` record shows no zombie. `scanned` passes
/// over a process whose `environ` read fails with `ENOENT` or `ESRCH`, the errors of a process that
/// has gone, or with `EACCES` or `EPERM`, the errors of a process the test process may not read,
/// and one whose `stat` shows it gone; a process whose `stat` read fails otherwise stays listed,
/// and [`Pinned::carrying`] decides whether it gets a signal.
///
/// # Errors
///
/// `scanned` returns the error of a failed listing of `/proc`, any other error of an `environ`
/// read with the file's path, and `InvalidInput` for an empty `marker`, which every process with
/// an empty `RUNNER_TRACKING_ID` would match.
pub(crate) fn scanned(marker: &str) -> io::Result<Vec<libc::pid_t>> {
    if marker.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "an empty marker",
        ));
    }
    let token = format!("RUNNER_TRACKING_ID={marker}").into_bytes();
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Some(pid) = numbered(&entry.file_name()) else {
            continue;
        };
        let path = entry.path().join("environ");
        let environ = match fs::read(&path) {
            Ok(environ) => environ,
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT | libc::ESRCH | libc::EACCES | libc::EPERM)
                ) =>
            {
                continue;
            }
            Err(error) => {
                let named = format!("{}: {error}", path.display());
                return Err(io::Error::new(error.kind(), named));
            }
        };
        if !carries(&environ, &token) {
            continue;
        }
        match Stat::read(pid) {
            Ok(None) => {}
            Ok(Some(stat)) if stat.state == b'Z' => {}
            _ => found.push(pid),
        }
    }
    Ok(found)
}

/// `numbered` parses a `/proc` entry name in the canonical id format of the path [`Stat::read`]
/// opens: ASCII decimal digits starting with `1` through `9`.
fn numbered(name: &OsStr) -> Option<libc::pid_t> {
    name.to_str()
        .filter(|name| !name.is_empty() && !name.starts_with('0'))
        .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|name| name.parse::<libc::pid_t>().ok())
}

fn carries(environ: &[u8], token: &[u8]) -> bool {
    environ.split(|&byte| byte == 0).any(|entry| entry == token)
}

/// `described` names each process of `found` by its id and, where `/proc` still gives one, the
/// command line read as the description is built.
fn described(found: &[libc::pid_t]) -> String {
    let named: Vec<String> = found
        .iter()
        .map(|pid| match fs::read(format!("/proc/{pid}/cmdline")) {
            Ok(line) if !line.is_empty() => {
                let words: Vec<String> = line
                    .split(|&byte| byte == 0)
                    .filter(|word| !word.is_empty())
                    .map(|word| String::from_utf8_lossy(word).into_owned())
                    .collect();
                format!("{pid} ({})", words.join(" ").escape_debug())
            }
            _ => pid.to_string(),
        })
        .collect();
    named.join(", ")
}

/// `made` creates the new directory `path`, requesting mode 0700; it panics where `path` exists.
fn made(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `led_by` puts `directory` ahead of the test process's `PATH`. It panics where `directory`
/// holds a `:`, which would split it into two entries of `PATH`.
pub(crate) fn led_by(directory: &Path) -> OsString {
    led_over(directory, own_path())
}

fn led_over(directory: &Path, rest: OsString) -> OsString {
    assert!(
        !directory.as_os_str().as_encoded_bytes().contains(&b':'),
        "{} holds a colon",
        directory.display()
    );
    let mut path = OsString::from(directory);
    path.push(":");
    path.push(rest);
    path
}

/// `own_path` panics if the test process has no `PATH`.
pub(crate) fn own_path() -> OsString {
    std::env::var_os("PATH").expect("the test process has a PATH")
}

/// A line of a stand-in `pkg-config`, behind its `#!` line: the stand-in goes on where
/// `PKG_CONFIG_LIBDIR` names the metadata directory that [`asked_over`] wrote beside it, and
/// exits 1 elsewhere. The reader of `pkg-config`'s answers starts the program without its
/// caller's variables, so a case names the directory its script is to ask over in that file.
pub(crate) const ASKED_OVER: &str =
    "[ \"$PKG_CONFIG_LIBDIR\" = \"$(cat \"${0%/*}/pkg-config.asked\")\" ] || exit 1\n";

/// `asked_over` names `metadata` as the directory over which a stand-in `pkg-config` of
/// `lane`'s `bin/` that holds [`ASKED_OVER`] answers.
pub(crate) fn asked_over(lane: &Lane, metadata: &Path) {
    let file = lane.bin().join("pkg-config.asked");
    fs::write(&file, metadata.as_os_str().as_encoded_bytes())
        .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
}

/// `removed` returns true for a name that [`shapes_as_variable`] matches, except `CARGO_TARGET_DIR`,
/// and for a name that starts with `STUB_`, `BASH_FUNC_` or `GIT_`.
fn removed(name: &OsStr) -> bool {
    let shapes =
        (name.to_str()).is_some_and(|name| name != "CARGO_TARGET_DIR" && shapes_as_variable(name));
    let name = name.as_encoded_bytes();
    shapes
        || name.starts_with(b"STUB_")
        || name.starts_with(b"BASH_FUNC_")
        || name.starts_with(b"GIT_")
}

pub(crate) fn marker() -> String {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .expect("the random device reads");
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("lane-test-{digits}")
}
