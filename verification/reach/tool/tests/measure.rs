//! `measure.sh` limits concurrent batches to the smaller of `BATCH_WORKERS`
//! and the count `nproc` reports. When SIGTERM or SIGINT ends the script,
//! or the batch pool ends with a failure, its batch workers exit too. The
//! script measures on an aarch64 host, from a checkout with no untracked
//! file, and merges a batch only when each of its roots completed a run of
//! the scheduled profile. The script reads the build's messages and judges
//! the batches through the tool `reach-measure` of `crates/kestrike-tools`,
//! which the fixture's launcher starts through the launcher of this checkout,
//! so the tests need the pinned toolchain that launcher builds with.
//!
//! A test signals a process in one of two ways. `Child::kill` goes to a
//! child that the test started, and it signals only a child the test has
//! not waited for; until then the ID stays that child's. Every other
//! signal goes through `Process::send`, to a process that `Process::open`
//! opened by an ID above 1. There a signal other than 0 goes to a process
//! that was opened before the test checked whose it is: the script while
//! it is the test's child, the pool while it is the script's child, or a
//! process the held directory names while it carries the fixture's
//! `REACH_FIXTURE`.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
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

const CARGO: &str = r#"#!/bin/sh
if [ "$1" = build ]; then
  printf '{"reason":"compiler-artifact","target":{"name":"campaign"},"executable":"%s/bin/campaign"}\n' \
    "$REACH_FIXTURE"
fi
"#;

const CAMPAIGN: &str = r#"#!/bin/sh
if [ "$1" = sim ]; then
  mkdir -p "$4/lib"
  cp "$REACH_FIXTURE/bin/worker" "$4/worker"
  printf '{"record":{"provenance":{"revision":"%s","dirty":false,"untracked":%s,"environment":{"RUSTFLAGS":"%s"}}}}' \
    "$(git -C "$REACH_FIXTURE/repo" rev-parse HEAD)" "${REACH_UNTRACKED:-0}" "$RUSTFLAGS" > "$4/build"
  exit
fi
while [ $# -gt 1 ]; do
  case $1 in
  --root) root=$2 ;;
  --profiles) profiles=$2 ;;
  --set) echo "$root $2" >> "$REACH_FIXTURE/sets" ;;
  esac
  shift
done
mkdir -p "$root/manifests"
for profile in $(echo "$profiles" | tr , ' '); do
  printf 'toolchain = t\nbuild = b\nexecutable = e\n' > "$root/manifests/$profile.manifest"
done
"#;

