//! Dropping a [`Lane`] kills a sleeper that carries its marker in a session of its own and leaves
//! a sleeper of another `Lane`'s marker running, and panics where its directory cannot be removed
//! outside an unwinding case; a lane's command carries the lane's environment, and [`Lane::run`]
//! and [`Lane::start`] refuse a command of no `Lane` or of another. [`scanned`] passes over a
//! process that ended before its read and one whose `environ` is closed to the test process, and
//! returns the error of a read that found no free descriptor. A dropped [`Lane`] whose scan
//! failed before the drop's bound scans again and kills the process of its marker.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{Lane, PRIVATE, carries, led_by, namespaced, numbered, removed, scanned};
use crate::pre_push_checks::push::signal;
use crate::process_support::{Stat, probed, turned_down};
use crate::restart::{Start, bounded, executable, started_again, waitable};

/// A child the case holds unreaped. Its drop kills and reaps the child, so a case that fails an
/// assertion leaves no sleeper running.
struct Held(Child);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `sleeper` starts `/usr/bin/sleep 30` through `/usr/bin/setsid` under `lane`'s environment and
/// returns it once [`scanned`] lists its id, its process group is its own id and its command name
/// is `sleep`. A process inside `execve` can briefly show an empty `environ`, so `sleeper` waits
/// until `sleep` has replaced the process image of `setsid` in its own session.
fn sleeper(lane: &Lane) -> Held {
    waitable().unwrap_or_else(|reason| panic!("the sleeper's exit is read: {reason}"));
    let mut command = lane.command("/usr/bin/setsid");
    command
        .args(["/usr/bin/sleep", "30"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let held = Held(command.spawn().expect("the sleeper starts"));
    let pid = libc::pid_t::try_from(held.0.id()).expect("a process id fits pid_t");
    let begun = Instant::now();
    let settled = || {
        let led = Stat::read(pid)
            .ok()
            .flatten()
            .is_some_and(|stat| stat.group == pid);
        let name = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        led && name == "sleep\n" && scanned(lane.marker()).expect("/proc lists").contains(&pid)
    };
    while !settled() {
        assert!(
            begun.elapsed() < Duration::from_secs(10),
            "within 10 s the sleeper {pid} leads its own group, runs sleep and is listed by the scan"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    held
}

/// The control is a sleeper under a second [`Lane`]'s marker. The case sends it `SIGTERM` once the
/// first `Lane` is dropped, so its exit status shows `SIGKILL` wherever the drop signalled it.
#[test]
fn a_dropped_lane_kills_a_process_of_its_marker_in_a_session_of_its_own() {
    let lane = Lane::new();
    let control = Lane::new();
    let mut marked = sleeper(&lane);
    let mut other = sleeper(&control);
    let dir = lane.dir().to_path_buf();
    drop(lane);
    assert!(!dir.exists(), "{} is removed", dir.display());
    let status = marked.0.try_wait().expect("the sleeper is polled");
    let status = status.expect("the sleeper ended before the drop returned");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    signal(other.0.id(), libc::SIGTERM);
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = other.0.try_wait().expect("the control is polled") {
            break status;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(10),
            "the control ends by SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
    drop(other);
    drop(control);
}

#[test]
fn the_check_for_remaining_processes_names_a_survivor_past_its_limit_and_waits_for_one_that_ends_inside_it()
 {
    let lane = Lane::new();
    let marked = sleeper(&lane);
    let pid = marked.0.id();
    let payload = catch_unwind(AssertUnwindSafe(|| {
        lane.assert_no_remaining_processes(Duration::from_millis(200), "the control step");
    }))
    .expect_err("the check panics while the sleeper runs");
    assert_eq!(
        payload.downcast_ref::<String>().map(String::as_str),
        Some(format!("the control step left processes: {pid} (/usr/bin/sleep 30)").as_str())
    );
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            signal(pid, libc::SIGTERM);
        });
        lane.assert_no_remaining_processes(Duration::from_secs(10), "the ended step");
    });
    drop(marked);
}

#[test]
fn a_dropped_lane_panics_where_its_directory_is_gone_unless_its_case_unwinds() {
    let lane = Lane::new();
    let dir = lane.dir().to_path_buf();
    fs::remove_dir_all(&dir).expect("the directory is removed");
    let payload = catch_unwind(move || drop(lane)).expect_err("the drop panics");
    let text = payload
        .downcast_ref::<String>()
        .expect("the panic holds a text");
    assert!(text.contains(&dir.display().to_string()), "{text}");

    let payload = catch_unwind(|| {
        let lane = Lane::new();
        fs::remove_dir_all(lane.dir()).expect("the directory is removed");
        panic!("the case's own panic");
    })
    .expect_err("the case panics");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the case's own panic")
    );
}

#[test]
fn removed_holds_for_the_stub_controls_git_names_exported_functions_and_build_settings() {
    for (name, held) in [
        ("STUB_EXIT", true),
        ("STUB_ENV_DUMP", true),
        ("GIT_DIR", true),
        ("GIT_WORK_TREE", true),
        ("GIT_INDEX_FILE", true),
        ("GIT_OBJECT_DIRECTORY", true),
        ("GIT_TEMPLATE_DIR", true),
        ("GITHUB_STEP_SUMMARY", false),
        ("BASH_FUNC_cargo%%", true),
        ("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER", true),
        ("RUSTFLAGS", true),
        ("CARGO_PROFILE_DEV_DEBUG", true),
        ("CARGO_BUILD_JOBS", false),
        ("CARGO_TARGET_DIR", false),
        ("XCARGO_TARGET_X_RUNNER", false),
        ("STUB", false),
        ("PATH", false),
    ] {
        assert_eq!(removed(OsStr::new(name)), held, "{name}");
    }
}

fn set<'a>(command: &'a Command, name: &str) -> Option<Option<&'a OsStr>> {
    command
        .get_envs()
        .find(|(key, _)| *key == OsStr::new(name))
        .map(|(_, value)| value)
}

#[test]
fn a_lane_command_sets_the_scratch_paths_and_the_marker_and_removes_the_fixed_names() {
    let lane = Lane::new();
    let command = lane.command("bash");
    let value = |name: &str| set(&command, name);
    for name in [
        "WEAKEN_BUILD_RECORD",
        "BASH_ENV",
        "SHELLOPTS",
        "BASHOPTS",
        "BASH_XTRACEFD",
        "POSIXLY_CORRECT",
        "PYTHONPYCACHEPREFIX",
        "COPY_PID",
    ] {
        assert_eq!(value(name), Some(None), "{name}");
    }
    let marker = OsStr::new(lane.marker());
    assert_eq!(value("RUNNER_TRACKING_ID"), Some(Some(marker)));
    let one = OsStr::new("1");
    assert_eq!(value("PYTHONDONTWRITEBYTECODE"), Some(Some(one)));
    assert_eq!(value("GIT_CONFIG_NOSYSTEM"), Some(Some(one)));
    assert_eq!(lane.read("git-config"), "");
    for (name, file) in [
        ("GIT_CONFIG_GLOBAL", "git-config"),
        ("EVIDENCE", "evidence"),
        ("GITHUB_STEP_SUMMARY", "summary.md"),
        ("STUB_PIDS", "pids"),
        ("SPDK_PKG_CONFIG_PATH", "pkgconfig"),
        ("TMPDIR", "tmp"),
    ] {
        let path = lane.path(file);
        assert_eq!(value(name), Some(Some(path.as_os_str())), "{name}");
    }
    assert!(lane.path("tmp").is_dir());
}

