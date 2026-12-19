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
    /// In a process started at a role of the fake controller. Such a
    /// process runs its role case alone; a start whose words select a
    /// further case fails that case here, ahead of its first directory
    /// and its first child process.
    fn held(label: &str, hold: impl FnOnce() -> Hold) -> Self {
        assert!(
            std::env::var_os(controller::ROLE).is_none(),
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
fn wait(path: &Path) {
    let began = Instant::now();
    while !path.exists() {
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "missing {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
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
    let outside = Command::new(std::env::current_exe().unwrap())
        .args(selection)
        .args(["sweep", "--artifacts"])
        .arg(&artifacts)
        .env("FAKE_EXIT", "7")
        .env_remove(controller::ROLE)
        .output()
        .unwrap();
    let lines = String::from_utf8_lossy(&outside.stdout);
    assert!(outside.status.success(), "{lines}");
    assert!(
        lines.contains("test result: ok. 1 passed; 0 failed; 0 ignored;"),
        "{lines}"
    );
    assert_eq!(fs::read_dir(&run).unwrap().count(), 2);
    let started = Command::new("bash")
        .arg(&case.lane)
        .args(["hardware-lane", "sweep", "--artifacts"])
        .arg(&artifacts)
        .env("FAKE_EXIT", "7")
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&started.stderr);
    assert_eq!(started.status.code(), Some(7), "{errors}");
    assert!(started.stdout.is_empty());
    assert!(run.join("ready").exists());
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

/// The stand-in's checks of a start are oracles of every case that
/// reaches a lane. Each row is a start with one check broken, and it ends
/// with the check's status and words and ahead of the controller's
/// `ready` file.
///
/// - Six rows break a check of the role's own start, behind a lane's
///   text. `parent-death` sets the signal on the thread that becomes the
///   role's first thread; a read on the thread the harness starts for
///   the role case would find 0. `file-size` holds that a write past the
///   limit fails the role where SIGXFSZ would end it by a signal, which
///   the supervisor classes as held.
/// - `selection` starts the role with its words in another order, and
///   `case` starts an ordinary case in a role's process. A role's process
///   that ran further cases would start their supervisors, whose lanes
///   start such a process again.
/// - `first-word` starts a lane's text with another first word.
#[test]
fn a_start_that_breaks_a_check_of_the_stand_in_ends_ahead_of_the_controllers_work() {
    for (row, status, told) in [
        ("unrecorded", 101, "the record intent is unread"),
        ("unstarted", 101, "the record started is unread"),
        ("mislabelled", 101, "the record started holds its phase"),
        ("finished", 101, "the run is unfinished"),
        ("parent-death", 101, "no parent-death signal"),
        ("file-size", 101, "File too large"),
        ("selection", 101, "a role's start selects its case alone"),
        ("case", 101, "a process started at a role makes no case"),
        ("first-word", 97, ""),
    ] {
        let case = Case::new(&format!("stand-in-refuses-{row}"));
        let run = started_run(&case);
        let role = |selection: [&str; 4]| {
            let mut role = Command::new(std::env::current_exe().unwrap());
            role.args(selection).env(controller::ROLE, "controller");
            role
        };
        let mut start = Command::new("bash");
        start.arg(&case.lane).arg("hardware-lane");
        match row {
            "unrecorded" => fs::remove_file(run.join("intent")).unwrap(),
            "unstarted" => fs::remove_file(run.join("started")).unwrap(),
            "mislabelled" => {
                let record = json!({"record": {"phase": "intent"}});
                fs::write(run.join("started"), record.to_string()).unwrap();
            }
            "finished" => fs::write(run.join("finished"), "").unwrap(),
            "parent-death" => request_parent_death(&mut start),
            "file-size" => review::limit_file_size(&mut start, 1, 65_536),
            "selection" => {
                start = role(["--nocapture", "--exact", controller::CONTROLLER, "--"]);
            }
            "case" => {
                let ordinary = "additional::sweep_argv_and_environment_are_exact";
                start = role(["--exact", ordinary, "--nocapture", "--"]);
            }
            "first-word" => {
                start = Command::new("bash");
                start.arg(&case.lane);
            }
            other => panic!("the row {other} breaks no check"),
        }
        start
            .args(["sweep", "--artifacts"])
            .arg(run.join("artifacts"));
        let output = start.output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{row}: {errors}");
        assert!(errors.contains(told), "{row}: {errors}");
        assert!(!run.join("ready").exists(), "{row}");
    }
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
    wait(&dir.join("signals"));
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
        let row = result(&case.run("exit", 0), 0);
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
        (1, "uncredited", 0),
        (2, "rejected", 0),
        (4, "held", 4),
        (5, "interrupted", 0),
        (9, "infrastructure", 0),
    ] {
        let case = Case::new(&format!("exit-{code}"));
        let row = result(&case.run("exit", code), supervisor_code);
        assert_eq!(row["class"], class);
        assert_eq!(row["exit"], code);
        let stored = &case.report()["hardware"][0];
        assert_eq!(stored["phase"], "finished");
        assert_eq!(stored["exit"], code);
        assert_eq!(stored["class"], class);
        if supervisor_code == 0 {
            assert_eq!(result(&case.run("exit", 0), 0)["class"], "completed");
            assert!(case.dir(2).join("ready").exists());
        }
    }
    let case = Case::new("signal");
    let row = result(&case.run("signal", 0), 4);
    assert_eq!(row["signal"], 10);
    assert_eq!(row["class"], "held");
    let stored = &case.report()["hardware"][0];
    assert_eq!(stored["phase"], "finished");
    assert_eq!(stored["signal"], 10);
    assert_eq!(stored["exit"], Value::Null);
    assert_eq!(stored["class"], "held");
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
