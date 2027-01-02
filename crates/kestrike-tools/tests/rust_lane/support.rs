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
use crate::process_support::Stat;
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
/// produced stdout free of the substring `skipped`.
fn alone(variable: &str, name: &str) {
    let case = crate::case_id(module_path!(), name);
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "ulimit -S -n 64 2>/dev/null; exec \"$@\"", "sh"])
        .arg(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", &case, "--nocapture", "--test-threads", "1"]);
    let start = Start::of(&mut command, variable);
    let output = bounded(command, Duration::from_secs(120));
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
/// one of `bin/` is a stand-in that stands first on the lane's `PATH`, `lane.sh` is the lane's
/// command, and one of the directory itself is a program of the host that [`on_a_host`] gives a
/// started case.
fn host(planted: &[(&str, &str)]) -> Lane {
    let lane = Lane::new();
    for (file, text) in planted {
        executable(&lane.path(file), text);
    }
    lane
}

/// `over_a_mount` is the body of a case that mounts, in a started test process. On the [`host`]
/// of `planted` it runs the lane's command through [`Lane::over_mount`], reads the run through
/// [`Lane::mount_kept`] and prints the line of a body that ran.
fn over_a_mount(name: &str, planted: &[(&str, &str)]) {
    let lane = host(planted);
    let command = lane.lane(lane.dir(), Path::new("lane.sh"), &[]);
    let step = lane.run(lane.over_mount(&command, "held"));
    if lane.mount_kept(&step, "evidence", "held", &lane.path("held")) {
        println!("body ran {name}");
    }
}

/// `exact` is the test executable with the words that run the one case `id`, as the ordinary gate
/// starts a case, with `KESTRIKE_REQUIRE_BODY` set where `required` and taken out of its
/// environment otherwise.
fn exact(id: &str, required: bool) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("the test executable is known"));
    command.args(["--exact", id, "--nocapture", "--test-threads", "1"]);
    if required {
        command.env("KESTRIKE_REQUIRE_BODY", "1");
    } else {
        command.env_remove("KESTRIKE_REQUIRE_BODY");
    }
    command
}

/// `finished` waits for `command`, a process of [`exact`], and returns its status and both of its
/// streams. The started process makes a [`Lane`], which waits for the launcher's call as
/// [`super::tool::warmed`] states. The bound is one budget for the whole process: the sum of that
/// call's limits, [`super::tool::WARM`], and 120 seconds for the case. It is a sum of limits and
/// no measure of the longest wait.
fn finished(command: Command) -> (Option<i32>, String, String) {
    let bound = super::tool::WARM.saturating_add(Duration::from_secs(120));
    let output = bounded(command, bound);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

/// `again` starts the test executable again for the case `name` of this module alone, with the
/// start that `variable` names in a directory named `row`, through [`exact`] and [`finished`].
fn again(variable: &str, name: &str, row: &str, required: bool) -> (Option<i32>, String, String) {
    let mut command = exact(&crate::case_id(module_path!(), name), required);
    let start = Start::named(&mut command, variable, row);
    let ended = finished(command);
    assert!(start.taken(), "the started process claims its start");
    ended
}

/// `on_a_host` starts the test executable again for the one case `id`, of any module, on the
/// [`host`] of `planted`: the host's directory leads the started process's `PATH`. A [`Lane`]
/// links each program of its `shell/` to the first of that name on its process's `PATH`, so the
/// lane that the started case makes runs a planted `unshare` or `mount` where the case asks for
/// the program by name. The started process claims no start, and its result line shows that the
/// case ran.
fn on_a_host(id: &str, planted: &[(&str, &str)], required: bool) -> (Option<i32>, String, String) {
    let lane = host(planted);
    let mut command = exact(id, required);
    command.env("PATH", led_by(lane.dir()));
    finished(command)
}

/// `not_run` reads one case on one host through `start` twice: once without
/// `KESTRIKE_REQUIRE_BODY` and once with it. It requires that the first process passes its one
/// case and the second fails it, that neither prints a `body ran` line, and that each holds one
/// line of standard error with the words `not run`: the whole line of [`super::unrun`] for
/// `reason` in the first, and the whole message of its failure for `reason` in the second.
fn not_run(start: impl Fn(bool) -> (Option<i32>, String, String), reason: &str) {
    let said = |stderr: &str| -> Vec<String> {
        let lines = stderr.lines().filter(|line| line.contains("not run"));
        lines.map(str::to_owned).collect()
    };
    let (code, stdout, stderr) = start(false);
    assert!(
        code == Some(0)
            && stdout.contains("test result: ok. 1 passed")
            && !stdout.contains("body ran")
            && said(&stderr) == [format!("not run: {reason}")],
        "without the variable: {code:?}: {stdout}{stderr}"
    );
    let (code, stdout, stderr) = start(true);
    let failed = format!("not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}");
    assert!(
        code == Some(101) && !stdout.contains("body ran") && said(&stderr) == [failed],
        "with the variable: {code:?}: {stdout}{stderr}"
    );
}

/// `fails` reads one case on one host through `start` twice, as [`not_run`] does. It requires
/// that each process fails its one case, that some line of standard error holds each text of
/// `failed`, and that no line of it has the words `not run`: the case fails with those words
/// whether the variable is set or not, and does not say that it did not run.
fn fails(start: impl Fn(bool) -> (Option<i32>, String, String), failed: &[&str]) {
    for required in [false, true] {
        let (code, stdout, stderr) = start(required);
        let named = |text: &&str| stderr.lines().any(|line| line.contains(text));
        assert!(
            code == Some(101)
                && stdout.contains("test result: FAILED. 0 passed; 1 failed")
                && !stderr.contains("not run")
                && failed.iter().all(named),
            "with the variable {required}: {code:?}: {stdout}{stderr}"
        );
    }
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
        return over_a_mount(NAME, &[("bin/unshare", "#!/bin/sh\nexit 1\n")]);
    }
    let unmade = "`unshare` makes no user and mount namespace here: \
                  Run { code: Some(1), stdout: \"\", stderr: \"\" }";
    not_run(|required| again(UNMADE, NAME, "unmade", required), unmade);
}