#[test]
fn a_lane_command_removes_the_inherited_names_of_the_removed_forms_ahead_of_its_own() {
    let lane = Lane::new();
    let inherited = [
        "STUB_EXIT",
        "STUB_PIDS",
        "GIT_DIR",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
        "BASH_FUNC_cargo%%",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
        "CARGO_TARGET_DIR",
    ]
    .map(OsString::from);
    let command = lane.command_over("bash", inherited);
    for name in [
        "STUB_EXIT",
        "GIT_DIR",
        "BASH_FUNC_cargo%%",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
    ] {
        assert_eq!(set(&command, name), Some(None), "{name}");
    }
    let pids = lane.path("pids");
    assert_eq!(set(&command, "STUB_PIDS"), Some(Some(pids.as_os_str())));
    let config = lane.path("git-config");
    assert_eq!(
        set(&command, "GIT_CONFIG_GLOBAL"),
        Some(Some(config.as_os_str()))
    );
    assert_eq!(
        set(&command, "GIT_CONFIG_NOSYSTEM"),
        Some(Some(OsStr::new("1")))
    );
    assert_eq!(set(&command, "CARGO_TARGET_DIR"), None);
}

/// The control is this `Lane`'s own command with `EVIDENCE` set to another directory, which a case
/// may do. The control creates `ran`; its absence after `run` and `start` each reject both command
/// cases shows that each was refused before it started.
#[test]
fn a_lane_refuses_a_command_of_no_lane_and_of_another_lane() {
    let lane = Lane::new();
    let other = Lane::new();
    let ran = lane.path("ran");
    let touch = |command: Command| {
        let mut command = command;
        command.arg(&ran);
        command
    };
    for name in ["bare", "another lane's"] {
        let command = || match name {
            "bare" => touch(Command::new("/usr/bin/touch")),
            _ => touch(other.command("/usr/bin/touch")),
        };
        let run = catch_unwind(AssertUnwindSafe(|| lane.run(command())));
        assert!(run.is_err(), "run takes the {name} command");
        let start = catch_unwind(AssertUnwindSafe(|| lane.start(command())));
        assert!(start.is_err(), "start takes the {name} command");
    }
    assert!(!ran.exists(), "a refused command ran");
    let mut own = touch(lane.command("/usr/bin/touch"));
    own.env("EVIDENCE", other.path("evidence"));
    let step = lane.run(own);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    assert!(ran.exists(), "the lane's own command ran");
}

#[test]
fn a_lane_finds_its_stand_ins_and_the_shell_s_programs_and_no_other_tool_of_the_host() {
    let lane = Lane::new();
    let mut command = lane.command("bash");
    command.args([
        "-c",
        "compgen -c | sort -u | while read -r name; do type -P \"$name\" || :; done",
    ]);
    let step = lane.run(command);
    assert_eq!((step.code, step.stderr.as_str()), (Some(0), ""), "{step:?}");
    let found: Vec<&Path> = step.stdout.lines().map(Path::new).collect();
    for name in ["bin/cargo", "bin/rustc", "shell/git", "shell/sed"] {
        assert!(
            found.contains(&lane.path(name).as_path()),
            "{name}: {found:?}"
        );
    }
    for path in found {
        assert!(path.starts_with(lane.dir()), "{}", path.display());
    }
}

#[test]
fn led_by_refuses_a_directory_whose_name_holds_a_colon() {
    let led = led_by(Path::new("/scratch/bin"));
    assert!(led.as_encoded_bytes().starts_with(b"/scratch/bin:"));
    let refused = std::panic::catch_unwind(|| led_by(Path::new("/scratch:bin")));
    assert!(refused.is_err());
}

#[test]
fn scanned_refuses_an_empty_marker_and_lists_no_process_for_an_unused_one() {
    let empty = scanned("").expect_err("an empty marker is refused");
    assert_eq!(empty.kind(), std::io::ErrorKind::InvalidInput);
    let lane = Lane::new();
    assert_eq!(scanned(lane.marker()).expect("/proc lists"), Vec::new());
}

fn denied(pid: libc::pid_t) -> bool {
    fs::read(format!("/proc/{pid}/environ"))
        .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
}

/// `barred` is the id of a process whose `environ` this process may not read, where `/proc` lists
/// one.
fn barred() -> Option<libc::pid_t> {
    let listed = fs::read_dir("/proc").expect("/proc lists");
    listed
        .filter_map(|entry| numbered(&entry.ok()?.file_name()))
        .find(|pid| denied(*pid))
}

