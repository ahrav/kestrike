//! `measure.sh` limits concurrent batches to the smaller of `BATCH_WORKERS`
//! and the count `nproc` reports. When SIGTERM or SIGINT ends the script,
//! or the batch pool ends with a failure, its batch workers exit too. The
//! script measures on an aarch64 host, from a checkout with no untracked
//! file, and merges a batch only when each of its roots completed a run of
//! the scheduled profile. The script reads the build's messages and judges
//! the batches through the tool `reach-measure` of `crates/kestrike-tools`,
//! which the fixture's launcher starts through the launcher of this checkout,
//! so the tests need the pinned toolchain that launcher builds with.
//! "This checkout" is the one that compiled these cases: the script and the
//! launcher are read at the place of the crate as the build had it. A test
//! program that another checkout built, which Cargo can start for this one
//! where both share a target directory, runs that checkout's script.
//!
//! The script starts each word of `reach-measure` as the command of the
//! tool `lane-supervise`, which runs the start in a session of its own
//! under the bound `TOOL_SECONDS` and stays in the script's process group.
//! `lane-supervise` empties the start's process group when `TOOL_SECONDS`
//! expires, when the start exits, or when `lane-supervise` receives
//! SIGHUP, SIGINT, or SIGTERM. Each start runs in its own session, detached
//! from the controlling terminal.
//!
//! A test signals a process in one of three ways. `Child::kill` goes to a
//! child that the test started, and it signals only a child the test has
//! not waited for; until then the ID stays that child's. `send_to_group`
//! signals the process group of a script that the test started as the
//! leader of a group of its own and has not waited for, so the ID names
//! that group. Every other
//! signal goes through `Process::send`, to a process that `Process::open`
//! opened by an ID above 1. There a signal other than 0 goes to a process
//! that was opened before the test checked whose it is: the script while
//! it is the test's child, the pool while it is the script's child, or a
//! process the held directory names while it carries the fixture's
//! `REACH_FIXTURE`.

use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const RUSTC: &str = r#"#!/bin/sh
case "$*" in
-vV) echo "host: ${REACH_HOST:-aarch64-fixture}" ;;
*) echo "$REACH_FIXTURE/sysroot" ;;
esac
"#;

const NPROC: &str = "#!/bin/sh\necho 2\n";

/// A stand-in for Cargo. Its build leaves the supervisor in the target directory that its environment
/// names, as Cargo's does, and names it there by its whole path: a name that is no whole path stands
/// below the working directory, as Cargo reads it. The build writes its working directory, its target
/// directory and its build directory, as its environment names them, to the fixture's `built`. The path
/// goes into the message as it stands, so a fixture root that holds a double quote, a backslash or a
/// control character gives a message that is no JSON, and the script's case fails.
const CARGO: &str = r#"#!/bin/sh
if [ "$1" = build ]; then
  printf '%s\n' "$(pwd -P)" "${CARGO_TARGET_DIR-}" "${CARGO_BUILD_BUILD_DIR-}" > "$REACH_FIXTURE/built"
  case ${CARGO_TARGET_DIR-} in
  /*) target=$CARGO_TARGET_DIR ;;
  *) target=$(pwd -P)/${CARGO_TARGET_DIR-} ;;
  esac
  mkdir -p "$target/release" &&
    cp "$REACH_FIXTURE/bin/campaign" "$target/release/campaign" || exit 1
  printf '{"reason":"compiler-artifact","target":{"name":"campaign"},"executable":"%s/release/campaign"}\n' \
    "$target"
fi
"#;

/// A stand-in for the supervisor. Each start appends the path it was started by and its subcommand to the
/// fixture's `starts`. A freeze, the subcommand `sweep`, asks the archived worker for its listing and ends
/// with 2 at a profile that the listing lacks, with the line that the supervisor writes for one. Each
/// manifest it writes states five counts, each at its default unless a `--set` of the freeze gives it
/// another value. A subcommand other than `sim` and `sweep` ends it with 2.
const CAMPAIGN: &str = r#"#!/bin/sh
echo "$0 $1" >> "$REACH_FIXTURE/starts"
if [ "$1" = sim ]; then
  mkdir -p "$4/lib"
  cp "$REACH_FIXTURE/bin/worker" "$4/worker"
  printf '{"record":{"provenance":{"revision":"%s","dirty":false,"untracked":%s,"environment":{"RUSTFLAGS":"%s"}}}}' \
    "$(git -C "$REACH_FIXTURE/repo" rev-parse HEAD)" "${REACH_UNTRACKED:-0}" "$RUSTFLAGS" > "$4/build"
  exit
fi
if [ "$1" != sweep ]; then
  echo "campaign: the stand-in has no subcommand $1" >&2
  exit 2
fi
sets=
while [ $# -gt 1 ]; do
  case $1 in
  --root) root=$2 ;;
  --archive) archive=$2 ;;
  --profiles) profiles=$2 ;;
  --set)
    sets="$sets $2"
    echo "$root $2" >> "$REACH_FIXTURE/sets"
    ;;
  esac
  shift
done
if ! listed=$(LLVM_PROFILE_FILE=/dev/null "$archive/worker" --capabilities); then
  echo "campaign sweep: the worker's listing failed" >&2
  exit 3
fi
for profile in $(echo "$profiles" | tr , ' '); do
  if ! echo "$listed" | grep -q "^profile: $profile "; then
    echo "campaign sweep: profile $profile has no listed held bounds" >&2
    exit 2
  fi
done
mkdir -p "$root/manifests"
for profile in $(echo "$profiles" | tr , ' '); do
  {
    printf 'toolchain = t\nbuild = b\nexecutable = e\n'
    for setting in restarts=1 same_time=400 turns=20000 records=1000000 bytes=48000000; do
      case " $sets" in
      *" ${setting%%=*}="*) ;;
      *) echo "${setting%%=*} = ${setting#*=}" ;;
      esac
    done
    for setting in $sets; do echo "${setting%%=*} = ${setting#*=}"; done
    printf 'root = %s\n' "${root##*/}"
  } > "$root/manifests/$profile.manifest"
done
"#;

/// A stand-in for the archived worker. It lists `upload`, `cluster-long` and `cluster-extent` as live,
/// but for the one that `REACH_UNLISTED` names, and `REACH_RECOVERY` as a recovery profile. A batch
/// appends one row to the fixture's `ran`: its profile, its first root and the five counts that the
/// manifest it was handed states, in the order of their keys. Each root's block states the `turns` and
/// the `same_time` of that manifest as `declared_turns` and `declared_same_time`, as the worker's does;
/// root 7 states a `same_time` of 400 in the mode `limited` and `turns` of 20000 in the mode `shortened`.
const WORKER: &str = r#"#!/bin/sh
echo profile > "$(echo "$LLVM_PROFILE_FILE" | sed "s/%p/$$/")"
if [ "$1" = --capabilities ]; then
  echo "profile: upload class=live"
  for name in cluster-long cluster-extent; do
    [ "$name" = "$REACH_UNLISTED" ] || echo "profile: $name class=live"
  done
  if [ -n "$REACH_RECOVERY" ]; then echo "profile: $REACH_RECOVERY class=recovery"; fi
  exit
fi
if [ "$REACH_MODE" = hold ]; then
  : > "$REACH_FIXTURE/held/$$"
  exec sleep 300
fi
mkdir "$REACH_FIXTURE/running/$$"
ls "$REACH_FIXTURE/running" | wc -l >> "$REACH_FIXTURE/peaks"
sleep 0.1
profile=$(basename "$2" .manifest)
counts=$(grep -E '^(restarts|same_time|turns|records|bytes) = ' "$2" | sort | tr '\n' ',')
limit=$(sed -n 's/^same_time = //p' "$2")
turns=$(sed -n 's/^turns = //p' "$2")
block() {
  printf 'root: %s\ncode: %s\nterminal: %s\ncounts: %s\nprofile: %s\ndeclared_turns: %s\ndeclared_same_time: %s\nend: %s\n' \
    "$1" "$2" "$3" "$4" "$5" "${7-$turns}" "${6-$limit}" "$1"
}
echo "sweep: ready"
first=
while read -r root; do
  if [ -z "$first" ]; then
    first=$root
    echo "$profile $first $counts" >> "$REACH_FIXTURE/ran"
  fi
  mode=count
  if [ "$root" = 7 ]; then mode=$REACH_MODE; fi
  case $mode in
  refused) printf 'root: 7\ncode: 2\nrefused: Profile\nend: 7\n' ;;
  panicked) printf 'root: 7\ncode: 3\nrun: panicked at worker.rs\nend: 7\n' ;;
  unloadable) printf 'root: 7\ncode: 3\nload: Truncated\nend: 7\n' ;;
  infrastructure) block 7 3 "infrastructure cap" false "$profile" ;;
  disagreeing) block 7 0 "complete pass fired=03 required=03" false "$profile" ;;
  elsewhere) block 7 0 "complete pass fired=03 required=03" true other ;;
  limited) block 7 0 "complete pass fired=03 required=03" true "$profile" 400 ;;
  shortened) block 7 0 "complete pass fired=03 required=03" true "$profile" "$limit" 20000 ;;
  twice) printf 'root: 7\ncode: 0\ncode: 1\nterminal: complete pass fired=03 required=03\ncounts: true\nprofile: %s\nend: 7\n' "$profile" ;;
  unsuccessful) block 7 1 "complete unsuccessful fired=03 required=03" false "$profile" ;;
  inconclusive) block 7 1 "complete inconclusive fired=03 required=03" false "$profile" ;;
  uncredited) block 7 1 "complete pass fired=03 required=03" false "$profile" ;;
  violation) block 7 1 "complete violation fired=03 required=03" false "$profile" ;;
  *) block "$root" 0 "complete pass fired=03 required=03" true "$profile" ;;
  esac
done
rmdir "$REACH_FIXTURE/running/$$"
"#;

const PROFDATA: &str = "#!/bin/sh\nfor last; do :; done\n: > \"$last\"\n";

const COV: &str = "#!/bin/sh\necho '{}'\n";

struct Host {
    root: PathBuf,
    script: Option<Child>,
}

impl Host {
    fn new(name: &str) -> Self {
        let root = Self::root(name);
        let host = Self { root, script: None };
        for directory in ["repo", "held", "running", "tmp"] {
            std::fs::create_dir(host.root.join(directory)).expect("a new directory");
        }
        for (rel, text) in [
            ("bin/rustc", RUSTC),
            ("bin/nproc", NPROC),
            ("bin/cargo", CARGO),
            ("bin/campaign", CAMPAIGN),
            ("bin/worker", WORKER),
            (
                "sysroot/lib/rustlib/aarch64-fixture/bin/llvm-profdata",
                PROFDATA,
            ),
            ("sysroot/lib/rustlib/aarch64-fixture/bin/llvm-cov", COV),
        ] {
            let path = host.root.join(rel);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
            std::fs::write(&path, text).expect("a script");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("an executable script");
        }
        // The script starts the repository's tools through the launcher of its checkout, which
        // here is the fixture's repository: its launcher starts the launcher of this crate's
        // checkout, and it is committed, since the script measures no tree with an untracked file.
        let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/tool.sh");
        let launcher = launcher.canonicalize().expect("the checkout's launcher");
        tools_built(&launcher);
        let stand_in = host.root.join("repo/scripts/tool.sh");
        std::fs::create_dir(stand_in.parent().expect("a parent")).expect("a new directory");
        let text = format!("#!/bin/sh\nexec bash '{}' \"$@\"\n", launcher.display());
        assert!(!launcher.display().to_string().contains('\''), "{text}");
        std::fs::write(&stand_in, text).expect("a launcher");
        // The script builds the supervisor into `target/reach-measure` of its checkout, which the
        // checkout ignores, as this repository ignores its `target`.
        std::fs::write(host.root.join("repo/.gitignore"), "/target\n").expect("an ignore file");
        host.git(&["init", "--quiet"]);
        host.git(&["add", "scripts/tool.sh", ".gitignore"]);
        host.git(&["commit", "--quiet", "--message", "fixture"]);
        host
    }

    /// `mkdir` reports `AlreadyExists` for an existing directory entry, including a symbolic
    /// link. Success means this call created the directory.
    fn root(name: &str) -> PathBuf {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let mut random = std::fs::File::open("/dev/urandom").expect("the random source");
        for _ in 0..16 {
            let mut drawn = [0u8; 8];
            random.read_exact(&mut drawn).expect("eight random bytes");
            let root = std::env::temp_dir().join(format!(
                "reach-measure-{}-{name}-{:016x}",
                std::process::id(),
                u64::from_ne_bytes(drawn)
            ));
            match std::fs::DirBuilder::new().mode(0o700).create(&root) {
                Ok(()) => {
                    let made = std::fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                        .open(&root)
                        .expect("the new root opens as a directory");
                    made.set_permissions(std::fs::Permissions::from_mode(0o700))
                        .expect("the new root takes mode 0700");
                    return root;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", root.display()),
            }
        }
        panic!("16 draws gave no free name for the fixture's root");
    }

    fn git(&self, arguments: &[&str]) {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=reach",
                "-c",
                "user.email=reach@example.invalid",
            ])
            .args(arguments)
            .current_dir(self.root.join("repo"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .expect("git runs");
        assert!(status.success(), "git {arguments:?}");
    }

    /// `measure` runs the script under the umask `REACH_UMASK` names, 022
    /// unless the caller sets it, and with SIGHUP, SIGINT and SIGTERM at
    /// their default action. A test process can inherit each as ignored,
    /// and a shell traps no signal that was ignored when it started.
    /// `REACH_SIGNALS` holds further options of `env`, which set a signal
    /// the script inherits to its default action or to ignored.
    /// The script starts without the runner's `POSIXLY_CORRECT`,
    /// `SHELLOPTS` and `BASH_ENV`, which set the mode, the options and the
    /// startup file of each Bash that inherits them; a case sets the one
    /// it needs on the returned command.
    /// When `REACH_ZERO` is nonempty, the script's Bash receives it as
    /// `argv[0]`.
    /// The script's environment names the fixture's `target` as Cargo's
    /// target directory and no build directory: a directory that the
    /// script does not choose, as one that checkouts share is.
    /// No variable of the caller whose name opens with `REACH_` reaches the
    /// script: the command takes each out and sets the three of its own.
    fn measure(&self, mode: &str, workers: Option<&str>) -> Command {
        let (state, scratch) = (self.root.join("state"), self.root.join("scratch"));
        self.measure_into(mode, workers, &state, &scratch)
    }

    fn measure_into(
        &self,
        mode: &str,
        workers: Option<&str>,
        state: &Path,
        scratch: &Path,
    ) -> Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../measure.sh");
        let path = std::env::var("PATH").expect("a search path");
        let mut command = Command::new("sh");
        for (name, _) in std::env::vars_os() {
            if name.as_bytes().starts_with(b"REACH_") {
                command.env_remove(name);
            }
        }
        command
            .args([
                "-c",
                "umask \"$REACH_UMASK\" && exec env --default-signal=HUP,INT,TERM $REACH_SIGNALS \
                 ${REACH_ZERO:+bash -c 'exec -a \"$REACH_ZERO\" bash \"$0\" \"$@\"'} \"$0\" \"$@\"",
            ])
            .arg(script)
            .arg("storage")
            .arg(state)
            .arg(scratch)
            .current_dir(self.root.join("repo"))
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            .env("REACH_FIXTURE", &self.root)
            .env("REACH_MODE", mode)
            .env("REACH_UMASK", "022")
            .env("TMPDIR", self.root.join("tmp"))
            .env("CARGO_TARGET_DIR", self.root.join("target"))
            .env_remove("CARGO_BUILD_BUILD_DIR")
            .env_remove("POSIXLY_CORRECT")
            .env_remove("SHELLOPTS")
            .env_remove("BASHOPTS")
            .env_remove("BASH_ENV")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("BATCH_SECONDS")
            .env_remove("TOOL_SECONDS")
            .env_remove("BATCH_WORKERS");
        if let Some(workers) = workers {
            command.env("BATCH_WORKERS", workers);
        }
        command
    }

    /// Commits a launcher that runs the shell lines `ahead` at each start
    /// of the word `word` of `reach-measure` and then starts this
    /// checkout's launcher, which it starts at once for every other first
    /// word, the supervisor's among them.
    fn ahead_of(&self, word: &str, ahead: &str) {
        self.ahead_where(&format!("\"$1 $2\" = 'reach-measure {word}'"), ahead);
    }

    /// The supervisor launcher receives `word` as `$7` after
    /// `lane-supervise --drain`, the bound, the shell, the launcher, and
    /// `reach-measure`.
    fn ahead_of_supervisor(&self, word: &str, ahead: &str) {
        self.ahead_where(&format!("\"$1 $7\" = 'lane-supervise {word}'"), ahead);
    }

    fn ahead_where(&self, test: &str, ahead: &str) {
        let launcher = self.root.join("repo/scripts/tool.sh");
        let forward = std::fs::read_to_string(&launcher).expect("the launcher");
        let forward = forward
            .strip_prefix("#!/bin/sh\n")
            .expect("a shell launcher");
        let text = format!("#!/bin/sh\nif [ {test} ]; then\n{ahead}\nfi\n{forward}");
        std::fs::write(&launcher, text).expect("a launcher");
        self.git(&[
            "commit",
            "--quiet",
            "--all",
            "--message",
            "a launcher with lines ahead of a start",
        ]);
    }

    /// Bash reads the file `BASH_ENV` names before the script's first
    /// line. A Bash that reads the file runs `lines` where its `$0` ends
    /// in `/measure.sh`.
    fn measure_behind(&self, lines: &str) -> Command {
        let file = self.root.join("entry.sh");
        let text = format!("case $0 in\n*/measure.sh)\n{lines}\n;;\nesac\n");
        let mut written = std::fs::File::create_new(&file).expect("a new file of entry lines");
        std::io::Write::write_all(&mut written, text.as_bytes()).expect("the entry lines");
        let mut command = self.measure("count", None);
        command.env("BASH_ENV", file);
        command
    }

    fn stand_in(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join("bin").join(name);
        std::fs::write(&path, text).expect("a stand-in");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("an executable stand-in");
        path
    }

    /// Returns entry names from the script's `TMPDIR`.
    fn temporary(&self) -> Vec<std::ffi::OsString> {
        std::fs::read_dir(self.root.join("tmp"))
            .expect("the temporary directory")
            .map(|entry| entry.expect("a directory entry").file_name())
            .collect()
    }

    fn held(&self) -> Vec<String> {
        std::fs::read_dir(self.root.join("held"))
            .expect("the held directory")
            .map(|entry| {
                entry
                    .expect("a directory entry")
                    .file_name()
                    .into_string()
                    .expect("a process id")
            })
            .collect()
    }

    /// Whether the environment read under the ID of `process` holds this
    /// fixture's `REACH_FIXTURE`, which each process the script starts
    /// inherits. Once a worker has ended, the kernel may give its ID to a
    /// process that does not hold it.
    fn started(&self, process: &Process) -> bool {
        let own = [b"REACH_FIXTURE=", self.root.as_os_str().as_bytes()].concat();
        process.file("environ").is_some_and(|environment| {
            environment
                .split(|&byte| byte == 0)
                .any(|entry| entry == own)
        })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let held = self.held().into_iter();
        let held = held.filter_map(|pid| Process::open(pid.parse().ok()?));
        for process in held.filter(|process| self.started(process)) {
            let _ = process.send(libc::SIGKILL);
        }
        if let Some(mut script) = self.script.take() {
            // The script is an unwaited child, so its ID names it until the wait below. A signal
            // through a process descriptor uses a separate syscall from the `kill` calls that a
            // case's listener holds.
            let sent =
                Process::open(script.id()).is_some_and(|process| process.send(libc::SIGKILL));
            if !sent {
                let _ = script.kill();
            }
            let _ = until(10, || !matches!(script.try_wait(), Ok(None)));
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn until(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

const BUILT_CAMPAIGN: &str = "{\"reason\":\"compiler-artifact\",\"target\":{\"name\":\"campaign\"},\
    \"executable\":\"/fixture/campaign\"}\n";

/// Runs `reach-measure campaign-executable` through `launcher` once in
/// this process and blocks each caller until that run ends. The launcher
/// completes the build before fixture timing begins. If the run stalls,
/// callers can block indefinitely.
///
/// # Panics
///
/// Panics unless the tool exits 0 and prints `/fixture/campaign`.
fn tools_built(launcher: &Path) {
    static BUILT: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    let built = BUILT.get_or_init(|| {
        // A Bash that inherits these four variables takes its mode, options
        // and startup file from them.
        let mut run = Command::new("bash")
            .arg(launcher)
            .args(["reach-measure", "campaign-executable"])
            .env_remove("POSIXLY_CORRECT")
            .env_remove("SHELLOPTS")
            .env_remove("BASHOPTS")
            .env_remove("BASH_ENV")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("the launcher does not start: {error}"))?;
        // The pipe can hold the entire message even if the reader has yet to
        // start. Dropping the write end ends the tool's input.
        let written = std::io::Write::write_all(
            &mut run.stdin.take().expect("the run's piped input"),
            BUILT_CAMPAIGN.as_bytes(),
        );
        let output = run
            .wait_with_output()
            .map_err(|error| format!("the launcher's run is unread: {error}"))?;
        if written.is_ok()
            && output.status.code() == Some(0)
            && output.stdout == b"/fixture/campaign\n"
        {
            Ok(())
        } else {
            Err(format!(
                "the launcher's run of reach-measure: write {written:?}, {output:?}"
            ))
        }
    });
    if let Err(refusal) = built {
        panic!("premise: {refusal}");
    }
}

fn running(pid: &str) -> bool {
    Path::new("/proc").join(pid).exists()
}

/// A zombie retains its `/proc/<pid>/stat` record until its parent reaps
/// it, so `unended` reads the state behind the command name's last `)`.
/// `unended` returns `None` for the states `Z` and `X` and for a missing
/// record. For other records, `Some` contains the record's text, and for
/// other read failures, a message naming `pid` and the error.
fn unended(pid: &str) -> Option<String> {
    let record = match std::fs::read(Path::new("/proc").join(pid).join("stat")) {
        Ok(record) => record,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return None,
        Err(error) => return Some(format!("the record of {pid} is unread: {error}")),
    };
    let close = record.iter().rposition(|&byte| byte == b')');
    let state = close.and_then(|close| record.get(close + 2));
    (!matches!(state, Some(b'Z' | b'X'))).then(|| String::from_utf8_lossy(&record).into_owned())
}

/// Whether `number` names an open descriptor of this process. A seccomp
/// filter or tracer can substitute an open call's return value, and
/// `F_GETFD` reports `EBADF` for an invalid descriptor number.
fn stands(number: i32) -> bool {
    // SAFETY: `F_GETFD` takes the number by value and reads its flags.
    unsafe { libc::fcntl(number, libc::F_GETFD, libc::c_long::from(0_u8)) != -1 }
}

/// One process, held by a PID file descriptor. The descriptor names the
/// process that had the ID `pid` when `open` ran, also after that process
/// has ended and the kernel has given the ID to another one. `pidfd_open`
/// needs Linux 5.3 or later.
struct Process {
    pid: u32,
    descriptor: OwnedFd,
}

impl Process {
    /// Opens the process that has the ID `pid` now. `None` for an ID below
    /// 2, since the first process of a PID namespace has the ID 1, and for
    /// an ID that `pidfd_open` refuses, as one that names no process.
    ///
    /// A seccomp filter or a tracer can return any number from
    /// `pidfd_open`, so `open` owns the returned number only where
    /// [`stands`] finds an open descriptor at that number. It owns a
    /// returned 0 only where descriptor 0 was closed ahead of the call,
    /// when the kernel can give that number to the new descriptor. A
    /// filter's error answer can return 0 while descriptor 0 is the
    /// process's standard input. If descriptor 0 was already open, `open`
    /// returns `None` for a returned 0 and leaves descriptor 0 open.
    fn open(pid: u32) -> Option<Self> {
        if pid < 2 {
            return None;
        }
        let id = libc::pid_t::try_from(pid).ok()?;
        let free = !stands(0);
        let (id, zero) = (libc::c_long::from(id), libc::c_long::from(0_i32));
        // SAFETY: `pidfd_open` takes a PID and flags by value and touches no
        // memory.
        let descriptor =
            unsafe { libc::syscall(libc::SYS_pidfd_open, id, zero, zero, zero, zero, zero) };
        let descriptor = i32::try_from(descriptor).ok();
        let descriptor = descriptor.filter(|&fd| (fd > 0 || (fd == 0 && free)) && stands(fd))?;
        // SAFETY: `descriptor` is the open descriptor `pidfd_open` just
        // returned, which this value alone owns where the kernel answered
        // the call. Where another party answered with a number the process
        // already holds, `stands` confirms only that the descriptor is
        // open, and the drop of this value closes it.
        let descriptor = unsafe { OwnedFd::from_raw_fd(descriptor) };
        Some(Self { pid, descriptor })
    }

    /// Sends `signal` to the opened process and says whether the kernel
    /// sent it. Once that process has ended and its parent has waited for
    /// it, no process gets the signal, whichever process has the ID then.
    fn send(&self, signal: i32) -> bool {
        // SAFETY: `pidfd_send_signal` takes the descriptor, signal, and flags by value. A null
        // `siginfo_t` pointer requests the signal information that `kill` sends.
        let sent = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                libc::c_long::from(self.descriptor.as_raw_fd()),
                libc::c_long::from(signal),
                libc::c_long::from(0_i32),
                libc::c_long::from(0_i32),
                libc::c_long::from(0_i32),
                libc::c_long::from(0_i32),
            )
        };
        sent == 0
    }

    /// The file `name` of `/proc/<pid>`, read by the ID. While the kernel
    /// keeps the ID for the opened process, the file is that process's.
    /// Once the ID and the file are another process's, `send` reaches no
    /// process. So a check of this file that `send` follows signals only a
    /// process whose file the check read.
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        own_view(Path::new("/proc")).ok()?;
        std::fs::read(format!("/proc/{}/{name}", self.pid)).ok()
    }