/// `REFUSED` names the environment variable for the directory of the process that runs a lane over
/// a mount where `unshare` makes the namespace and every `mount` is refused.
const REFUSED: &str = "KESTRIKE_TOOLS_RUST_LANE_NO_MOUNT";

/// An `unshare` that simulates the answers of a host that makes the namespace and turns down
/// the `mount` by which `unshare` changes the propagation of the mount tree. It takes `--user`,
/// `--map-root-user`, `--mount` and the propagation option, in any order and any number, and
/// ends at 1 for another option. Where its words leave the propagation to it, it ends at 1 with
/// the line of `unshare` for that `mount` refused. Where they keep the propagation, in either
/// spelling of that option, it starts its program. It holds a caller's words to no exact list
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
/// premise of that line and the run that ended at 77.
#[test]
fn a_lane_over_a_mount_keeps_the_line_of_a_refused_mount_where_unshare_makes_the_namespace() {
    const NAME: &str =
        "a_lane_over_a_mount_keeps_the_line_of_a_refused_mount_where_unshare_makes_the_namespace";
    if started_again(REFUSED).is_some() {
        let mount = "#!/bin/sh\nexit 1\n";
        return over_a_mount(NAME, &[("bin/unshare", KEEPS), ("bin/mount", mount)]);
    }
    let refused = "no mount in a user namespace here: \
                   Run { code: Some(77), stdout: \"\", stderr: \"\" }";
    not_run(
        |required| again(REFUSED, NAME, "refused", required),
        refused,
    );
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

/// An `unshare` that starts its program with a `MOUNT_MARK` that numbers no descriptor.
const UNNUMBERED: &str = r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  case "$1" in
    --propagation) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
MOUNT_MARK=mark exec "$@"
"#;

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
/// stands. The other rows hold no mark. The `unshare` of `unmade` ends at 1, as on a host that
/// makes no namespace, and that of `unstarted` at 127, as where it cannot start the wrapper's
/// shell, which is neither 1 nor 77. Under [`UNNUMBERED`] the wrapper has no descriptor to mark
/// the run through, and ends at 97 ahead of the lane's command.
const RUNS: [(&str, &str, &str, End); 7] = [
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
            "held: the run ended ahead of its mount at neither 1 nor 77: \
             Run { code: Some(127), stdout: \"\", stderr: \"\" }",
        ),
    ),
    (
        "unnumbered",
        UNNUMBERED,
        "",
        End::Fails(
            "held: the run ended ahead of its mount at neither 1 nor 77: \
             Run { code: Some(97), stdout: \"\", stderr: \"\" }",
        ),
    ),
];

/// An `unshare` that adds a line to the file `starts` of the lane's directory at each of its
/// starts and then becomes the row's `unshare`, which stands beside it as `unshare.row`.
const COUNTS: &str = r#"#!/bin/sh
echo started >> "${0%/bin/unshare}/starts"
exec "$0.row" "$@"
"#;