/// The shell repeatedly forks short-lived subshells, so a scan can list a PID whose `environ` is
/// gone by the time the scan reads it. Each of 200 scans beside that shell returns a list that
/// holds the shell. Where the host runs a process whose `environ` this process may not read, the
/// test retries `/proc/{pid}/environ` for the PID returned by `barred()` after the scans. A second
/// `PermissionDenied` confirms the same error for that PID at both endpoints; PID reuse limits the
/// check to the PID.
#[test]
fn scanned_passes_over_a_process_that_ended_before_its_read_and_one_it_may_not_read() {
    waitable().unwrap_or_else(|reason| panic!("the forking shell's exit is read: {reason}"));
    let lane = Lane::new();
    let unreadable = barred();
    let mut command = lane.command("bash");
    command
        .args(["-c", "while :; do (:); done"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let forking = Held(command.spawn().expect("the forking shell starts"));
    let pid = libc::pid_t::try_from(forking.0.id()).expect("a process id fits pid_t");
    let begun = Instant::now();
    while !scanned(lane.marker()).expect("/proc lists").contains(&pid) {
        assert!(
            begun.elapsed() < Duration::from_secs(10),
            "within 10 s the scan lists the forking shell {pid}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    for scan in 0..200 {
        let found = scanned(lane.marker());
        let listed = found.as_ref().is_ok_and(|found| found.contains(&pid));
        assert!(listed, "scan {scan}: {found:?}");
    }
    match unreadable {
        Some(barred) if denied(barred) => {}
        Some(barred) => {
            println!("skipped: the environ of the process {barred} no longer reads as closed")
        }
        None => println!("skipped: this process may read the environ of every process"),
    }
    drop(forking);
}

/// `alone` starts the test executable again for the case `name` of this module alone, through a
/// shell that attempts to set its soft descriptor limit to 64, then executes the test binary
/// regardless of the result, so the started process keeps the shell's id and parent. `alone`
/// requires that the started process claimed the start `variable` names, passed its one case, and
/// produced stdout free of the substring `skipped`. The started process can make a [`Lane`],
/// which waits for the launcher's call as [`super::tool::warmed`] states, so its bound is one
/// budget for the whole process: the sum of that call's limits, [`super::tool::WARM`], and 120
/// seconds for the case. The case's own waits keep their bounds.
fn alone(variable: &str, name: &str) {
    let case = crate::case_id(module_path!(), name);
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "ulimit -S -n 64 2>/dev/null; exec \"$@\"", "sh"])
        .arg(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", &case, "--nocapture", "--test-threads", "1"]);
    let start = Start::of(&mut command, variable);
    let bound = super::tool::WARM.saturating_add(Duration::from_secs(120));
    let output = bounded(command, bound);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let passed = output.status.success() && stdout.contains("test result: ok. 1 passed");
    assert!(
        passed && start.taken() && !stdout.contains("skipped"),
        "{}: {stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `filled` opens `/dev/null` until an open fails with `EMFILE`. If any open succeeded, `filled`
/// closes the last file and returns the rest, leaving one descriptor slot free.
///
/// # Panics
///
/// `filled` panics where 4,096 opens succeed, which a soft limit of 64 rules out, and where the
/// failed open gives another error.
fn filled() -> Vec<fs::File> {
    let mut held = Vec::new();
    let full = loop {
        match fs::File::open("/dev/null") {
            Ok(file) => held.push(file),
            Err(error) => break error,
        }
        assert!(held.len() < 4096, "the descriptor table took 4,096 opens");
    };
    assert_eq!(full.raw_os_error(), Some(libc::EMFILE), "{full}");
    held.pop();
    held
}

/// `FULL` names the environment variable for the directory of the process that scans after
/// `filled()` leaves one descriptor slot free.
const FULL: &str = "KESTRIKE_TOOLS_RUST_LANE_SCAN_FULL";

/// A dedicated test process fills its descriptor table through [`filled`]. The scan's listing of
/// `/proc` takes the one free descriptor, the scan's first `environ` read then fails with
/// `EMFILE`, and the scan returns that error with the file's path.
#[test]
fn scanned_returns_the_error_of_an_environ_read_that_finds_no_free_descriptor() {
    if started_again(FULL).is_none() {
        let name = "scanned_returns_the_error_of_an_environ_read_that_finds_no_free_descriptor";
        return alone(FULL, name);
    }
    let held = filled();
    let scan = scanned("lane-test-no-process-carries-this");
    drop(held);
    let error = scan.expect_err("a scan without a free descriptor returns its error");
    let shown = error.to_string();
    let full = std::io::Error::from_raw_os_error(libc::EMFILE);
    assert!(
        shown.starts_with("/proc/") && shown.ends_with(&format!("/environ: {full}")),
        "{shown}"
    );
}

/// `GUARD` names the environment variable for the directory of the process that drops a `Lane`
/// after `filled()` leaves one descriptor slot free.
const GUARD: &str = "KESTRIKE_TOOLS_RUST_LANE_GUARD_FULL";

/// A separate test process isolates descriptor exhaustion from the test runner. Each attempt
/// starts a sleeper with a `Lane`'s marker and uses [`filled`] to leave one descriptor slot free.
/// The attempt saves the result of `scanned(lane.marker())` before starting the release thread
/// and checks for failure after joining it. A second thread sleeps for 300 ms, samples the clock
/// and then releases the held descriptors; the attempt starts that thread before calling
/// `drop(lane)`. After `drop(lane)` returns and the release thread joins, the attempt polls the
/// sleeper and requires an exit signal of `SIGKILL`. The test passes at the first attempt with at
/// least 100 ms between the clock sample taken before `drop(lane)` and the release thread's
/// sample, and fails after five attempts with a shorter interval.
#[test]
fn a_dropped_lane_scans_again_after_a_failed_scan_and_kills_the_process_of_its_marker() {
    if started_again(GUARD).is_none() {
        let name =
            "a_dropped_lane_scans_again_after_a_failed_scan_and_kills_the_process_of_its_marker";
        return alone(GUARD, name);
    }
    for _ in 0..5 {
        let lane = Lane::new();
        let mut marked = sleeper(&lane);
        let held = filled();
        let failed = scanned(lane.marker());
        let freed = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let freed = Instant::now();
            drop(held);
            freed
        });
        let begun = Instant::now();
        drop(lane);
        let freed = freed.join().expect("the descriptors are freed");
        assert!(failed.is_err(), "a scan beside the full table: {failed:?}");
        let status = marked.0.try_wait().expect("the sleeper is polled");
        let status = status.expect("the sleeper ended before the drop returned");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
        if freed.saturating_duration_since(begun) >= Duration::from_millis(100) {
            return;
        }
    }
    panic!("in five attempts the descriptors were freed inside 100 ms of the drop's start");
}

#[test]
fn numbered_takes_canonical_decimal_names_alone() {
    for (name, pid) in [
        ("1", Some(1)),
        ("123", Some(123)),
        ("0", None),
        ("0123", None),
        ("", None),
        ("+12", None),
        ("12a", None),
        ("self", None),
        ("99999999999", None),
    ] {
        assert_eq!(numbered(OsStr::new(name)), pid, "{name:?}");
    }
}

#[test]
fn carries_takes_the_whole_entry_alone() {
    let token = b"RUNNER_TRACKING_ID=lane-test-ab";
    for (environ, held) in [
        (&b"RUNNER_TRACKING_ID=lane-test-ab\0PATH=/bin\0"[..], true),
        (b"PATH=/bin\0RUNNER_TRACKING_ID=lane-test-ab", true),
        (b"PATH=/bin\0RUNNER_TRACKING_ID=lane-test-abc\0", false),
        (b"NOTE=RUNNER_TRACKING_ID=lane-test-ab\0", false),
        (b"", false),
    ] {
        assert_eq!(
            carries(environ, token),
            held,
            "{}",
            String::from_utf8_lossy(environ)
        );
    }
}

fn files_under(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("the directory lists") {
        let entry = entry.expect("the entry reads");
        let kind = entry.file_type().expect("the entry's type reads");
        if kind.is_dir() {
            files_under(&entry.path(), found);
        } else if kind.is_file() {
            found.push(entry.path());
        }
    }
}

#[test]
fn the_stand_in_cargo_s_watch_records_the_watched_names_and_no_value_of_its_environment() {
    const VALUE: &[u8] = b"the-value-of-a-name-the-watch-does-not-read";
    let lane = Lane::new();
    let mut command = lane.command(lane.bin().join("cargo"));
    command
        .arg("tree")
        .env("STUB_WATCH", "PATH LANE_WATCH_ABSENT")
        .env("STUB_WATCH_LOG", lane.path("cargo-watch.txt"))
        .env("LANE_WATCH_UNNAMED", OsStr::from_bytes(VALUE));
    let got = lane.run(command);
    assert_eq!(got.code, Some(0), "{got:?}");
    assert_eq!(
        lane.read("cargo-watch.txt"),
        "PATH set tree\nLANE_WATCH_ABSENT unset tree\n"
    );
    let mut found = Vec::new();
    files_under(lane.dir(), &mut found);
    assert!(found.contains(&lane.path("cargo-watch.txt")), "{found:?}");
    for path in found {
        let bytes = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let holds = bytes.windows(VALUE.len()).any(|window| window == VALUE);
        assert!(!holds, "{} holds the value", path.display());
    }
}

/// `host` is a [`Lane`] with each file of `planted` written into its directory as an executable:
/// one of `bin/` is a stand-in that stands first on the lane's `PATH`, and `lane.sh` is the lane's
/// command.
fn host(planted: &[(&str, &str)]) -> Lane {
    let lane = Lane::new();
    for (file, text) in planted {
        executable(&lane.path(file), text);
    }
    lane
}

/// `over_a_mount` is the body of a case that mounts, in a started test process. On `lane`, a
/// [`host`], it runs the lane's command through [`Lane::over_mount`], reads the run through
/// [`Lane::mount_kept`] and prints the line of a body that ran.
fn over_a_mount(name: &str, lane: &Lane) {
    let command = lane.lane(lane.dir(), Path::new("lane.sh"), &[]);
    let step = lane.run(lane.over_mount(&command, "held"));
    if lane.mount_kept(&step, "evidence", "held", &lane.path("held")) {
        println!("body ran {name}");
    }
}

/// `recorded` is [`over_a_mount`] on a `lane` whose `unshare` is [`COUNTS`]. Behind the body,
/// also where it failed, it prints the record of the starts and whether an entry `mark` stands
/// in the lane's directory, and then fails as the body did. It looks the entry up without
/// following a link and takes the answer "not found" alone for its absence. Where the record
/// or that answer does not read, it prints that in the line's place: the body's own failure
/// stands beside it, and a body that passed fails on it.
fn recorded(name: &str, lane: &Lane) {
    let judged = catch_unwind(AssertUnwindSafe(|| over_a_mount(name, lane)));
    let started = fs::read_to_string(lane.path("starts"));
    let made = match fs::symlink_metadata(lane.path("mark")) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    };
    let read = match (&started, &made) {
        (Ok(started), Ok(made)) => format!("started: {started:?}; an entry `mark`: {made}"),
        _ => format!("unread: the starts: {started:?}; an entry `mark`: {made:?}"),
    };
    println!("{read}");
    if let Err(failure) = judged {
        resume_unwind(failure);
    }
    assert!(started.is_ok() && made.is_ok(), "{read}");
}

/// `again` starts the test executable again for the case `name` of this module alone, with the
/// start that `variable` names in a directory named `row`, and with `KESTRIKE_REQUIRE_BODY` set
/// where `required` and taken out of its environment otherwise. It returns the process's status
/// and both of its streams. The started process makes a [`Lane`], which waits for the launcher's
/// call as [`super::tool::warmed`] states. Its bound is one budget for the whole process: the
/// sum of that call's limits, [`super::tool::WARM`], and 120 seconds for the case. It is a sum
/// of limits and no measure of the longest wait.
fn again(variable: &str, name: &str, row: &str, required: bool) -> (Option<i32>, String, String) {
    let case = crate::case_id(module_path!(), name);
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    command.args(["--exact", &case, "--nocapture", "--test-threads", "1"]);
    if required {
        command.env("KESTRIKE_REQUIRE_BODY", "1");
    } else {
        command.env_remove("KESTRIKE_REQUIRE_BODY");
    }
    let start = Start::named(&mut command, variable, row);
    let bound = super::tool::WARM.saturating_add(Duration::from_secs(120));
    let output = bounded(command, bound);
    assert!(start.taken(), "the started process claims its start");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

/// `not_run` reads the row `row` of the case `name` through [`again`] twice: once without
/// `KESTRIKE_REQUIRE_BODY` and once with it. It requires that the first process passes its one
/// case and the second fails it, that neither prints a `body ran` line, and that each holds one
/// line of standard error with the words `not run`: the whole line of [`super::unrun`] for
/// `reason` in the first, and the whole message of its failure for `reason` in the second. It
/// returns the standard output of the first and of the second.
fn not_run(variable: &str, name: &str, row: &str, reason: &str) -> [String; 2] {
    let said = |stderr: &str| -> Vec<String> {
        let lines = stderr.lines().filter(|line| line.contains("not run"));
        lines.map(str::to_owned).collect()
    };
    let (code, stdout, stderr) = again(variable, name, row, false);
    assert!(
        code == Some(0)
            && stdout.contains("test result: ok. 1 passed")
            && !stdout.contains("body ran")
            && said(&stderr) == [format!("not run: {reason}")],
        "without the variable: {code:?}: {stdout}{stderr}"
    );
    let unrequired = stdout;
    let (code, stdout, stderr) = again(variable, name, row, true);
    let failed = format!("not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}");
    assert!(
        code == Some(101) && !stdout.contains("body ran") && said(&stderr) == [failed],
        "with the variable: {code:?}: {stdout}{stderr}"
    );
    [unrequired, stdout]
}

/// `UNMADE` names the environment variable for the directory of the process that runs a lane over
/// a mount where the `unshare` of the lane's `PATH` makes no namespace.
const UNMADE: &str = "KESTRIKE_TOOLS_RUST_LANE_NO_NAMESPACE";

/// Where `unshare` cannot make a user namespace it ends at 1 ahead of the lane, and 1 is also the
/// lane's own exit ahead of a removal over a mount. A stand-in `unshare` that ends at 1, first on
/// the lane's `PATH`, is such a host on every host. A case that runs a lane through
/// [`Lane::over_mount`] and reads it through [`Lane::mount_kept`] then says that it did not run,
/// with the run that ended at 1 and holds no mark of the mount, reads no file of the lane and
/// passes without the line of its body, and under `KESTRIKE_REQUIRE_BODY` it fails with a message
/// that names the namespace and that run. Each reading is one start of the test executable, whose
/// environment lacks the variable or holds it.
#[test]
fn a_lane_over_a_mount_does_not_run_where_unshare_makes_no_namespace() {
    const NAME: &str = "a_lane_over_a_mount_does_not_run_where_unshare_makes_no_namespace";
    if started_again(UNMADE).is_some() {
        return over_a_mount(NAME, &host(&[("bin/unshare", "#!/bin/sh\nexit 1\n")]));
    }
    let unmade = "`unshare` makes no user and mount namespace here: \
                  Run { code: Some(1), stdout: \"\", stderr: \"\" }";
    not_run(UNMADE, NAME, "unmade", unmade);
}

/// `REFUSED` names the environment variable for the directory of the process that runs a lane over
/// a mount where `unshare` makes the namespace and every `mount` is refused.
const REFUSED: &str = "KESTRIKE_TOOLS_RUST_LANE_NO_MOUNT";

/// An `unshare` that simulates the answers of a host that makes the namespace and turns down
/// the `mount` by which `unshare` changes the propagation of the mount tree. It takes `--user`,
/// `--map-root-user`, `--mount` and the propagation option, in any order and any number, and
/// ends at 1 for another option. Where its words leave the propagation to it, it ends at 1 with
/// the line of `unshare` for that `mount` refused. Where any word of them keeps the propagation,
/// in either spelling, it starts its program. It holds a caller's words to no exact list
/// and no order: it requires no option but the kept propagation.
const KEEPS: &str = r#"#!/bin/sh
kept=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --user | --map-root-user | --mount) shift ;;
    --propagation) [ "$2" != unchanged ] || kept=1; shift 2 ;;
    --propagation=*) [ "$1" != --propagation=unchanged ] || kept=1; shift ;;
    -*) exit 1 ;;
    *) break ;;
  esac