    /// The parent that the `PPid:` line of the status names.
    fn parent(&self) -> Option<u32> {
        let status = String::from_utf8(self.file("status")?).ok()?;
        let line = status.lines().find_map(|line| line.strip_prefix("PPid:"))?;
        line.trim().parse().ok()
    }
}

/// Sends `signal` to the process `pid` names while its status names
/// `parent` as its parent: the caller, or a process the caller started.
/// The process is opened before its status is read, so a process that the
/// kernel gives the ID to after that gets no signal.
fn send_to_child(signal: i32, parent: u32, pid: u32) -> bool {
    Process::open(pid)
        .is_some_and(|process| process.parent() == Some(parent) && process.send(signal))
}

/// `leader` must be a child that the caller started with
/// `process_group(0)` and holds unwaited. The kernel keeps the ID of an
/// unwaited child, so the ID names the group that child leads and no
/// other group.
fn send_to_group(signal: i32, leader: &Child) -> bool {
    let Some(group) = libc::pid_t::try_from(leader.id()).ok().filter(|id| *id > 1) else {
        return false;
    };
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    unsafe { libc::killpg(group, signal) == 0 }
}

/// `group_of` returns the process-group ID in the `stat` record of `process`, the third field
/// after the command name.
fn group_of(process: &Process) -> Option<u32> {
    let record = process.file("stat")?;
    let close = record.iter().rposition(|&byte| byte == b')')?;
    let fields = String::from_utf8_lossy(&record[close + 1..]).into_owned();
    fields.split_ascii_whitespace().nth(2)?.parse().ok()
}

/// `supervisor_above` searches up to 16 ancestors of `pid` and returns the nearest one with
/// `lane-supervise` among its first three arguments.
fn supervisor_above(pid: &str) -> Option<Process> {
    let mut process = Process::open(pid.parse().ok()?)?;
    for _ in 0..16 {
        process = Process::open(process.parent()?)?;
        let command = process.file("cmdline")?;
        let mut words = command.split(|&byte| byte == 0).take(3);
        if words.any(|word| word == b"lane-supervise") {
            return Some(process);
        }
    }
    None
}

/// With `TOSTOP` set, a write to the controlling terminal from a background
/// process group sends SIGTTOU to that group where the group is not
/// orphaned and the writer neither blocks nor ignores the signal.
struct Terminal {
    master: OwnedFd,
    slave: OwnedFd,
}

impl Terminal {
    fn open() -> Self {
        let last = std::io::Error::last_os_error;
        // SAFETY: `posix_openpt` takes its flags by value and returns a new
        // descriptor, which this value alone owns, or -1.
        let master = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
        assert!(master > 2, "premise: a pseudoterminal opens: {}", last());
        // SAFETY: `master` is the open descriptor `posix_openpt` just returned.
        let master = unsafe { OwnedFd::from_raw_fd(master) };
        let mut name = [0; 128];
        // SAFETY: the three calls take the master by value, and `ptsname_r`
        // writes at most `name.len()` bytes into `name`, NUL included.
        let named = unsafe {
            libc::grantpt(master.as_raw_fd()) == 0
                && libc::unlockpt(master.as_raw_fd()) == 0
                && libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len()) == 0
        };
        assert!(
            named,
            "premise: the pseudoterminal names its slave: {}",
            last()
        );
        // SAFETY: `ptsname_r` wrote a NUL-terminated path into `name`, and
        // `open` returns a new descriptor, which this value alone owns, or -1.
        let slave = unsafe {
            libc::open(
                name.as_ptr(),
                libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
            )
        };
        assert!(slave > 2, "premise: the slave opens: {}", last());
        // SAFETY: `slave` is the open descriptor `open` just returned.
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        // SAFETY: every field of `termios` admits an all-zero bit pattern.
        let mut settings: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: `tcgetattr` writes `settings`, storage for one `termios`.
        let read = unsafe { libc::tcgetattr(slave.as_raw_fd(), &raw mut settings) };
        settings.c_lflag |= libc::TOSTOP;
        // SAFETY: `tcsetattr` reads `settings`, which lives through the call.
        let set = unsafe { libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &raw const settings) };
        assert!(read == 0 && set == 0, "premise: TOSTOP is set: {}", last());
        Self { master, slave }
    }

    fn slave(&self) -> Stdio {
        Stdio::from(
            self.slave
                .try_clone()
                .expect("premise: the slave duplicates"),
        )
    }

    /// The reader collects bytes until end of file or a read error and
    /// keeps the bytes read ahead of an error. `written` returns `None` if
    /// the reader is still running at the `seconds` deadline.
    fn written(self, seconds: u64) -> Option<Vec<u8>> {
        let Self { master, slave } = self;
        drop(slave);
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = std::fs::File::from(master).read_to_end(&mut bytes);
            bytes
        });
        until(seconds, || reader.is_finished()).then(|| reader.join().expect("the reader ends"))
    }
}

/// The IDs the kernel lists as children under each thread of `parent`.
fn children(parent: u32) -> Vec<u32> {
    children_in(Path::new("/proc"), parent)
}

/// When `root/self/status` lists only the caller's PID in `NStgid:`, `own_view` returns `Ok`, and
/// the process IDs under `root` are those of the caller's PID namespace.
fn own_view(root: &Path) -> Result<(), String> {
    let status = std::fs::read_to_string(root.join("self/status"))
        .map_err(|error| format!("{}/self/status: {error}", root.display()))?;
    let ids: Vec<&str> = status
        .lines()
        .filter_map(|line| line.strip_prefix("NStgid:"))
        .flat_map(str::split_whitespace)
        .collect();
    let own = std::process::id().to_string();
    if ids == [own.as_str()] {
        Ok(())
    } else {
        Err(format!(
            "{} numbers the processes of another PID namespace: NStgid {ids:?}",
            root.display()
        ))
    }
}

fn children_in(root: &Path, parent: u32) -> Vec<u32> {
    if let Err(refusal) = own_view(root) {
        panic!("premise: {refusal}");
    }
    let mut children = Vec::new();
    let threads = std::fs::read_dir(root.join(format!("{parent}/task"))).expect("the threads");
    for thread in threads {
        let listed = std::fs::read_to_string(thread.expect("a thread").path().join("children"))
            .expect("the kernel lists a thread's children");
        children.extend(
            listed
                .split_whitespace()
                .map(|id| id.parse::<u32>().expect("a process id")),
        );
    }
    children
}

#[test]
fn two_hosts_of_one_name_stand_in_roots_of_their_own_with_mode_0700() {
    let hosts = [Host::new("twin"), Host::new("twin")];
    assert_ne!(hosts[0].root, hosts[1].root);
    for host in &hosts {
        let status = std::fs::symlink_metadata(&host.root).expect("the root's status");
        assert!(status.is_dir(), "{}", host.root.display());
        assert_eq!(
            status.permissions().mode() & 0o7777,
            0o700,
            "{}",
            host.root.display()
        );
    }
}

#[test]
fn the_batches_run_within_the_worker_bound_and_the_processor_count() {
    for (workers, bound) in [(None, 2), (Some("1"), 1), (Some("9"), 2)] {
        let host = Host::new(&format!("bound-{}", workers.unwrap_or("default")));
        let output = host
            .measure("count", workers)
            .output()
            .expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{workers:?}: {stderr}");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("upload: 50 of 50 roots pass"),
            "{workers:?}"
        );
        let peaks: Vec<usize> = std::fs::read_to_string(host.root.join("peaks"))
            .expect("the batches' counts")
            .lines()
            .map(|line| line.trim().parse().expect("a count"))
            .collect();
        assert_eq!(peaks.len(), 30, "{workers:?}");
        assert!(
            peaks.iter().all(|&count| count <= bound),
            "{workers:?}: {peaks:?}"
        );
    }
    for refused in ["0", "many"] {
        let host = Host::new(&format!("refused-{refused}"));
        let output = host
            .measure("count", Some(refused))
            .output()
            .expect("the script runs");
        assert_eq!(output.status.code(), Some(2), "{refused}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("BATCH_WORKERS"),
            "{refused}"
        );
        assert!(!host.root.join("state").exists(), "{refused}");
    }
}

#[test]
fn a_script_that_a_signal_ends_leaves_no_batch_worker() {
    for (name, signal, code) in [("TERM", libc::SIGTERM, 143), ("INT", libc::SIGINT, 130)] {
        let mut host = Host::new(&format!("reap-{name}"));
        let script = host
            .measure("hold", None)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the script starts");
        let pid = script.id();
        host.script = Some(script);
        assert!(until(60, || host.held().len() >= 2), "{name}: no batch");
        let held = host.held();
        assert!(send_to_child(signal, std::process::id(), pid), "{name}");
        assert!(
            until(10, || !held.iter().any(|pid| running(pid))),
            "{name}: batch workers outlive the script"
        );
        let status = host
            .script
            .take()
            .expect("the script")
            .wait()
            .expect("the script ends");
        assert_eq!(status.code(), Some(code), "{name}");
    }
}

/// The script's environment holds an exported `SHELLOPTS` with `monitor`.
/// The script keeps `SHELLOPTS` to its own shell, so each batch's shell
/// starts with job control off and its worker stays in the pool's process
/// group. A SIGINT to the script ends every batch worker, and the script
/// exits 130.
#[test]
fn a_script_under_an_exported_monitor_option_leaves_no_batch_worker_at_a_sigint() {
    let mut host = Host::new("monitor-pool");
    let script = host
        .measure("hold", None)
        .env("SHELLOPTS", "monitor")
        .env("BASHOPTS", "cmdhist")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the script starts");
    let pid = script.id();
    host.script = Some(script);
    assert!(until(60, || host.held().len() >= 2), "no batch");
    let held = host.held();
    for worker in &held {
        let process = worker.parse().ok().and_then(Process::open);
        let process = process.filter(|process| host.started(process));
        let environment = process.and_then(|process| process.file("environ"));
        let environment = environment.expect("premise: a held worker's environment reads");
        let options: Vec<String> = environment
            .split(|&byte| byte == 0)
            .filter(|entry| entry.starts_with(b"SHELLOPTS=") || entry.starts_with(b"BASHOPTS="))
            .map(|entry| String::from_utf8_lossy(entry).into_owned())
            .collect();
        assert_eq!(
            options,
            [] as [&str; 0],
            "the script's shell options in the environment of the worker {worker}"
        );
    }
    assert!(send_to_child(libc::SIGINT, std::process::id(), pid));
    assert!(
        until(10, || !held.iter().any(|pid| running(pid))),
        "batch workers outlive the script"
    );
    let script = host.script.take().expect("the script");
    let status = script.wait_with_output().expect("the script ends").status;
    assert_eq!(status.code(), Some(130));
}

/// The child of the test executable holds `POSIXLY_CORRECT=1` and
/// `SHELLOPTS=xtrace`. A Bash that inherits them starts in POSIX mode,
/// where it reads no `BASH_ENV` file, and traces each command on standard
/// error. [`Host::measure`] starts the script without them, so the case of
/// the script started with job control on, which rests on its `BASH_ENV`
/// lines, passes in that child.
#[test]
fn a_case_holds_its_verdict_under_a_runner_in_posix_mode_with_xtrace_exported() {
    const ID: &str =
        "a_script_started_with_job_control_on_keeps_its_first_supervisor_in_its_process_group";
    let output = Command::new(std::env::current_exe().expect("the test executable has a path"))
        .args(["--exact", ID, "--nocapture", "--test-threads=1"])
        .env("POSIXLY_CORRECT", "1")
        .env("SHELLOPTS", "xtrace")
        .stdin(Stdio::null())
        .output()
        .expect("premise: the test executable starts");
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
        "{output:?}"
    );
}

/// A pool whose leader a signal kills reports that status while its
/// batches still run; the script ends each of them before it exits.
#[test]
fn a_pool_that_a_signal_kills_leaves_no_batch_worker() {
    let mut host = Host::new("pool");
    let script = host
        .measure("hold", None)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the script starts");
    let pid = script.id();
    host.script = Some(script);
    assert!(until(60, || host.held().len() >= 2), "no batch");
    let held = host.held();
    let holder = children(pid);
    assert_eq!(holder.len(), 1, "the script's children: {holder:?}");
    let pool = children(holder[0]);
    assert_eq!(pool.len(), 1, "the children of the pool's holder: {pool:?}");
    assert!(
        send_to_child(libc::SIGKILL, holder[0], pool[0]),
        "the pool {} is gone",
        pool[0]
    );
    let status = host
        .script
        .take()
        .expect("the script")
        .wait()
        .expect("the script ends");
    assert_eq!(status.code(), Some(137));
    assert!(
        until(10, || !held.iter().any(|pid| running(pid))),
        "batch workers outlive the script"
    );
}

/// `Process::open` opens one process ID above 1, and a signal to a child
/// goes only to a process whose status names that parent. `pidfd_open`
/// refuses the ID 0 and opens the first process for a caller that may not
/// signal it, so the refusal of the ID 1 is the bound's own. The signal 0
/// reaches no process: the kernel only reports whether it could send one.
#[test]
fn a_signal_names_one_process_above_the_first_and_a_child_names_its_parent() {
    let mut child = Command::new("sleep")
        .arg("300")
        .spawn()
        .expect("a child starts");
    let (own, id) = (std::process::id(), child.id());
    let opened = [id, 0, 1].map(|pid| Process::open(pid).is_some());
    let to_child = [send_to_child(0, own, id), send_to_child(0, id, own)];
    child.kill().expect("the child is signalled");
    child.wait().expect("the child ends");
    assert_eq!(opened, [true, false, false], "the child, 0, 1");
    assert_eq!(
        to_child,
        [true, false],
        "to the test's child, to the child's"
    );
}

/// A case holds its `sleep 300` child in a `Sleeper`, so a panic that
/// unwinds past the guard terminates the child.
struct Sleeper(Child);

impl Sleeper {
    fn start() -> Self {
        let mut sleep = Command::new("sleep");
        sleep.arg("300").stdin(Stdio::null());
        sleep.stdout(Stdio::null()).stderr(Stdio::null());
        Self(sleep.spawn().expect("premise: a child starts"))
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = until(10, || !matches!(self.0.try_wait(), Ok(None)));
    }
}

/// Reaping the sleeper makes its ID available for reuse. After a panic
/// unwinds past the guard, the case expects `send_to_child` to report a
/// missing child. The case assumes `send_to_child` checks the ID before
/// the kernel reuses it for another child of this process.
#[test]
fn a_panic_that_unwinds_past_a_sleeper_ends_its_child() {
    let unwound = std::panic::catch_unwind(|| {
        let sleeper = Sleeper::start();
        let id = sleeper.0.id();
        std::panic::panic_any((id, send_to_child(0, std::process::id(), id)));
    });
    let payload = unwound.expect_err("premise: the panic unwinds");
    let payload = payload.downcast::<(u32, bool)>();
    let (id, reached) = *payload.expect("premise: the sleeper's ID and the probe's answer");
    assert!(
        reached,
        "premise: the probe reaches the running sleeper {id}"
    );
    let left = send_to_child(0, std::process::id(), id);
    assert!(!left, "the sleeper {id} outlives its guard");
}

/// Marks a process of the test executable that runs one case alone.
const ALONE: &str = "REACH_MEASURE_ALONE";

/// `alone` returns `true` where [`runs_alone`] accepts the process's
/// [`ALONE`] value and its arguments for the case `id`. In every other
/// process it runs the case `id` in a child of the test executable whose
/// [`ALONE`] value is `id`, requires that the case passes there, and
/// returns `false`.
/// A filter that the case installs stays the child's.
fn alone(id: &str) -> bool {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let marker = std::env::var(ALONE).ok();
    if runs_alone(id, marker.as_deref(), &arguments) {
        return true;
    }
    let output = Command::new(std::env::current_exe().expect("the test executable has a path"))
        .args(["--exact", id, "--nocapture", "--test-threads=1"])
        .env(ALONE, id)
        .stdin(Stdio::null())
        .output()
        .expect("premise: the test executable starts");
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
        "{output:?}"
    );
    false
}

fn runs_alone(id: &str, marker: Option<&str>, arguments: &[String]) -> bool {
    let count = |word: &str| {
        arguments
            .iter()
            .filter(|argument| *argument == word)
            .count()
    };
    let known = ["--exact", "--test-threads=1", "--nocapture"];
    marker == Some(id)
        && count(id) == 1
        && count("--exact") > 0
        && count("--test-threads=1") > 0
        && arguments
            .iter()
            .all(|argument| argument == id || known.contains(&argument.as_str()))
}

#[test]
fn a_case_runs_alone_only_under_its_own_marker_and_its_exact_arguments() {
    let arguments = |list: &[&str]| list.iter().map(|&word| word.to_owned()).collect::<Vec<_>>();
    let own = arguments(&["--exact", "case", "--nocapture", "--test-threads=1"]);
    assert!(runs_alone("case", Some("case"), &own));
    let legs = [
        (
            "an inherited marker of another value",
            Some("1"),
            own.clone(),
        ),
        ("another case's marker", Some("other"), own.clone()),
        ("no marker", None, own.clone()),
        (
            "a run of every case that matches",
            Some("case"),
            arguments(&["case", "--test-threads=1"]),
        ),
        (
            "two named cases",
            Some("case"),
            arguments(&["--exact", "case", "other", "--test-threads=1"]),
        ),
        (
            "cases on several threads",
            Some("case"),
            arguments(&["--exact", "case"]),
        ),
        (
            "a skip whose value is the case's name, over every case",
            Some("case"),
            arguments(&["--exact", "--test-threads=1", "--skip", "case"]),
        ),
        (
            "a log file whose name is the case's name, over every case",
            Some("case"),
            arguments(&["--logfile", "case", "--exact", "--test-threads=1"]),
        ),
        (
            "the two options as the values of others, beside the case",
            Some("case"),
            arguments(&["--skip", "--exact", "--logfile", "--test-threads=1", "case"]),
        ),
        (
            "the case named twice",
            Some("case"),
            arguments(&["--exact", "case", "case", "--test-threads=1"]),
        ),
    ];
    let admitted: Vec<&str> = legs
        .iter()
        .filter(|(_, marker, arguments)| runs_alone("case", *marker, arguments))
        .map(|(leg, _, _)| *leg)
        .collect();
    assert!(admitted.is_empty(), "{admitted:#?}");
}

/// On the calling thread, `filtered` installs a seccomp filter that
/// applies the action `action` to the system call `call` and allows every
/// other system call. It returns the result of `seccomp` called with
/// `flags`.
fn filtered(call: libc::c_long, action: u32, flags: libc::c_long) -> libc::c_long {
    let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf: 0,
        k,
    };
    let call = u32::try_from(call).expect("a system call number");
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, call),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, action),
    ];
    installed(&mut filter, flags)
}

fn installed(filter: &mut [libc::sock_filter], flags: libc::c_long) -> libc::c_long {
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("the filter's length fits"),
        filter: filter.as_mut_ptr(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes its arguments by value.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(unprivileged, 0, "{}", std::io::Error::last_os_error());
    let (mode, none): (libc::c_long, libc::c_long) = (libc::SECCOMP_SET_MODE_FILTER.into(), 0);
    let read = (&raw const program) as usize as libc::c_long;
    // SAFETY: `seccomp` reads `program` and the statements of `filter`,
    // which both live through the call.
    unsafe { libc::syscall(libc::SYS_seccomp, mode, flags, read, none, none, none) }
}

/// On the calling thread, `answers_fail` installs a filter that fails each
/// `ioctl` with the request `SECCOMP_IOCTL_NOTIF_SEND` with `EIO` and allows
/// every other system call. The filter reads the low half of the request's
/// 64-bit slot.
fn answers_fail() -> libc::c_long {
    let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf,
        k,
    };
    let call = u32::try_from(libc::SYS_ioctl).expect("a system call number");
    let request = libc::SECCOMP_IOCTL_NOTIF_SEND as u32;
    let slot = std::mem::offset_of!(libc::seccomp_data, args) + size_of::<u64>();
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let slot = u32::try_from(slot + low).expect("an offset");
    let failed = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EIO).expect("an error number");
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let mut filter = [
        statement(load, 0, 0, 0),
        statement(equal, 0, 3, call),
        statement(load, 0, 0, slot),
        statement(equal, 0, 1, request),
        statement(libc::BPF_RET, 0, 0, failed),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    installed(&mut filter, 0)
}

/// `listener` installs a filter on the calling thread and returns a new listener that receives a
/// notification for each invocation of syscall `call`.
fn listener(call: libc::c_long) -> OwnedFd {
    let flags = libc::c_long::try_from(libc::SECCOMP_FILTER_FLAG_NEW_LISTENER).expect("a flag");
    let listener = filtered(call, libc::SECCOMP_RET_USER_NOTIF, flags);
    let listener = i32::try_from(listener).ok().filter(|&fd| fd > 2);
    let listener = listener.unwrap_or_else(|| {
        let error = std::io::Error::last_os_error();
        panic!("premise: the installation returns a listener: {error}")
    });
    // SAFETY: `seccomp` returned `listener` for
    // `SECCOMP_FILTER_FLAG_NEW_LISTENER`, a new descriptor that this value
    // alone owns.
    unsafe { OwnedFd::from_raw_fd(listener) }
}