/// The wrapper's mark, and no look at the host, tells a run that reached its mount from one that
/// ended ahead of it, so [`Lane::mount_kept`] judges a run on every host. Each row of [`RUNS`] is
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
/// explains fails with that run. So does a run whose wrapper got a word that numbers no
/// descriptor: Bash would write the mark to a file of that name and start the lane, whose own
/// exit of 1 would then read as a host with no namespace, so the wrapper ends at 97 first.
///
/// [`COUNTS`] stands in front of each row's `unshare`, and each row holds one start of it, the
/// run's: [`Lane::mount_kept`] reads the run and starts no `unshare` to explain it. A second
/// start behind a run that ended at 1, with the mark or without it, would count two, though the
/// row's `unshare` answers it as it answered the run.
#[test]
fn a_lane_over_a_mount_is_judged_whole_behind_its_mark_and_fails_an_unexplained_end_ahead_of_it() {
    const NAME: &str = "a_lane_over_a_mount_is_judged_whole_behind_its_mark_and_fails_an_unexplained_end_ahead_of_it";
    if let Some(place) = started_again(JUDGED) {
        let row = place.file_name().expect("the start's directory has a name");
        let (_, unshare, ahead, _) = RUNS
            .iter()
            .find(|(name, _, _, _)| row == *name)
            .expect("the start names a row");
        let mount = "#!/bin/sh\nexit 0\n";
        let payload = format!("{ahead}{RECORD}");
        let planted = [
            ("bin/unshare", COUNTS),
            ("bin/unshare.row", *unshare),
            ("bin/mount", mount),
            ("lane.sh", payload.as_str()),
        ];
        let lane = host(&planted);
        let command = lane.lane(lane.dir(), Path::new("lane.sh"), &[]);
        let step = lane.run(lane.over_mount(&command, "held"));
        let read = catch_unwind(AssertUnwindSafe(|| {
            lane.mount_kept(&step, "evidence", "held", &lane.path("held"))
        }));
        let starts = lane.read("starts").lines().count();
        println!("starts of unshare: {starts}");
        match read {
            Ok(true) => println!("body ran {NAME}"),
            Ok(false) => {}
            Err(failure) => resume_unwind(failure),
        }
        return;
    }
    let ran = format!("body ran {NAME}\n");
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
        assert!(
            held && stdout.contains("starts of unshare: 1\n"),
            "{row}: {code:?}: {stdout}{stderr}"
        );
    }
}

/// `PROBED` names the environment variable for the directory of the process that probes one host
/// of the case below ahead of a run; the directory's name is the host's.
const PROBED: &str = "KESTRIKE_TOOLS_RUST_LANE_PROBED_HOST";

/// An `unshare` that simulates the answer of a host that makes the namespace: it starts its
/// program where its first three words are those of [`PRIVATE`], and ends at 2 otherwise. It
/// holds the words behind those three to no list, and so a caller's words to no exact one.
const STARTS: &str = r#"#!/bin/sh
[ "$1 $2 $3" = '--user --map-root-user --mount' ] || exit 2
shift 3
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
    not_run(|required| again(PROBED, NAME, "unmade", required), &unmade);
    let refused = "unshare: cannot change root filesystem propagation: Permission denied";
    let refused = run(1, refused);
    let refused = format!("no propagation mount in a user namespace here: {refused}");
    not_run(
        |required| again(PROBED, NAME, "refused", required),
        &refused,
    );
    let (code, stdout, stderr) = again(PROBED, NAME, "unstarted", false);
    let failed = run(127, NO_SHELL);
    let failed = format!(
        "the probe ended at neither 0 nor 1, the status of `unshare`'s own failure: {failed}"
    );
    assert!(
        code == Some(101)
            && !stdout.contains("body ran")
            && stderr.lines().any(|line| line == failed)
            && !stderr.contains("not run"),
        "unstarted: {code:?}: {stdout}{stderr}"
    );
}

/// The case of `crate::rust_lane_workflows` that runs a TLC start over a mount at its old output.
const TLC_OVER_A_MOUNT: &str = "rust_lane_workflows::\
    a_tlc_start_keeps_the_entries_of_a_mount_at_its_old_output_where_mountpoint_fails";