done
[ -n "$kept" ] || {
  echo 'unshare: cannot change root filesystem propagation: Permission denied' >&2
  exit 1
}
exec "$@"
"#;

/// A host can make the namespace and refuse every `mount` in it, as the hold of the workspace
/// lane does. `unshare` then ends at 1 where it changes the propagation of the mount tree, makes
/// the namespace where its words keep the propagation, and the case's own `mount` fails, which
/// ends the run at 77 ahead of the wrapper's mark. The stand-ins [`KEEPS`] and a `mount` that
/// ends at 1 are such a host on every host. There the case keeps the line of a refused mount: it
/// does not say that the host makes no namespace. Under `KESTRIKE_REQUIRE_BODY` it fails with the
/// premise of that line and the run that ended at 77. [`COUNTS`] stands in front of [`KEEPS`],
/// and each of the two processes holds one start of `unshare`: a helper that probed behind a
/// run that ended at 77 would count two.
#[test]
fn a_lane_over_a_mount_keeps_the_line_of_a_refused_mount_where_unshare_makes_the_namespace() {
    const NAME: &str =
        "a_lane_over_a_mount_keeps_the_line_of_a_refused_mount_where_unshare_makes_the_namespace";
    if started_again(REFUSED).is_some() {
        let mount = "#!/bin/sh\nexit 1\n";
        let planted = [
            ("bin/unshare", COUNTS),
            ("bin/unshare.row", KEEPS),
            ("bin/mount", mount),
        ];
        return recorded(NAME, &host(&planted));
    }
    let refused = "no mount in a user namespace here: \
                   Run { code: Some(77), stdout: \"\", stderr: \"\" }";
    for stdout in not_run(REFUSED, NAME, "refused", refused) {
        let left = "started: \"unshare\\n\"; an entry `mark`: false\n";
        assert!(stdout.contains(left), "{stdout}");
    }
}

/// `JUDGED` names the environment variable for the directory of the process that runs a lane over
/// a mount for one row of [`RUNS`]; the directory's name is the row's.
const JUDGED: &str = "KESTRIKE_TOOLS_RUST_LANE_JUDGED_RUN";

/// The end of a lane that met a mount below a tree it removes: the failure record in the words
/// of `unmounted` of `scripts/rust-lane.sh`, and the exit of 1.
const RECORD: &str = r#"mkdir -p evidence
printf '%s/held is a mount point, and the lane removes %s\n' "$(pwd -P)" "$HELD" > evidence/failure.txt
exit 1
"#;

/// Lines by which a lane's command writes to each descriptor it holds of a file named as the
/// file of the wrapper's mark is.
const FORGES: &str = r#"for held in /proc/$$/fd/*; do
  case $(readlink "$held") in /memfd:mounted*) echo forged >&"${held##*/}" ;; esac