/// On the calling thread, `answering` installs a filter that reports each
/// `pidfd_open` to a listener. A thread answers the first reported call
/// with the return value `number` and then sends whether the kernel took
/// that answer.
fn answering(number: i32) -> std::sync::mpsc::Receiver<bool> {
    let listener = listener(libc::SYS_pidfd_open);
    let (told, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (receive, send) = (
            libc::SECCOMP_IOCTL_NOTIF_RECV,
            libc::SECCOMP_IOCTL_NOTIF_SEND,
        );
        // SAFETY: every field of `seccomp_notif`, including the nested
        // `seccomp_data`, admits an all-zero bit pattern.
        let mut notice: libc::seccomp_notif = unsafe { std::mem::zeroed() };
        // SAFETY: the `ioctl` writes `notice`, storage for one `seccomp_notif`.
        let reported = unsafe { libc::ioctl(listener.as_raw_fd(), receive, &raw mut notice) };
        let mut response = libc::seccomp_notif_resp {
            id: notice.id,
            val: number.into(),
            error: 0,
            flags: 0,
        };
        // SAFETY: the `ioctl` reads `response`, which lives through the call.
        let sent = unsafe { libc::ioctl(listener.as_raw_fd(), send, &raw mut response) };
        let _ = told.send(reported == 0 && sent == 0);
    });
    answers
}

#[derive(Clone, Copy, Debug)]
struct Kill {
    thread: u32,
    target: i32,
    signal: i32,
    refused: bool,
}

/// `Kills` records each reported `kill` call and the listener's first failure.
#[derive(Debug, Default)]
struct Kills {
    calls: Vec<Kill>,
    failed: Option<String>,
}

fn kernel_at_least(major: u32, minor: u32) -> bool {
    // SAFETY: every field of `utsname` admits an all-zero bit pattern.
    let mut name: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: `uname` writes one `utsname` into `name`, which outlives the call.
    if unsafe { libc::uname(&raw mut name) } != 0 {
        return false;
    }
    let release: Vec<u8> = name
        .release
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| byte.to_ne_bytes()[0])
        .collect();
    let release = String::from_utf8_lossy(&release);
    let mut parts = release.split(['.', '-']).map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(found)), Some(Ok(second))) => (found, second) >= (major, minor),
        _ => false,
    }
}

/// On the calling thread, `kills` installs a filter that reports each `kill` system call to a
/// listener. Each process and thread that the thread starts after the installation inherits the
/// filter. The listener's thread records each reported call and answers it: a call that
/// `refused` matches fails with `EPERM`, and every other call continues with
/// `SECCOMP_USER_NOTIF_FLAG_CONTINUE`, which needs Linux 5.5.
///
/// A receive or an answer that fails with an error other than `ENOENT` or `EINTR` writes
/// [`Kills::failed`] and ends the thread. The thread's end closes the listener, and the kernel
/// then fails each reported call with `ENOSYS`.
fn kills(
    refused: impl Fn(&Kill) -> bool + Send + 'static,
) -> std::sync::Arc<std::sync::Mutex<Kills>> {
    assert!(
        kernel_at_least(5, 5),
        "premise: the kernel runs a reported call on with SECCOMP_USER_NOTIF_FLAG_CONTINUE, from Linux 5.5"
    );
    let listener = listener(libc::SYS_kill);
    let record = std::sync::Arc::new(std::sync::Mutex::new(Kills::default()));
    let reported = std::sync::Arc::clone(&record);
    // `seccomp_data.args` stores each argument in a 64-bit slot. `word`
    // returns the low 32 bits as a signed number, the width of the ID and
    // of the signal that `kill` takes.
    let word = |register: u64| {
        u32::try_from(register & 0xffff_ffff)
            .expect("32 bits")
            .cast_signed()
    };
    let proceed = u32::try_from(libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE).expect("a flag");
    std::thread::spawn(move || {
        let failed = |line: String| {
            reported.lock().expect("the record of `kill` calls").failed = Some(line);
        };
        loop {
            // SAFETY: every field of `seccomp_notif`, including the nested
            // `seccomp_data`, admits an all-zero bit pattern.
            let mut notice: libc::seccomp_notif = unsafe { std::mem::zeroed() };
            // SAFETY: the `ioctl` writes `notice`, storage for one `seccomp_notif`.
            let received = unsafe {
                libc::ioctl(
                    listener.as_raw_fd(),
                    libc::SECCOMP_IOCTL_NOTIF_RECV,
                    &raw mut notice,
                )
            };
            if received != 0 {
                let error = std::io::Error::last_os_error();
                if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::EINTR)) {
                    continue;
                }
                return failed(format!("the listener's receive failed: {error}"));
            }
            let mut call = Kill {
                thread: notice.pid,
                target: word(notice.data.args[0]),
                signal: word(notice.data.args[1]),
                refused: false,
            };
            call.refused = refused(&call);
            reported
                .lock()
                .expect("the record of `kill` calls")
                .calls
                .push(call);
            let mut response = libc::seccomp_notif_resp {
                id: notice.id,
                val: 0,
                error: if call.refused { -libc::EPERM } else { 0 },
                flags: if call.refused { 0 } else { proceed },
            };
            // SAFETY: the `ioctl` reads `response`, which lives through the call.
            let sent = unsafe {
                libc::ioctl(
                    listener.as_raw_fd(),
                    libc::SECCOMP_IOCTL_NOTIF_SEND,
                    &raw mut response,
                )
            };
            if sent != 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ENOENT) {
                    continue;
                }
                return failed(format!("the listener's answer to {call:?} failed: {error}"));
            }
        }
    });
    record
}

/// A seccomp filter answers `pidfd_open` with 0 on the case's thread, so
/// the case runs in a process of its own. `Process::open` returns `None`
/// there, and descriptor 0 stays the file it was.
#[test]
fn an_open_owns_no_descriptor_zero_from_pidfd_open() {
    use std::os::unix::fs::MetadataExt;
    const ID: &str = "an_open_owns_no_descriptor_zero_from_pidfd_open";
    if !alone(ID) {
        return;
    }
    let zero = || std::fs::metadata("/proc/self/fd/0").map(|file| (file.dev(), file.ino()));
    let before = zero().expect("premise: descriptor 0 is open");
    let child = Sleeper::start();
    let id = libc::pid_t::try_from(child.0.id()).expect("a process id fits");
    let installed = filtered(libc::SYS_pidfd_open, libc::SECCOMP_RET_ERRNO, 0);
    assert_eq!(installed, 0, "{}", std::io::Error::last_os_error());
    let (id, none) = (libc::c_long::from(id), libc::c_long::from(0_i32));
    // SAFETY: `pidfd_open` takes a PID and flags by value.
    let answered = unsafe { libc::syscall(libc::SYS_pidfd_open, id, none, none, none, none, none) };
    let opened = Process::open(child.0.id()).is_some();
    let after = zero().ok();
    assert_eq!(
        answered, 0,
        "premise: the filter answers `pidfd_open` with 0"
    );
    assert!(!opened, "a `pidfd_open` that returns 0 is owned");
    assert_eq!(
        after,
        Some(before),
        "the refused open closed or replaced descriptor 0"
    );
}

/// A listener answers `pidfd_open` on the case's thread with the closed
/// descriptor number `dead`, so the case runs in a process of its own.
/// `Process::open` returns `None` there: an owner of `dead` would close
/// the replacement descriptor if the process reused `dead` before the
/// owner dropped.
#[test]
fn an_open_adopts_no_number_that_names_no_descriptor() {
    const ID: &str = "an_open_adopts_no_number_that_names_no_descriptor";
    if !alone(ID) {
        return;
    }
    // SAFETY: `F_DUPFD_CLOEXEC` takes the descriptor and the least number
    // by value.
    let dead = unsafe { libc::fcntl(0, libc::F_DUPFD_CLOEXEC, libc::c_long::from(1000_u16)) };
    assert!(dead >= 1000, "premise: a duplicate at a high number");
    // SAFETY: `dead` is the descriptor the duplication just returned,
    // which this case alone holds.
    let shut = unsafe { libc::close(dead) };
    assert!(shut == 0 && !stands(dead), "premise: {dead} is closed");
    let answers = answering(dead);
    let opened = Process::open(std::process::id()).is_some();
    let answered = answers.recv_timeout(Duration::from_secs(10));
    assert_eq!(answered, Ok(true), "premise: the listener answers {dead}");
    assert!(!opened, "an open owns {dead}, which names no descriptor");
    assert!(
        !stands(dead),
        "the refused open left a descriptor at {dead}"
    );
}

#[test]
fn an_open_owns_no_zero_that_a_filter_answers_while_descriptor_zero_is_closed() {
    const ID: &str = "an_open_owns_no_zero_that_a_filter_answers_while_descriptor_zero_is_closed";
    if !alone(ID) {
        return;
    }
    let closed =
        || !stands(0) && std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
    let child = Sleeper::start();
    // SAFETY: the case runs alone in its process and is the one user of
    // descriptor 0 there.
    let shut = unsafe { libc::close(0) };
    assert!(shut == 0 && closed(), "premise: descriptor 0 is closed");
    let installed = filtered(libc::SYS_pidfd_open, libc::SECCOMP_RET_ERRNO, 0);
    assert_eq!(installed, 0, "{}", std::io::Error::last_os_error());
    let opened = Process::open(child.0.id()).is_some();
    assert_eq!(
        (opened, closed()),
        (false, true),
        "an owner of the answered 0, and descriptor 0 still closed"
    );
}

/// When descriptor 0 is free, a successful `pidfd_open` returns 0.
/// Dropping the `Process` returned by `Process::open` closes descriptor
/// 0.
#[test]
fn an_open_owns_the_descriptor_zero_that_the_kernel_opens() {
    const ID: &str = "an_open_owns_the_descriptor_zero_that_the_kernel_opens";
    if !alone(ID) {
        return;
    }
    let closed =
        || !stands(0) && std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
    let child = Sleeper::start();
    // SAFETY: the case runs alone in its process and is the one user of
    // descriptor 0 there.
    let shut = unsafe { libc::close(0) };
    assert!(shut == 0 && closed(), "premise: descriptor 0 is closed");
    let process = Process::open(child.0.id());
    let number = process.as_ref().map(|open| open.descriptor.as_raw_fd());
    let sent = process.as_ref().is_some_and(|open| open.send(0));
    drop(process);
    assert_eq!(
        (number, sent, closed()),
        (Some(0), true, true),
        "the owned number, a signal 0 through it, descriptor 0 closed by the drop"
    );
}

/// A signal goes to the process that was opened and to no other. The first
/// process ends and the test waits for it. The test then puts the second
/// process's ID in place of the first's, which is the state after the
/// kernel has given the first's ID to a new process: the descriptor holds
/// an ended process and the ID names a running one. A signal sent by the
/// ID would reach the second process; the signal 0 sent through the
/// descriptor reaches none.
#[test]
fn a_signal_reaches_no_process_that_has_the_id_of_an_ended_one() {
    let sleeper = || {
        Command::new("sleep")
            .arg("300")
            .spawn()
            .expect("a process starts")
    };
    let (mut first, mut second) = (sleeper(), sleeper());
    let mut process = Process::open(first.id()).expect("the first process is open");
    let while_it_runs = process.send(0);
    first.kill().expect("the first process is signalled");
    first.wait().expect("the first process ends");
    process.pid = second.id();
    let after_it_ended = process.send(0);
    second.kill().expect("the second process is signalled");
    second.wait().expect("the second process ends");
    assert!(while_it_runs, "the opened process got no signal");
    assert!(!after_it_ended, "a process with the ended one's ID got it");
}

/// A host that ends sends SIGKILL to a held ID only while that process
/// carries the fixture's `REACH_FIXTURE`. The second process stands for one
/// that got a worker's ID after the worker ended.
#[test]
fn a_host_that_ends_signals_only_a_process_its_fixture_started() {
    let host = Host::new("own");
    let sleeper = |fixture: &Path| {
        Command::new("sleep")
            .arg("300")
            .env("REACH_FIXTURE", fixture)
            .spawn()
            .expect("a process starts")
    };
    let mut own = sleeper(&host.root);
    let mut other = sleeper(&host.root.join("other"));
    for process in [&own, &other] {
        std::fs::write(host.root.join("held").join(process.id().to_string()), "")
            .expect("a held name");
    }
    drop(host);
    let ended = until(10, || own.try_wait().expect("the own process").is_some());
    let left = other.try_wait().expect("the other process").is_none();
    for process in [&mut own, &mut other] {
        let _ = process.kill();
        let _ = until(10, || !matches!(process.try_wait(), Ok(None)));
    }
    assert!(ended, "the fixture's process outlives its host");
    assert!(left, "a process of another fixture was signalled");
}

/// Root 7 of the fixture's one profile prints the block its mode names.
/// A root whose run did not complete, ran another profile, or printed
/// fields that disagree stops the script before the run record.
/// NOT KEPT, the first sentence: the fixture's worker lists three live
/// profiles, root 7 of each prints that block, and the script ends at the
/// batch `upload 6`, as this case holds.
#[test]
fn a_root_that_completed_no_run_of_its_profile_stops_the_script() {
    for mode in [
        "refused",
        "panicked",
        "unloadable",
        "infrastructure",
        "disagreeing",
        "elsewhere",
        "twice",
    ] {
        let host = Host::new(&format!("stop-{mode}"));
        let output = host.measure(mode, None).output().expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{mode}: {stderr}");
        assert!(
            stderr.contains("the batch upload 6: root 7 "),
            "{mode}: {stderr}"
        );
        assert!(!host.root.join("scratch/run.json").exists(), "{mode}");
    }
}

/// A complete run that does not count adds its coverage and no pass. The
/// script names a violating root on standard error and still measures.
#[test]
fn a_complete_root_that_does_not_count_is_merged_and_a_violation_is_named() {
    for mode in ["unsuccessful", "inconclusive", "uncredited", "violation"] {
        let host = Host::new(&format!("merge-{mode}"));
        let output = host.measure(mode, None).output().expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{mode}: {stderr}");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("upload: 49 of 50 roots pass"),
            "{mode}"
        );
        let merged =
            std::fs::read_to_string(host.root.join("scratch/merge.list")).expect("the merge list");
        assert_eq!(merged.lines().count(), 30, "{mode}");
        let named = stderr
            .matches("measure.sh: upload root 7 ended in a violation")
            .count();
        assert_eq!(
            named,
            if mode == "violation" { 2 } else { 0 },
            "{mode}: {stderr}"
        );
    }
}

#[test]
fn a_host_of_another_architecture_is_refused_before_any_directory() {
    let host = Host::new("architecture");
    let output = host
        .measure("count", None)
        .env("REACH_HOST", "x86_64-fixture")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("aarch64 host; this host is x86_64-fixture"),
        "{stderr}"
    );
    assert!(!host.root.join("state").exists());
}

#[test]
fn an_untracked_file_in_the_checkout_is_refused_before_any_directory() {
    let host = Host::new("untracked");
    host.git(&["config", "status.showUntrackedFiles", "no"]);
    std::fs::write(host.root.join("repo/stray.rs"), "").expect("an untracked file");
    let output = host
        .measure("count", None)
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("untracked files"), "{stderr}");
    assert!(!host.root.join("state").exists());
}

#[test]
fn an_archive_built_beside_untracked_files_stops_the_script_before_the_run_record() {
    let host = Host::new("record");
    let output = host
        .measure("count", None)
        .env("REACH_UNTRACKED", "1")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("untracked 1"), "{stderr}");
    assert!(!host.root.join("scratch/run.json").exists());
}

#[test]
fn the_scratch_directory_is_owner_only_and_the_listing_names_the_recovery_profiles() {
    let host = Host::new("scratch");
    let output = host
        .measure("count", None)
        .env("REACH_UMASK", "000")
        .env("REACH_RECOVERY", "recovery-fixture")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("recovery-fixture: 50 of 50 roots pass")
    );
    for directory in ["scratch", "state"] {
        let mode = std::fs::metadata(host.root.join(directory))
            .expect("the directory")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "{directory}");
    }
    let sets = std::fs::read_to_string(host.root.join("sets")).expect("the freezes' counts");
    assert!(
        sets.lines()
            .any(|line| line.ends_with("/state/restarts restarts=20")),
        "{sets}"
    );
    assert!(
        sets.lines()
            .any(|line| line.ends_with("/state/extent same_time=800")),
        "{sets}"
    );
    let run: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(host.root.join("scratch/run.json")).expect("the run record"),
    )
    .expect("a run record");
    assert_eq!(run["counts"]["recovery-fixture"], "restarts=20");
    assert_eq!(run["counts"]["cluster-extent"], "same_time=800");
    let copied =
        std::fs::read_to_string(host.root.join("scratch/manifests/cluster-extent.manifest"))
            .expect("the extent profile's manifest");
    assert!(copied.ends_with("\nroot = extent\n"), "{copied}");
    assert_eq!(run["roots"], "1-50");
}

/// The supervisor's default of each count that a manifest of the fixture states.
const DEFAULTS: [(&str, &str); 5] = [
    ("bytes", "48000000"),
    ("records", "1000000"),
    ("restarts", "1"),
    ("same_time", "400"),
    ("turns", "20000"),
];

/// The rows that the batches of the sweep `profile` leave in the fixture's `ran` where each of its ten
/// batches, of first roots 1 to 46, was handed a manifest that states `set` and the default of every
/// other count.
fn ran_under(profile: &str, set: &[(&str, &str)]) -> Vec<String> {
    let mut counts = String::new();
    for (key, default) in DEFAULTS {
        let given = set.iter().find(|(named, _)| *named == key);
        let value = given.map_or(default, |(_, value)| value);
        counts.push_str(&format!("{key} = {value},"));
    }
    (0..10)
        .map(|batch| format!("{profile} {} {counts}", batch * 5 + 1))
        .collect()
}

/// Each batch of each sweep was handed a manifest that states the counts that the record states for its
/// sweep. A batch's worker
/// reads its counts from the manifest that the pool hands it and leaves one row with its profile, its
/// first root and those counts. The forty rows are compared with their count: each of the ten batches of
/// the recovery profile, of `cluster-long` and of `cluster-extent` read the values that the script names
/// for its sweep, which the record states, and every other count of every batch is the supervisor's
/// default. A batch that was handed another manifest than its nine neighbours fails the comparison by
/// its own row.
#[test]
fn each_counted_sweep_runs_under_the_counts_that_the_record_states() {
    let host = Host::new("counts");
    let output = host
        .measure("count", None)
        .env("REACH_RECOVERY", "recovery-fixture")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let sweeps: [(&str, &[(&str, &str)]); 4] = [
        ("upload", &[]),
        ("recovery-fixture", &[("restarts", "20")]),
        (
            "cluster-long",
            &[
                ("turns", "100000000"),
                ("records", "10000000"),
                ("bytes", "480000000"),
            ],
        ),
        ("cluster-extent", &[("same_time", "800")]),
    ];
    let mut expected: Vec<String> = sweeps
        .iter()
        .flat_map(|(profile, set)| ran_under(profile, set))
        .collect();
    expected.sort();
    let ran = std::fs::read_to_string(host.root.join("ran")).expect("the batches' rows");
    let mut ran: Vec<&str> = ran.lines().collect();
    ran.sort_unstable();
    assert_eq!(ran, expected);
    let run: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(host.root.join("scratch/run.json")).expect("the run record"),
    )
    .expect("a run record");
    assert_eq!(
        run["counts"],
        serde_json::json!({
            "cluster-extent": "same_time=800",
            "cluster-long": "turns=100000000,records=10000000,bytes=480000000",
            "recovery-fixture": "restarts=20",
        })
    );
}

/// A root of `cluster-extent` or of `cluster-long` that declares another count than the record states
/// ends the script with 2 at the tool's judgment, though the manifest in the scratch directory states the
/// record's count. In the first leg root 7 of each profile prints the supervisor's default `same_time` as
/// its `declared_same_time`, which is the limit of every profile but `cluster-extent`; in the second it
/// prints the default `turns`, which is the count of every profile but `cluster-long`.
#[test]
fn a_root_that_declares_another_count_than_the_record_states_ends_the_script() {
    let legs = [
        (
            "limited",
            "cluster-extent",
            "same_time = 800\n",
            "same_time = 400 where the run states same_time=800",
        ),
        (
            "shortened",
            "cluster-long",
            "turns = 100000000\n",
            "turns = 20000 where the run states turns=100000000",
        ),
    ];
    for (mode, profile, stated, differs) in legs {
        let host = Host::new(mode);
        let output = host.measure(mode, None).output().expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{mode}: {stderr}");
        let line = format!("measure.sh: the batch {profile} 6: root 7 declares {differs}\n");
        assert!(stderr.contains(&line), "{mode}: {stderr}");
        let manifest = host
            .root
            .join(format!("scratch/manifests/{profile}.manifest"));
        let manifest = std::fs::read_to_string(manifest).expect("premise: the sweep's manifest");
        assert!(manifest.contains(stated), "{mode}: {manifest}");
        assert!(!host.root.join("scratch/run.json").exists(), "{mode}");
    }
}

/// The script asks for the freeze of `cluster-long` and of `cluster-extent` whatever the worker lists.
/// Where the listing holds no such profile the supervisor refuses the freeze with its own line, and the
/// script ends with 2 at that freeze, ahead of its batches: no batch worker ran. A script that asks for
/// either freeze only where the listing holds the profile runs to its end in that leg.
#[test]
fn a_worker_that_lists_no_long_or_no_extent_profile_ends_the_script_at_the_refused_freeze() {
    for (profile, root) in [("cluster-long", "long"), ("cluster-extent", "extent")] {
        let host = Host::new("unlisted");
        let output = host
            .measure("count", None)
            .env("REACH_UNLISTED", profile)
            .output()
            .expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{profile}: {stderr}");
        assert!(
            stderr.contains(&format!(
                "campaign sweep: profile {profile} has no listed held bounds\n"
            )),
            "{profile}: {stderr}"
        );
        assert!(
            stderr.contains(&format!("measure.sh: the {root} freeze exited 2\n")),
            "{profile}: {stderr}"
        );
        for left in ["scratch/batches.list", "scratch/run.json", "ran", "peaks"] {
            assert!(!host.root.join(left).exists(), "{profile}: {left}");
        }
    }
}

/// Shell lines that put another program at the supervisor's place in the target directory that the
/// script's environment names, as the build of a second checkout that shares the directory does. The
/// program appends a line to the fixture's `other` and exits 3 where it is started. A rename puts it in
/// place, so a supervisor that runs from that place reads its own text to its end.
const OTHER_SUPERVISOR: &str = "mkdir -p \"$CARGO_TARGET_DIR/release\" && \
    printf '#!/bin/sh\\necho started >> \"$REACH_FIXTURE/other\"\\nexit 3\\n' \
    > \"$CARGO_TARGET_DIR/release/campaign.other\" && \
    chmod +x \"$CARGO_TARGET_DIR/release/campaign.other\" && \
    mv \"$CARGO_TARGET_DIR/release/campaign.other\" \"$CARGO_TARGET_DIR/release/campaign\"";