/// The fixture of [`TLC_OVER_A_MOUNT`] starts a script under `unshare`. The script mounts a
/// tmpfs, makes the entry `kept` on it and then starts the lane. Each host below ends the
/// fixture ahead of the lane with no line of output, and is one start of the test executable for
/// that case without `KESTRIKE_REQUIRE_BODY` and one with it. Where [`STARTS`] makes the
/// namespace and `mount` ends at 1, the script ends at 0, and where `unshare` ends at 1, the
/// fixture does: the case says either as not run, in one line with the premise and the run, and
/// under the variable it fails with both. The other three ends are the fixture's own and fail
/// the case in both settings: a `mount` that leaves a file where its mount point stood, so that
/// `kept` cannot be made and the script ends at 97; an `unshare` that ends at 127, as where it
/// cannot start the shell; and an `unshare` that a signal ends. A case that read each end with
/// no output as a host that mounts no tmpfs would pass those three without the variable.
#[test]
fn a_tlc_start_over_a_mount_says_a_refused_mount_or_namespace_as_not_run_and_fails_its_fixture_s_other_ends()
 {
    let hosts = [
        (
            &[("unshare", STARTS), ("mount", "#!/bin/sh\nexit 1\n")][..],
            "Some(0)",
            true,
        ),
        (&[("unshare", "#!/bin/sh\nexit 1\n")][..], "Some(1)", true),
        (
            &[
                ("unshare", STARTS),
                ("mount", "#!/bin/sh\nrmdir \"$HELD\" && : > \"$HELD\"\n"),
            ][..],
            "Some(97)",
            false,
        ),
        (
            &[("unshare", "#!/bin/sh\nexit 127\n")][..],
            "Some(127)",
            false,
        ),
        (
            &[("unshare", "#!/bin/sh\nkill -KILL $$\n")][..],
            "None",
            false,
        ),
    ];
    for (planted, end, unrun) in hosts {
        let start = |required| on_a_host(TLC_OVER_A_MOUNT, planted, required);
        if unrun {
            let reason = format!(
                "no tmpfs mounts in a user and mount namespace here: \
                 exit {end}; standard error \"\""
            );
            not_run(start, &reason);
        } else {
            let failed = format!(
                "the fixture ended ahead of the lane at neither 0, its end at a refused mount, \
                 nor 1, the status of `unshare`'s own failure: exit {end}; standard error "
            );
            fails(start, &[&failed]);
        }
    }
}

/// The case of `crate::rust_lane_workflows` that runs the first step of each device job under the
/// mounts of [`super::MOUNT_LISTS`].
const DEVICE_JOBS: &str =
    "rust_lane_workflows::each_device_job_empties_its_workspace_ahead_of_its_checkouts";

/// The three cases whose lane installs a tool over a tmpfs that the startup file `MOUNTING` of
/// `crate::rust_lane_checker_tools` mounts at or below the tool's cache entry.
const INSTALLS: [&str; 3] = [
    "rust_lane_checker_tools::\
     a_tlc_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command",
    "rust_lane::verus::\
     a_verus_install_over_a_mount_at_or_below_its_cache_entry_leaves_the_mount_and_fetches_nothing",
    "rust_lane_quint::\
     a_quint_install_that_cannot_clear_or_replace_its_cache_entry_ends_at_that_command",
];

/// [`DEVICE_JOBS`] and each case of [`INSTALLS`] probe `unshare` ahead of a fixture that mounts.
/// [`STARTS`] and a `mount` that ends at 1 are, on every host, a host that passes the probe and
/// refuses the fixture's mount. There the fixture ends ahead of the step the case is about, and
/// the case fails with the words of the refused mount whether `KESTRIKE_REQUIRE_BODY` is set or
/// not, and does not say that it did not run: the device jobs' case with its own sentence and
/// the fixture's run, and each install with the startup file's line and the startup's exit of
/// 77. The startup file ends at 97 for a step of its own that fails, with that step's line: a
/// `cp` that ends at 1 gives the line of the copy, and a `mount` that leaves a file where its
/// mount point stood gives the line of the mark.
#[test]
fn a_mount_refused_behind_a_made_namespace_fails_each_case_with_the_words_of_its_fixture() {
    let refuses = "#!/bin/sh\nexit 1\n";
    let refused = [("unshare", STARTS), ("mount", refuses)];
    fails(
        |required| on_a_host(DEVICE_JOBS, &refused, required),
        &[
            "assertion `left != right` failed: hardware: held: the namespace that the probe made \
             refuses the fixture's mount: Run { code: Some(77), stdout: \"\", stderr: \"\" }",
        ],
    );
    for install in INSTALLS {
        fails(
            |required| on_a_host(install, &refused, required),
            &[
                "mounting.sh: the namespace refuses the tmpfs mount at the cache entry",
                "  left: Some(77)",
            ],
        );
    }
    let uncopied = [("unshare", STARTS), ("cp", refuses)];
    fails(
        |required| on_a_host(INSTALLS[0], &uncopied, required),
        &[
            "mounting.sh: the mount point or the copy of the cache entry was not made",
            "  left: Some(97)",
        ],
    );
    let unmarked = [
        ("unshare", STARTS),
        ("mount", "#!/bin/sh\nrmdir \"$4\" && : > \"$4\"\n"),
    ];
    fails(
        |required| on_a_host(INSTALLS[0], &unmarked, required),
        &[
            "mounting.sh: the mark on the mount was not written",
            "  left: Some(97)",
        ],
    );
}