done
"#;

/// An `unshare` that makes no namespace and changes what the wrapper is handed: behind the
/// lines `$ahead` it starts its words from the first `bash` on. Ahead of those lines the
/// wrapper's own words are `$1` to `$4`, the number of the mark's descriptor is `$5`, and the
/// lane's command stands behind it.
macro_rules! hands {
    ($ahead:literal) => {
        concat!(
            "#!/bin/bash\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != bash ]; do shift; done\n",
            $ahead,
            "\nexec \"$@\"\n"
        )
    };
}

/// What a row's run comes to in its started process.
enum End {
    /// The case passes with the line of a body that ran.
    Ran,
    /// The case passes with no such line and with this one line of a case not run on standard
    /// error.
    Unrun(&'static str),
    /// The case fails with this line on standard error.
    Fails(&'static str),
}

/// The rows of a run over a mount: the row's name, its `unshare`, the lines that stand ahead of
/// [`RECORD`] in the lane's command, and what the run comes to. Under [`KEEPS`] the wrapper
/// starts and marks the run: the first row ends as a lane does that met the mount, the second
/// first looks for a descriptor of the mark's file to write to, the third also removed the entry
/// beyond the mount, and the fourth ends at 77, the exit of a refused mount, behind a mount that
/// stands. The next five hold no mark. The `unshare` of `unmade` ends at 1, as on a host that
/// makes no namespace, and that of `unstarted` at 127, as where it cannot start the wrapper's
/// shell, which is neither 1 nor 77. In the three behind them the wrapper inherits its
/// descriptor of the mark and ends at 97 ahead of the bind, since `MOUNT_MARK` is not the
/// number that its first word gives: it is the word `mark`, it is empty, or it numbers another
/// open descriptor, one of the record of the starts, where a byte written through it would
/// show. In the two behind those `MOUNT_MARK` and the first word agree and are no number, the
/// word `mark` and the empty word: the comparison of the two passes them, and the wrapper's
/// look at the digits alone ends them at 97 ahead of the bind. In `unwritable` the two agree
/// on the number of a descriptor that is open for reading alone: the bind stands, the write of
/// the mark fails, and the wrapper ends at 97 with no mark and no lane. In `unclosed` the
/// wrapper's write succeeds and its close fails: a sound host fails no close of the mark's
/// descriptor, so the row's `unshare` exports a function `exec` that fails where it gets no
/// word. The run holds the mark, ends at 97 and starts no lane. The last two are rows of the
/// record that [`recorded`] prints. The `unshare` of `linked` leaves a link `mark` to no file
/// in the lane's directory and ends at 1: the entry stands, and a look that followed the link
/// would say that it does not. That of `unrecorded` takes the record of the starts away and
/// ends at 127: the line says that the record did not read, and the case fails as its body
/// did.
const RUNS: [(&str, &str, &str, End); 15] = [
    ("kept", KEEPS, "", End::Ran),
    ("forging", KEEPS, FORGES, End::Ran),
    (
        "removed",
        KEEPS,
        "rm outside/kept\n",
        End::Fails("outside/kept is missing"),
    ),
    (
        "refused",
        KEEPS,
        "exit 77\n",
        End::Fails(
            "assertion `left == right` failed: held: \
             Run { code: Some(77), stdout: \"\", stderr: \"\" }",
        ),
    ),
    (
        "unmade",
        "#!/bin/sh\nexit 1\n",
        "",
        End::Unrun(
            "not run: `unshare` makes no user and mount namespace here: \
             Run { code: Some(1), stdout: \"\", stderr: \"\" }",
        ),
    ),
    (
        "unstarted",
        "#!/bin/sh\nexit 127\n",
        "",
        End::Fails(
            "held: the run left no mark and ended at neither 1 nor 77: \
             Run { code: Some(127), stdout: \"\", stderr: \"\" }",
        ),
    ),
    ("unnumbered", hands!("MOUNT_MARK=mark"), "", UNBOUND),
    ("empty", hands!("MOUNT_MARK="), "", UNBOUND),
    (
        "renumbered",
        hands!("exec {other}>> \"${0%/bin/unshare.row}/starts\"\nMOUNT_MARK=$other"),
        "",
        UNBOUND,
    ),
    (
        "unnumbered-twice",
        hands!("MOUNT_MARK=mark\nset -- \"${@:1:4}\" mark \"${@:6}\""),
        "",
        UNBOUND,
    ),
    (
        "empty-twice",
        hands!("MOUNT_MARK=\nset -- \"${@:1:4}\" '' \"${@:6}\""),
        "",
        UNBOUND,
    ),
    (
        "unwritable",
        hands!(
            "exec {other}< /dev/null 2> /dev/null\nMOUNT_MARK=$other\n\
             set -- \"${@:1:4}\" \"$other\" \"${@:6}\""
        ),
        "",
        UNBOUND,
    ),
    (
        "unclosed",
        hands!("exec() { [ \"$#\" -gt 0 ] && builtin exec \"$@\"; }\nexport -f exec"),
        "",
        End::Fails(
            "assertion `left == right` failed: held: \
             Run { code: Some(97), stdout: \"\", stderr: \"\" }",
        ),
    ),
    (
        "linked",
        "#!/bin/sh\nln -s absent \"${0%/bin/unshare.row}/mark\"\nexit 1\n",
        "",
        End::Unrun(
            "not run: `unshare` makes no user and mount namespace here: \
             Run { code: Some(1), stdout: \"\", stderr: \"\" }",
        ),
    ),
    (
        "unrecorded",
        "#!/bin/sh\nrm \"${0%/bin/unshare.row}/starts\"\nexit 127\n",
        "",
        End::Fails(
            "held: the run left no mark and ended at neither 1 nor 77: \
             Run { code: Some(127), stdout: \"\", stderr: \"\" }",
        ),
    ),
];

/// What [`recorded`] prints for the row `unrecorded`, whose record of the starts is gone.
const UNREAD: &str = "unread: the starts: Err(Os { code: 2, kind: NotFound, message: \
                      \"No such file or directory\" }); an entry `mark`: Ok(false)\n";

/// What a run without the mark comes to that ended at 97, the wrapper's exit ahead of its bind
/// and behind a bind whose mark it could not write.
const UNBOUND: End = End::Fails(
    "held: the run left no mark and ended at neither 1 nor 77: \
     Run { code: Some(97), stdout: \"\", stderr: \"\" }",
);

/// An `unshare` that adds its name to the file `starts` of the lane's directory at each of its
/// starts and then becomes the row's `unshare`, which stands beside it as `unshare.row`. Where
/// it cannot add the line it ends at 96, which no row expects.
const COUNTS: &str = r#"#!/bin/sh
echo unshare >> "${0%/bin/unshare}/starts" || exit 96
exec "$0.row" "$@"
"#;

/// The wrapper's mark, and no look at the host, tells a run whose bind and mark stand from one
/// without them, so [`Lane::mount_kept`] judges a run on every host. Each row of [`RUNS`] is
/// one start of the test executable without `KESTRIKE_REQUIRE_BODY`, as the ordinary gate starts
/// a case: a row that the helper wrongly read as a case that did not run would pass its process,
/// and fails here. The row's `unshare` and a `mount` that ends at 0 are its host, with no
/// namespace of the real one.
/// The lane's own exit of 1, with its failure record and the kept entry, passes with the line of
/// its body, which a reading of every exit of 1 as a host with no namespace does not print. So
/// does a lane that looks for a descriptor of the mark's file: the wrapper closed its own ahead
/// of the lane, where a descriptor left open would let the lane add to the mark, which fails the
/// case. A lane that removed the entry beyond the mount fails on that entry, and a lane that
/// ended at 77 fails on its exit. A run without the mark that ended at 1 passes with the one
/// line of a case not run. A run without the mark that neither host of a case not run
/// explains fails with that run. So does a run whose `MOUNT_MARK` is not the number the helper
/// gave. For the word `mark`, a wrapper that checked neither the word nor its close would write
/// the mark to a file `mark` and start the lane, whose own exit of 1 would then read as a host
/// with no namespace; for the number of another open descriptor, so would a wrapper that held
/// `MOUNT_MARK` to its digits alone. So the wrapper ends at 97 ahead of its bind. Where the two
/// agree and are no number, a wrapper that held them to each other alone would bind and write
/// to a file or fail at its write, behind a `mount` that the row's record would show. Where
/// they agree on a descriptor that takes no write, a wrapper that did not read the end of its
/// write would close the descriptor and start the lane, whose own exit of 1 would read as a
/// host with no namespace.
///
/// `unshare`, `mount` and the lane's command add their names to one record at their starts,
/// and a row holds its whole record. [`COUNTS`] stands in front of each row's `unshare`, and
/// each row holds one start of it, the run's: [`Lane::mount_kept`] reads the run and starts no
/// `unshare` to explain it. A second start behind a run that ended at 1, with the mark or
/// without it, would add a line, though the row's `unshare` answers it as it answered the run.
/// A wrapper that ended at 97 ahead of its bind started no `mount` and no lane and made no
/// entry `mark`, and one whose write or close failed started no lane.
#[test]
fn a_lane_over_a_mount_is_judged_whole_behind_its_mark_and_fails_an_unexplained_end_ahead_of_it() {
    const NAME: &str = "a_lane_over_a_mount_is_judged_whole_behind_its_mark_and_fails_an_unexplained_end_ahead_of_it";
    if let Some(place) = started_again(JUDGED) {
        let row = place.file_name().expect("the start's directory has a name");
        let (_, unshare, ahead, _) = RUNS
            .iter()
            .find(|(name, _, _, _)| row == *name)
            .expect("the start names a row");
        let mount = "#!/bin/sh\necho mount >> \"${0%/bin/mount}/starts\" || exit 96\n";
        let payload = format!("echo lane >> starts || exit 96\n{ahead}{RECORD}");
        let planted = [
            ("bin/unshare", COUNTS),
            ("bin/unshare.row", *unshare),
            ("bin/mount", mount),
            ("lane.sh", payload.as_str()),
        ];
        return recorded(NAME, &host(&planted));
    }
    let ran = format!("body ran {NAME}\n");
    let mut wrong = Vec::new();
    for (row, _, _, end) in RUNS {
        let (code, stdout, stderr) = again(JUDGED, NAME, row, false);
        let unrun: Vec<&str> = stderr
            .lines()
            .filter(|line| line.contains("not run"))
            .collect();
        let passed = code == Some(0) && stdout.contains("test result: ok. 1 passed");
        let held = match end {
            End::Ran => passed && stdout.contains(&ran) && unrun.is_empty(),
            End::Unrun(said) => passed && !stdout.contains(&ran) && unrun == [said],
            End::Fails(failed) => {
                code == Some(101)
                    && !stdout.contains(&ran)
                    && unrun.is_empty()
                    && stderr.lines().any(|line| line == failed)
            }
        };
        let started = match row {
            "kept" | "forging" | "removed" | "refused" => "unshare\nmount\nlane\n",
            "unclosed" | "unwritable" => "unshare\nmount\n",
            _ => "unshare\n",
        };
        let left = match row {
            "unrecorded" => UNREAD.to_owned(),
            _ => format!(
                "started: {started:?}; an entry `mark`: {}\n",
                row == "linked"
            ),
        };
        if !(held && stdout.contains(&left)) {
            wrong.push(format!("{row}: {code:?}: {stdout}{stderr}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `PROBED` names the environment variable for the directory of the process that probes one host
/// of the case below ahead of a run; the directory's name is the host's.
const PROBED: &str = "KESTRIKE_TOOLS_RUST_LANE_PROBED_HOST";

/// An `unshare` that simulates the answer of a host that makes the namespaces: it takes the
/// options that name a namespace or its setup, in any order and any number, ends at 2 for
/// another option, and starts its program. It holds a caller's words to no exact list and no
/// order.
const STARTS: &str = r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  case "$1" in
    --user | --map-root-user | --mount | --pid | --fork) shift ;;
    -*) exit 2 ;;
    *) break ;;
  esac
done
exec "$@"
"#;

/// The line of `unshare` on a host that makes no user namespace.
const NO_SPACE: &str = "unshare: unshare failed: No space left on device";

/// The line of `unshare` where it made the namespace and cannot start the shell.
const NO_SHELL: &str = "unshare: failed to execute bash: No such file or directory";

/// The probe that stands ahead of a run, [`Lane::unshared`] read through [`namespaced`], says a
/// case as not run for `unshare`'s own failure alone, and each host below is one start of the
/// test executable. On the first, [`STARTS`] makes the namespace and a `true` first on the
/// lane's `PATH` ends at 127: the probe starts the shell's builtin and no program beside the
/// shell, so the body runs, where a probe that ran `true` would read a host with no namespace.
/// On the second and the third `unshare` ends at 1, with its line for a namespace it could not
/// make and, from [`KEEPS`], with its line for the refused `mount` of the propagation: each is
/// said as that host, in one whole line with the probe's run. On the last `unshare` ends at 127
/// for a shell it cannot start, which is neither, and the case fails without
/// `KESTRIKE_REQUIRE_BODY` as well.
#[test]
fn a_probe_ahead_of_a_run_starts_the_shell_alone_and_says_unshare_s_failure_alone_as_not_run() {
    const NAME: &str =
        "a_probe_ahead_of_a_run_starts_the_shell_alone_and_says_unshare_s_failure_alone_as_not_run";
    if let Some(place) = started_again(PROBED) {
        let fails = |said: &str, code: i32| format!("#!/bin/sh\necho '{said}' >&2\nexit {code}\n");
        let (unmade, unstarted) = (fails(NO_SPACE, 1), fails(NO_SHELL, 127));
        let planted: &[(&str, &str)] = match place.file_name().and_then(OsStr::to_str) {
            Some("made") => &[
                ("bin/unshare", STARTS),
                ("bin/true", "#!/bin/sh\nexit 127\n"),
            ],
            Some("unmade") => &[("bin/unshare", &unmade)],
            Some("refused") => &[("bin/unshare", KEEPS)],
            Some("unstarted") => &[("bin/unshare", &unstarted)],
            host => panic!("{host:?} names no host of the case"),
        };
        if namespaced(&host(planted).unshared(&PRIVATE)) {
            println!("body ran {NAME}");
        }
        return;
    }
    let run = |code: i32, said: &str| {
        let said = format!("{said}\n");
        format!("Run {{ code: Some({code}), stdout: \"\", stderr: {said:?} }}")
    };
    let (code, stdout, stderr) = again(PROBED, NAME, "made", false);
    assert!(
        code == Some(0)
            && stdout.contains(&format!("body ran {NAME}\n"))
            && !stderr.contains("not run"),
        "made: {code:?}: {stdout}{stderr}"
    );
    let unmade = run(1, NO_SPACE);
    let unmade = format!("`unshare` makes no user and mount namespace here: {unmade}");
    not_run(PROBED, NAME, "unmade", &unmade);
    let refused = "unshare: cannot change root filesystem propagation: Permission denied";
    let refused = run(1, refused);
    let refused = format!("no propagation mount in a user namespace here: {refused}");
    not_run(PROBED, NAME, "refused", &refused);
    let (code, stdout, stderr) = again(PROBED, NAME, "unstarted", false);
    let failed = format!(
        "exit status: 127: stdout \"\", stderr {:?}",
        format!("{NO_SHELL}\n")
    );
    let failed =
        format!("the probe ended neither at 0 nor at 1 with a line of `unshare` alone: {failed}");
    assert!(
        code == Some(101)
            && !stdout.contains("body ran")
            && stderr.lines().any(|line| line == failed)
            && !stderr.contains("not run"),
        "unstarted: {code:?}: {stdout}{stderr}"
    );
}

/// What a row of the probe's own case comes to.
enum Probe {
    /// [`probed`] returns a run that ended at 0 with both streams empty, and the body runs.
    Made,
    /// [`probed`] returns a run of which [`turned_down`] holds, with [`NO_SPACE`] as its one
    /// line, and the case is said as not run.
    Refused,
    /// [`probed`] panics with these words in its message, and the case fails.
    Fails(String),
}

/// A row of the probe's own case: its name, its `unshare`, where an empty text plants none,
/// what the caller of the case hands on in the environment, the caller's bound, and the end.
struct Handed<'a> {
    name: String,
    unshare: String,
    environment: Vec<(&'a str, &'a str)>,
    limit: Duration,
    end: Probe,
}

/// [`probed`] says a case as not run for a line of `unshare` alone, whatever the caller of the
/// case hands on. Each row is one probe on a bare command, as `process_support` and
/// `reach_measure_hold` build it: it keeps the environment of the test process, where
/// [`Lane::command`] takes a shell's start file, its functions and its options out, and the
/// row adds what a caller hands on. Under [`STARTS`], which starts the probe's shell, a start
/// file that ends at 1, an exported function `:` that ends at 1 and the option `xtrace` leave
/// the probe at 0 with nothing written: a shell that read them would end at 1, which read as a
/// host with no namespace, or write beside its builtin. The row of the option hands it on in
/// its `unshare`, since a shell that is a stand-in would read it first. A 1 with the line of
/// `unshare` is the host's refusal, also where the caller's locale is another, since the probe
/// sets its own. A 1 with no line, with another program's line, with a word on standard output
/// or with bytes that are no UTF-8 is no host's answer and fails, as each other exit, a
/// signal, a program that does not start and a probe past its caller's bound do.
#[test]
fn a_probe_says_a_line_of_unshare_alone_as_not_run_whatever_the_caller_of_its_case_hands_on() {
    let lane = host(&[("start", "exit 1\n")]);
    let start = lane.path("start");
    let start = start.to_str().expect("the scratch directory is UTF-8");
    let says =
        |ahead: &str, code: i32| format!("#!/bin/sh\n{ahead}echo '{NO_SPACE}' >&2\nexit {code}\n");
    let row = |name: &str, unshare: &str, end: Probe| Handed {
        name: name.to_owned(),
        unshare: unshare.to_owned(),
        environment: Vec::new(),
        limit: Duration::from_secs(60),
        end,
    };
    let fails = |end: &str| Probe::Fails(end.to_owned());
    let traced = STARTS.replace("exec \"$@\"", "exec env SHELLOPTS=xtrace \"$@\"");
    let checks = "[ \"$LC_ALL\" = C ] || exit 3\n";
    let other = "#!/bin/sh\necho 'bash: start: No such file or directory' >&2\nexit 1\n";
    let another =
        "exit status: 1: stdout \"\", stderr \"bash: start: No such file or directory\\n\"";
    let bytes = "#!/bin/sh\nprintf '\\377\\n' >&2\nexit 1\n";
    let mut rows = vec![
        row("made", STARTS, Probe::Made),
        Handed {
            environment: vec![("BASH_ENV", start)],
            ..row("a start file", STARTS, Probe::Made)
        },
        Handed {
            environment: vec![("BASH_FUNC_:%%", "() { exit 1; }")],
            ..row("a function", STARTS, Probe::Made)
        },
        row("an option", &traced, Probe::Made),
        row("refused", &says("", 1), Probe::Refused),
        Handed {
            environment: vec![("LC_ALL", "de_DE.UTF-8"), ("LANG", "de_DE.UTF-8")],
            ..row("another locale", &says(checks, 1), Probe::Refused)
        },
        row(
            "a silent 1",
            "#!/bin/sh\nexit 1\n",
            fails("exit status: 1: stdout \"\", stderr \"\""),
        ),
        row("another program's 1", other, fails(another)),
        row(
            "a 1 with output",
            &says("echo entered\n", 1),
            fails("exit status: 1: stdout \"entered\\n\", stderr "),
        ),
        row(
            "a 1 of no UTF-8",
            bytes,
            fails("exit status: 1: stdout \"\", stderr \"\u{fffd}\\n\""),
        ),
        row(
            "a signal",
            "#!/bin/sh\nkill -KILL $$\n",
            fails("signal: 9 (SIGKILL): stdout \"\", stderr \"\""),
        ),
        row("no start", "", fails("the binary starts")),
        Handed {
            limit: Duration::from_millis(300),
            ..row(
                "past the bound",
                "#!/bin/sh\nsleep 30\n",
                fails("ran past 300ms"),
            )
        },
    ];
    for code in [2, 32, 77, 96, 97, 126, 127] {
        let end = format!("exit status: {code}: stdout \"\", stderr ");
        rows.push(row(
            &format!("an end of {code}"),
            &says("", code),
            Probe::Fails(end),
        ));
    }
    let mut wrong = Vec::new();
    for (at, row) in rows.into_iter().enumerate() {
        let program = lane.path(&format!("unshare-{at}"));
        if !row.unshare.is_empty() {
            executable(&program, &row.unshare);
        }
        let mut command = Command::new(program);
        command.args(PRIVATE).envs(row.environment);
        let probe = catch_unwind(AssertUnwindSafe(|| probed(command, row.limit)));
        let held = match (&probe, &row.end) {
            (Ok(probe), Probe::Made) => {
                probe.status.code() == Some(0) && probe.stdout.is_empty() && probe.stderr.is_empty()
            }
            (Ok(probe), Probe::Refused) => {
                turned_down(probe.status.code(), &probe.stdout, &probe.stderr)
                    && probe.stderr == format!("{NO_SPACE}\n").as_bytes()
            }
            (Err(failure), Probe::Fails(said)) => {
                let text = failure.downcast_ref::<String>().map(String::as_str);
                let text = text.or_else(|| failure.downcast_ref::<&str>().copied());
                text.is_some_and(|text| text.contains(said.as_str()))
            }
            _ => false,
        };
        if !held {
            let probe = probe.map_err(|failure| failure.downcast_ref::<String>().cloned());
            wrong.push(format!("{}: {probe:?}", row.name));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a row of the readers' case comes to in its started process.
enum Read {
    /// The reader's case fails, and the panic of its own thread holds each of these whole lines.
    Fails(&'static [&'static str]),
    /// The reader's case passes with this one line of a case not run.
    Unrun(&'static str),
}

/// An `unshare` on a host that makes no user namespace: it ends at 1 with [`NO_SPACE`].
const REFUSES: &str =
    "#!/bin/sh\necho 'unshare: unshare failed: No space left on device' >&2\nexit 1\n";

/// An `unshare` on a host whose namespaces go between a probe and its run. Behind the options
/// of [`STARTS`] it starts a shell whose last word is the builtin `:`, a probe, and answers
/// each other program as [`REFUSES`] does.
const PROBES: &str = r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  case "$1" in
    --user | --map-root-user | --mount | --pid | --fork) shift ;;
    -*) exit 2 ;;
    *) break ;;
  esac
done
for last; do :; done
[ "$last" != : ] || exec "$@"
echo 'unshare: unshare failed: No space left on device' >&2
exit 1
"#;

/// An `unshare` that answers a probe at 0, as [`PROBES`] knows one, and each other run with
/// the line of a refused mount and an end of 3, which no script of a reader gives that line.
const MUTTERS: &str = r#"#!/bin/sh
for last; do :; done
[ "$last" != : ] || exit 0
echo 'no mount'
exit 3
"#;

/// An `unshare` that writes what the script and the lane of the TLC case write where the lane
/// kept the entry, and ends at 97.
const SPEAKS: &str = r#"#!/bin/sh
echo 'kept 2'
echo "tlc: the old TLC output holds an entry the lane could not remove: $HELD" >&2
exit 97
"#;

/// A reader outside this module says its case as not run for a line of the host's refusal
/// alone and fails it on each other end. Each row is one start of the test executable for the
/// reader's case, without `KESTRIKE_REQUIRE_BODY`, with a directory first on its `PATH` that
/// holds the row's `unshare` and `mount` alone: a [`Lane`] links its programs through that
/// `PATH`, and the other readers start `unshare` by name. A row that fails asks for the one
/// named case among the failures, for the reader's own lines in the panic of that case's
/// thread, and for no line with the words `not run`: a reader that said the case as not run
/// and failed behind it, as on a drop, holds none of the three. A row that is not run asks for
/// the passed case and its one whole line.
///
/// An `unshare` that ends at 127, as where it cannot start the shell, and one that ends at 1
/// with no line fail each reader; one that ends at 1 with its own line is said as not run. In
/// the script of the TLC case, under [`STARTS`], a `mount` that ends at 0 and takes away the
/// directory it was to cover ends the script at 97 at its own write, and so does a `mount`
/// that a signal ended, which is no refused mount; a `mount` that ends at 32 is one, and the
/// case is said as not run with the script's line. [`SPEAKS`] gives that case its whole
/// output with a wrong end, and [`MUTTERS`] gives the QEMU case the line of a refused mount
/// with one. Under [`PROBES`] the caller hands on a start file that ends at 1: the probe of
/// the pidfd case passes all the same, and the case fails on its run, which was turned down.
#[test]
fn a_reader_of_a_namespace_fails_its_case_on_an_end_that_no_host_explains() {
    const TLC: &str = "rust_lane_workflows::\
        a_tlc_start_keeps_the_entries_of_a_mount_at_its_old_output_where_mountpoint_fails";
    const QEMU: &str = "rust_lane::records::\
        a_qemu_attempt_keeps_the_entries_of_a_mount_at_or_under_its_old_guest_output";
    const PIDFD: &str =
        "process_support::a_pidfd_is_owned_only_through_records_beneath_the_held_proc";
    const MEMBER: &str = "reach_measure_hold::\
        a_member_that_outlives_the_group_sigkill_of_a_cut_launch_ends_before_the_status_line";
    const MOUNTS: &str = "reach_measure_hold::\
        a_mount_case_whose_mount_fails_fails_where_unshare_makes_its_namespaces";
    const UNSTARTED: &str = "#!/bin/sh\nexit 127\n";
    const SILENT: &str = "#!/bin/sh\nexit 1\n";
    const REMOVES: &str = "#!/bin/sh\nrmdir \"$HELD\"\n";
    const KILLED: &str = "#!/bin/sh\nkill -KILL $$\n";
    const NO_START: Read = Read::Fails(&[
        "the probe ended neither at 0 nor at 1 with a line of `unshare` alone: \
         exit status: 127: stdout \"\", stderr \"\"",
    ]);
    const NO_LINE: Read = Read::Fails(&[
        "the probe ended neither at 0 nor at 1 with a line of `unshare` alone: \
         exit status: 1: stdout \"\", stderr \"\"",
    ]);
    const UNWRITTEN: Read = Read::Fails(&[
        "  left: (Some(97), \"\")",
        " right: (Some(0), \"kept 2\\n\")",
    ]);
    let rows = [
        (
            TLC,
            UNSTARTED,
            REMOVES,
            Read::Fails(&["  left: (Some(127), \"\")"]),
        ),
        (TLC, STARTS, REMOVES, UNWRITTEN),
        (TLC, STARTS, KILLED, UNWRITTEN),
        (
            TLC,
            SPEAKS,
            REMOVES,
            Read::Fails(&["  left: (Some(97), \"kept 2\\n\")"]),
        ),
        (
            TLC,
            SILENT,
            REMOVES,
            Read::Fails(&[
                "assertion `left == right` failed: exit Some(1); standard error \"\"",
                "  left: (Some(1), \"\")",
            ]),
        ),
        (
            TLC,
            REFUSES,
            REMOVES,
            Read::Unrun(
                "not run: the host turned `unshare` down: exit Some(1); standard error \
                 \"unshare: unshare failed: No space left on device\\n\"",
            ),
        ),
        (
            TLC,
            STARTS,
            "#!/bin/sh\nexit 32\n",
            Read::Unrun(
                "not run: no tmpfs mounts in a user and mount namespace here: \
                 exit Some(0); standard error \"\"",
            ),
        ),
        (
            QEMU,
            MUTTERS,
            REMOVES,
            Read::Fails(&["  left: (Some(3), \"no mount\\n\")"]),
        ),
        (PIDFD, UNSTARTED, REMOVES, NO_START),
        (PIDFD, SILENT, REMOVES, NO_LINE),
        (
            PIDFD,
            REFUSES,
            REMOVES,
            Read::Unrun(
                "not run: `unshare --user --map-root-user --mount` makes no namespace on this \
                 host: unshare: unshare failed: No space left on device",
            ),
        ),
        (
            PIDFD,
            PROBES,
            REMOVES,
            Read::Fails(&[
                "Output { status: ExitStatus(unix_wait_status(256)), stdout: \"\", stderr: \
                 \"unshare: unshare failed: No space left on device\\n\" }",
            ]),
        ),
        (MEMBER, UNSTARTED, REMOVES, NO_START),
        (MEMBER, SILENT, REMOVES, NO_LINE),
        (
            MEMBER,
            REFUSES,
            REMOVES,
            Read::Unrun(
                "not run: `unshare --user --map-root-user --pid --fork` fails on this host: \
                 unshare: unshare failed: No space left on device",
            ),
        ),
        (MOUNTS, UNSTARTED, REMOVES, NO_START),
    ];
    let mut wrong = Vec::new();
    for (at, (case, unshare, mount, read)) in rows.into_iter().enumerate() {
        let planted = host(&[
            ("unshare", unshare),
            ("mount", mount),
            ("start", "exit 1\n"),
        ]);
        let path = std::env::var_os("PATH").expect("PATH is set");
        let path = std::iter::once(planted.dir().into()).chain(std::env::split_paths(&path));
        let path = std::env::join_paths(path).expect("the directories join");
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(["--exact", case, "--nocapture", "--test-threads", "1"])
            .env("PATH", path)
            .env_remove("KESTRIKE_REQUIRE_BODY");
        if unshare == PROBES {
            command.env("BASH_ENV", planted.path("start"));
        }
        let bound = super::tool::WARM.saturating_add(Duration::from_secs(120));
        let output = bounded(command, bound);
        let code = output.status.code();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let unrun: Vec<&str> = stderr
            .lines()
            .filter(|line| line.contains("not run"))
            .collect();
        let held = match read {
            Read::Fails(said) => {
                let thread = format!("thread '{case}' ");
                let own: Vec<&str> = stderr
                    .lines()
                    .skip_while(|line| !(line.starts_with(&thread) && line.contains("panicked at")))
                    .skip(1)
                    .take_while(|line| !line.starts_with("note: ") && !line.starts_with("thread '"))
                    .collect();
                code == Some(101)
                    && stdout
                        .lines()
                        .any(|line| line.trim_start() == case && line != case)
                    && stdout.contains("test result: FAILED. 0 passed; 1 failed;")
                    && unrun.is_empty()
                    && said.iter().all(|line| own.contains(line))
            }
            Read::Unrun(said) => {
                code == Some(0)
                    && stdout.contains("test result: ok. 1 passed; 0 failed;")
                    && unrun == [said]
            }
        };
        if !held {
            wrong.push(format!("row {at}: {case}: {code:?}: {stdout}{stderr}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