const WORKER: &str = r#"#!/bin/sh
echo profile > "$(echo "$LLVM_PROFILE_FILE" | sed "s/%p/$$/")"
if [ "$1" = --capabilities ]; then
  echo "profile: upload class=live"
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
block() {
  printf 'root: %s\ncode: %s\nterminal: %s\ncounts: %s\nprofile: %s\nend: %s\n' "$1" "$2" "$3" "$4" "$5" "$1"
}
echo "sweep: ready"
while read -r root; do
  mode=count
  if [ "$root" = 7 ]; then mode=$REACH_MODE; fi
  case $mode in
  refused) printf 'root: 7\ncode: 2\nrefused: Profile\nend: 7\n' ;;
  panicked) printf 'root: 7\ncode: 3\nrun: panicked at worker.rs\nend: 7\n' ;;
  unloadable) printf 'root: 7\ncode: 3\nload: Truncated\nend: 7\n' ;;
  infrastructure) block 7 3 "infrastructure cap" false "$profile" ;;
  disagreeing) block 7 0 "complete pass fired=03 required=03" false "$profile" ;;
  elsewhere) block 7 0 "complete pass fired=03 required=03" true other ;;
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
        let root =
            std::env::temp_dir().join(format!("reach-measure-{}-{name}", std::process::id()));
        std::fs::create_dir(&root).expect("a new root");
        let host = Self { root, script: None };
        for directory in ["repo", "held", "running"] {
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
        let stand_in = host.root.join("repo/scripts/tool.sh");
        std::fs::create_dir(stand_in.parent().expect("a parent")).expect("a new directory");
        let text = format!("#!/bin/sh\nexec bash '{}' \"$@\"\n", launcher.display());
        assert!(!launcher.display().to_string().contains('\''), "{text}");
        std::fs::write(&stand_in, text).expect("a launcher");
        host.git(&["init", "--quiet"]);
        host.git(&["add", "scripts/tool.sh"]);
        host.git(&["commit", "--quiet", "--message", "fixture"]);
        host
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
    /// unless the caller sets it, and with SIGINT and SIGTERM at their
    /// default action. A test process can inherit both as ignored, and a
    /// shell traps no signal that was ignored when it started.
    fn measure(&self, mode: &str, workers: Option<&str>) -> Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../measure.sh");
        let path = std::env::var("PATH").expect("a search path");
        let mut command = Command::new("sh");
        command
            .args([
                "-c",
                "umask \"$REACH_UMASK\" && exec env --default-signal=INT,TERM \"$0\" \"$@\"",
            ])
            .arg(script)
            .arg("storage")
            .arg(self.root.join("state"))
            .arg(self.root.join("scratch"))
            .current_dir(self.root.join("repo"))
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            .env("REACH_FIXTURE", &self.root)
            .env("REACH_MODE", mode)
            .env("REACH_UMASK", "022")
            .env_remove("REACH_RECOVERY")
            .env_remove("REACH_HOST")
            .env_remove("REACH_UNTRACKED")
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
            let _ = script.kill();
            let _ = script.wait();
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

fn running(pid: &str) -> bool {
    Path::new("/proc").join(pid).exists()
}

/// Whether `number` names an open descriptor of this process. A seccomp
/// filter or tracer can substitute an open call's return value, and
/// `F_GETFD` reports `EBADF` for an invalid descriptor number.
fn stands(number: i32) -> bool {
    // SAFETY: `F_GETFD` takes the number by value and reads its flags.
    unsafe { libc::fcntl(number, libc::F_GETFD) != -1 }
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
        // SAFETY: `pidfd_open` takes a PID and flags by value and touches no
        // memory.
        let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, id, 0) };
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
        // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and
        // the flags by value; the null pointer asks for the signal
        // information that `kill` sends.
        let sent = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.descriptor.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0,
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

/// The IDs the kernel lists as children under each thread of `parent`.
fn children(parent: u32) -> Vec<u32> {
    let mut children = Vec::new();
    let threads = std::fs::read_dir(format!("/proc/{parent}/task")).expect("the threads");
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
        assert_eq!(peaks.len(), 10, "{workers:?}");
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

/// A pool whose leader a signal kills reports that status while its
/// batches still run; the script ends each of them before it exits. While
/// the script waits on its batches the pool's leader is its one child.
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
    let pool = children(pid);
    assert_eq!(pool.len(), 1, "the script's children: {pool:?}");
    assert!(
        send_to_child(libc::SIGKILL, pid, pool[0]),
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
        let _ = self.0.wait();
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
/// applies the action `action` to `pidfd_open` and allows every other
/// system call. It returns the result of `seccomp` called with `flags`.
fn filtered(action: u32, flags: libc::c_long) -> libc::c_long {
    let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf: 0,
        k,
    };
    let call = u32::try_from(libc::SYS_pidfd_open).expect("a system call number");
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, call),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, action),
    ];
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