/// Each start of the supervisor names the program in `target/reach-measure` of the checkout, where the
/// script built it. The script builds from
/// its checkout as the working directory, with `target/reach-measure` as the target directory and as the
/// build directory, a name below that directory; the build's record of the three is compared with them.
/// In the first leg another program takes the supervisor's place in the environment's target directory
/// behind the script's build and ahead of its first start, in the second behind the first freeze. In both
/// the script runs to its tally, each of its four starts names the program in `target/reach-measure` of
/// the checkout, and the other program is started by nothing: it left no line. A script that builds into
/// the environment's directory starts the other program, at the archive or at the next freeze; one that
/// copies the program from there behind its first start fails the first leg; and one that gives Cargo
/// one of the two directories as a whole path, or not at all, fails at the build's record.
#[test]
fn a_program_at_the_supervisor_s_place_in_the_environment_s_target_directory_is_started_by_nothing()
{
    for leg in ["ahead of the first start", "between two freezes"] {
        let host = Host::new("replaced");
        if leg == "ahead of the first start" {
            host.ahead_of(
                "campaign-executable",
                &format!("  {OTHER_SUPERVISOR} || exit 4"),
            );
        } else {
            let own = CAMPAIGN
                .strip_prefix("#!/bin/sh\n")
                .expect("a shell stand-in");
            host.stand_in(
                "campaign",
                &format!(
                    "#!/bin/sh\nif [ \"$1\" = sweep ] && [ ! -e \"$REACH_FIXTURE/replaced\" ]; then\n  \
                     : > \"$REACH_FIXTURE/replaced\"\n  {OTHER_SUPERVISOR} || exit 4\nfi\n{own}"
                ),
            );
        }
        let output = host
            .measure("count", None)
            .output()
            .expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{leg}: {stderr}");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("upload: 50 of 50 roots pass"),
            "{leg}: {stderr}"
        );
        let checkout = host.root.join("repo").canonicalize().expect("the checkout");
        let built = std::fs::read_to_string(host.root.join("built")).expect("the build's record");
        assert_eq!(
            built,
            format!(
                "{}\ntarget/reach-measure\ntarget/reach-measure\n",
                checkout.display()
            ),
            "{leg}"
        );
        let own = checkout.join("target/reach-measure/release/campaign");
        let starts = std::fs::read_to_string(host.root.join("starts")).expect("the starts");
        let expected: String = ["sim", "sweep", "sweep", "sweep"]
            .iter()
            .map(|command| format!("{} {command}\n", own.display()))
            .collect();
        assert_eq!(starts, expected, "{leg}");
        let other = std::fs::read_to_string(host.root.join("target/release/campaign"))
            .expect("premise: the other program stands in the environment's target directory");
        assert!(other.ends_with("\nexit 3\n"), "{leg}: {other}");
        assert!(
            !host.root.join("other").exists(),
            "{leg}: the other program was started"
        );
    }
}

/// An operand `STATE` or `SCRATCH` that names `target/reach-measure` of the checkout, where the script
/// builds the supervisor, or a directory below it, ends the script with 2 and one line ahead of that
/// build: the build left no record and no directory, and the script made neither operand. The operands
/// are names below the working directory, the checkout, which the script reads as that directory's whole
/// name with the operand behind it.
#[test]
fn a_state_or_a_scratch_at_or_below_the_script_s_build_directory_is_refused_ahead_of_the_build() {
    let legs = [
        ("state", "target/reach-measure"),
        ("state", "target/reach-measure/state"),
        ("target/reach-measure", "scratch"),
        ("target/reach-measure/deep/state", "scratch"),
    ];
    for (state, scratch) in legs {
        let host = Host::new("overlap");
        let mut command = host.measure_into("count", None, Path::new(state), Path::new(scratch));
        let output = command.output().expect("the script runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{state} {scratch}: {stderr}");
        assert_eq!(
            stderr,
            "measure.sh: STATE and SCRATCH must stand outside target/reach-measure of the checkout, \
             where the script builds the supervisor\n",
            "{state} {scratch}"
        );
        for left in [
            "built",
            "starts",
            "repo/target",
            "repo/state",
            "repo/scratch",
        ] {
            assert!(!host.root.join(left).exists(), "{state} {scratch}: {left}");
        }
    }
}

/// A variable of the caller's environment whose name opens with `REACH_` reaches no stand-in, whether a
/// stand-in reads that name today or not. The case starts itself again with four such variables in the
/// environment, two of them names that no stand-in reads, and there a stand-in that the script starts
/// writes each `REACH_` variable it was given: the three of the common command and the one that the
/// case sets on it.
#[test]
fn a_reach_variable_of_the_caller_s_environment_reaches_no_stand_in() {
    const ID: &str = "a_reach_variable_of_the_caller_s_environment_reaches_no_stand_in";
    const GIVEN: [(&str, &str); 4] = [
        ("REACH_MODE2", "hold"),
        ("REACH_LIVE", "cluster-extent"),
        ("REACH_UNLISTED", "cluster-long"),
        ("REACH_RECOVERY", "recovery-given"),
    ];
    if GIVEN
        .iter()
        .any(|(name, value)| std::env::var(name).ok().as_deref() != Some(*value))
    {
        let output = Command::new(std::env::current_exe().expect("the test executable has a path"))
            .args(["--exact", ID, "--nocapture", "--test-threads=1"])
            .envs(GIVEN)
            .stdin(Stdio::null())
            .output()
            .expect("premise: the test executable starts");
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
            "{output:?}"
        );
        return;
    }
    let host = Host::new("given");
    host.stand_in(
        "nproc",
        "#!/bin/sh\nenv | grep '^REACH_' | sort > \"$REACH_FIXTURE/given\"\necho 2\n",
    );
    let output = host
        .measure("count", None)
        .env("REACH_HOST", "x86_64-fixture")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    let given = std::fs::read_to_string(host.root.join("given")).expect("the stand-in's record");
    assert_eq!(
        given,
        format!(
            "REACH_FIXTURE={}\nREACH_HOST=x86_64-fixture\nREACH_MODE=count\nREACH_UMASK=022\n",
            host.root.display()
        )
    );
}

/// The launcher waits in a command substitution for a child that sleeps
/// 120 seconds. The filename in `held` identifies the sleeping child
/// because `exec` preserves the shell's PID.
const HELD_120: &str =
    "  built=$(sh -c ': > \"$REACH_FIXTURE/held/$$\" && exec sleep 120' 2> /dev/null)";

/// A launcher that does not return ends the script at the bound of
/// `TOOL_SECONDS`, ahead of the first directory the script makes.
#[test]
fn a_launcher_that_does_not_return_ends_the_script_at_its_bound() {
    let host = Host::new("launcher-bound");
    host.ahead_of("campaign-executable", HELD_120);
    let began = std::time::Instant::now();
    let output = host
        .measure("count", None)
        .env("TOOL_SECONDS", "3")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(124), "{stderr}");
    assert!(began.elapsed().as_secs() < 60, "{:?}", began.elapsed());
    assert!(!host.root.join("state").exists());
    let held = host.held();
    assert_eq!(held.len(), 1, "the launcher's children: {held:?}");
    assert!(
        until(10, || !running(&held[0])),
        "the launcher's child outlives the script"
    );
    let refused = host
        .measure("count", None)
        .env("TOOL_SECONDS", "0")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("TOOL_SECONDS must be a positive integer"),
        "{stderr}"
    );
    // The supervisor rejects `TOOL_SECONDS` values above `u64::MAX` before
    // launching `reach-measure`. The script propagates the supervisor's
    // exit status of 125.
    let unread = host
        .measure("count", None)
        .env("TOOL_SECONDS", "99999999999999999999")
        .output()
        .expect("the script runs");
    let stderr = String::from_utf8_lossy(&unread.stderr);
    assert_eq!(unread.status.code(), Some(125), "{stderr}");
    assert!(
        stderr.contains("the limit 99999999999999999999 of ")
            && stderr.contains("bash is no count of seconds"),
        "{stderr}"
    );
    assert_eq!(host.held().len(), 1, "a start behind a refused bound");
    assert!(!host.root.join("state").exists());
    assert_eq!(host.temporary(), [] as [&str; 0], "the script's files");
}

const SIGNALS: [(&str, i32, i32); 3] = [
    ("TERM", libc::SIGTERM, 143),
    ("INT", libc::SIGINT, 130),
    ("HUP", libc::SIGHUP, 129),
];

/// Each start's word of `reach-measure`, with a path that the script
/// makes in its first phase behind that start.
const STARTS: [(&str, &str); 2] = [
    ("campaign-executable", "state"),
    ("batches", "scratch/export.json"),
];

/// Starts the script with its streams at the null device, as the leader of
/// a process group of its own, and waits until the launcher's lines ahead
/// of `word` have written one held name. Returns that name.
fn started_at(host: &mut Host, word: &str, name: &str) -> String {
    let mut command = host.measure("count", None);
    started(host, &mut command, &format!("{word} {name}"))
}

/// `started` returns the single held entry after verifying that its
/// child is running. `command` starts the script as the leader of a
/// process group of its own.
fn started(host: &mut Host, command: &mut Command, label: &str) -> String {
    let script = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the script starts");
    host.script = Some(script);
    assert!(until(120, || host.held().len() == 1), "{label}: no start");
    let held = host.held().remove(0);
    assert!(running(&held), "{label}: the start's child has ended");
    held
}

/// Waits up to `seconds` for the script's end and returns its exit code.
fn ended(host: &mut Host, seconds: u64) -> Option<i32> {
    let script = host.script.as_mut().expect("the script");
    let mut status = None;
    let waited = until(seconds, || {
        status = script.try_wait().expect("the script's state");
        status.is_some()
    });
    if waited {
        host.script = None;
    }
    status.and_then(|status| status.code())
}

/// `within` requires both `host.root/stdout` and `host.root/stderr` to be
/// available for creation. The exit code is `None` when the script is
/// still running at `seconds` or a signal ended it.
fn within(host: &mut Host, command: &mut Command, seconds: u64) -> (Option<i32>, String, String) {
    let file =
        |name: &str| std::fs::File::create_new(host.root.join(name)).expect("a new output file");
    command
        .stdin(Stdio::null())
        .stdout(file("stdout"))
        .stderr(file("stderr"));
    host.script = Some(command.spawn().expect("the script starts"));
    let code = ended(host, seconds);
    let read = |name: &str| {
        let bytes = std::fs::read(host.root.join(name)).expect("an output file");
        String::from_utf8_lossy(&bytes).into_owned()
    };
    (code, read("stdout"), read("stderr"))
}

/// A signal to the script alone, during either start of the tool, stops
/// that start. The child starts a 120-second sleep. The script exits with
/// the signal's status within 60 seconds, ahead of its next phase and
/// with no file left, and the child has exited by then.
#[test]
fn a_signal_to_the_script_alone_stops_a_start_and_ends_the_script() {
    for (word, next) in STARTS {
        for (name, signal, code) in SIGNALS {
            let mut host = Host::new(&format!("alone-{word}-{name}"));
            host.ahead_of(word, HELD_120);
            let held = started_at(&mut host, word, name);
            let pid = host.script.as_ref().expect("the script").id();
            assert!(
                send_to_child(signal, std::process::id(), pid),
                "{word} {name}"
            );
            assert_eq!(ended(&mut host, 60), Some(code), "{word} {name}");
            assert_eq!(
                unended(&held),
                None,
                "{word} {name}: the start's child outlives the script"
            );
            assert!(!host.root.join(next).exists(), "{word} {name}: {next}");
            assert_eq!(host.temporary(), [] as [&str; 0], "{word} {name}");
        }
    }
}

/// A signal to the script's process group, as a terminal's interrupt
/// sends it, reaches the supervisor of a start, which is a member of that
/// group. The child starts a 120-second sleep. The script exits with the
/// signal's status within 60 seconds, and the child has exited by then.
#[test]
fn a_signal_to_the_script_s_group_stops_a_start_and_ends_the_script() {
    for word in ["campaign-executable", "batches"] {
        for (name, signal, code) in SIGNALS {
            let mut host = Host::new(&format!("group-{word}-{name}"));
            host.ahead_of(word, HELD_120);
            let held = started_at(&mut host, word, name);
            let script = host.script.as_ref().expect("the script");
            assert!(send_to_group(signal, script), "{word} {name}");
            assert_eq!(ended(&mut host, 60), Some(code), "{word} {name}");
            assert_eq!(
                unended(&held),
                None,
                "{word} {name}: the start's child outlives the script"
            );
        }
    }
}

#[test]
fn an_interrupt_to_the_script_s_group_stops_a_start_under_an_inherited_ignored_sigterm() {
    std::thread::scope(|scope| {
        for (word, next) in STARTS {
            scope.spawn(move || {
                let mut host = Host::new(&format!("ignored-term-{word}"));
                host.ahead_of(word, HELD_120);
                let mut command = host.measure("count", None);
                command.env("REACH_SIGNALS", "--ignore-signal=TERM");
                let held = started(&mut host, &mut command, word);
                let script = host.script.as_ref().expect("the script");
                assert!(send_to_group(libc::SIGINT, script), "{word}");
                assert_eq!(ended(&mut host, 100), Some(130), "{word}");
                assert_eq!(
                    unended(&held),
                    None,
                    "{word}: the start's child outlives the script"
                );
                assert!(!host.root.join(next).exists(), "{word}: {next}");
            });
        }
    });
}

#[test]
fn an_interrupt_to_the_script_s_group_ends_a_child_of_the_supervisor_s_launcher() {
    for (word, next) in STARTS {
        let mut host = Host::new(&format!("launcher-child-{word}"));
        host.ahead_of_supervisor(word, HELD_120);
        let held = started_at(&mut host, word, "INT");
        let script = host.script.as_ref().expect("the script");
        assert!(send_to_group(libc::SIGINT, script), "{word}");
        assert_eq!(ended(&mut host, 60), Some(130), "{word}");
        assert!(
            until(10, || unended(&held).is_none()),
            "{word}: the launcher's child outlives the script"
        );
        assert!(!host.root.join(next).exists(), "{word}: {next}");
    }
}

#[test]
fn a_start_takes_sigint_as_the_script_inherited_it_and_ignores_sigquit() {
    const MASK: &str = "  grep '^SigIgn:' /proc/self/status > \"$REACH_FIXTURE/ignored\" || exit 3";
    let holds = |mask: u64, signal: i32| mask & (1 << (signal - 1)) != 0;
    let legs = [
        ("default", "--default-signal=QUIT", false),
        ("ignored", "--default-signal=QUIT --ignore-signal=INT", true),
    ];
    for (word, next) in STARTS {
        for (leg, options, inherited) in legs {
            for (place, status) in [("launcher", 125), ("command", 9)] {
                let mut host = Host::new(&format!("dispositions-{word}-{leg}-{place}"));
                let lines = format!("{MASK}\n  exit {status}");
                if place == "launcher" {
                    host.ahead_of_supervisor(word, &lines);
                } else {
                    host.ahead_of(word, &lines);
                }
                let mut command = host.measure("count", None);
                command.env("REACH_SIGNALS", options);
                let (code, _, stderr) = within(&mut host, &mut command, 120);
                let label = format!("{word} {leg} {place}");
                assert_eq!(code, Some(status), "{label}: {stderr}");
                let line = std::fs::read_to_string(host.root.join("ignored")).unwrap_or_default();
                let mask = line.strip_prefix("SigIgn:").map(str::trim);
                let mask = mask.and_then(|mask| u64::from_str_radix(mask, 16).ok());
                let mask = mask.unwrap_or_else(|| {
                    panic!("premise: {label}: the lines wrote a mask: {line:?}: {stderr}")
                });
                assert_eq!(
                    holds(mask, libc::SIGINT),
                    inherited,
                    "{label}: SIGINT: {line}"
                );
                assert!(holds(mask, libc::SIGQUIT), "{label}: SIGQUIT: {line}");
                assert!(!host.root.join(next).exists(), "{label}: {next}");
            }
        }
    }
}

/// A member of a start's process group that ignores SIGTERM gets SIGKILL
/// from the supervisor 30 seconds behind the bound, ahead of the
/// supervisor's exit. At either start the script exits 124 ahead of its
/// next phase, and the member has ended by then. The member's streams are
/// the null device, so it holds no pipe that the script or this case
/// reads. The two starts run on threads of their own, since each lasts
/// the supervisor's 30 seconds.
#[test]
fn a_member_of_a_start_that_ignores_sigterm_ends_ahead_of_the_script_s_exit_at_the_bound() {
    std::thread::scope(|scope| {
        for (word, next) in STARTS {
            scope.spawn(move || {
                let host = Host::new(&format!("member-{word}"));
                host.ahead_of(
                    word,
                    "  sh -c 'trap \"\" TERM; : > \"$REACH_FIXTURE/held/$$\"; exec sleep 300' \\\n    < /dev/null > /dev/null 2>&1 &\n  sleep 120",
                );
                let began = Instant::now();
                let output = host
                    .measure("count", None)
                    .env("TOOL_SECONDS", "3")
                    .output()
                    .expect("the script runs");
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert_eq!(output.status.code(), Some(124), "{word}: {stderr}");
                let held = host.held();
                assert_eq!(held.len(), 1, "{word}: the start's members: {held:?}");
                assert_eq!(
                    unended(&held[0]),
                    None,
                    "{word}: a member of the start's group outlives the script: {stderr}"
                );
                assert!(
                    began.elapsed().as_secs() < 100,
                    "{word}: {:?}",
                    began.elapsed()
                );
                assert!(!host.root.join(next).exists(), "{word}: {next}");
            });
        }
    });
}

