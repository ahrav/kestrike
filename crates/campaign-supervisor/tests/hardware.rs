#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use campaign_supervisor::record::{Hardware, HardwareDisposition};
use campaign_supervisor::store::{Name, Store};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::marker::PhantomData;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

#[path = "hardware/additional.rs"]
mod additional;

#[path = "hardware/controller.rs"]
mod controller;

#[path = "hardware/review.rs"]
mod review;

const FAKE_FIS: &str = r#"set -eu
artifacts= previous=
for argument; do
  if [ "$previous" = --artifacts ]; then artifacts=$argument; fi
  previous=$argument
done
root=${artifacts%/*}
grep -q '"phase":"intent"' "$root/intent"
grep -q '"phase":"started"' "$root/started"
[ ! -e "$root/finished" ]
printf '%s' "${KESTRIKE_HARDWARE_PLATFORM-}" > "$root/platform"
printf '%s\0' "$@" > "$root/argv"
exit "${FAKE_EXIT:-0}"
"#;

/// Held shared by the cases of a test that only starts child processes,
/// and exclusively by the cases of a test that opens a store in this
/// process. A child holds a copy of every descriptor of this process from
/// its fork until its exec, a store's locked directory handle included,
/// so a store that one test dropped could stay locked by another test's
/// child.
static FORKS: RwLock<()> = RwLock::new(());

/// One thread's hold on [`FORKS`].
enum Hold {
    Shared {
        _guard: RwLockReadGuard<'static, ()>,
    },
    Alone {
        _guard: RwLockWriteGuard<'static, ()>,
    },
}

thread_local! {
    /// This thread's live cases and, while any lives, the one hold they
    /// share; a thread never takes a second guard, which a waiting writer
    /// would block.
    static HELD: RefCell<(usize, Option<Hold>)> = const { RefCell::new((0, None)) };
}

/// A test's own directory with its state directory, lane and manifest,
/// removed on drop. A case stays on the thread that made it, whose count
/// of live cases it keeps.
struct Case {
    root: PathBuf,
    state: PathBuf,
    lane: PathBuf,
    fis: PathBuf,
    manifest: PathBuf,
    _thread: PhantomData<MutexGuard<'static, ()>>,
}
impl Case {
    /// A case for a test that starts child processes and opens no store in
    /// this process.
    fn new(label: &str) -> Self {
        Self::held(label, || Hold::Shared {
            _guard: FORKS.read().unwrap_or_else(PoisonError::into_inner),
        })
    }

    /// A case for a test that opens a store in this process: it waits for
    /// every other thread's case to drop and holds new ones off until it
    /// drops, so no other test's child holds a copy of the store's handle.
    ///
    /// # Panics
    ///
    /// When this thread holds a case, whose hold would block the exclusive
    /// one forever.
    fn alone(label: &str) -> Self {
        let live = HELD.with_borrow(|(live, _)| *live);
        assert_eq!(live, 0, "a test makes its `alone` case first");
        Self::held(label, || Hold::Alone {
            _guard: FORKS.write().unwrap_or_else(PoisonError::into_inner),
        })
    }

    /// A case whose thread takes `hold` when it holds no case yet.
    ///
    /// # Panics
    ///
    /// In a process started at a role of the fake controller, whose
    /// `FAKE_ROLE` holds `controller` or `member`. Such a process runs
    /// its role case alone; a start whose words select a further case
    /// fails that case here, ahead of its first directory and its first
    /// child process.
    fn held(label: &str, hold: impl FnOnce() -> Hold) -> Self {
        assert!(
            !controller::in_role(),
            "a process started at a role makes no case"
        );
        HELD.with_borrow_mut(|(live, held)| {
            if *live == 0 {
                *held = Some(hold());
            }
            *live += 1;
        });
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("hardware-{label}-{}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .unwrap_or_else(|error| panic!("case root {}: {error}", root.display()));
        let state = root.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let lane = root.join("fake launcher.sh");
        create(&lane, &controller::lane());
        let fis = root.join("fake fis controller.sh");
        create(&fis, FAKE_FIS);
        let manifest = root.join("hardware.json");
        let machine = std::env::consts::ARCH;
        create(&manifest, &json!({"platforms": {"local": {"supported": true, "machine": machine}}, "profiles": {"profile": {"platforms": {"local": "runs"}, "roles": {"owner": {}}}}}).to_string());
        Self {
            root,
            state,
            lane,
            fis,
            manifest,
            _thread: PhantomData,
        }
    }
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_campaign"));
        command
            .args(["hardware", "run", "--state"])
            .arg(&self.state)
            .args([
                "--profile",
                "profile",
                "--platform",
                "local",
                "--wall",
                "30",
                "--grace",
                "0.2",
                "--manifest",
            ])
            .arg(&self.manifest)
            .arg("--lane")
            .arg(&self.lane)
            .arg("--custody")
            .arg(self.root.join("custody"));
        command.env_remove("KESTRIKE_HARDWARE_ROLES");
        command
    }
    fn run(&self, mode: &str, exit: i32) -> Output {
        self.command()
            .env("FAKE_MODE", mode)
            .env("FAKE_EXIT", exit.to_string())
            .output()
            .unwrap()
    }
    fn dir(&self, number: u64) -> PathBuf {
        self.state
            .join("hardware/runs")
            .join(format!("{number:04}"))
    }
    fn dispose(&self, evidence: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_campaign"))
            .args(["hardware", "dispose", "--state"])
            .arg(&self.state)
            .args(["--run", "1", "--evidence", evidence])
            .output()
            .unwrap()
    }
    fn report(&self) -> Value {
        let output = self.report_output();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        if let Ok(entries) = fs::read_dir(self.state.join("hardware/runs")) {
            for entry in entries.flatten() {
                if entry.path().join("alive").exists() || entry.path().join("member-ready").exists()
                {
                    let _ = fs::write(entry.path().join("release"), "go");
                    let began = Instant::now();
                    while !entry.path().join("exit-marker").exists()
                        && !entry.path().join("member-exit").exists()
                        && began.elapsed() < Duration::from_secs(2)
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }
        }
        let _ = fs::remove_dir_all(&self.root);
        HELD.with_borrow_mut(|(live, held)| {
            *live -= 1;
            if *live == 0 {
                *held = None;
            }
        });
    }
}
fn create(path: &Path, contents: &str) {
    use std::io::Write;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(contents.as_bytes()))
        .unwrap_or_else(|error| panic!("fixture {}: {error}", path.display()));
}
fn result(output: &Output, code: i32) -> Value {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn within_ten_seconds(mut holds: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    while !holds() {
        if began.elapsed() >= Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}
fn wait(path: &Path) {
    let exists = within_ten_seconds(|| path.exists());
    assert!(exists, "missing {}", path.display());
}
fn wait_for_line(path: &Path) {
    let mut read = Ok(Vec::new());
    let whole = within_ten_seconds(|| {
        read = fs::read(path);
        matches!(&read, Ok(text) if text.ends_with(b"\n"))
    });
    let path = path.display();
    assert!(
        whole,
        "no whole line in {path} inside ten seconds: {read:?}"
    );
}

/// A thread's `stat` file under `/proc` gives its name in parentheses
/// ahead of its state letter, and the name may hold `)`.
fn thread_states(pid: u32) -> std::io::Result<String> {
    let mut states = String::new();
    for thread in fs::read_dir(format!("/proc/{pid}/task"))? {
        let stat = fs::read_to_string(thread?.path().join("stat"))?;
        let behind = stat.rsplit_once(')').map(|(_, behind)| behind.trim_start());
        let state = behind.and_then(|behind| behind.chars().next());
        let unread = || std::io::Error::other(format!("no state in {stat:?}"));
        states.push(state.ok_or_else(unread)?);
    }
    Ok(states)
}

/// Threads can enter the `T` state at different times after a SIGSTOP,
/// so a process stands stopped only where every thread reads `T`.
fn stands_stopped(pid: u32) -> bool {
    let stopped = |states: String| !states.is_empty() && states.chars().all(|state| state == 'T');
    thread_states(pid).is_ok_and(stopped)
}
fn assert_alive(dir: &Path) {
    let path = dir.join("alive");
    wait(&path);
    let before = fs::read_to_string(&path).unwrap();
    let began = Instant::now();
    loop {
        let after = fs::read_to_string(&path).unwrap();
        if !after.is_empty() && after != before {
            return;
        }
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "controller heartbeat stopped"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn signal(pid: u32) {
    assert!(
        Command::new("/bin/kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn every_test_makes_a_case() {
    let sources = [
        include_str!("hardware.rs"),
        include_str!("hardware/additional.rs"),
        include_str!("hardware/review.rs"),
    ];
    let mut bare = Vec::new();
    for source in sources {
        let mut tests = 0;
        let mut lines = source.lines();
        while let Some(attribute) = lines.next() {
            if attribute.trim_start() != "#[test]" {
                continue;
            }
            tests += 1;
            let end = attribute.replace("#[test]", "}");
            let body: Vec<&str> = lines.by_ref().take_while(|line| *line != end).collect();
            let makes = |line: &&str| line.contains("Case::new(") || line.contains("Case::alone(");
            if !body.iter().any(makes) {
                let name = |line: &&str| line.trim_start().starts_with("fn ");
                bare.push(body.iter().copied().find(name).unwrap_or(attribute));
            }
        }
        assert_ne!(tests, 0, "a source lists no test");
    }
    assert_eq!(
        bare, [""; 0],
        "an `alone` case does not hold off the child processes of a test that makes no case"
    );
    let roles = include_str!("hardware/controller.rs").lines();
    let roles = roles.filter(|line| line.trim_start() == "#[test]").count();
    assert_eq!(
        roles, 2,
        "the role file holds its two role cases alone, which start nothing under the harness"
    );
}

/// A run's directory as a controller finds it at its start, laid outside
/// any supervisor: the records `intent` and `started`, each with its
/// phase.
fn started_run(case: &Case) -> PathBuf {
    let run = case.root.join("run");
    fs::create_dir(&run).unwrap();
    for phase in ["intent", "started"] {
        let record = json!({"record": {"phase": phase}});
        create(&run.join(phase), &record.to_string());
    }
    run
}

/// A start of `program` outside any supervisor, for a case that probes
/// the stand-in. No wall ends such a start and nothing writes `release`,
/// so the controller's mode is `exit` and it starts no member, whatever
/// the harness's environment holds: a check that stops refusing then
/// ends the start in place of leaving it to linger.
fn probe(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut probe = Command::new(program);
    probe.env("FAKE_MODE", "exit").env_remove("FAKE_MEMBER");
    probe
}

/// Waits for a probe's end and returns its status. No wall ends a start
/// outside a supervisor, so a probe still running after 60 s is killed
/// and fails its case.
fn reaped(probe: &mut std::process::Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = probe.try_wait().unwrap() {
            return status;
        }
        if Instant::now() >= deadline {
            let killed = probe.kill().and_then(|()| probe.wait());
            panic!("a probe of the stand-in runs past 60 s: {killed:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Reads a probe's stream to its end on a thread of its own.
fn drained(mut stream: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        bytes
    })
}

/// Runs a probe to its end under the bound of [`reaped`] and returns its
/// output. Both streams are read while the probe runs, so a probe that
/// writes more than a pipe holds ends as it does with its streams
/// uncaptured.
fn ended(probe: &mut Command) -> Output {
    let (output, errors) = (std::process::Stdio::piped(), std::process::Stdio::piped());
    let mut probe = probe.stdout(output).stderr(errors).spawn().unwrap();
    let stdout = drained(probe.stdout.take().unwrap());
    let stderr = drained(probe.stderr.take().unwrap());
    let status = reaped(&mut probe);
    Output {
        status,
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

/// A pipe of the default size holds 65,536 bytes on a host of 4,096-byte
/// pages. A probe that writes one byte more to either stream ends with
/// every byte in its output: a probe whose pipe nothing read would block
/// in its write until the bound of [`reaped`] killed it.
#[test]
fn a_probe_that_writes_more_than_a_pipe_holds_ends_with_its_output() {
    let _case = Case::new("probe-output");
    for stream in ["1", "2"] {
        let output = ended(probe("bash").args(["-c", "printf %65537s >&\"$0\"", stream]));
        assert!(output.status.success(), "{stream}");
        let (written, other) = match stream {
            "1" => (output.stdout, output.stderr),
            _ => (output.stderr, output.stdout),
        };
        assert_eq!((written.len(), other.len()), (65_537, 0), "{stream}");
    }
}

/// Every run of the target runs the controller's role case, which is one
/// of the harness's cases. Started with the words and the variables of a
/// lane's start and no marker, it passes and leaves the run's directory
/// as it found it. Started by a lane's text, it does the controller's
/// work and ends with the status `FAKE_EXIT` names, and the harness's
/// lines reach no standard output.
#[test]
fn the_controllers_role_case_acts_under_a_lanes_start_alone() {
    let case = Case::new("role-guard");
    let run = started_run(&case);
    let artifacts = run.join("artifacts");
    let selection = ["--exact", controller::CONTROLLER, "--nocapture", "--"];
    let outside = ended(
        probe(std::env::current_exe().unwrap())
            .args(selection)
            .args(["sweep", "--artifacts"])
            .arg(&artifacts)
            .env("FAKE_EXIT", "7")
            .env_remove(controller::ROLE),
    );
    let lines = String::from_utf8_lossy(&outside.stdout);
    assert!(outside.status.success(), "{lines}");
    assert!(
        lines.contains("test result: ok. 1 passed; 0 failed; 0 ignored;"),
        "{lines}"
    );
    assert_eq!(fs::read_dir(&run).unwrap().count(), 2);
    let started = ended(
        probe("bash")
            .arg(&case.lane)
            .args(["hardware-lane", "sweep", "--artifacts"])
            .arg(&artifacts)
            .env("FAKE_EXIT", "7"),
    );
    let errors = String::from_utf8_lossy(&started.stderr);
    assert_eq!(started.status.code(), Some(7), "{errors}");
    assert!(started.stdout.is_empty());
    assert!(run.join("ready").exists());
}

/// The guard's starts of the stand-in set its mode and remove its member
/// themselves. A harness whose environment holds a lingering mode, and
/// one whose environment holds a member, each run the guard alone to a
/// pass inside the bound of [`reaped`]; a start that took either from
/// its harness would linger, with no wall to end it. Both streams of
/// each harness go to the null device, so a member that outlived it
/// would hold no pipe of this case. A harness whose words select no case
/// passes as well, so the guard's name is read in this file first.
#[test]
fn the_guard_ends_under_a_harness_that_inherits_a_mode_or_a_member() {
    let _case = Case::new("role-guard-inherited");
    let guard = "the_controllers_role_case_acts_under_a_lanes_start_alone";
    let named = format!("\nfn {guard}() {{\n");
    assert!(include_str!("hardware.rs").contains(&named), "{guard}");
    for (name, value) in [("FAKE_MODE", "linger"), ("FAKE_MEMBER", "1")] {
        let mut harness = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", guard])
            .env(name, value)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(reaped(&mut harness).success(), "{name}={value}");
    }
}

/// Gives `command` a hook that asks, in the forked child and ahead of the
/// exec, for SIGTERM at the death of the thread that starts it. The
/// setting stays with the child's one thread across each exec in place.
fn request_parent_death(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook runs in the forked child ahead of its exec. It
    // calls `prctl` with each argument by value; the C library makes one
    // system call for it, takes no lock and allocates nothing. On failure
    // the hook builds its `io::Error` from `errno`, which stores the
    // number inline.
    unsafe {
        command.pre_exec(|| {
            let none: libc::c_ulong = 0;
            let term = libc::SIGTERM as libc::c_ulong;
            if libc::prctl(libc::PR_SET_PDEATHSIG, term, none, none, none) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Gives `command` a hook that sets SIGXFSZ to its default action and
/// unblocks it in the forked child, ahead of the exec. A child inherits
/// an ignored or blocked signal, and under either a write past a
/// file-size limit returns an error whatever the started program does.
fn default_file_size_signal(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook runs in the forked child ahead of its exec. It
    // calls `sigemptyset`, `sigaddset` and `sigprocmask` on a signal set
    // it owns and `signal` with its arguments by value, and each is
    // async-signal-safe. All-zero bytes are a value of `sigset_t`, and
    // `sigemptyset` sets it before a read. On failure the hook builds its
    // `io::Error` from `errno`, which stores the number inline.
    unsafe {
        command.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            let failed = libc::sigemptyset(&raw mut set) != 0
                || libc::sigaddset(&raw mut set, libc::SIGXFSZ) != 0
                || libc::signal(libc::SIGXFSZ, libc::SIG_DFL) == libc::SIG_ERR
                || libc::sigprocmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut()) != 0;
            if failed {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The stand-in's checks of a start are oracles of every case that
/// reaches a lane. Each row is a start with one check broken, and it ends
/// with the check's status and words and ahead of the controller's
/// `ready` file.
///
/// - Nine rows break a check of the role's own start, behind a lane's
///   text. `parent-death` sets the signal on the thread that becomes the
///   role's first thread; a read on the thread the harness starts for
///   the role case would find 0. `file-size` holds that a write past the
///   limit fails the role where SIGXFSZ would end it by a signal, which
///   the supervisor classes as held; the row starts with the signal at
///   its default action and with no `BASH_ENV`, so the role's own
///   setting and the role's own write decide it. `member` lays
///   `member-ready` as a link that the member cannot write through, so
///   the member ends ahead of it.
/// - `selection` starts the role with its words in another order and
///   `captured` without `--nocapture`, where the harness captures what a
///   case prints. `case` starts an ordinary case in a role's process. A
///   role's process that ran further cases would start their
///   supervisors, whose lanes start such a process again.
///   `member-selection` and `member-case` are the same two starts at the
///   member's role.
/// - `first-word` starts a lane's text with another first word.
/// - `stray-marker` is the other side of `case`: under a marker that
///   names no role, an ordinary case runs as it does under the harness.
#[test]
fn a_start_that_breaks_a_check_of_the_stand_in_ends_ahead_of_the_controllers_work() {
    let role = |marker: &str, selection: &[&str]| {
        let mut role = probe(std::env::current_exe().unwrap());
        role.args(selection)
            .env(controller::ROLE, marker)
            .env_remove("RUST_TEST_NOCAPTURE");
        role
    };
    let ordinary = "additional::sweep_argv_and_environment_are_exact";
    for (row, status, told) in [
        ("unrecorded", 101, "the record intent is unread"),
        ("unstarted", 101, "the record started is unread"),
        (
            "mislabelled-intent",
            101,
            "the record intent holds its phase",
        ),
        (
            "mislabelled-started",
            101,
            "the record started holds its phase",
        ),
        ("finished", 101, "the run is unfinished"),
        ("parent-death", 101, "no parent-death signal"),
        ("file-size", 101, "File too large"),
        ("mode", 101, "the controller has no mode lingr"),
        ("member", 101, "the member ended ahead of member-ready"),
        ("selection", 101, "a role's start selects its case alone"),
        ("captured", 101, "a role's start selects its case alone"),
        ("case", 101, "a process started at a role makes no case"),
        (
            "member-selection",
            101,
            "a role's start selects its case alone",
        ),
        (
            "member-case",
            101,
            "a process started at a role makes no case",
        ),
        ("first-word", 97, ""),
        ("stray-marker", 0, ""),
    ] {
        let case = Case::new(&format!("stand-in-refuses-{row}"));
        let run = started_run(&case);
        let mislabel = |record: &str, phase: &str| {
            let text = json!({"record": {"phase": phase}}).to_string();
            fs::write(run.join(record), text).unwrap();
        };
        let mut start = probe("bash");
        start.arg(&case.lane).arg("hardware-lane");
        match row {
            "unrecorded" => fs::remove_file(run.join("intent")).unwrap(),
            "unstarted" => fs::remove_file(run.join("started")).unwrap(),
            "mislabelled-intent" => mislabel("intent", "started"),
            "mislabelled-started" => mislabel("started", "intent"),
            "finished" => fs::write(run.join("finished"), "").unwrap(),
            "parent-death" => request_parent_death(&mut start),
            "file-size" => {
                start.env_remove("BASH_ENV");
                review::limit_file_size(&mut start, 1, 65_536);
                default_file_size_signal(&mut start);
            }
            "mode" => {
                start.env("FAKE_MODE", "lingr");
            }
            "member" => {
                let nowhere = run.join("absent").join("member-ready");
                std::os::unix::fs::symlink(nowhere, run.join("member-ready")).unwrap();
                start.env("FAKE_MEMBER", "1");
            }
            "selection" => {
                let reordered = ["--nocapture", "--exact", controller::CONTROLLER, "--"];
                start = role("controller", &reordered);
            }
            "captured" => start = role("controller", &["--exact", controller::CONTROLLER, "--"]),
            "case" => start = role("controller", &["--exact", ordinary, "--nocapture", "--"]),
            "member-selection" => {
                let reordered = ["--nocapture", "--exact", controller::MEMBER, "--"];
                start = role("member", &reordered);
            }
            "member-case" => start = role("member", &["--exact", ordinary, "--nocapture", "--"]),
            "first-word" => {
                start = probe("bash");
                start.arg(&case.lane);
            }
            "stray-marker" => start = role("", &["--exact", ordinary, "--nocapture", "--"]),
            other => panic!("the row {other} breaks no check"),
        }
        start
            .args(["sweep", "--artifacts"])
            .arg(run.join("artifacts"));
        let output = ended(&mut start);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{row}: {errors}");
        assert!(errors.contains(told), "{row}: {errors}");
        assert!(!run.join("ready").exists(), "{row}");
    }
}

/// A SIGTERM whose line the handler cannot write ends the role with
/// status 101: a lost line would read as no signal, and the cases on an
/// unsignalled controller or member would pass. A directory stands where
/// the controller's record goes. The member's handler is the same
/// function.
#[test]
fn a_role_that_cannot_record_its_sigterm_ends_as_a_failed_case() {
    let case = Case::new("role-signal-record");
    let run = started_run(&case);
    fs::create_dir(run.join("signals")).unwrap();
    let mut lane = probe("bash")
        .arg(&case.lane)
        .args(["hardware-lane", "sweep", "--artifacts"])
        .arg(run.join("artifacts"))
        .env("FAKE_MODE", "linger")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    wait(&run.join("ready"));
    signal(lane.id());
    assert_eq!(reaped(&mut lane).code(), Some(101));
}

/// The cases on an unsignalled member read `member-signals` as absent,
/// and one reads `member-exit` behind the controller's `exit-marker`.
/// The first shows a stop that reached the controller alone only where a
/// SIGTERM to the controller's process group leaves the file, and the
/// second holds only where a released controller waits for its member.
///
/// A lane's text starts here as the leader of a process group. The group
/// takes one SIGTERM, and the controller and its member each record it:
/// the member stands in the controller's group with its handler. The
/// group is then stopped, the run released and the controller alone
/// continued: it sees the release and does not end while its member
/// stands stopped. Once the group is continued, the member ends and the
/// controller behind it. No assertion stands between the stop and the
/// group's continue, so a failed one leaves no process stopped. The run
/// stands under the state's runs, where the case's teardown releases a
/// role that lingers.
///
/// The test waits for every member thread to reach `T` before writing
/// `release`: a running member thread could observe `release` and exit
/// before the test checks the controller.
#[test]
fn the_member_takes_its_groups_sigterm_and_ends_ahead_of_its_controller() {
    use std::os::unix::process::CommandExt;
    let case = Case::new("role-member-group");
    let run = case.dir(1);
    fs::create_dir_all(run.parent().unwrap()).unwrap();
    fs::rename(started_run(&case), &run).unwrap();
    let mut lane = probe("bash")
        .arg(&case.lane)
        .args(["hardware-lane", "sweep", "--artifacts"])
        .arg(run.join("artifacts"))
        .env("FAKE_MODE", "linger")
        .env("FAKE_MEMBER", "1")
        .env("FAKE_EXIT", "7")
        .process_group(0)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let sent = |signal: &str, target: &str| {
        let kill = Command::new("/bin/kill")
            .args([signal, "--", target])
            .status();
        kill.is_ok_and(|status| status.success())
    };
    let (controller, group) = (lane.id().to_string(), format!("-{}", lane.id()));
    wait(&run.join("ready"));
    let member = fs::read_to_string(run.join("member-id")).unwrap();
    let member: u32 = member.parse().unwrap();
    assert!(sent("-TERM", &group));
    wait_for_line(&run.join("signals"));
    wait_for_line(&run.join("member-signals"));
    let stopped = sent("-STOP", &group);
    let order = (|| {
        if !stopped {
            return Err("the group takes no SIGSTOP".to_owned());
        }
        if !within_ten_seconds(|| stands_stopped(member)) {
            let threads = thread_states(member);
            return Err(format!(
                "the member does not stand stopped inside ten seconds: its threads read {threads:?}"
            ));
        }
        fs::write(run.join("release"), "go").map_err(|error| format!("release: {error}"))?;
        if !sent("-CONT", &controller) {
            return Err("the controller takes no SIGCONT".to_owned());
        }
        let mut ended = Ok(None);
        let awaited = within_ten_seconds(|| {
            ended = lane.try_wait();
            !matches!(ended, Ok(None)) || run.join("member-awaited").exists()
        });
        match ended {
            Ok(Some(status)) => Err(format!(
                "the controller ends ahead of its stopped member, with {status}"
            )),
            Err(error) => Err(format!("the controller's state is unread: {error}")),
            Ok(None) if !awaited => Err(
                "the released controller leaves no member-awaited inside ten seconds".to_owned(),
            ),
            Ok(None) if run.join("exit-marker").exists() => {
                Err("the controller leaves its exit marker ahead of its stopped member".to_owned())
            }
            Ok(None) if !stands_stopped(member) => {
                let threads = thread_states(member);
                Err(format!(
                    "the member leaves its stop: its threads read {threads:?}"
                ))
            }
            Ok(None) => Ok(()),
        }
    })();
    let resumed = sent("-CONT", &group);
    assert_eq!(order, Ok(()));
    assert!(resumed);
    assert_eq!(reaped(&mut lane).code(), Some(7));
    assert!(run.join("member-exit").exists());
    let marker = fs::read_to_string(run.join("exit-marker")).unwrap();
    assert_eq!(
        marker,
        "controller released itself behind its member (exit status: 0)"
    );
    assert_eq!(fs::read_to_string(run.join("signals")).unwrap(), "15\n");
    let member = fs::read_to_string(run.join("member-signals")).unwrap();
    assert_eq!(member, "15\n");
}

#[test]
fn one_sigterm_holds_a_live_controller_and_disposition_releases_admission() {
    let case = Case::new("stop");
    let dir = case.dir(1);
    let mut supervisor = Case::options(&case, &[("--grace", Some("1"))])
        .env("FAKE_MODE", "linger")
        .env("FAKE_MEMBER", "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    wait(&dir.join("ready"));
    signal(supervisor.id());
    wait(&dir.join("signals"));
    assert!(supervisor.try_wait().unwrap().is_none());
    signal(supervisor.id());
    let output = supervisor.wait_with_output().unwrap();
    assert_eq!(result(&output, 4)["class"], "held");
    wait_for_line(&dir.join("signals"));
    assert_eq!(fs::read_to_string(dir.join("signals")).unwrap(), "15\n");
    assert!(!dir.join("member-signals").exists());
    wait(&dir.join("member-ready"));
    assert!(!dir.join("exit-marker").exists());
    assert_alive(&dir);
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert!(!case.dir(2).exists());
    assert_eq!(fs::read_to_string(dir.join("signals")).unwrap(), "15\n");
    assert_eq!(case.dispose(" ").status.code(), Some(2));
    result(&case.dispose("contained: operator log /evidence/host"), 0);
    let first = fs::read(dir.join("disposition")).unwrap();
    assert_eq!(
        result(&case.dispose("later evidence"), 0),
        json!({"run": 1, "disposed": true, "recorded": false})
    );
    assert_eq!(fs::read(dir.join("disposition")).unwrap(), first);
    assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
    fs::write(dir.join("release"), "go").unwrap();
    wait(&dir.join("exit-marker"));
    assert!(dir.join("member-exit").exists());
    assert!(!dir.join("member-signals").exists());
    assert_eq!(case.report()["hardware"][0]["disposed"], true);
}

#[test]
fn restart_records_held_and_sends_no_signal() {
    let case = Case::new("restart");
    let dir = case.dir(1);
    let mut supervisor = case
        .command()
        .env("FAKE_MODE", "linger")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    wait(&dir.join("ready"));
    supervisor.kill().unwrap();
    supervisor.wait().unwrap();
    let snapshot = case.report();
    assert_eq!(snapshot["hardware"][0]["class"], "held");
    assert_eq!(snapshot["hardware"][0]["phase"], "started");
    assert!(!dir.join("finished").exists());
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert!(!case.dir(2).exists());
    assert!(!dir.join("signals").exists());
    assert_alive(&dir);
    assert_eq!(case.report()["hardware"][0]["class"], "held");
    fs::write(dir.join("release"), "go").unwrap();
    wait(&dir.join("exit-marker"));
    assert!(!dir.join("signals").exists());
}

#[test]
fn remaining_marker_holds_and_removed_sentinel_completes() {
    let case = Case::new("marker");
    assert_eq!(result(&case.run("marker", 0), 4)["class"], "held");
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert_eq!(
        case.options(&[("--grace", Some("NaN"))])
            .output()
            .unwrap()
            .status
            .code(),
        Some(4)
    );
    assert!(!case.dir(2).exists());
    assert_eq!(case.report()["hardware"][0]["class"], "held");
    let case = Case::new("transient");
    assert_eq!(result(&case.run("transient", 0), 0)["class"], "completed");
    assert_eq!(case.report()["hardware"][0]["class"], "completed");
}

#[test]
fn platform_status_support_and_machine_gate_without_spawn() {
    for (index, supported, machine, status) in [
        (0, false, std::env::consts::ARCH, "runs"),
        (1, true, "foreign", "runs"),
        (2, true, std::env::consts::ARCH, "pending"),
    ] {
        let case = Case::new(&format!("gate-{index}"));
        fs::write(&case.manifest, json!({"platforms": {"local": {"supported": supported, "machine": machine}}, "profiles": {"profile": {"platforms": {"local": status}, "roles": {"owner": {}}}}}).to_string()).unwrap();
        let row = result(&case.run("exit", 0), 1);
        assert_eq!(row["class"], "gated");
        assert!(row["reason"].as_str().unwrap().contains(status));
        assert!(!case.dir(1).join("ready").exists());
        fs::write(&case.manifest, json!({"platforms": {"local": {"supported": true, "machine": std::env::consts::ARCH}}, "profiles": {"profile": {"platforms": {"local": "runs"}, "roles": {"owner": {}}}}}).to_string()).unwrap();
        assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
        assert_eq!(case.report()["hardware"][0]["class"], "gated");
    }
}

#[test]
fn controller_exit_and_signal_are_authoritative() {
    for (code, class, supervisor_code) in [
        (0, "completed", 0),
        (1, "uncredited", 1),
        (2, "rejected", 1),
        (4, "held", 4),
        (5, "interrupted", 1),
        (9, "infrastructure", 1),
    ] {
        let case = Case::new(&format!("exit-{code}"));
        let row = result(&case.run("exit", code), supervisor_code);
        assert_eq!(row["class"], class);
        assert_eq!(row["exit"], code);
        let stored = &case.report()["hardware"][0];
        assert_eq!(stored["phase"], "finished");
        assert_eq!(stored["exit"], code);
        assert_eq!(stored["class"], class);
        if supervisor_code != 4 {
            assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
            assert!(case.dir(2).join("ready").exists());
        }
    }
    let case = Case::new("signal");
    let row = result(&case.run("signal", 0), 4);
    assert_eq!(row["signal"], 10);
    assert_eq!(row["class"], "held");
    let reason = row["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("controller exit=none, signal=10, stopped=false, "),
        "{reason}"
    );
    let stored = &case.report()["hardware"][0];
    assert_eq!(stored["phase"], "finished");
    assert_eq!(stored["signal"], 10);
    assert_eq!(stored["exit"], Value::Null);
    assert_eq!(stored["class"], "held");
}

#[test]
fn a_run_behind_a_held_run_is_refused_with_the_disposition_command() {
    let case = Case::new("held-line");
    let row = result(&case.run("exit", 4), 4);
    let reason = row["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("controller exit=4, signal=none, stopped=false, "),
        "{reason}"
    );
    let refused = case.run("exit", 0);
    assert_eq!(refused.status.code(), Some(4));
    assert!(refused.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&refused.stderr),
        format!(
            "campaign hardware: hardware run 0001 requires evidence-backed disposition: {reason}; \
             record one with `campaign hardware dispose --state DIR --run 1 --evidence TEXT`\n"
        )
    );
    assert!(!case.dir(2).exists());
}

#[test]
fn damaged_run_and_disposition_stay_as_found() {
    let case = Case::new("damage");
    result(&case.run("exit", 0), 0);
    let dir = case.dir(1);
    fs::write(dir.join("finished"), b"damaged evidence").unwrap();
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    result(&case.dispose("contained with receipt"), 0);
    assert_eq!(fs::read(dir.join("finished")).unwrap(), b"damaged evidence");
    result(&case.run("exit", 0), 0);
    assert!(case.dir(2).join("ready").exists());
    fs::write(dir.join("disposition"), b"damaged disposition").unwrap();
    assert_eq!(case.dispose("replacement evidence").status.code(), Some(4));
    assert_eq!(
        fs::read(dir.join("disposition")).unwrap(),
        b"damaged disposition"
    );
    assert_eq!(case.run("exit", 0).status.code(), Some(4));
    assert_eq!(case.report()["hardware"][0]["disposed"], false);
}