/// On the calling thread, `answering` installs a filter that reports each
/// `pidfd_open` to a listener. A thread answers the first reported call
/// with the return value `number` and then sends whether the kernel took
/// that answer.
fn answering(number: i32) -> std::sync::mpsc::Receiver<bool> {
    let flags = libc::c_long::try_from(libc::SECCOMP_FILTER_FLAG_NEW_LISTENER).expect("a flag");
    let listener = filtered(libc::SECCOMP_RET_USER_NOTIF, flags);
    let listener = i32::try_from(listener).ok().filter(|&fd| fd > 2);
    let listener = listener.unwrap_or_else(|| {
        let error = std::io::Error::last_os_error();
        panic!("premise: the installation returns a listener: {error}")
    });
    // SAFETY: `seccomp` returned `listener` for
    // `SECCOMP_FILTER_FLAG_NEW_LISTENER`, a new descriptor that this value
    // alone owns.
    let listener = unsafe { OwnedFd::from_raw_fd(listener) };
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
    let installed = filtered(libc::SECCOMP_RET_ERRNO, 0);
    assert_eq!(installed, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `pidfd_open` takes a PID and flags by value.
    let answered = unsafe { libc::syscall(libc::SYS_pidfd_open, id, 0) };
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
    let dead = unsafe { libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 1000) };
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
    let installed = filtered(libc::SECCOMP_RET_ERRNO, 0);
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
        let _ = process.wait();
    }
    assert!(ended, "the fixture's process outlives its host");
    assert!(left, "a process of another fixture was signalled");
}

/// Root 7 of the fixture's one profile prints the block its mode names.
/// A root whose run did not complete, ran another profile, or printed
/// fields that disagree stops the script before the run record.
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
        assert_eq!(merged.lines().count(), 10, "{mode}");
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
    let run: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(host.root.join("scratch/run.json")).expect("the run record"),
    )
    .expect("a run record");
    assert_eq!(run["counts"]["recovery-fixture"], "restarts=20");
    assert_eq!(run["roots"], "1-50");
}

/// A launcher that does not return ends the script at the bound of
/// `TOOL_SECONDS`, ahead of the first directory the script makes.
#[test]
fn a_launcher_that_does_not_return_ends_the_script_at_its_bound() {
    let host = Host::new("launcher-bound");
    let stalled = "#!/bin/sh\nbuilt=$(sh -c ': > \"$REACH_FIXTURE/held/$$\" && exec sleep 120' 2> /dev/null)\n";
    std::fs::write(host.root.join("repo/scripts/tool.sh"), stalled).expect("a launcher");
    host.git(&[
        "commit",
        "--quiet",
        "--all",
        "--message",
        "a stalled launcher",
    ]);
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
}

#[test]
fn a_signal_during_the_start_of_the_batches_ends_the_script_behind_that_start() {
    for (name, signal, code) in [("TERM", libc::SIGTERM, 143), ("INT", libc::SIGINT, 130)] {
        let mut host = Host::new(&format!("start-{name}"));
        let launcher = host.root.join("repo/scripts/tool.sh");
        let forward = std::fs::read_to_string(&launcher).expect("the launcher");
        let forward = forward
            .strip_prefix("#!/bin/sh\n")
            .expect("a shell launcher");
        let stalled = format!(
            "#!/bin/sh\nif [ \"$2\" = batches ]; then\n  built=$(sh -c ': > \"$REACH_FIXTURE/held/$$\" && exec sleep 5' 2> /dev/null)\nfi\n{forward}"
        );
        std::fs::write(&launcher, stalled).expect("a launcher");
        host.git(&[
            "commit",
            "--quiet",
            "--all",
            "--message",
            "a launcher that stalls at the batches",
        ]);
        let script = host
            .measure("count", None)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the script starts");
        let pid = script.id();
        host.script = Some(script);
        assert!(
            until(120, || host.held().len() == 1),
            "{name}: no start of the batches"
        );
        let held = host.held();
        assert!(running(&held[0]), "{name}: the start's child has ended");
        assert!(send_to_child(signal, std::process::id(), pid), "{name}");
        let status = host
            .script
            .take()
            .expect("the script")
            .wait()
            .expect("the script ends");
        assert_eq!(status.code(), Some(code), "{name}");
        assert!(
            !running(&held[0]),
            "{name}: the start's child outlives the script"
        );
        assert!(!host.root.join("scratch/export.json").exists(), "{name}");
    }
}