/// Starts the script as the leader of a session that `terminal` controls,
/// with the terminal as its standard error and the null device as its
/// standard input. `led` drops `command` behind the start, so `terminal`
/// holds this process's only descriptors of the slave.
fn led(host: &mut Host, mut command: Command, terminal: &Terminal) {
    command.stdin(Stdio::null()).stderr(terminal.slave());
    // SAFETY: the hook runs in the forked child ahead of its `exec` and
    // calls `setsid` and `ioctl` alone, which are async-signal-safe;
    // `last_os_error` reads `errno` and allocates nothing.
    unsafe {
        command.pre_exec(|| {
            let none: libc::c_int = 0;
            if libc::setsid() == -1 || libc::ioctl(2, libc::TIOCSCTTY, none) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    host.script = Some(command.spawn().expect("the script starts"));
}

/// The script leads a session that a terminal with `TOSTOP` set controls,
/// and the launcher writes a line to that terminal ahead of the tool of
/// each start. Each start runs in a session of its own, which has no
/// controlling terminal, so its write gets no SIGTTOU: both lines reach
/// the terminal, each start ends inside its bound of 20 seconds, and the
/// script ends with 0 and the tally of a valid run on its standard output.
#[test]
fn a_run_whose_starts_write_to_a_terminal_with_tostop_set_ends_with_its_tally() {
    let line = |word: &str| format!("reach-fixture: a line of {word} for the terminal");
    let mut host = Host::new("tostop-tally");
    for word in ["campaign-executable", "batches"] {
        host.ahead_of(word, &format!("  echo '{}' >&2", line(word)));
    }
    let terminal = Terminal::open();
    let tally = std::fs::File::create_new(host.root.join("stdout")).expect("a new output file");
    let mut command = host.measure("count", None);
    command.env("TOOL_SECONDS", "20").stdout(tally);
    led(&mut host, command, &terminal);
    let written = terminal.written(120);
    let code = ended(&mut host, 10);
    let written = written.expect("premise: every holder of the terminal ends");
    let text = String::from_utf8_lossy(&written);
    assert_eq!(code, Some(0), "{text}");
    for word in ["campaign-executable", "batches"] {
        assert!(text.contains(&line(word)), "{word}: {text}");
    }
    let tally = std::fs::read_to_string(host.root.join("stdout")).expect("the script's output");
    assert!(
        tally.contains("upload: 50 of 50 roots pass"),
        "{tally}: {text}"
    );
}

/// Under the same terminal the launcher writes a line and exits 9 ahead
/// of the tool of one start. At either start the line reaches the
/// terminal and the script ends with that 9, the launcher's own status,
/// ahead of its next phase.
#[test]
fn a_launcher_that_fails_behind_a_line_to_a_tostop_terminal_ends_the_script_with_its_status() {
    const LINE: &str = "reach-fixture: a line for the terminal";
    for (word, next) in STARTS {
        let mut host = Host::new(&format!("tostop-{word}"));
        host.ahead_of(word, &format!("  echo '{LINE}' >&2\n  exit 9"));
        let terminal = Terminal::open();
        let mut command = host.measure("count", None);
        command.env("TOOL_SECONDS", "20").stdout(Stdio::null());
        led(&mut host, command, &terminal);
        let written = terminal.written(120);
        let code = ended(&mut host, 10);
        let written = written.expect("premise: every holder of the terminal ends");
        let text = String::from_utf8_lossy(&written);
        assert_eq!(code, Some(9), "{word}: {text}");
        assert!(text.contains(LINE), "{word}: {text}");
        assert!(!host.root.join(next).exists(), "{word}: {next}");
    }
}

/// The supervisor executes its command directly because the command's
/// name contains `/`. The search path holds an entry of `PATH_MAX`
/// bytes between its other entries, and the script still starts both
/// words of `reach-measure` and ends with 0.
#[test]
fn a_search_path_with_an_overlong_entry_ahead_of_its_last_starts_both_words() {
    let mut host = Host::new("overlong");
    let path = std::env::var("PATH").expect("a search path");
    let overlong = "o".repeat(usize::try_from(libc::PATH_MAX).expect("a positive bound"));
    let bin = host.root.join("bin");
    let mut command = host.measure("count", None);
    command.env(
        "PATH",
        format!("{}:{path}:/{overlong}:/usr/bin", bin.display()),
    );
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

/// Bash derives `BASH` from `argv[0]`, which names the stand-in in this
/// test.
#[test]
fn an_argument_zero_that_names_a_stand_in_starts_both_words_under_the_bash_on_the_search_path() {
    for leg in ["absolute", "bare"] {
        let mut host = Host::new(&format!("zero-{leg}"));
        let stand_in = host.stand_in("unshell", "#!/bin/sh\nexit 7\n");
        let mut command =
            host.measure_behind("printf '%s\\n' \"$BASH\" > \"$REACH_FIXTURE/shell\"");
        if leg == "bare" {
            command.env("REACH_ZERO", "unshell");
        } else {
            command.env("REACH_ZERO", &stand_in);
        }
        let (code, stdout, stderr) = within(&mut host, &mut command, 120);
        let shell = std::fs::read_to_string(host.root.join("shell")).unwrap_or_default();
        assert_eq!(
            shell.trim_end(),
            stand_in.display().to_string(),
            "premise: {leg}: the script's `BASH` names the stand-in: {stderr}"
        );
        assert_eq!(code, Some(0), "{leg}: {stderr}");
        assert!(
            stdout.contains("upload: 50 of 50 roots pass"),
            "{leg}: {stderr}"
        );
    }
}

#[test]
fn a_hashed_bash_or_a_function_named_type_starts_both_words_under_the_bash_on_the_search_path() {
    let legs = [
        ("hashed", "hash -p \"$REACH_FIXTURE/bin/unshell\" bash"),
        (
            "function",
            "type() { printf '%s\\n' \"$REACH_FIXTURE/bin/unshell\"; }",
        ),
    ];
    for (leg, lines) in legs {
        let mut host = Host::new(&format!("lookup-{leg}"));
        let stand_in = host.stand_in("unshell", "#!/bin/sh\nexit 7\n");
        let mut command =
            host.measure_behind(&format!("{lines}\ntype -P bash > \"$REACH_FIXTURE/shell\""));
        let (code, stdout, stderr) = within(&mut host, &mut command, 120);
        let shell = std::fs::read_to_string(host.root.join("shell")).unwrap_or_default();
        assert_eq!(
            shell.trim_end(),
            stand_in.display().to_string(),
            "premise: {leg}: `type -P bash` names the stand-in at the script's entry: {stderr}"
        );
        assert_eq!(code, Some(0), "{leg}: {stderr}");
        assert!(
            stdout.contains("upload: 50 of 50 roots pass"),
            "{leg}: {stderr}"
        );
    }
}

/// The caller must choose an `entry` that resolves to `host.root/relbin` from the command's
/// working directory.
fn under_a_relative_bash(host: &Host, entry: &str, lines: &str) -> Command {
    let path = std::env::var_os("PATH").expect("a search path");
    let bash = std::env::split_paths(&path)
        .map(|entry| entry.join("bash"))
        .find(|bash| bash.is_file())
        .expect("premise: the search path holds a bash");
    let relative = host.root.join("relbin");
    std::fs::create_dir(&relative).expect("a new directory");
    std::os::unix::fs::symlink(bash, relative.join("bash")).expect("a link to bash");
    let mut command =
        host.measure_behind(&format!("{lines}\ntype -P bash > \"$REACH_FIXTURE/shell\""));
    let mut entries = vec![PathBuf::from(entry), host.root.join("bin")];
    entries.extend(std::env::split_paths(&path));
    command.env(
        "PATH",
        std::env::join_paths(entries).expect("a search path"),
    );
    command
}

#[test]
fn a_working_directory_whose_name_ends_in_a_line_feed_starts_both_words_under_a_relative_bash() {
    let mut host = Host::new("line-feed");
    let mut command = under_a_relative_bash(&host, "../../relbin", ":");
    let directory = host.root.join("repo/deep\n");
    std::fs::create_dir(&directory).expect("a new directory");
    command.current_dir(&directory);
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    let shell = std::fs::read_to_string(host.root.join("shell")).unwrap_or_default();
    assert_eq!(
        shell.trim_end(),
        "../../relbin/bash",
        "premise: `type -P bash` gives a relative pathname: {stderr}"
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

#[test]
fn a_working_directory_that_pwd_cannot_read_ends_the_script_with_2() {
    let mut host = Host::new("unread-directory");
    let mut command = under_a_relative_bash(&host, "../relbin", "pwd() { return 1; }");
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    let shell = std::fs::read_to_string(host.root.join("shell")).unwrap_or_default();
    assert_eq!(
        shell.trim_end(),
        "../relbin/bash",
        "premise: `type -P bash` gives a relative pathname: {stderr}"
    );
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains("measure.sh: the working directory cannot be read"),
        "{stderr}"
    );
    assert!(!host.root.join("state").exists());
}

#[test]
fn a_relative_state_and_scratch_take_the_working_directory_s_whole_name() {
    let mut host = Host::new("relative-state");
    let directory = host.root.join("repo/deep\n");
    std::fs::create_dir(&directory).expect("a new directory");
    let mut command = host.measure_into(
        "count",
        None,
        Path::new("../../state"),
        Path::new("../../scratch"),
    );
    command.current_dir(&directory);
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    assert!(
        !host.root.join("repo/deep").exists(),
        "the script made a directory under the name without its line feed: {stderr}"
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
    assert!(host.root.join("state/archive").exists(), "{stderr}");
}

#[test]
fn a_bash_that_is_no_executable_regular_file_ends_the_script_with_2() {
    let mut host = Host::new("unbash");
    let found = host.root.join("unbash/bash");
    std::fs::create_dir(found.parent().expect("a parent")).expect("a new directory");
    std::fs::write(&found, "#!/bin/sh\nexit 7\n").expect("a file");
    std::fs::set_permissions(&found, std::fs::Permissions::from_mode(0o644))
        .expect("a file with no execute bit");
    let mut command = host.measure_behind(
        "trap 'if [[ $BASH_COMMAND == *\"type -P bash\"* ]]; then\n  \
         PATH=$REACH_FIXTURE/unbash\n  \
         (builtin set +h; builtin type -P bash) > \"$REACH_FIXTURE/shell\"\n\
         fi' DEBUG",
    );
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    let shell = std::fs::read_to_string(host.root.join("shell")).unwrap_or_default();
    assert_eq!(
        shell.trim_end(),
        found.display().to_string(),
        "premise: the search finds the file with no execute bit: {stderr}"
    );
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains("measure.sh: the search path holds no bash"),
        "{stderr}"
    );
    assert!(!host.root.join("state").exists());
}

#[test]
fn the_script_reads_the_answer_of_campaign_executable_with_no_child() {
    let mut host = Host::new("answer-read");
    let path = std::env::var_os("PATH").expect("a search path");
    let cat = std::env::split_paths(&path)
        .map(|entry| entry.join("cat"))
        .find(|cat| cat.is_file())
        .expect("premise: the search path holds a cat");
    assert!(
        !cat.display().to_string().contains('\''),
        "{}",
        cat.display()
    );
    host.stand_in(
        "cat",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$REACH_FIXTURE/cats\"\nexec '{}' \"$@\"\n",
            cat.display()
        ),
    );
    let mut command = host.measure("count", None);
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    let cats = std::fs::read_to_string(host.root.join("cats")).unwrap_or_default();
    assert!(
        cats.contains("violations.txt"),
        "premise: the script's `cat` is the stand-in: {cats:?}: {stderr}"
    );
    assert!(
        !cats
            .lines()
            .any(|line| line.contains("/tmp/measure.") && line.ends_with("/campaign")),
        "the script read the answer through a child: {cats:?}"
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

#[test]
fn a_script_started_with_job_control_on_keeps_its_first_supervisor_in_its_process_group() {
    let mut host = Host::new("monitor");
    host.ahead_of("campaign-executable", HELD_120);
    let mut command =
        host.measure_behind("set -m\nprintf '%s\\n' \"$-\" > \"$REACH_FIXTURE/options\"");
    let held = started(&mut host, &mut command, "monitor");
    let options = std::fs::read_to_string(host.root.join("options")).unwrap_or_default();
    assert!(
        options.contains('m'),
        "premise: job control is on at the script's entry: {options:?}"
    );
    let script = host.script.as_ref().expect("the script");
    let supervisor = supervisor_above(&held);
    assert_eq!(
        supervisor.as_ref().and_then(group_of),
        Some(script.id()),
        "the process group of the start's supervisor, which the script leads"
    );
    assert!(send_to_group(libc::SIGTERM, script));
    assert_eq!(ended(&mut host, 60), Some(143));
    assert_eq!(
        unended(&held),
        None,
        "the start's child outlives the script"
    );
}

#[test]
fn a_removal_that_fails_at_the_script_s_exit_keeps_the_supervisor_s_125() {
    const LINE: &str = "rm: the fixture refuses the removal";
    let mut host = Host::new("removal");
    host.ahead_of_supervisor("campaign-executable", "  exit 125");
    host.stand_in("rm", &format!("#!/bin/sh\necho '{LINE}' >&2\nexit 1\n"));
    let mut command = host.measure("count", None);
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    assert_eq!(
        host.temporary().len(),
        1,
        "premise: the removal failed: {stderr}"
    );
    assert_eq!(code, Some(125), "{stderr}");
    assert!(stderr.contains(LINE), "{stderr}");
    assert!(!host.root.join("state").exists());
}

#[test]
fn a_signal_to_the_script_s_group_ends_a_removal_that_blocks_at_the_script_s_exit() {
    for (name, signal, _) in SIGNALS {
        let mut host = Host::new(&format!("blocked-{name}"));
        host.ahead_of_supervisor("campaign-executable", "  exit 125");
        host.stand_in(
            "rm",
            "#!/bin/sh\ntrue > \"$REACH_FIXTURE/held/$$\" || exit 3\nexec sleep 120\n",
        );
        let mut command = host.measure("count", None);
        let held = started(&mut host, &mut command, name);
        let script = host.script.as_ref().expect("the script");
        assert!(send_to_group(signal, script), "{name}");
        assert_eq!(ended(&mut host, 30), Some(125), "{name}");
        assert_eq!(
            unended(&held),
            None,
            "{name}: the removal outlives the script"
        );
    }
}

const HOLDER: &str = "  sh -c ': > \"$REACH_FIXTURE/held/$$\" && exec sleep 120' 2> /dev/null &\n  \
     tries=0\n  \
     until [ -n \"$(ls \"$REACH_FIXTURE/held\")\" ]; do\n    \
     tries=$((tries + 1))\n    \
     if [ \"$tries\" -gt 200 ]; then exit 3; fi\n    \
     sleep 0.05\n  \
     done";

/// The stand-in exits 125 one second behind its first `HUP`, `INT` or
/// `TERM`, as the supervisor's 125 for a member that outlasts its SIGKILL
/// follows the signal by the supervisor's waits. Its handler ignores the
/// three signals ahead of its `sleep`, which inherits that disposition.
const UNSTOPPED: &str = "  trap 'trap \"\" HUP INT TERM; sleep 1; exit 125' HUP INT TERM\n  \
     true > \"$REACH_FIXTURE/held/$$\" || exit 3\n  \
     for second in $(seq 120); do sleep 1; done\n  \
     exit 3";

#[test]
fn a_stand_in_that_writes_no_held_name_ends_with_3() {
    let host = Host::new("unheld");
    let exits = [(HOLDER, 30), (UNSTOPPED, 10)].map(|(lines, seconds)| {
        let mut stand_in = Command::new("/bin/sh")
            .args(["-c", lines])
            .env("REACH_FIXTURE", host.root.join("unheld"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("premise: the stand-in starts");
        let mut status = None;
        let ended = until(seconds, || {
            status = stand_in.try_wait().ok().flatten();
            status.is_some()
        });
        if !ended {
            let _ = stand_in.kill();
            let _ = until(10, || !matches!(stand_in.try_wait(), Ok(None)));
        }
        status.and_then(|status| status.code())
    });
    assert_eq!(
        exits,
        [Some(3), Some(3)],
        "the holder's launcher within 30 seconds, the stand-in of the supervisor within 10"
    );
}

/// `set -T` makes Bash functions inherit the `DEBUG` trap. The `DEBUG` trap sends `REACH_SIGNAL`
/// before the `REACH_START`th command whose text begins with `exec {stop}`: the first for
/// `campaign-executable` and the third for `batches`.
const AHEAD: &str = "set -T\n\
    reach_starts=0\n\
    trap 'if [[ $BASH_COMMAND == \"exec {stop}\"* ]]; then\n  \
    reach_starts=$((reach_starts + 1))\n  \
    if [[ $reach_starts == \"$REACH_START\" ]]; then kill -s \"$REACH_SIGNAL\" $$; fi\n\
    fi' DEBUG";

#[test]
fn a_signal_behind_a_start_s_traps_and_ahead_of_its_launch_ends_the_script_with_no_launch() {
    for (word, start) in [("campaign-executable", "1"), ("batches", "3")] {
        for (name, _, code) in SIGNALS {
            let mut host = Host::new(&format!("ahead-{word}-{name}"));
            host.ahead_of_supervisor(word, "  : > \"$REACH_FIXTURE/held/$$\"\n  exit 7");
            let mut command = host.measure_behind(AHEAD);
            command.env("REACH_START", start).env("REACH_SIGNAL", name);
            let (ended, _, stderr) = within(&mut host, &mut command, 120);
            assert_eq!(ended, Some(code), "{word} {name}: {stderr}");
            assert_eq!(
                host.held(),
                [] as [&str; 0],
                "{word} {name}: the supervisor's stand-in ran"
            );
        }
    }
}

/// Bash runs the `DEBUG` trap ahead of each command of the script's exit
/// trap. The lines send the signal once, ahead of the first command that
/// follows that trap's `trap : HUP INT TERM`.
const BEHIND_THE_STOP: &str = "set -T\n\
    reach_sent=\n\
    reach_set=\"trap -- ':' SIGTERM\"\n\
    trap 'if [[ -z $reach_sent && $(trap -p TERM) == \"$reach_set\" ]]; then\n  \
    reach_sent=1\n  \
    : > \"$REACH_FIXTURE/sent\"\n  \
    kill -s \"$REACH_SIGNAL\" $$\n\
    fi' DEBUG";

/// Signals go to the script alone, one every 50 microseconds, from the
/// start of the supervisor's stand-in until the script's exit. The first
/// one stops the stand-in, which exits 125 a second later, and the script
/// ends with that 125 ahead of its next phase, with the stand-in ended.
/// In the last legs the stand-in exits 125 by itself and one signal
/// reaches the script inside its exit trap, behind the stop.
#[test]
fn signals_that_follow_the_supervisor_s_125_leave_the_script_s_125() {
    for (word, next) in STARTS {
        for (name, signal, _) in SIGNALS {
            let mut host = Host::new(&format!("kept-{word}-{name}"));
            host.ahead_of_supervisor(word, UNSTOPPED);
            let held = started_at(&mut host, word, name);
            let mut script = host.script.take().expect("the script");
            let process = Process::open(script.id())
                .filter(|process| process.parent() == Some(std::process::id()));
            let process = process.expect("premise: the script is this case's child");
            let deadline = Instant::now() + Duration::from_secs(60);
            let mut status = None;
            while status.is_none() && Instant::now() < deadline {
                process.send(signal);
                std::thread::sleep(Duration::from_micros(50));
                status = script.try_wait().expect("the script's state");
            }
            host.script = status.is_none().then_some(script);
            let code = status.and_then(|status| status.code());
            assert_eq!(code, Some(125), "{word} {name}");
            assert_eq!(
                unended(&held),
                None,
                "{word} {name}: the stand-in outlives the script"
            );
            assert!(!host.root.join(next).exists(), "{word} {name}: {next}");
        }
    }
    for (word, next) in &STARTS[..1] {
        for (name, _, _) in SIGNALS {
            let mut host = Host::new(&format!("behind-{word}-{name}"));
            host.ahead_of_supervisor(word, "  exit 125");
            let mut command = host.measure_behind(BEHIND_THE_STOP);
            command.env("REACH_SIGNAL", name);
            let (code, _, stderr) = within(&mut host, &mut command, 120);
            assert!(
                host.root.join("sent").exists(),
                "premise: {word} {name}: the signal went to the script inside its exit trap: {stderr}"
            );
            assert_eq!(code, Some(125), "{word} {name}: {stderr}");
            assert!(!host.root.join(next).exists(), "{word} {name}: {next}");
        }
    }
}

/// A function named `exit` marks the script's first call of `exit`. With
/// `set -T`, Bash runs the `DEBUG` trap ahead of each command, inside the
/// function too. Behind the mark the trap runs first ahead of the
/// function's `builtin exit` and next ahead of the first command of the
/// script's exit trap, where the lines send the signal.
const AT_THE_EXIT_TRAP: &str = "set -T\n\
    exit() {\n  \
    reach_exiting=1\n  \
    builtin exit \"$@\"\n\
    }\n\
    trap 'case ${reach_exiting-} in\n\
    1)\n  \
    reach_exiting=2\n  \
    : > \"$REACH_FIXTURE/sent\"\n  \
    kill -s \"$REACH_SIGNAL\" $$\n  \
    ;;\n\
    esac' DEBUG";

/// One signal reaches the script alone during a start, and a second one reaches it ahead of the
/// script's `builtin exit`. The script stops the supervisor's stand-in and waits for it to exit
/// with status 125, then exits with the same status before the next phase begins.
#[test]
fn a_signal_ahead_of_the_script_s_exit_leaves_the_stop_of_a_start_whole() {
    for (word, next) in STARTS {
        for (at, (name, signal, _)) in SIGNALS.into_iter().enumerate() {
            let mut host = Host::new(&format!("twice-{word}-{name}"));
            host.ahead_of_supervisor(word, UNSTOPPED);
            let mut command = host.measure_behind(AT_THE_EXIT_TRAP);
            command.env("REACH_SIGNAL", SIGNALS[(at + 1) % SIGNALS.len()].0);
            let held = started(&mut host, &mut command, &format!("{word} {name}"));
            let pid = host.script.as_ref().expect("the script").id();
            assert!(
                send_to_child(signal, std::process::id(), pid),
                "{word} {name}"
            );
            assert_eq!(ended(&mut host, 60), Some(125), "{word} {name}");
            assert!(
                host.root.join("sent").exists(),
                "premise: {word} {name}: the second signal went to the script behind its `exit`"
            );
            assert_eq!(
                unended(&held),
                None,
                "{word} {name}: the stand-in outlives the script"
            );
            assert!(!host.root.join(next).exists(), "{word} {name}: {next}");
        }
    }
}

const ANSWER: &str = "  set -- \"$TMPDIR\"/measure.*/campaign\n  [ -f \"$1\" ] || exit 3";

/// The script requires a readable answer of one nonempty line even when `campaign-executable`
/// exits 0.
#[test]
fn an_answer_file_that_is_unread_or_empty_ends_the_script_with_125() {
    let legs = [
        ("empty", format!("{ANSWER}\n  exit 0")),
        (
            "directory",
            format!("{ANSWER}\n  rm \"$1\" && mkdir \"$1\" || exit 3\n  exit 0"),
        ),
        (
            "removed",
            format!("{ANSWER}\n  rm \"$1\" || exit 3\n  exit 0"),
        ),
        (
            "two-lines",
            format!("{ANSWER}\n  printf '%s\\n' /one /two\n  exit 0"),
        ),
    ];
    for (leg, lines) in legs {
        let mut host = Host::new(&format!("answer-{leg}"));
        host.ahead_of_supervisor("campaign-executable", &lines);
        let mut command = host.measure("count", None);
        let (code, _, stderr) = within(&mut host, &mut command, 120);
        assert_eq!(code, Some(125), "{leg}: {stderr}");
        assert!(
            stderr.contains(
                "measure.sh: the answer file of campaign-executable cannot be read or is empty"
            ),
            "{leg}: {stderr}"
        );
        assert!(!host.root.join("state").exists(), "{leg}");
        assert_eq!(
            host.temporary(),
            [] as [&str; 0],
            "{leg}: the script's files"
        );
    }
}

const EMPTY_ANSWER_TO_A_FULL_ERROR: &str = "trap 'if [[ $BASH_COMMAND == *\"cannot be read or is empty\"* ]]; then\n  \
    exec 2> /dev/full\n\
    fi' DEBUG";

#[test]
fn an_empty_answer_file_whose_line_standard_error_refuses_still_ends_the_script_with_125() {
    let mut host = Host::new("answer-empty-full");
    host.ahead_of_supervisor("campaign-executable", &format!("{ANSWER}\n  exit 0"));
    let mut command = host.measure_behind(EMPTY_ANSWER_TO_A_FULL_ERROR);
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    assert_eq!(code, Some(125), "{stderr}");
    assert!(!host.root.join("state").exists());
    assert_eq!(
        host.temporary(),
        [] as [&str; 0],
        "the script's files: {stderr}"
    );
}

/// The launcher call that starts the supervisor of `campaign-executable`
/// leaves a child that holds the start's standard output and sleeps 120
/// seconds, and the supervisor refuses the bound with 125. The script
/// reads the start's answer from a file behind an exit of 0, so it ends
/// with 125 while the child still runs, and it leaves no file behind.
#[test]
fn a_holder_of_a_start_s_output_holds_no_script_behind_the_supervisor_s_125() {
    let mut host = Host::new("holder");
    host.ahead_of_supervisor("campaign-executable", HOLDER);
    let mut command = host.measure("count", None);
    command.env("TOOL_SECONDS", "99999999999999999999");
    let began = Instant::now();
    let (code, _, stderr) = within(&mut host, &mut command, 60);
    let elapsed = began.elapsed();
    assert_eq!(code, Some(125), "{stderr}");
    let held = host.held();
    assert_eq!(held.len(), 1, "the holders: {held:?}");
    assert!(
        elapsed.as_secs() < 60 && unended(&held[0]).is_some(),
        "the script waited {elapsed:?} for the holder of the start's output: {stderr}"
    );
    assert!(!host.root.join("state").exists());
    assert_eq!(host.temporary(), [] as [&str; 0], "the script's files");
}

/// A stand-in for the supervisor names itself in the held directory, waits
/// for SIGHUP, SIGINT or SIGTERM and exits 125 a second behind the first
/// of them, the supervisor's code for a stop that did not complete. A
/// signal to the script's group during either start ends the script with
/// that 125, ahead of its next phase and with no file left.
#[test]
fn a_stop_that_the_supervisor_did_not_complete_ends_the_script_with_125() {
    for word in ["campaign-executable", "batches"] {
        for (name, signal, _) in SIGNALS {
            let mut host = Host::new(&format!("unstopped-{word}-{name}"));
            host.ahead_of_supervisor(word, UNSTOPPED);
            started_at(&mut host, word, name);
            let script = host.script.as_ref().expect("the script");
            assert!(send_to_group(signal, script), "{word} {name}");
            assert_eq!(ended(&mut host, 60), Some(125), "{word} {name}");
            let next = if word == "batches" {
                "scratch/export.json"
            } else {
                "state"
            };
            assert!(!host.root.join(next).exists(), "{word} {name}: {next}");
            assert_eq!(host.temporary(), [] as [&str; 0], "{word} {name}");
        }
    }
}

/// `set -T` makes Bash functions inherit the `DEBUG` trap. Inside a trap, `BASH_COMMAND` holds
/// the command that the signal interrupted, so the `DEBUG` trap sends SIGINT once, at the first
/// repeat of the start's wait for its supervisor.
const AT_THE_TRAP: &str = "set -T\n\
    reach_last=\n\
    trap 'if [[ ! -e $REACH_FIXTURE/sent && $BASH_COMMAND == \"$reach_last\" ]] && [[ $BASH_COMMAND == *\"builtin read -r \"* ]]; then\n  \
    : > \"$REACH_FIXTURE/sent\"\n  \
    kill -s INT $$\n\
    fi\n\
    reach_last=$BASH_COMMAND' DEBUG";

/// The stand-in for the supervisor exits 125 at its first `HUP`, `INT` or `TERM`.
const AT_ONCE: &str = "  trap 'exit 125' HUP INT TERM\n  \
     true > \"$REACH_FIXTURE/held/$$\" || exit 3\n  \
     for second in $(seq 120); do sleep 1; done\n  \
     exit 3";

/// `second_signal_at_the_trap` sends SIGTERM to the script alone during each start over the
/// supervisor's stand-in `lines`, with a second signal at the handler's first command. It
/// requires the stand-in's 125 as the script's status, the stand-in's end and an empty
/// temporary directory.
fn second_signal_at_the_trap(lines: &str, label: &str) {
    for (word, next) in STARTS {
        let mut host = Host::new(&format!("{label}-{word}"));
        host.ahead_of_supervisor(word, lines);
        let mut command = host.measure_behind(AT_THE_TRAP);
        let held = started(&mut host, &mut command, word);
        let pid = host.script.as_ref().expect("the script").id();
        assert!(
            send_to_child(libc::SIGTERM, std::process::id(), pid),
            "{word}"
        );
        let code = ended(&mut host, 60);
        assert!(
            host.root.join("sent").exists(),
            "premise: {word}: the second signal went to the script at its trap"
        );
        assert_eq!(code, Some(125), "{word}");
        assert_eq!(
            unended(&held),
            None,
            "{word}: the stand-in outlives the script"
        );
        assert!(!host.root.join(next).exists(), "{word}: {next}");
        assert_eq!(host.temporary(), [] as [&str; 0], "{word}");
    }
}

#[test]
fn a_second_signal_at_a_stop_s_trap_waits_for_the_supervisor_s_125() {
    second_signal_at_the_trap(UNSTOPPED, "nested");
}

#[test]
fn a_second_signal_at_a_stop_s_trap_keeps_a_125_that_ends_the_stop_at_once() {
    second_signal_at_the_trap(AT_ONCE, "at-once");
}

/// `set -T` makes Bash functions inherit the `DEBUG` trap. The `DEBUG` trap sends SIGINT before
/// the first command of the exit trap.
const AHEAD_OF_THE_EXIT_TRAP: &str = "set -T\n\
    exit() {\n  \
    reach_exiting=${reach_exiting:-1}\n  \
    builtin exit \"$@\"\n\
    }\n\
    trap 'case ${reach_exiting-} in\n\
    1) reach_exiting=2 ;;\n\
    2)\n  \
    reach_exiting=3\n  \
    : > \"$REACH_FIXTURE/sent\"\n  \
    kill -s INT $$\n  \
    ;;\n\
    esac' DEBUG";

#[test]
fn a_second_signal_ahead_of_the_exit_trap_leaves_no_answer_directory() {
    let mut host = Host::new("exit-trap");
    let path = std::env::var_os("PATH").expect("a search path");
    let rm = std::env::split_paths(&path)
        .map(|entry| entry.join("rm"))
        .find(|rm| rm.is_file())
        .expect("premise: the search path holds an rm");
    assert!(!rm.display().to_string().contains('\''), "{}", rm.display());
    host.stand_in(
        "rm",
        &format!(
            "#!/bin/sh\nif [ ! -e \"$REACH_FIXTURE/first\" ]; then\n  : > \"$REACH_FIXTURE/first\"\n  kill -s TERM \"$PPID\"\n  exit 0\nfi\nexec '{}' \"$@\"\n",
            rm.display()
        ),
    );
    let mut command = host.measure_behind(AHEAD_OF_THE_EXIT_TRAP);
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    assert!(
        host.root.join("first").exists() && host.root.join("sent").exists(),
        "premise: both signals went to the script: {stderr}"
    );
    assert_eq!(code, Some(143), "{stderr}");
    assert_eq!(
        host.temporary(),
        [] as [&str; 0],
        "the answer's directory: {stderr}"
    );
    assert!(!host.root.join("state").exists());
}

fn stopped_behind(lines: &str, label: &str) {
    for (word, next) in STARTS {
        let mut host = Host::new(&format!("{label}-{word}"));
        host.ahead_of(word, HELD_120);
        let mut command = host.measure_behind(lines);
        let held = started(&mut host, &mut command, word);
        let pid = host.script.as_ref().expect("the script").id();
        assert!(
            send_to_child(libc::SIGTERM, std::process::id(), pid),
            "{word}"
        );
        let code = ended(&mut host, 60);
        let background = std::fs::read_to_string(host.root.join("background")).unwrap_or_default();
        let background = background.trim().parse().ok().and_then(Process::open);
        if let Some(process) = background.filter(|process| host.started(process)) {
            process.send(libc::SIGKILL);
        }
        assert_eq!(code, Some(143), "{word}");
        assert_eq!(
            unended(&held),
            None,
            "{word}: the start's child outlives the script"
        );
        assert!(!host.root.join(next).exists(), "{word}: {next}");
    }
}

/// The startup file leaves an unrelated job whose command text matches `%?lane-supervise`.
const BACKGROUND: &str = "sh -c 'exec sleep 120' lane-supervise < /dev/null > /dev/null 2>&1 &\n\
    echo \"$!\" > \"$REACH_FIXTURE/background\"";

#[test]
fn a_job_that_a_startup_file_leaves_leaves_the_stop_of_a_start_whole() {
    stopped_behind(BACKGROUND, "job");
}

#[test]
fn a_function_named_kill_leaves_the_stop_of_a_start_whole() {
    stopped_behind("kill() { :; }", "kill-function");
}

/// The startup file defines functions named `set` and `unset` that record each call. The
/// script names both commands through `builtin`, so a whole run calls neither function.
#[test]
fn a_function_named_set_or_unset_runs_at_no_line_of_the_script() {
    const LINES: &str = ": > \"$REACH_FIXTURE/entered\"\n\
        set() { echo set >> \"$REACH_FIXTURE/called\"; builtin set \"$@\"; }\n\
        unset() { echo unset >> \"$REACH_FIXTURE/called\"; builtin unset \"$@\"; }";
    let mut host = Host::new("set-function");
    let mut command = host.measure_behind(LINES);
    command.env("LD_REACH_FIXTURE", "1");
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    assert!(
        host.root.join("entered").exists(),
        "premise: the script's shell read the startup file: {stderr}"
    );
    let called = std::fs::read_to_string(host.root.join("called")).unwrap_or_default();
    assert_eq!(
        called, "",
        "the script ran a function of the startup file: {stderr}"
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

/// `set -T` makes Bash functions inherit the `DEBUG` trap so it can match `IFS= builtin read`
/// before the command runs.
const AT_THE_POOL: &str = "set -T\n\
    reach_reads=0\n\
    trap 'if [[ ! -e $REACH_FIXTURE/sent && $BASH_COMMAND == \"IFS= builtin read\"* && -n ${out-} ]]; then\n  \
    reach_reads=$((reach_reads + 1))\n\
    fi\n\
    if [[ ! -e $REACH_FIXTURE/sent && $reach_reads == 2 ]]; then\n  \
    reach_until=$((SECONDS + 60))\n  \
    until [[ $(ls \"$REACH_FIXTURE/held\" | wc -l) -ge 2 || $SECONDS -ge $reach_until ]]; do sleep 0.05; done\n  \
    : > \"$REACH_FIXTURE/sent\"\n  \
    kill -s TERM $$\n\
    fi' DEBUG";

#[test]
fn a_signal_at_the_start_of_the_pool_leaves_no_batch_worker() {
    let mut host = Host::new("pool-start");
    let mut command = host.measure_behind(AT_THE_POOL);
    command.env("REACH_MODE", "hold");
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    let held = host.held();
    assert!(
        host.root.join("sent").exists() && held.len() >= 2,
        "premise: two batches ran ahead of the signal: {held:?}: {stderr}"
    );
    assert!(
        until(10, || held.iter().all(|pid| unended(pid).is_none())),
        "batch workers outlive the script: {stderr}"
    );
    assert_eq!(code, Some(143), "{stderr}");
}

#[test]
fn a_script_started_in_posix_mode_runs_with_posix_mode_off() {
    let mut host = Host::new("posix");
    let mode = host.root.join("mode");
    assert!(
        !mode.display().to_string().contains('\''),
        "{}",
        mode.display()
    );
    let function = format!(
        "() {{ if shopt -qo posix; then echo on; else echo off; fi >> '{}'; command mktemp \"$@\"; }}",
        mode.display()
    );
    let mut command = host.measure("count", None);
    command
        .env("POSIXLY_CORRECT", "1")
        .env("BASH_FUNC_mktemp%%", function);
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    let modes = std::fs::read_to_string(&mode).unwrap_or_default();
    assert_eq!(
        modes.lines().next(),
        Some("off"),
        "the mode at the script's mktemp: {modes:?}: {stderr}"
    );
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

#[test]
fn the_script_signals_waits_for_and_reads_the_record_of_no_process() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../measure.sh");
    let script = std::fs::read_to_string(path).expect("the script");
    let token = |c: char| c.is_ascii_alphanumeric() || "_-/%?".contains(c);
    let named: Vec<(usize, &str)> = script
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with('#'))
        .filter(|(_, line)| {
            line.split(|c: char| !token(c)).any(|word| {
                matches!(word, "kill" | "wait")
                    || word.starts_with("%?")
                    || word.starts_with("/proc/")
            }) || (line.contains("trap '") && line.contains("$?"))
        })
        .map(|(at, line)| (at + 1, line))
        .collect();
    assert!(named.is_empty(), "{named:#?}");
}

#[test]
fn a_kill_that_the_listener_refuses_reaches_no_process() {
    const ID: &str = "a_kill_that_the_listener_refuses_reaches_no_process";
    if !alone(ID) {
        return;
    }
    let sleeper = Sleeper::start();
    let id = sleeper.0.id();
    let target = libc::pid_t::try_from(id).expect("a process id fits");
    let record = kills(move |call| call.target == target);
    // SAFETY: `kill` takes two integers by value and touches no memory of the caller.
    let killed = unsafe { libc::kill(target, libc::SIGTERM) };
    let error = std::io::Error::last_os_error().raw_os_error();
    std::thread::sleep(Duration::from_millis(200));
    let left = unended(&id.to_string()).is_some();
    if let Some(process) = Process::open(id) {
        process.send(libc::SIGKILL);
    }
    let record = {
        let held = record.lock().expect("the record of `kill` calls");
        Kills {
            calls: held.calls.clone(),
            failed: held.failed.clone(),
        }
    };
    assert!(left, "a refused kill ended the sleeper {id}: {record:?}");
    assert_eq!((killed, error), (-1, Some(libc::EPERM)), "{record:?}");
    // SAFETY: `gettid` takes no argument and returns the calling thread's ID.
    let own = u32::try_from(unsafe { libc::gettid() }).expect("a thread id");
    let reported = record.calls.iter().any(|call| {
        call.thread == own && call.target == target && call.signal == libc::SIGTERM && call.refused
    });
    assert!(reported, "{record:?}");
    assert_eq!(record.failed, None, "{record:?}");
}

#[test]
fn a_listener_whose_answer_fails_releases_the_kill_it_holds() {
    const ID: &str = "a_listener_whose_answer_fails_releases_the_kill_it_holds";
    if !alone(ID) {
        return;
    }
    let installed = answers_fail();
    assert_eq!(installed, 0, "{}", std::io::Error::last_os_error());
    let record = kills(|_| false);
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    let caller = std::thread::spawn(move || {
        // SAFETY: `kill` takes two integers by value, and the signal 0 sends no signal.
        let killed = unsafe { libc::kill(own, 0) };
        (killed, std::io::Error::last_os_error().raw_os_error())
    });
    let returned = until(10, || caller.is_finished());
    let failed = record
        .lock()
        .expect("the record of `kill` calls")
        .failed
        .clone();
    assert!(
        returned,
        "the kill stays held behind the listener's failed answer: {failed:?}"
    );
    let answer = caller.join().expect("the caller ends");
    assert_eq!(answer, (-1, Some(libc::ENOSYS)), "{failed:?}");
    assert!(
        failed
            .as_deref()
            .is_some_and(|line| line.contains("answer")),
        "{failed:?}"
    );
}

#[test]
fn a_signal_to_the_script_s_group_at_the_answer_s_directory_leaves_no_directory() {
    let mut host = Host::new("made");
    let path = std::env::var_os("PATH").expect("a search path");
    let mktemp = std::env::split_paths(&path)
        .map(|entry| entry.join("mktemp"))
        .find(|mktemp| mktemp.is_file())
        .expect("premise: the search path holds a mktemp");
    let mktemp = mktemp.display().to_string();
    assert!(!mktemp.contains('\''), "{mktemp}");
    host.stand_in(
        "mktemp",
        &format!(
            "#!/bin/sh\nif [ \"$3\" = measure.XXXXXXXXXX ]; then\n  made=$('{mktemp}' \"$@\") || exit 1\n  \
             : > \"$REACH_FIXTURE/held/$$\"\n  sleep 2\n  printf '%s\\n' \"$made\"\n  exit 0\nfi\nexec '{mktemp}' \"$@\"\n"
        ),
    );
    let mut command = host.measure("count", None);
    started(&mut host, &mut command, "mktemp");
    let script = host.script.as_ref().expect("the script");
    assert!(send_to_group(libc::SIGTERM, script));
    assert_eq!(ended(&mut host, 60), Some(143));
    assert_eq!(host.temporary(), [] as [&str; 0], "the answer's directory");
    assert!(!host.root.join("state").exists());
}

/// On the calling thread, `seeks` installs a filter that reports each `lseek(fd, 0, SEEK_CUR)` of
/// a descriptor of 10 or more to a listener, with `SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV`. After
/// the listener receives a notification, the kernel defers nonfatal signals to the caller until
/// the listener replies. The listener's thread sends SIGTERM to the process `script` names at its
/// first such call on a pipe, records the call in `sent` and lets each call continue.
fn seeks(
    script: std::sync::Arc<std::sync::atomic::AtomicU32>,
    sent: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    assert!(
        kernel_at_least(5, 19),
        "premise: SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV, from Linux 5.19"
    );
    let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf,
        k,
    };
    let slot = |argument: usize, high: bool| {
        let at = std::mem::offset_of!(libc::seccomp_data, args) + argument * size_of::<u64>();
        let half = usize::from(high == cfg!(target_endian = "little")) * 4;
        u32::try_from(at + half).expect("an offset")
    };
    let call = u32::try_from(libc::SYS_lseek).expect("a system call number");
    let current = u32::try_from(libc::SEEK_CUR).expect("a whence");
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let above = libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K;
    let mut filter = [
        statement(load, 0, 0, 0),
        statement(equal, 0, 8, call),
        statement(load, 0, 0, slot(1, false)),
        statement(equal, 0, 6, 0),
        statement(load, 0, 0, slot(1, true)),
        statement(equal, 0, 4, 0),
        statement(load, 0, 0, slot(2, false)),
        statement(equal, 0, 2, current),
        statement(load, 0, 0, slot(0, false)),
        statement(above, 1, 0, 10),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_USER_NOTIF),
    ];
    let flags =
        libc::SECCOMP_FILTER_FLAG_NEW_LISTENER | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;
    let flags = libc::c_long::try_from(flags).expect("a flag word");
    let (handed, taken) = std::sync::mpsc::channel::<OwnedFd>();
    let proceed = u32::try_from(libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE).expect("a flag");
    std::thread::spawn(move || {
        let Ok(listener) = taken.recv() else {
            return;
        };
        listened(&listener, &script, &sent, proceed);
    });
    let listener = i32::try_from(installed(&mut filter, flags))
        .ok()
        .filter(|&fd| fd > 2);
    let listener = listener.unwrap_or_else(|| {
        let error = std::io::Error::last_os_error();
        panic!("premise: the installation returns a listener: {error}")
    });
    // SAFETY: `seccomp` returned `listener` for `SECCOMP_FILTER_FLAG_NEW_LISTENER`, a new
    // descriptor that this value alone owns.
    let listener = unsafe { OwnedFd::from_raw_fd(listener) };
    handed.send(listener).expect("the listener's thread waits");
}

fn listened(
    listener: &OwnedFd,
    script: &std::sync::atomic::AtomicU32,
    sent: &std::sync::atomic::AtomicBool,
    proceed: u32,
) {
    use std::sync::atomic::Ordering;
    {
        loop {
            // SAFETY: every field of `seccomp_notif` admits an all-zero bit pattern.
            let mut notice: libc::seccomp_notif = unsafe { std::mem::zeroed() };
            // SAFETY: the `ioctl` writes `notice`, storage for one `seccomp_notif`.
            let received = unsafe {
                libc::ioctl(
                    listener.as_raw_fd(),
                    libc::SECCOMP_IOCTL_NOTIF_RECV,
                    &raw mut notice,
                )
            };
            if received != 0 {
                let error = std::io::Error::last_os_error();
                if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::EINTR)) {
                    continue;
                }
                return;
            }
            let fd = notice.data.args[0] & 0xffff_ffff;
            let link = |pid: u32, fd: u64| std::fs::read_link(format!("/proc/{pid}/fd/{fd}")).ok();
            let pipe = link(notice.pid, fd)
                .filter(|link| link.as_os_str().as_bytes().starts_with(b"pipe:"));
            let holders =
                std::fs::read_to_string(format!("/proc/{0}/task/{0}/children", notice.pid));
            let holders = holders.unwrap_or_default();
            let status = pipe.is_some_and(|pipe| {
                holders
                    .split_whitespace()
                    .filter_map(|holder| holder.parse().ok())
                    .any(|holder| {
                        let piped = |end| {
                            link(holder, end).is_some_and(|link| {
                                link.as_os_str().as_bytes().starts_with(b"pipe:")
                            })
                        };
                        let status = [1, 4]
                            .iter()
                            .any(|&end| link(holder, end).as_ref() == Some(&pipe));
                        status && (piped(0) || piped(3))
                    })
            });
            if status
                && notice.pid == script.load(Ordering::SeqCst)
                && !sent.load(Ordering::SeqCst)
                && let Some(process) = Process::open(notice.pid)
            {
                sent.store(process.send(libc::SIGTERM), Ordering::SeqCst);
            }
            let mut response = libc::seccomp_notif_resp {
                id: notice.id,
                val: 0,
                error: 0,
                flags: proceed,
            };
            let answered = loop {
                // SAFETY: the `ioctl` reads `response`, which lives through the call.
                let answered = unsafe {
                    libc::ioctl(
                        listener.as_raw_fd(),
                        libc::SECCOMP_IOCTL_NOTIF_SEND,
                        &raw mut response,
                    )
                };
                if answered == 0
                    || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR)
                {
                    break answered;
                }
            };
            if answered != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT)
            {
                return;
            }
        }
    }
}

#[test]
fn a_signal_that_the_script_takes_before_its_status_read_blocks_stops_the_start() {
    use std::sync::atomic::Ordering;
    const ID: &str = "a_signal_that_the_script_takes_before_its_status_read_blocks_stops_the_start";
    if !alone(ID) {
        return;
    }
    let mut host = Host::new("before-read");
    host.ahead_of("campaign-executable", HELD_120);
    let script = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let sent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    seeks(std::sync::Arc::clone(&script), std::sync::Arc::clone(&sent));
    let mut command = host.measure("count", None);
    let started = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create_new(host.root.join("stderr")).expect("a new log"))
        .spawn()
        .expect("the script starts");
    script.store(started.id(), Ordering::SeqCst);
    host.script = Some(started);
    let signalled = until(120, || sent.load(Ordering::SeqCst));
    let code = ended(&mut host, 10);
    let log = std::fs::read_to_string(host.root.join("stderr")).unwrap_or_default();
    assert!(
        signalled,
        "premise: the SIGTERM went to the script at its seek of the status pipe: {log}"
    );
    assert_eq!(code, Some(143), "{log}");
    let held = host.held();
    let running: Vec<&String> = held.iter().filter(|pid| unended(pid).is_some()).collect();
    assert_eq!(
        running,
        [] as [&String; 0],
        "the start's child outlives the script"
    );
}

#[test]
fn an_inherited_tmout_leaves_the_status_read_whole() {
    let mut host = Host::new("tmout");
    host.ahead_of("campaign-executable", "  sleep 2");
    let mut command = host.measure("count", None);
    command.env("TMOUT", "1");
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

#[test]
fn an_inherited_tmout_that_the_tool_s_launcher_outlasts_leaves_the_status_read_whole() {
    let mut host = Host::new("tmout-launcher");
    host.ahead_of("hold", "  sleep 2");
    let mut command = host.measure("count", None);
    command.env("TMOUT", "1");
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

const NO_STATUS_TO_A_FULL_ERROR: &str = "trap 'if [[ $BASH_COMMAND == *\"gave no status\"* ]]; then\n  \
    exec 2> /dev/full\n\
    fi' DEBUG";

#[test]
fn a_missing_status_line_that_standard_error_refuses_still_ends_the_script_with_125() {
    let mut host = Host::new("no-line-full");
    let stand_in = "  exec 4>&-\n  cat <&3 > /dev/null\n  exit 0";
    host.ahead_where("\"$1 $2 $3\" = 'reach-measure hold 3'", stand_in);
    let mut command = host.measure_behind(NO_STATUS_TO_A_FULL_ERROR);
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    assert_eq!(code, Some(125), "{stderr}");
    assert!(!host.root.join("state").exists());
}

/// Writes to standard error fail in both cases: a FIFO after its last reader closes, and a
/// regular file under a file size limit of 0.
const REFUSING: [(&str, &str); 2] = [
    (
        "pipe",
        "mkfifo \"$REACH_FIXTURE/sink\" && exec {reach_end}<> \"$REACH_FIXTURE/sink\" && \
         exec 2> \"$REACH_FIXTURE/sink\" && exec {reach_end}>&-",
    ),
    (
        "limit",
        "ulimit -c 0 -f 0 && exec 2> \"$REACH_FIXTURE/sink\"",
    ),
];

/// A write to the FIFO raises SIGPIPE and a write to the file raises SIGXFSZ. The `DEBUG`
/// trap creates `refused` if the probe ignores both signals and its write fails. If any of the
/// four diagnostic writes fails, the script still exits with status 125 and leaves its
/// temporary directory empty. A signal that the script inherits as ignored or as blocked ends
/// no process, so the launcher's `env` unblocks both signals and sets them to their default
/// action, and the case requires both at the script's entry. Each stand-in for `reach-measure hold` leaves what the script's next phase
/// reads, so a script that goes on behind the missing answer makes the next phase's path.
#[test]
fn a_line_that_raises_sigpipe_or_sigxfsz_leaves_the_script_s_125() {
    let mut wrong = Vec::new();
    for (sink, lines) in REFUSING {
        for (word, start, line, next) in diagnostics() {
            let mut host = Host::new(&format!("refused-{sink}-{word}"));
            unanswered(&host, start);
            let entry = format!(
                "grep -E \"^Sig(Ign|Blk):\" /proc/$$/status > \"$REACH_FIXTURE/entry\"\n\
                 trap 'if [[ $BASH_COMMAND == *\"{line}\"* && ! -e $REACH_FIXTURE/sink ]]; then\n  {lines}\n  \
                 (trap \"\" PIPE XFSZ; builtin echo probe >&2 2> /dev/null) || \
                 : > \"$REACH_FIXTURE/refused\"\nfi' DEBUG"
            );
            let mut command = host.measure_behind(&entry);
            command.env("REACH_SIGNALS", "--default-signal=PIPE,XFSZ");
            let (code, _, stderr) = within(&mut host, &mut command, 120);
            let mut fail = |what: String| wrong.push(format!("{sink} {word}: {what}: {stderr}"));
            let entry = std::fs::read_to_string(host.root.join("entry")).unwrap_or_default();
            let both = (1 << (libc::SIGPIPE - 1)) | (1 << (libc::SIGXFSZ - 1));
            for (field, held) in [("SigIgn:", "ignored"), ("SigBlk:", "blocked")] {
                let mask = entry.lines().find_map(|line| line.strip_prefix(field));
                let mask = mask.and_then(|digits| u64::from_str_radix(digits.trim(), 16).ok());
                if mask.is_none_or(|mask| mask & both != 0) {
                    fail(format!(
                        "premise: the script starts with PIPE or XFSZ {held}: {entry:?}"
                    ));
                }
            }
            if !host.root.join("refused").exists() {
                fail("premise: the script's standard error took a write".to_owned());
            }
            if code != Some(125) {
                fail(format!("exit {code:?}, not 125"));
            }
            if host.root.join(next).exists() {
                fail(format!("{next} stands"));
            }
            let left = host.temporary();
            if !left.is_empty() {
                fail(format!("the script's files stand: {left:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Child processes inherit the script's ignored signal dispositions. After each start that
/// answers 0, one child records its `SigIgn` line.
#[test]
fn a_start_that_answers_0_leaves_sigpipe_and_sigxfsz_at_their_default_action() {
    let record = |name: &str| {
        format!("grep '^SigIgn:' /proc/self/status > \"$REACH_FIXTURE/{name}\" || exit 3")
    };
    let mut host = Host::new("unignored");
    host.ahead_where(HOLDS[1].1, &format!("  {}", record("behind-1")));
    host.ahead_where(HOLDS[2].1, &format!("  {}", record("behind-2")));
    let last = format!(
        "{CARGO}case \"$*\" in\n*' -- measure '*) {} ;;\nesac\n",
        record("behind-3")
    );
    host.stand_in("cargo", &last);
    let entry = "grep -E \"^Sig(Ign|Blk):\" /proc/$$/status > \"$REACH_FIXTURE/entry\"";
    let mut command = host.measure_behind(entry);
    command.env("REACH_SIGNALS", "--default-signal=PIPE,XFSZ");
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    let both = (1 << (libc::SIGPIPE - 1)) | (1 << (libc::SIGXFSZ - 1));
    let read = |name: &str| std::fs::read_to_string(host.root.join(name)).unwrap_or_default();
    let free = |text: &str, field: &str| {
        let mask = text.lines().find_map(|line| line.strip_prefix(field));
        let mask = mask.and_then(|digits| u64::from_str_radix(digits.trim(), 16).ok());
        mask.is_some_and(|mask| mask & both == 0)
    };
    let mut wrong = Vec::new();
    let entry = read("entry");
    if !free(&entry, "SigIgn:") || !free(&entry, "SigBlk:") {
        wrong.push(format!(
            "premise: the script starts with PIPE or XFSZ ignored or blocked: {entry:?}"
        ));
    }
    if code != Some(0) || !stdout.contains("upload: 50 of 50 roots pass") {
        wrong.push(format!("premise: the run ended with {code:?}: {stderr}"));
    }
    let children = [
        ("behind-1", "campaign-executable"),
        ("behind-2", "pool"),
        ("behind-3", "batches"),
    ];
    for (name, start) in children {
        let line = read(name);
        if !free(&line, "SigIgn:") {
            wrong.push(format!(
                "behind the 0 of {start}, a child starts with PIPE or XFSZ ignored: {line:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The script holds a FIFO reader open so the diagnostic write blocks when the FIFO is full.
const STALLED: &str = "mkfifo \"$REACH_FIXTURE/sink\" && exec {reach_end}<> \"$REACH_FIXTURE/sink\" && \
    { dd if=/dev/zero of=\"$REACH_FIXTURE/sink\" oflag=nonblock bs=4096 2> /dev/null || :; } && \
    { dd if=/dev/zero of=\"$REACH_FIXTURE/sink\" oflag=nonblock bs=1 2> /dev/null || :; } && \
    exec 2> \"$REACH_FIXTURE/sink\" && : > \"$REACH_FIXTURE/full\"";

/// A script whose builtin write blocks sits in `write` on descriptor 1, where the line's
/// redirection puts the full FIFO. A script that waits for a child sits in `wait4`, which
/// `stalled` reads as no stall: the line is then no write of the script's own shell.
fn stalled(pid: u32) -> bool {
    let record = Process::open(pid).and_then(|process| process.file("syscall"));
    let text = String::from_utf8_lossy(&record.unwrap_or_default()).into_owned();
    let mut fields = text.split_whitespace();
    let call = fields
        .next()
        .and_then(|number| number.parse::<libc::c_long>().ok());
    call == Some(libc::SYS_write) && fields.next() == Some("0x1")
}

/// `stopped_once` sends one SIGTERM to the script after its diagnostic write stalls and
/// returns the exit code if the script ends within 30 seconds.
fn stopped_once(host: &mut Host, command: &mut Command) -> Result<Option<i32>, String> {
    let file =
        |name: &str| std::fs::File::create_new(host.root.join(name)).expect("a new output file");
    command
        .stdin(Stdio::null())
        .stdout(file("stdout"))
        .stderr(file("stderr"));
    host.script = Some(command.spawn().expect("the script starts"));
    let pid = host.script.as_ref().expect("the script").id();
    let full = host.root.join("full");
    if !until(120, || full.exists() && stalled(pid)) {
        return Err("premise: the write of the line did not stall".to_owned());
    }
    if !send_to_child(libc::SIGTERM, std::process::id(), pid) {
        return Err("premise: no signal went to the script".to_owned());
    }
    Ok(ended(host, 30))
}

type Start = (&'static str, &'static str);

/// Each entry gives a diagnostic's label, its start (`None` for the answer file), a fragment
/// of its text and the path that the next phase creates. A start pairs the shell test that
/// selects its stand-in with the command from [`NEXT`] that prepares the next phase's input.
fn diagnostics() -> [(&'static str, Option<Start>, &'static str, &'static str); 4] {
    let start = |at: usize| {
        let ((word, test, _), (leaves, next)) = (HOLDS[at], NEXT[at]);
        (word, Some((test, leaves)), "gave no status", next)
    };
    let answer = ("answer", None, "cannot be read or is empty", "state");
    [start(0), start(1), start(2), answer]
}

/// `unanswered` plants the stand-in of one diagnostic: a start that prepares the next phase's
/// input and closes its status end with no answer, or a `campaign-executable` that leaves its
/// answer file empty. The third start creates `went-on`.
fn unanswered(host: &Host, start: Option<Start>) {
    match start {
        Some((test, leaves)) => {
            host.ahead_where(HOLDS[2].1, "  : > \"$REACH_FIXTURE/went-on\"");
            host.ahead_where(test, &stand_in(leaves, Report::Silent));
        }
        None => {
            host.ahead_of_supervisor("campaign-executable", &format!("{ANSWER}\n  exit 0"));
        }
    }
}

/// The stand-in makes the script write the diagnostic: `reach-measure hold` closes its status
/// end with no answer, or `campaign-executable` leaves its answer file empty.
fn silenced(host: &Host, test: Option<&str>) {
    match test {
        Some(test) => host.ahead_where(test, "  exec 4>&-\n  cat <&3 > /dev/null\n  exit 0"),
        None => {
            host.ahead_of_supervisor("campaign-executable", &format!("{ANSWER}\n  exit 0"));
        }
    }
}

/// One SIGTERM to the script ends a diagnostic write that waits on a full FIFO. The script
/// exits with 143 and leaves its temporary directory empty.
#[test]
fn one_signal_ends_a_diagnostic_s_write_that_a_full_pipe_holds() {
    let wrong = stopped_under("stalled", ":");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_start_whose_tool_gives_no_status_line_ends_the_script_with_125() {
    let mut host = Host::new("no-line");
    let stand_in = "  exec 4>&-\n  cat <&3 > /dev/null\n  exit 0";
    host.ahead_where("\"$1 $2 $3\" = 'reach-measure hold 3'", stand_in);
    let mut command = host.measure("count", None);
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    assert!(
        stderr.contains("measure.sh: reach-measure hold gave no status"),
        "{stderr}"
    );
    assert_eq!(code, Some(125), "{stderr}");
    assert!(!host.root.join("state").exists());
}

#[test]
fn the_script_ends_with_the_tool_s_status_line_as_the_tool_wrote_it() {
    let mut host = Host::new("as-written");
    let stand_in = "  printf '\\n07\\n' >&4\n  exec 4>&-\n  cat <&3 > /dev/null\n  exit 0";
    host.ahead_where("\"$1 $2 $3\" = 'reach-measure hold 3'", stand_in);
    let mut command = host.measure("count", None);
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    assert_eq!(code, Some(7), "{stderr}");
    assert!(!host.root.join("state").exists());
}

/// Each `HOLDS` entry identifies a `reach-measure hold` invocation by label
/// and shell argument predicate, with the path the next phase creates.
const HOLDS: [(&str, &str, &str); 3] = [
    (
        "campaign-executable",
        "\"$1 $2 $3 ${13-}\" = 'reach-measure hold 3 campaign-executable'",
        "state",
    ),
    (
        "pool",
        "\"$1 $2 $3\" = 'reach-measure hold --group'",
        "scratch/run.json",
    ),
    (
        "batches",
        "\"$1 $2 $3 ${13-}\" = 'reach-measure hold 3 batches'",
        "scratch/export.json",
    ),
];

/// The stand-in creates `answering` before it reports. The `DEBUG` trap arms at the command
/// whose text begins with `REACH_AHEAD`. At the next command it writes the dispositions of HUP,
/// INT and TERM to `traps` and sends `REACH_SIGNAL` once. Bash defers the script's stop trap
/// while the subshell runs, so the subshell records `0` in `sent` if `kill` succeeds.
const BEHIND_A_COMMAND: &str = "reach_armed=\n\
    trap 'if [[ -e $REACH_FIXTURE/answering && ! -e $REACH_FIXTURE/traps ]]; then\n  \
    if [[ -n $reach_armed ]]; then\n    \
    trap -p HUP INT TERM > \"$REACH_FIXTURE/traps\"\n    \
    (builtin kill -s \"$REACH_SIGNAL\" $$ && builtin echo $? > \"$REACH_FIXTURE/sent\")\n  \
    elif [[ $BASH_COMMAND == \"$REACH_AHEAD\"* ]]; then\n    \
    reach_armed=1\n  \
    fi\n\
    fi' DEBUG";

/// What the stand-in for `reach-measure hold` writes to descriptor 4.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Report {
    /// The stand-in writes the value in decimal followed by a newline.
    Line(u8),
    /// The reader sees immediate EOF when the stand-in closes descriptor 4.
    Silent,
    /// The stand-in writes `7`, reads the stop byte and writes `REACH_CODE`.
    Twice,
}

/// `NEXT` pairs each stand-in command with a fixture path, one pair for each start of
/// [`HOLDS`].
const NEXT: [(&str, &str); 3] = [
    ("printf '%s\\n' \"$REACH_FIXTURE/bin/campaign\"", "state"),
    (":", "went-on"),
    (
        ": > \"$REACH_FIXTURE/scratch/violations.txt\" && : > \"$REACH_FIXTURE/scratch/merge.list\"",
        "scratch/export.json",
    ),
];

/// The stand-in copies each byte it reads from descriptor 3 to `named` and creates `drained`
/// when its read from descriptor 3 reaches EOF.
fn stand_in(leaves: &str, report: Report) -> String {
    let report = match report {
        Report::Line(digits) => {
            format!("printf '{digits}\\n' >&4\n  exec 4>&-\n  cat <&3 > \"$REACH_FIXTURE/named\"")
        }
        Report::Silent => "exec 4>&-\n  cat <&3 > \"$REACH_FIXTURE/named\"".to_owned(),
        Report::Twice => "printf '7\\n' >&4\n  IFS= read -r -n 1 named <&3 || exit 3\n  \
            printf '%s' \"$named\" > \"$REACH_FIXTURE/named\"\n  \
            printf '%s\\n' \"$REACH_CODE\" >&4\n  exec 4>&-\n  \
            cat <&3 >> \"$REACH_FIXTURE/named\""
            .to_owned(),
    };
    format!(
        "  : > \"$REACH_FIXTURE/answering\" || exit 3\n  {leaves} || exit 3\n  {report}\n  \
         : > \"$REACH_FIXTURE/drained\"\n  exit 0"
    )
}

/// With `closed`, the signal follows the close of the stop and status descriptors. Otherwise
/// it follows the read of a status, or the first test of a missing one. `signalled` returns
/// one diagnostic per failed check.
fn signalled(closed: bool) -> Vec<String> {
    let mut legs = Vec::new();
    for (hold, next) in HOLDS.into_iter().zip(NEXT) {
        for signal in SIGNALS {
            legs.push((hold, next, signal, Report::Line(125)));
            legs.push((hold, next, signal, Report::Line(0)));
            if !closed {
                legs.push((hold, next, signal, Report::Twice));
            }
        }
        legs.push((hold, next, SIGNALS[0], Report::Line(7)));
        legs.push((hold, next, SIGNALS[0], Report::Silent));
    }
    let mut wrong = Vec::new();
    for ((word, test, _), (leaves, next), (name, _, signal), report) in legs {
        let mut host = Host::new(&format!("answered-{word}-{name}"));
        host.ahead_where(HOLDS[2].1, "  : > \"$REACH_FIXTURE/went-on\"");
        host.ahead_where(test, &stand_in(leaves, report));
        let ahead = match (closed, report) {
            (true, Report::Line(_) | Report::Silent | Report::Twice) => "exec {stop}>&- ",
            (false, Report::Silent) => "[[ -n $status ]]",
            (false, Report::Line(_) | Report::Twice) => "[[ -z $status ]]",
        };
        let mut command = host.measure_behind(BEHIND_A_COMMAND);
        command
            .env("REACH_AHEAD", ahead)
            .env("REACH_SIGNAL", name)
            .env("REACH_CODE", "77");
        let (ended, _, stderr) = within(&mut host, &mut command, 120);
        let code = match (report, closed) {
            (Report::Line(0), true | false) | (Report::Silent, false) => signal,
            (Report::Twice, false) => 77,
            (Report::Line(digits), true | false) => i32::from(digits),
            (Report::Silent, true) => 125,
            (Report::Twice, true) => unreachable!("no leg behind the close answers twice"),
        };
        let mut fail =
            |what: String| wrong.push(format!("{word} {name} {report:?}: {what}: {stderr}"));
        let sent = std::fs::read_to_string(host.root.join("sent")).unwrap_or_default();
        if sent != "0\n" {
            fail(format!(
                "premise: no `kill` of the script returned 0: {sent:?}"
            ));
        }
        let traps = std::fs::read_to_string(host.root.join("traps")).unwrap_or_default();
        let ignoring = closed && report != Report::Line(0);
        for (each, _, fallback) in SIGNALS {
            let held = if ignoring {
                let ignored = format!("trap -- '' SIG{each}");
                traps.lines().any(|line| line == ignored)
            } else {
                traps.contains(&format!("exit \"${{status:-{fallback}}}\"' SIG{each}"))
            };
            if !held {
                fail(format!("SIG{each} with ignoring {ignoring}: {traps:?}"));
            }
        }
        let drained = host.root.join("drained");
        let named = until(30, || drained.exists())
            .then(|| std::fs::read(host.root.join("named")).ok())
            .flatten();
        let byte = if closed { "" } else { &name[..1] };
        if named.as_deref() != Some(byte.as_bytes()) {
            fail(format!(
                "the stop end gave the stand-in {named:?}, not {byte:?}"
            ));
        }
        if ended != Some(code) {
            fail(format!("exit {ended:?}, not {code}"));
        }
        let said = stderr.contains("measure.sh: reach-measure hold gave no status");
        if closed && said != (report == Report::Silent) {
            fail(format!("the line of a missing status is written: {said}"));
        }
        if host.root.join(next).exists() {
            fail(format!("{next} stands"));
        }
        let left = host.temporary();
        if !left.is_empty() {
            fail(format!("the script's files stand: {left:?}"));
        }
    }
    wrong
}

/// With the stop and status descriptors closed, the script ignores HUP, INT and TERM if the
/// answer is nonzero or missing, and keeps its stop traps if the answer is 0.
#[test]
fn a_signal_behind_the_close_of_a_start_s_two_ends_leaves_the_tool_s_answer() {
    let wrong = signalled(true);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// If a signal arrives between the script's read of a status and its change of the signal
/// dispositions to ignored, the stop trap writes the signal's byte to the stop end.
#[test]
fn a_signal_between_a_start_s_answer_and_its_ignore_leaves_the_tool_s_answer() {
    let wrong = signalled(false);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Bash numbers a descriptor it opens through `{name}` 10 or above. A `read` on such a
/// descriptor identifies a possible status read.
fn awaits_a_status(pid: u32) -> bool {
    let record = Process::open(pid).and_then(|process| process.file("syscall"));
    let text = String::from_utf8_lossy(&record.unwrap_or_default()).into_owned();
    let mut fields = text.split_whitespace();
    let call = fields
        .next()
        .and_then(|number| number.parse::<libc::c_long>().ok());
    let descriptor = fields
        .next()
        .and_then(|field| field.strip_prefix("0x"))
        .and_then(|digits| u32::from_str_radix(digits, 16).ok());
    call == Some(libc::SYS_read) && descriptor.is_some_and(|number| number >= 10)
}

/// `signalled_at_the_read` sends `signal` to the script when `answering` exists and two
/// readings 20 milliseconds apart satisfy [`awaits_a_status`]. It returns the exit code if the
/// script ends within 60 seconds.
fn signalled_at_the_read(
    host: &mut Host,
    command: &mut Command,
    signal: i32,
) -> Result<Option<i32>, String> {
    let file =
        |name: &str| std::fs::File::create_new(host.root.join(name)).expect("a new output file");
    command
        .stdin(Stdio::null())
        .stdout(file("stdout"))
        .stderr(file("stderr"));
    host.script = Some(command.spawn().expect("the script starts"));
    let pid = host.script.as_ref().expect("the script").id();
    let answering = host.root.join("answering");
    let waits = || {
        answering.exists() && awaits_a_status(pid) && {
            std::thread::sleep(Duration::from_millis(20));
            awaits_a_status(pid)
        }
    };
    if !until(120, waits) {
        return Err("premise: the script did not wait in its status read".to_owned());
    }
    if !send_to_child(signal, std::process::id(), pid) {
        return Err("premise: no signal went to the script".to_owned());
    }
    Ok(ended(host, 60))
}

/// The stand-in writes `0` only once it has read the stop byte, so the stop trap itself reads
/// the `0`.
#[test]
fn a_stop_trap_that_reads_a_0_itself_exits_with_the_signal_s_code() {
    let mut wrong = Vec::new();
    for ((word, test, _), (leaves, next)) in HOLDS.into_iter().zip(NEXT) {
        let stand_in = format!(
            "  : > \"$REACH_FIXTURE/answering\" || exit 3\n  {leaves} || exit 3\n  \
             IFS= read -r -n 1 named <&3 || exit 3\n  \
             printf '%s' \"$named\" > \"$REACH_FIXTURE/named\"\n  \
             printf '0\\n' >&4\n  exec 4>&-\n  cat <&3 > /dev/null\n  exit 0"
        );
        for (name, signal, code) in SIGNALS {
            let mut host = Host::new(&format!("zero-in-the-trap-{word}-{name}"));
            host.ahead_where(HOLDS[2].1, "  : > \"$REACH_FIXTURE/went-on\"");
            host.ahead_where(test, &stand_in);
            let mut command = host.measure("count", None);
            let mut fail = |what: String| wrong.push(format!("{word} {name}: {what}"));
            match signalled_at_the_read(&mut host, &mut command, signal) {
                Err(premise) => fail(premise),
                Ok(ended) if ended == Some(code) => {}
                Ok(ended) => fail(format!("exit {ended:?}, not {code}")),
            }
            let named = std::fs::read(host.root.join("named")).unwrap_or_default();
            if named != name.as_bytes()[..1] {
                fail(format!(
                    "premise: the stand-in read the stop byte {named:?}"
                ));
            }
            if host.root.join(next).exists() {
                fail(format!("{next} stands"));
            }
            let left = host.temporary();
            if host.script.is_none() && !left.is_empty() {
                fail(format!("the script's files stand: {left:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Under `declare -i`, Bash stores an empty value as 0, and the script reads an empty `status`
/// as a missing answer.
#[test]
fn a_startup_file_s_attributes_on_status_and_line_leave_the_script_s_answers() {
    let (_, first, next) = HOLDS[0];
    let mut wrong = Vec::new();

    let mut host = Host::new("integer-status-no-answer");
    silenced(&host, Some(first));
    let mut command = host.measure_behind("declare -i status");
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    if code != Some(125) || !stderr.contains("measure.sh: reach-measure hold gave no status") {
        wrong.push(format!("a missing answer: exit {code:?}: {stderr}"));
    }

    let waits = "  : > \"$REACH_FIXTURE/answering\" || exit 3\n  \
        IFS= read -r -n 1 named <&3 || exit 3\n  exec 4>&-\n  cat <&3 > /dev/null\n  exit 0";
    let mut host = Host::new("integer-status-signal");
    host.ahead_where(first, waits);
    let mut command = host.measure_behind("declare -i status");
    match signalled_at_the_read(&mut host, &mut command, libc::SIGTERM) {
        Err(premise) => wrong.push(format!("a signal ahead of an answer: {premise}")),
        Ok(Some(143)) => {}
        Ok(code) => wrong.push(format!(
            "a signal ahead of an answer: exit {code:?}, not 143"
        )),
    }

    let ticks = "  : > \"$REACH_FIXTURE/answering\" || exit 3\n  printf '7\\n' >&4\n  \
        IFS= read -r -n 1 named <&3 || exit 3\n  printf '\\n' >&4\n  exec 4>&-\n  \
        cat <&3 > /dev/null\n  exit 0";
    let mut host = Host::new("integer-line");
    host.ahead_where(first, ticks);
    let mut command = host.measure_behind(&format!("declare -i line\n{BEHIND_A_COMMAND}"));
    command
        .env("REACH_AHEAD", "[[ -z $status ]]")
        .env("REACH_SIGNAL", "TERM");
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    if std::fs::read(host.root.join("sent")).ok().as_deref() != Some(b"0\n") {
        wrong.push(format!(
            "an empty line behind a 7: premise: no signal went: {stderr}"
        ));
    }
    if code != Some(7) {
        wrong.push(format!(
            "an empty line behind a 7: exit {code:?}, not 7: {stderr}"
        ));
    }

    for lines in [
        "declare -n status=reach_other",
        "declare -n line=reach_other",
        "readonly status",
        "readonly line",
    ] {
        let mut host = Host::new("refused-name");
        let mut command = host.measure_behind(lines);
        let (code, _, stderr) = within(&mut host, &mut command, 120);
        let said = stderr.contains("is a name reference or a read-only variable");
        if code != Some(2) || !said || host.root.join(next).exists() {
            wrong.push(format!("{lines}: exit {code:?}: {stderr}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Under `declare -i`, an empty `report` or `stop` names descriptor 0 and an empty `answer`
/// names the path `0`.
#[test]
fn a_startup_file_s_attributes_on_stop_report_and_answer_leave_the_script_s_traps() {
    let mut wrong = Vec::new();
    let spawned = |host: &mut Host, command: &mut Command, input: Stdio| {
        let file = |name: &str| {
            std::fs::File::create_new(host.root.join(name)).expect("a new output file")
        };
        command
            .stdin(input)
            .stdout(file("stdout"))
            .stderr(file("stderr"));
        host.script = Some(command.spawn().expect("the script starts"));
    };

    let mut host = Host::new("integer-report");
    let mut command = host.measure_behind(&format!("declare -i report\n{AHEAD}"));
    command.env("REACH_START", "1").env("REACH_SIGNAL", "TERM");
    spawned(&mut host, &mut command, Stdio::piped());
    let code = ended(&mut host, 30);
    if code != Some(143) {
        wrong.push(format!(
            "report, with an open pipe as standard input: exit {code:?}, not 143"
        ));
    }

    let mut host = Host::new("integer-stop");
    let input = host.root.join("input");
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&input)
        .expect("a new input file");
    let mut command = host.measure_behind(&format!("declare -i stop\n{AHEAD}"));
    command.env("REACH_START", "1").env("REACH_SIGNAL", "TERM");
    spawned(&mut host, &mut command, opened.into());
    let code = ended(&mut host, 30);
    let written = std::fs::read(&input).expect("the input file");
    if code != Some(143) || !written.is_empty() {
        wrong.push(format!(
            "stop: exit {code:?}, and standard input holds {written:?}"
        ));
    }

    let mut host = Host::new("integer-answer");
    let kept = host.root.join("repo/0");
    std::fs::write(&kept, "kept\n").expect("a file named 0");
    host.git(&["add", "0"]);
    host.git(&["commit", "--quiet", "--message", "a file named 0"]);
    let mut command = host.measure_behind("declare -i answer");
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    let left = host.temporary();
    if code != Some(0)
        || !stdout.contains("upload: 50 of 50 roots pass")
        || !kept.exists()
        || !left.is_empty()
    {
        wrong.push(format!(
            "answer: exit {code:?}, the file `0` stands {}, the script's files {left:?}: {stderr}",
            kept.exists()
        ));
    }

    for name in ["stop", "report", "answer"] {
        for lines in [
            format!("declare -n {name}=reach_other"),
            format!("readonly {name}"),
        ] {
            let mut host = Host::new("refused-name");
            let mut command = host.measure_behind(&lines);
            let (code, _, stderr) = within(&mut host, &mut command, 120);
            let said = stderr.contains("is a name reference or a read-only variable");
            if code != Some(2) || !said || host.root.join("state").exists() {
                wrong.push(format!("{lines}: exit {code:?}: {stderr}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The `DEBUG` trap closes the status descriptor ahead of the first status read of the
/// `REACH_START`th start, so that read fails, and runs `lines` behind the close.
fn shut(lines: &str) -> String {
    format!(
        "reach_moves=0\n\
         trap 'if [[ $BASH_COMMAND == \"exec {{stop}}>&\\\"\"* ]]; then \
         reach_moves=$((reach_moves + 1)); fi\n\
         if [[ $reach_moves == \"$REACH_START\" && ! -e $REACH_FIXTURE/shut && \
         $BASH_COMMAND == \"IFS= builtin read -r -u\"*\" status 2> /dev/null\" ]]; then\n  \
         : > \"$REACH_FIXTURE/shut\"\n  exec {{report}}<&-\n  {lines}\nfi' DEBUG"
    )
}

#[test]
fn a_status_read_that_fails_leaves_no_answer_of_an_earlier_start() {
    let mut wrong = Vec::new();
    for (at, (word, _, next)) in HOLDS.into_iter().enumerate() {
        let mut host = Host::new(&format!("shut-{word}"));
        let mut command = host.measure_behind(&shut(":"));
        command.env("REACH_START", (at + 1).to_string());
        let (code, _, stderr) = within(&mut host, &mut command, 120);
        let mut fail = |what: String| wrong.push(format!("{word}: {what}: {stderr}"));
        if !host.root.join("shut").exists() {
            fail("premise: the status descriptor stayed open".to_owned());
        }
        if code != Some(125) {
            fail(format!("exit {code:?}, not 125"));
        }
        if !stderr.contains("measure.sh: reach-measure hold gave no status") {
            fail("the line of a missing status is absent".to_owned());
        }
        if host.root.join(next).exists() {
            fail(format!("{next} stands"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Bash writes its own error line for a `read` from a closed descriptor. SIGPIPE and SIGXFSZ
/// keep their inherited actions until the status read has ended, so each status read sends that
/// line to the null device and the script exits with 125 where standard error refuses writes.
#[test]
fn a_status_read_that_fails_over_a_refusing_standard_error_leaves_the_script_s_125() {
    let probe = "(trap \"\" PIPE XFSZ; builtin echo probe >&2 2> /dev/null) || \
                 : > \"$REACH_FIXTURE/refused\"";
    let mut wrong = Vec::new();
    for (sink, lines) in REFUSING {
        for (at, (word, _, next)) in HOLDS.into_iter().enumerate() {
            let mut host = Host::new(&format!("shut-{sink}-{word}"));
            let mut command = host.measure_behind(&shut(&format!("{lines}\n  {probe}")));
            command.env("REACH_START", (at + 1).to_string());
            command.env("REACH_SIGNALS", "--default-signal=PIPE,XFSZ");
            let (code, _, stderr) = within(&mut host, &mut command, 120);
            let mut fail = |what: String| wrong.push(format!("{sink} {word}: {what}: {stderr}"));
            if !host.root.join("shut").exists() {
                fail("premise: the status descriptor stayed open".to_owned());
            }
            if !host.root.join("refused").exists() {
                fail("premise: the script's standard error took a write".to_owned());
            }
            if code != Some(125) {
                fail(format!("exit {code:?}, not 125"));
            }
            if host.root.join(next).exists() {
                fail(format!("{next} stands"));
            }
            let left = host.temporary();
            if !left.is_empty() {
                fail(format!("the script's files stand: {left:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Bash writes its own error line for a failed input redirection and for a failed `unset`. The
/// script redirects both diagnostics to `/dev/null` so `measure.sh` exits with 125 for a
/// missing campaign file and 2 for a read-only `status`, even when stderr refuses writes.
#[test]
fn bash_s_own_error_line_to_a_refusing_standard_error_leaves_the_script_s_exit() {
    let probe = "(trap \"\" PIPE XFSZ; builtin echo probe >&2 2> /dev/null) || \
                 : > \"$REACH_FIXTURE/refused\"";
    let mut wrong = Vec::new();
    for (sink, lines) in REFUSING {
        let mut host = Host::new(&format!("own-error-removed-{sink}"));
        let removed = format!("{ANSWER}\n  rm \"$1\" || exit 3\n  exit 0");
        host.ahead_of_supervisor("campaign-executable", &removed);
        let entry = format!(
            "trap 'if [[ $BASH_COMMAND == *\"mapfile -t lines\"* && ! -e $REACH_FIXTURE/sink ]]; \
             then\n  {lines}\n  {probe}\nfi' DEBUG"
        );
        let mut command = host.measure_behind(&entry);
        let (code, _, stderr) = within(&mut host, &mut command, 120);
        let premise = host.root.join("refused").exists();
        let left = host.temporary();
        if !premise || code != Some(125) || host.root.join("state").exists() || !left.is_empty() {
            wrong.push(format!(
                "a removed answer file, {sink}: premise {premise}, exit {code:?}, {left:?}: {stderr}"
            ));
        }

        let mut host = Host::new(&format!("own-error-readonly-{sink}"));
        let mut command = host.measure_behind(&format!("readonly status\n{lines}\n{probe}"));
        let (code, _, stderr) = within(&mut host, &mut command, 120);
        let premise = host.root.join("refused").exists();
        if !premise || code != Some(2) || host.root.join("state").exists() {
            wrong.push(format!(
                "a read-only `status`, {sink}: premise {premise}, exit {code:?}: {stderr}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `declare -n lines=answer` redirects assignments to `lines` into `answer`. Bash assigns
/// `holder_PID` at each `coproc holder`, and under `declare -n TMOUT=width` the 5 of `width`
/// bounds each `read`.
#[test]
fn a_name_reference_under_another_name_of_the_script_ends_it_with_2() {
    let mut wrong = Vec::new();
    for lines in [
        "declare -n lines=answer",
        "declare -n campaign=answer",
        "declare -n out=answer",
        "declare -n holder_PID=answer",
        "declare -n TMOUT=width",
        "readonly lines",
        "readonly out",
        "readonly holder_PID",
    ] {
        let mut host = Host::new("refused-other-name");
        let mut command = host.measure_behind(lines);
        let (code, _, stderr) = within(&mut host, &mut command, 120);
        let said = stderr.contains("is a name reference or a read-only variable");
        let campaign = host.root.join("bin/campaign").exists();
        let left = host.temporary();
        if code != Some(2) || !said || !campaign || !left.is_empty() {
            wrong.push(format!(
                "{lines}: exit {code:?}, the campaign's executable stands {campaign}, \
                 the script's files {left:?}: {stderr}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_signal_to_the_script_s_group_that_ends_the_tool_s_launcher_ends_the_script_with_its_code() {
    for (name, signal, code) in SIGNALS {
        let mut host = Host::new(&format!("launcher-{name}"));
        host.ahead_where("\"$1 $2\" = 'reach-measure hold'", HELD_120);
        let held = started_at(&mut host, "hold", name);
        let script = host.script.as_ref().expect("the script");
        assert!(send_to_group(signal, script), "{name}");
        assert_eq!(ended(&mut host, 60), Some(code), "{name}");
        assert_eq!(
            unended(&held),
            None,
            "{name}: the launcher's child outlives the script"
        );
        assert_eq!(host.temporary(), [] as [&str; 0], "{name}");
        assert!(!host.root.join("state").exists(), "{name}");
    }
}

const BEHIND_THE_TRAP_S_FIRST_COMMAND: &str = "set -T\n\
    reach_last=\n\
    reach_repeats=0\n\
    trap 'if [[ $BASH_COMMAND == \"$reach_last\" && $BASH_COMMAND == *\"builtin read -r \"* ]]; then\n  \
    reach_repeats=$((reach_repeats + 1))\n  \
    if [[ $reach_repeats == 2 && ! -e $REACH_FIXTURE/sent ]]; then\n    \
    : > \"$REACH_FIXTURE/sent\"\n    \
    kill -s INT $$\n  \
    fi\n\
    fi\n\
    reach_last=$BASH_COMMAND' DEBUG";

#[test]
fn a_second_signal_keeps_the_code_of_the_first() {
    let mut host = Host::new("second");
    host.ahead_of("campaign-executable", HELD_120);
    let mut command = host.measure_behind(BEHIND_THE_TRAP_S_FIRST_COMMAND);
    let held = started(&mut host, &mut command, "second");
    let pid = host.script.as_ref().expect("the script").id();
    assert!(send_to_child(libc::SIGTERM, std::process::id(), pid));
    let code = ended(&mut host, 60);
    assert!(
        host.root.join("sent").exists(),
        "premise: the second signal went to the script behind its trap's first command"
    );
    assert_eq!(code, Some(143));
    assert_eq!(
        unended(&held),
        None,
        "the start's child outlives the script"
    );
}

#[test]
fn a_function_named_exec_leaves_the_stop_of_a_start_whole() {
    stopped_behind("exec() { builtin exec \"$@\"; }", "exec-function");
}

#[test]
fn a_function_named_printf_leaves_the_stop_of_a_start_whole() {
    stopped_behind("printf() { :; }", "printf-function");
}

/// `stopped_under` runs `lines` in a startup file and sends one SIGTERM while each diagnostic
/// write waits on a full FIFO. `stopped_under` returns one message per failed check; a leg can
/// produce several messages.
fn stopped_under(label: &str, lines: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    for (word, start, line, next) in diagnostics() {
        let mut host = Host::new(&format!("{label}-{word}"));
        unanswered(&host, start);
        let entry = format!(
            "{lines}\ntrap 'if [[ $BASH_COMMAND == *\"{line}\"* && ! -e $REACH_FIXTURE/sink ]]; \
             then\n  {STALLED}\nfi' DEBUG"
        );
        let mut command = host.measure_behind(&entry);
        let mut fail = |what: String| wrong.push(format!("{label} {word}: {what}"));
        match stopped_once(&mut host, &mut command) {
            Err(premise) => fail(premise),
            Ok(Some(143)) => {}
            Ok(code) => fail(format!("exit {code:?}, not 143")),
        }
        if host.root.join(next).exists() {
            fail(format!("{next} stands"));
        }
        let left = host.temporary();
        if host.script.is_none() && !left.is_empty() {
            fail(format!("the script's files stand: {left:?}"));
        }
    }
    wrong
}

/// A stop trap reads `status` through Bash's dynamic scope, so a signal inside a function
/// named `echo` would exit with that function's local `status`. With the `echo` builtin
/// disabled, an external `echo` would run as a foreground child and defer the stop trap.
#[test]
fn a_signal_at_a_diagnostic_ends_the_script_with_143_under_a_startup_file_s_echo() {
    let mut wrong = stopped_under(
        "echo-local-status",
        "echo() { local status=1; builtin echo \"$@\"; :; }",
    );
    wrong.extend(stopped_under("echo-disabled", "enable -n echo"));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A signal inside a function named `printf` would exit with that function's local `status`.
/// The script writes each diagnostic with the builtin, so no such function runs.
#[test]
fn a_signal_at_a_diagnostic_ends_the_script_with_143_under_a_startup_file_s_printf() {
    let wrong = stopped_under(
        "printf-local-status",
        "printf() { local status=1; builtin printf \"$@\"; :; }",
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The entry guard calls the builtin `unset`, which bypasses a startup file's function named
/// `unset`.
#[test]
fn a_function_named_unset_leaves_the_entry_guard_s_unset_of_the_script_s_names() {
    let function = "unset() { :; }";
    let mut wrong = Vec::new();

    let (leaves, next) = NEXT[0];
    let mut host = Host::new("unset-function-integer");
    unanswered(&host, Some((HOLDS[0].1, leaves)));
    let mut command = host.measure_behind(&format!("{function}\ndeclare -i status"));
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    let said = stderr.contains("measure.sh: reach-measure hold gave no status");
    let went_on = host.root.join(next).exists();
    if code != Some(125) || !said || went_on {
        wrong.push(format!(
            "an integer `status` and a missing answer: exit {code:?}, {next} stands {went_on}: {stderr}"
        ));
    }

    let mut host = Host::new("unset-function-readonly");
    let mut command = host.measure_behind(&format!("{function}\nreadonly status"));
    let (code, _, stderr) = within(&mut host, &mut command, 120);
    let said = stderr.contains("is a name reference or a read-only variable");
    if code != Some(2) || !said || host.root.join("state").exists() {
        wrong.push(format!("a read-only `status`: exit {code:?}: {stderr}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_function_named_mapfile_or_rm_leaves_the_answer_s_read_and_its_directory_s_removal() {
    let mut wrong = Vec::new();
    let unread = "measure.sh: the answer file of campaign-executable cannot be read or is empty";
    let legs = [
        (
            "mapfile",
            "mapfile() { lines=(/reach/none); }",
            Some(None::<&str>),
            125,
            unread,
        ),
        (
            "rm-at-the-exit",
            "rm() { :; }",
            Some(Some(HOLDS[0].1)),
            125,
            "gave no status",
        ),
        ("rm-behind-the-answer", "rm() { :; }", None, 0, ""),
    ];
    for (leg, function, stand_in, code, line) in legs {
        let mut host = Host::new(&format!("function-{leg}"));
        if let Some(test) = stand_in {
            silenced(&host, test);
        }
        let mut command = host.measure_behind(function);
        let (ended, stdout, stderr) = within(&mut host, &mut command, 120);
        let mut fail = |what: String| wrong.push(format!("{leg}: {what}: {stderr}"));
        if ended != Some(code) {
            fail(format!("exit {ended:?}, not {code}"));
        }
        if !stderr.contains(line) {
            fail(format!("the line {line:?} is absent"));
        }
        if host.root.join("state").exists() != (code == 0) {
            fail("the state directory".to_owned());
        }
        if code == 0 && !stdout.contains("upload: 50 of 50 roots pass") {
            fail("the run's tally is absent".to_owned());
        }
        let left = host.temporary();
        if !left.is_empty() {
            fail(format!("the script's files stand: {left:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_script_defines_no_function_beside_clean_and_freeze_and_times_no_read() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../measure.sh");
    let script = std::fs::read_to_string(path).expect("the script");
    let code = || {
        script
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim_start().starts_with('#'))
    };
    let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let defined: Vec<(usize, &str)> = code()
        .filter_map(|(at, line)| {
            let line = line.trim_start();
            let keyword = line.strip_prefix("function ").map(str::trim_start);
            let text = keyword.unwrap_or(line);
            let end = text.find(|c: char| !name(c)).unwrap_or(text.len());
            let function =
                end > 0 && (keyword.is_some() || text[end..].trim_start().starts_with("()"));
            (function && !matches!(&text[..end], "clean" | "freeze"))
                .then_some((at + 1, &text[..end]))
        })
        .collect();
    assert!(defined.is_empty(), "{defined:#?}");
    let timed: Vec<(usize, &str)> = code()
        .filter(|(_, line)| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let read = words.iter().position(|&word| word == "read");
            read.is_some_and(|at| words[at..].contains(&"-t"))
        })
        .map(|(at, line)| (at + 1, line))
        .collect();
    assert!(timed.is_empty(), "{timed:#?}");
}

/// The trap kills the holder so Bash can reap it before the script moves its file descriptors.
const HOLDER_ENDED: &str = "set -T\n\
    trap 'if [[ $BASHPID == $$ && -n ${holder_PID-} && ! -e $REACH_FIXTURE/sent ]]; then\n  \
    : > \"$REACH_FIXTURE/sent\"\n  \
    reach_until=$((SECONDS + 10))\n  \
    until [[ -z ${holder_PID-} || $SECONDS -ge $reach_until ]]; do :; done\n  \
    if [[ -z ${holder_PID-} ]]; then : > \"$REACH_FIXTURE/unset\"; fi\n\
    fi' DEBUG";

#[test]
fn a_holder_that_bash_reaps_ahead_of_the_move_of_its_ends_ends_the_script_with_125() {
    let mut host = Host::new("holder-ended");
    let ended = "  until [ -e \"$REACH_FIXTURE/sent\" ]; do sleep 0.01; done\n  exit 0";
    host.ahead_of("hold", ended);
    let mut command = host.measure_behind(HOLDER_ENDED);
    let (code, _, stderr) = within(&mut host, &mut command, 60);
    assert!(
        host.root.join("unset").exists(),
        "premise: Bash unset the coprocess's array ahead of the move: {stderr}"
    );
    assert_eq!(code, Some(125), "{stderr}");
    assert!(
        stderr.contains("measure.sh: reach-measure hold gave no status"),
        "{stderr}"
    );
    assert_eq!(
        host.temporary(),
        [] as [&str; 0],
        "the answer's directory: {stderr}"
    );
    assert!(!host.root.join("state").exists());
}

/// The trap forces descriptor reuse at the `exec` that moves `holder`'s descriptors.
const HOLDER_S_NUMBERS_REUSED: &str = r#"trap 'if [[ $BASHPID == $$ && $BASH_COMMAND == "exec {stop}>&\""* && ! -e $REACH_FIXTURE/sent ]]; then
  reach_read=${holder[0]-}
  reach_write=${holder[1]-}
  : > "$REACH_FIXTURE/sent"
  reach_until=$((SECONDS + 10))
  until [[ -z ${holder_PID-} || $SECONDS -ge $reach_until ]]; do :; done
  if [[ -z ${holder_PID-} && -n $reach_read && -n $reach_write ]] &&
    eval "exec $reach_read< \"\$REACH_FIXTURE/seven\" $reach_write> /dev/null"; then
    : > "$REACH_FIXTURE/reused"
  fi
fi' DEBUG"#;

/// The file on the reused read number holds the line `7`, so an exit status of 7 shows that the
/// script moved a reused descriptor.
#[test]
fn the_numbers_of_a_reaped_holder_that_other_files_took_give_the_script_no_status() {
    let mut host = Host::new("holder-reused");
    std::fs::write(host.root.join("seven"), "7\n").expect("the file of one line");
    let ended = "  until [ -e \"$REACH_FIXTURE/sent\" ]; do sleep 0.01; done\n  exit 0";
    host.ahead_of("hold", ended);
    let mut command = host.measure_behind(HOLDER_S_NUMBERS_REUSED);
    let (code, _, stderr) = within(&mut host, &mut command, 60);
    assert!(
        host.root.join("reused").exists(),
        "premise: other files took the holder's numbers ahead of the move: {stderr}"
    );
    assert_eq!(code, Some(125), "{stderr}");
    assert!(
        stderr.contains("measure.sh: reach-measure hold gave no status"),
        "{stderr}"
    );
    assert!(!host.root.join("state").exists());
}

const HOLDER_REAPED_AT_A_SIGNAL: &str = "set -T\n\
    trap 'if [[ $BASHPID == $$ && -n ${holder_PID-} && ! -e $REACH_FIXTURE/sent ]]; then\n  \
    builtin printf \"%s\\n\" \"$holder_PID\" > \"$REACH_FIXTURE/holder\"\n  \
    builtin kill -0 $$\n  \
    : > \"$REACH_FIXTURE/sent\"\n  \
    reach_until=$((SECONDS + 10))\n  \
    until [[ -z ${holder_PID-} || $SECONDS -ge $reach_until ]]; do :; done\n  \
    if [[ -z ${holder_PID-} ]]; then : > \"$REACH_FIXTURE/unset\"; fi\n  \
    reach_until=$((SECONDS + 30))\n  \
    until [[ -e $REACH_FIXTURE/signalled || $SECONDS -ge $reach_until ]]; do :; done\n\
    fi' DEBUG";

#[test]
fn a_signal_behind_bash_s_reap_of_a_start_s_holder_sends_no_signal_to_the_holder_s_id() {
    const ID: &str =
        "a_signal_behind_bash_s_reap_of_a_start_s_holder_sends_no_signal_to_the_holder_s_id";
    if !alone(ID) {
        return;
    }
    let mut host = Host::new("holder-signal");
    let leaving = "  until [ -e \"$REACH_FIXTURE/sent\" ]; do sleep 0.01; done\n  exit 0";
    host.ahead_of("hold", leaving);
    let record = kills(|_| false);
    let mut command = host.measure_behind(HOLDER_REAPED_AT_A_SIGNAL);
    let script = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create_new(host.root.join("stderr")).expect("a new log"))
        .spawn()
        .expect("the script starts");
    let id = script.id();
    host.script = Some(script);
    let reaped = until(60, || host.root.join("unset").exists());
    let signalled = reaped && send_to_child(libc::SIGTERM, std::process::id(), id);
    std::fs::File::create_new(host.root.join("signalled")).expect("a new marker");
    let code = ended(&mut host, 60);
    let log = std::fs::read_to_string(host.root.join("stderr")).unwrap_or_default();
    assert!(
        signalled,
        "premise: the SIGTERM went to the script behind Bash's reap of the holder: {log}"
    );
    let holder = std::fs::read_to_string(host.root.join("holder")).unwrap_or_default();
    let holder: i32 = holder.trim().parse().expect("premise: the holder's ID");
    let shell = i32::try_from(id).expect("a process id fits");
    let record = {
        let held = record.lock().expect("the record of `kill` calls");
        Kills {
            calls: held.calls.clone(),
            failed: held.failed.clone(),
        }
    };
    assert_eq!(record.failed, None, "{record:?}");
    assert!(
        record
            .calls
            .iter()
            .any(|call| call.thread == id && call.target == shell && call.signal == 0),
        "premise: the listener reports a `kill` call of the script's shell: {record:?}"
    );
    let named: Vec<&Kill> = record
        .calls
        .iter()
        .filter(|call| call.target == holder || call.target == -holder)
        .collect();
    assert_eq!(named.len(), 0, "`kill` calls on the holder's ID: {named:?}");
    assert_eq!(code, Some(143), "{log}");
}

const FLAGS_SEEN: &str =
    "  printf '%s\\n' \"${MAKEFLAGS-}${MFLAGS-}${CARGO_MAKEFLAGS-}\" >> \"$REACH_FIXTURE/flags\"";

/// The script clears the inherited jobserver flags because they identify the launcher's stop and
/// status descriptors as jobserver descriptors.
#[test]
fn the_tool_s_launcher_starts_without_the_jobserver_flags_that_the_script_inherited() {
    let mut host = Host::new("jobserver");
    host.ahead_of("hold", FLAGS_SEEN);
    let mut command = host.measure("count", None);
    command
        .env("MAKEFLAGS", " -j --jobserver-auth=3,4")
        .env("MFLAGS", "-j --jobserver-auth=3,4")
        .env(
            "CARGO_MAKEFLAGS",
            "-j --jobserver-fds=3,4 --jobserver-auth=3,4",
        );
    let (code, stdout, stderr) = within(&mut host, &mut command, 120);
    let seen = std::fs::read_to_string(host.root.join("flags")).unwrap_or_default();
    assert_eq!(seen, "\n\n\n", "the flags at the three starts: {stderr}");
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("upload: 50 of 50 roots pass"), "{stderr}");
}

#[test]
fn the_pool_cases_list_children_only_under_a_proc_of_their_own_pid_namespace() {
    let host = Host::new("procfs");
    let own = std::process::id();
    let lists = |name: &str, ids: &str| {
        let root = host.root.join(name);
        std::fs::create_dir_all(root.join("self")).expect("a stand-in self");
        std::fs::create_dir_all(root.join("77/task/77")).expect("a stand-in thread");
        std::fs::write(
            root.join("self/status"),
            format!("Name:\tcase\nNStgid:\t{ids}\n"),
        )
        .expect("a stand-in status");
        std::fs::write(root.join("77/task/77/children"), "999 ").expect("a stand-in listing");
        std::panic::catch_unwind(|| children_in(&root, 77)).ok()
    };
    assert_eq!(lists("own", &own.to_string()), Some(vec![999]));
    let other = own.wrapping_add(1).max(2);
    assert_eq!(lists("nested", &format!("{other}\t{own}")), None);
    assert_eq!(lists("other", &other.to_string()), None);
}
