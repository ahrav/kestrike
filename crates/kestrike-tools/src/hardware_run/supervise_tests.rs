//! Each case starts its child through [`Lane::supervise`]: the test executable again, under the
//! role `role_of_the_supervised_cases`, which reads its mode from the directory `ROLE` names and
//! writes `ran` there. The lane reads the live `/proc`; the custody directory, the boot identity
//! and the observer directory stand in the case's scratch directory. [`Reaped`] kills the group of
//! a child still held unreaped and reaps it within [`LIMIT`], on return and on unwinding.

use std::ffi::OsString;
use std::fs::{self, File};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use super::{Ended, Start, Supervised};
use crate::environ::Environ;
use crate::hardware_host::{Clocks, ObserverError, System};
use crate::hardware_run::held::{Held, held};
use crate::hardware_run::lane::failure;
use crate::hardware_run::lane::tests::{Hooked, Place, case, entry, recorded, role, text_of};
use crate::hardware_run::{Error, Lane, Role};
use crate::json::{self, Object, Value};
use crate::process::Interrupt;
use crate::restart::{Start as Token, started_again};
use crate::test_run::{INTERRUPTED, REJECTED, Stop};
use crate::text::Text;

const STARTED: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_STARTED";
const ROLE: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_ROLE";
const CASE: &str = "hardware_run::supervise::tests::role_of_the_supervised_cases";
const LIMIT: Duration = Duration::from_secs(60);

/// The role sets SIGKILL as its parent-death signal and then writes `ran`, so from `ran` on it ends
/// with the test process. `ready` and `observe` print `READY` and `observe: x y`, respectively, and
/// `late-ready` prints `READY` after half a second, and `observe-three` prints three observations;
/// `wait`, `ready`, `late-ready`, `observe` and `observe-three` then
/// sleep for 120 seconds unless the case first kills their group. `exit` exits 3, `ready-exit`
/// prints the readiness line and exits 0, `observe-exit` prints one observation on each stream and
/// exits 0, `fork` runs [`fork_a_watched_member`], `kill` raises SIGKILL on itself,
/// `fsize` runs [`past_the_size_limit`], and `pass` returns. `watch` runs [`watch`] ahead of the
/// parent-death signal, since its parent is the `fork` role, which exits.
#[test]
fn role_of_the_supervised_cases() {
    if started_again(STARTED).is_none() {
        return;
    }
    let directory = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let mode = fs::read_to_string(directory.join("mode")).expect("the mode is read");
    if mode == "watch" {
        watch(&directory);
    }
    let zero: libc::c_ulong = 0;
    // SAFETY: `prctl` reads its four `c_ulong` operands after the option and no memory of the
    // caller.
    let set = unsafe {
        libc::prctl(
            libc::PR_SET_PDEATHSIG,
            libc::SIGKILL as libc::c_ulong,
            zero,
            zero,
            zero,
        )
    };
    assert_eq!(set, 0, "the parent-death signal is set");
    fs::write(directory.join("ran"), "").expect("the role records its run");
    match mode.as_str() {
        "pass" => return,
        "exit" => std::process::exit(3),
        "ready-exit" => {
            println!("READY");
            std::process::exit(0);
        }
        "fork" => fork_a_watched_member(&directory),
        "ready" => println!("READY"),
        "late-ready" => {
            thread::sleep(Duration::from_millis(500));
            println!("READY");
        }
        "observe" => println!("\nobserve: x y"),
        "observe-three" => println!("\nobserve: a 1\nobserve: b 2\nobserve: c 3"),
        "observe-exit" => {
            println!("\nobserve: out a");
            eprintln!("observe: err b");
            std::process::exit(0);
        }
        "wait" => {}
        "kill" => {
            // SAFETY: `raise` takes a signal number and reads no memory of the caller; SIGKILL ends
            // the role whatever disposition it inherited.
            unsafe { libc::raise(libc::SIGKILL) };
        }
        "fsize" => past_the_size_limit(&directory),
        other => panic!("no mode {other}"),
    }
    thread::sleep(Duration::from_secs(120));
}

fn pidfd_open(pid: u32) -> OwnedFd {
    let pid = libc::pid_t::try_from(pid).expect("a pid fits pid_t");
    // SAFETY: `pidfd_open` takes a pid and a flag word and reads no memory of the caller.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    let fd = i32::try_from(fd).expect("a descriptor fits i32");
    assert!(
        fd >= 0,
        "pidfd_open({pid}): {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `fd` is the descriptor `pidfd_open` returned, owned by no other value.
    unsafe { OwnedFd::from_raw_fd(fd) }
}

/// `fork_a_watched_member` starts `/usr/bin/sleep 120` in the role's group and then the test
/// executable again in the mode `watch`, in a session of its own, with a pidfd of the test process
/// as descriptor 3 and a pidfd of the sleep as descriptor 4. The test process holds the role
/// unreaped; the role reads its parent's id again behind `pidfd_open` to check that `testers`
/// refers to the test process. The role exits 0 once `watch` has written `ran`.
fn fork_a_watched_member(directory: &Path) -> ! {
    let tester = std::os::unix::process::parent_id();
    let member = std::process::Command::new("/usr/bin/sleep")
        .arg("120")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the member starts");
    let members = pidfd_open(member.id());
    let testers = pidfd_open(tester);
    assert_eq!(
        std::os::unix::process::parent_id(),
        tester,
        "the test process holds the role"
    );
    let watched = directory.join("watch");
    fs::create_dir(&watched).expect("the watch's directory is made");
    fs::write(watched.join("mode"), "watch").expect("the watch's mode is written");
    let token = Token::new(STARTED);
    let (testers, members) = (high(&testers), high(&members));
    let mut command =
        std::process::Command::new(std::env::current_exe().expect("the test executable is named"));
    command
        .args(["--exact", CASE, "--test-threads=1", "--nocapture"])
        .env(STARTED, token.place())
        .env(ROLE, &watched)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (from_testers, from_members) = (testers.as_raw_fd(), members.as_raw_fd());
    // SAFETY: the closure calls `setsid` and `dup2`, which are async-signal-safe, and reads `errno`
    // where one fails. `from_testers` and `from_members` are 10 or above, so neither is a target of
    // `dup2`, and `testers` and `members` keep them open until `spawn` returns.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0
                || libc::dup2(from_testers, 3) < 0
                || libc::dup2(from_members, 4) < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().expect("the watch starts");
    let begun = Instant::now();
    while !watched.join("ran").exists() && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        watched.join("ran").exists(),
        "the watch holds its descriptors"
    );
    drop(token);
    std::process::exit(0);
}

/// `high` keeps a copy of `fd` clear of the targets 3 and 4 of `dup2`.
fn high(fd: &OwnedFd) -> OwnedFd {
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes a descriptor and a lower bound and reads no memory
    // of the caller.
    let copy = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
    assert!(
        copy >= 10,
        "the descriptor is copied: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `copy` is the descriptor `fcntl` returned, owned by no other value.
    unsafe { OwnedFd::from_raw_fd(copy) }
}

/// `watch` writes `ran` and polls descriptors 3 and 4, the pidfds of the test process and of the
/// `fork` role's member, with a timeout of twice [`LIMIT`]. Where `revents` of descriptor 4 is zero
/// at the end of the poll, `watch` asks for SIGKILL through that pidfd; it then exits 0.
fn watch(directory: &Path) -> ! {
    fs::write(directory.join("ran"), "").expect("the watch records its run");
    let mut fds = [3, 4].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let begun = Instant::now();
    loop {
        let left = LIMIT.mul_f64(2.0).saturating_sub(begun.elapsed());
        let timeout = i32::try_from(left.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: `fds` is a live array of two `pollfd`, the count `poll` is given.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
        let interrupted = std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted;
        if ready >= 0 || !interrupted {
            break;
        }
    }
    if fds[1].revents == 0 {
        // SAFETY: `pidfd_send_signal` takes a descriptor, a signal number, a `siginfo_t` pointer that
        // is null and a flag word; descriptor 4 is the pidfd of the member.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                4,
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
        }
    }
    std::process::exit(0);
}

/// `past_the_size_limit` writes a log longer than 64 bytes, then ignores SIGXFSZ, sets the soft
/// file size limit to 64 bytes, appends to the log and writes `write EFBIG failure` to `fault`
/// where the append fails as [`ObserverError::Write`] with `EFBIG` and `failure` holds for it, and
/// the append result's `Debug` representation otherwise. The signal disposition and file size
/// limit apply to the role's process.
fn past_the_size_limit(directory: &Path) -> ! {
    let log = directory.join("observer");
    fs::create_dir_all(&log).expect("the observer directory is made");
    let line = "{\"profile\": \"p\", \"role\": \"r\", \"ordinal\": 1}\n";
    fs::write(log.join("e1.jsonl"), line.repeat(4)).expect("the log is written");
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `signal` takes two integers; `getrlimit` and `setrlimit` read and write only `limit`,
    // a live local of the type they take. The role runs alone in its process.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
        limit.rlim_cur = 64;
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
    }
    let observer = crate::hardware_host::Observer::new(
        log.as_os_str(),
        std::ffi::OsStr::new("e1"),
        Text::from("p"),
        Text::from("r"),
        Duration::from_secs(5),
    );
    let delivered = crate::host_stop::Delivered::new();
    let mut record = crate::host_stop::Record::new(&delivered);
    let appended = observer.append(&mut System, &mut record, "ready", Object::new());
    let verdict = match &appended {
        Err(error @ ObserverError::Write(io))
            if io.raw_os_error() == Some(libc::EFBIG) && failure(error) =>
        {
            "write EFBIG failure".to_owned()
        }
        other => format!("{other:?}"),
    };
    fs::write(directory.join("fault"), verdict).expect("the verdict is written");
    std::process::exit(0);
}

#[test]
fn the_supervised_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        "role_of_the_supervised_cases",
        STARTED,
        &[ROLE],
        &|directory| fs::write(directory.join("mode"), "pass").expect("the mode is written"),
        "the mode is read",
    );
}

/// `Reaped` holds a started case with the `/proc/<pid>/stat` record of its leader, opened while the
/// leader is unreaped, so the record names that one process whatever process takes its id later.
/// On drop, a leader whose record still reads gets SIGKILL to its group, which also ends a stopped
/// member. `drop` polls `try_wait` until it reaps the child, meets an error, or observes that
/// [`LIMIT`] has elapsed.
struct Reaped(Supervised, File);

impl Reaped {
    fn new(supervised: Supervised) -> Self {
        let pid = libc::pid_t::try_from(supervised.pid()).expect("a pid fits pid_t");
        Self(supervised, crate::process::tests::open_record(pid))
    }

    fn gone(&self) -> bool {
        crate::process::tests::released(&self.1)
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        if self.1.read_at(&mut [0], 0).is_err() {
            return;
        }
        let child = &mut self.0.child;
        let group = libc::pid_t::try_from(child.id()).expect("a pid fits pid_t");
        // SAFETY: `killpg` takes two integers. The record of `group` read just now, so the process
        // this value holds is unreaped and `group` names its group; only this thread waits on it.
        unsafe { libc::killpg(group, libc::SIGKILL) };
        let begun = Instant::now();
        while matches!(child.try_wait(), Ok(None)) && begun.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// The command, the environment and the role directory of one start of the role in `mode`, with the
/// token the child claims.
struct Run {
    _token: Token,
    directory: PathBuf,
    argv: Vec<OsString>,
    environ: Environ,
}

impl Run {
    fn new(place: &Place, mode: &str) -> Self {
        let directory = place.scratch.0.join("role");
        fs::create_dir_all(&directory).expect("the role directory is made");
        fs::write(directory.join("mode"), mode).expect("the mode is written");
        let token = Token::new(STARTED);
        let executable = std::env::current_exe().expect("the test executable is named");
        let argv = [
            executable.into_os_string(),
            "--exact".into(),
            CASE.into(),
            "--test-threads=1".into(),
            "--nocapture".into(),
        ]
        .to_vec();
        let environ = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            (STARTED.into(), token.place().as_os_str().to_owned()),
            (ROLE.into(), directory.clone().into_os_string()),
        ];
        Self {
            _token: token,
            directory,
            argv,
            environ,
        }
    }

    fn ran(&self) -> bool {
        self.directory.join("ran").exists()
    }

    /// `armed` waits up to [`LIMIT`] for `ran`, which the role writes once its parent-death signal
    /// is set.
    fn armed(&self) -> bool {
        let begun = Instant::now();
        while !self.ran() && begun.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(5));
        }
        self.ran()
    }

    fn start<'r>(&'r self, place: &'r Place) -> Start<'r> {
        Start {
            argv: &self.argv,
            environ: &self.environ,
            cwd: Some(&place.scratch.0),
            stdout: place.stdout(),
            stderr: place.stderr(),
        }
    }
}

fn started<C: crate::hardware_host::Clocks>(
    lane: &mut Lane<'_, C>,
    place: &Place,
    run: &Run,
    deadline: &str,
    entry: &mut Object,
) -> Reaped {
    match lane.supervise(&case(deadline), entry, &run.start(place)) {
        Ok(supervised) => Reaped::new(supervised),
        Err(error) => panic!("the case starts: {error}"),
    }
}

/// The command name can contain `)`, so the final `)` marks the boundary before the state field.
fn state(pid: u32) -> String {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the record reads");
    let (_, rest) = stat.rsplit_once(')').expect("the record names its command");
    rest.split_whitespace().next().expect("a state").to_owned()
}

fn member(object: &Object, name: &str) -> Value {
    object.get(name).cloned().unwrap_or(Value::Null)
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn ended(reaped: &Reaped, expected: Held) -> Ended {
    assert_eq!(
        held(reaped.0.pid()).ok(),
        Some(expected),
        "the leader stays unreaped"
    );
    match reaped.0.ended() {
        Ok(ended) => ended.clone(),
        Err(error) => panic!("the case ends with a reason, not {error}"),
    }
}

fn live<'a, C: crate::hardware_host::Clocks>(
    place: &Place,
    observer: &Path,
    role: Role,
    interrupt: &'a Interrupt,
    clocks: C,
) -> Lane<'a, C> {
    let host = place.host(Path::new("/proc"), observer.as_os_str());
    match Lane::new(&host, role, interrupt, clocks) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made over the live table: {error}"),
    }
}

/// `held_at_the_end` asserts that `run.armed()` is true, calls `lane.end`, and checks that it left
/// the group stopped under its marker with the leader in the `/proc` state `leader`, the sentinel
/// gone, and `seconds` recorded.
fn held_at_the_end<C: crate::hardware_host::Clocks>(
    lane: &mut Lane<'_, C>,
    reaped: &mut Reaped,
    entry: &mut Object,
    (place, run): (&Place, &Run),
    leader: &str,
) {
    assert!(run.armed(), "the role arms its parent-death signal");
    if let Err(error) = lane.end(&mut reaped.0, entry) {
        panic!("the ending step holds the group: {error}");
    }
    let pid = reaped.0.pid();
    let custody = format!("held: process group {pid} stopped until an operator contains it");
    assert_eq!(lane.held(), [(pid, Text::from(custody.as_str()))]);
    assert_eq!(member(entry, "custody"), string(&custody));
    assert_eq!(state(pid), leader, "the leader's state under its hold");
    let marker = fs::read_to_string(place.custody.join(format!("{pid}.json"))).expect("the marker");
    let Value::Object(marker) = json::parse(&marker).expect("the marker is JSON") else {
        panic!("the marker is an object");
    };
    assert_eq!(member(&marker, "custody"), string(&custody));
    assert_eq!(
        place.markers(),
        [format!("{pid}.json")],
        "the sentinel went"
    );
    assert!(matches!(entry.get("seconds"), Some(Value::Float(_))));
}

#[test]
fn a_case_past_its_deadline_ends_with_its_leader_running_and_the_ending_step_holds_it() {
    let place = Place::new("run-deadline");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    assert_eq!(
        ended(&reaped, Held::Running),
        Ended::Stopped(Text::from("deadline"))
    );
    assert_eq!(member(&entry, "stop"), string("deadline"));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
    let Some(Value::Float(seconds)) = entry.get("seconds") else {
        panic!("the seconds are a float");
    };
    assert!(*seconds >= 0.3, "{seconds}");
    assert_eq!(
        member(&entry, "stop"),
        string("deadline"),
        "a stop that stands"
    );
}

#[test]
fn a_recorded_signal_stops_the_case_and_the_first_of_two_is_kept() {
    let place = Place::new("run-signal");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(|at| {
        if at == 1 {
            assert!(run.armed(), "the role arms its parent-death signal");
            interrupt.record(libc::SIGTERM);
            interrupt.record(libc::SIGINT);
        }
    });
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "30", &mut entry);
    let stop = Text::from("lane signal 15");
    assert_eq!(ended(&reaped, Held::Running), Ended::Stopped(stop.clone()));
    assert_eq!(member(&entry, "stop"), Value::String(stop));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn a_failed_observer_stops_the_case_with_its_leader_running() {
    let place = Place::new("run-observer");
    let blocked = place.scratch.0.join("file");
    fs::write(&blocked, "").expect("the file is written");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe");
    let observer = blocked.join("observer");
    let mut lane = live(&place, &observer, role("owner", "{}"), &interrupt, System);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let Ended::Stopped(stop) = ended(&reaped, Held::Running) else {
        panic!("the observer's failure stops the case");
    };
    let made = "the observer log's directory cannot be made: ";
    assert!(
        stop.to_string()
            .starts_with(&format!("observer failure: {made}")),
        "{stop}"
    );
    let failure = lane.first_failure().expect("a first failure").to_string();
    let recorded = format!("the::case could not record an observation: {made}");
    assert!(failure.starts_with(&recorded), "{failure}");
    assert_eq!(member(&entry, "stop"), Value::String(stop));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn the_kill_point_ends_the_case_behind_its_readiness_with_its_leader_running() {
    let place = Place::new("run-kill");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready");
    let declared = role("owner", r#"{"ready": "READY", "kill": 0}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, System);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert_eq!(ended(&reaped, Held::Running), Ended::Kill);
    let Some(Value::Object(ready)) = entry.get("ready") else {
        panic!("the readiness is recorded");
    };
    assert_eq!(member(ready, "kind"), string("ready"));
    assert_eq!(member(ready, "case"), string("the::case"));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
    assert_eq!(member(&entry, "stop"), string("lane error"));
}

#[test]
fn a_case_that_exits_leaves_no_process_and_no_sentinel() {
    let place = Place::new("run-exit");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "exit");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 3,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(3)), exited);
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    let pid = reaped.0.pid();
    assert!(reaped.gone(), "the ending step reaped the leader");
    assert_eq!(
        place.markers(),
        [format!("{pid}.json")],
        "the sentinel went"
    );
    let marker = fs::read_to_string(place.custody.join(format!("{pid}.json"))).expect("read");
    let running = format!("running: process group {pid} started the::case; its supervisor");
    assert!(marker.contains(&running), "{marker}");
    assert!(lane.held().is_empty());
    assert_eq!(
        (member(&entry, "stop"), member(&entry, "custody")),
        (Value::Null, Value::Null)
    );
    assert!(matches!(entry.get("seconds"), Some(Value::Float(_))));
}

#[test]
fn a_readiness_with_no_log_records_a_null_event() {
    let place = Place::new("run-unlogged");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready-exit");
    let declared = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = live(&place, Path::new(""), declared, &interrupt, System);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    assert_eq!(
        entry.get("ready"),
        Some(&Value::Null),
        "the readiness stands with no event"
    );
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    assert!(reaped.gone(), "the ending step reaped the leader");
}

#[test]
fn an_exited_leader_whose_member_is_left_is_held_with_its_descendants() {
    let place = Place::new("run-member");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "fork");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 0,
        descendants: true,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    assert_eq!(
        member(&entry, "descendants"),
        string("left running after the case exited")
    );
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "Z");
    assert_eq!(
        beside(reaped.0.pid()),
        ["T"],
        "the member is stopped under the hold"
    );
    assert_eq!(member(&entry, "stop"), Value::Null, "an exit is no stop");
}

#[test]
fn an_observer_line_that_is_no_json_leaves_the_case_to_the_ending_step() {
    let place = Place::new("run-malformed");
    fs::create_dir_all(&place.observer).expect("the observer directory is made");
    fs::write(place.observer.join("e1.jsonl"), "{\n").expect("the log is written");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert_eq!(held(reaped.0.pid()).ok(), Some(Held::Running));
    assert!(
        matches!(
            reaped.0.ended(),
            Err(Error::Observer(ObserverError::Line { .. }))
        ),
        "{:?}",
        reaped.0.ended()
    );
    assert_eq!(
        lane.first_failure(),
        None,
        "an error is no recorded failure"
    );
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
    assert_eq!(member(&entry, "stop"), string("lane error"));
}

/// `deep` nests arrays [`json::MAX_DEPTH`] levels deep, which a marker's `case` cannot hold.
fn deep() -> Value {
    (0..json::MAX_DEPTH).fold(Value::Null, |inner, _| Value::Array(vec![inner]))
}

#[test]
fn a_group_marker_that_cannot_be_written_keeps_the_sentinel() {
    let place = Place::new("run-unmarked");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "exit");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = Object::new();
    entry.insert("id", deep());
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert!(matches!(
        ended(&reaped, Held::Ended(3)),
        Ended::Exited { status: 3, .. }
    ));
    let failure = lane.first_failure().expect("a first failure").to_string();
    assert!(
        failure.contains("custody marker could not be written"),
        "{failure}"
    );
    let sentinel = format!("starting-{}.json", std::process::id());
    assert_eq!(
        place.markers(),
        std::slice::from_ref(&sentinel),
        "the sentinel outlives a failed marker"
    );
    let written = fs::read_to_string(place.custody.join(&sentinel)).expect("the sentinel reads");
    let Value::Object(written) = json::parse(&written).expect("JSON") else {
        panic!("the sentinel is an object");
    };
    assert_eq!(written.get("pgid"), Some(&Value::Null));
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    assert!(reaped.gone(), "the ending step reaped the leader");
    assert_eq!(
        place.markers(),
        [sentinel],
        "the ending step leaves the sentinel"
    );
}

/// `refused` prepares the `exit` role in a fresh `Place` and calls `arrange` with the `Place`,
/// `Interrupt` and mutable `Run` before creating the lane. It returns `Ok(())` after the ending step
/// or `Err(error)` if `lane.supervise` fails, followed by whether the role ran and the custody
/// marker names.
fn refused(
    arrange: &dyn Fn(&Place, &Interrupt, &mut Run),
) -> (Result<(), Error>, bool, Vec<String>) {
    let place = Place::new("run-refused");
    let interrupt = Interrupt::new();
    let mut run = Run::new(&place, "exit");
    arrange(&place, &interrupt, &mut run);
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let outcome = match lane.supervise(&case("60"), &mut entry, &run.start(&place)) {
        Ok(supervised) => {
            let mut reaped = Reaped::new(supervised);
            let ended = lane.end(&mut reaped.0, &mut entry);
            assert!(ended.is_ok(), "the ending step reaps the case: {ended:?}");
            Ok(())
        }
        Err(error) => Err(error),
    };
    (outcome, run.ran(), place.markers())
}

#[test]
fn a_sentinel_that_cannot_be_written_starts_no_case() {
    let (outcome, ran, _) = refused(&|place, _, _| {
        fs::write(&place.custody, "").expect("a file takes the directory's name");
    });
    match outcome {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            let reason = reason.to_string();
            assert!(
                reason.contains("custody sentinel could not be written"),
                "{reason}"
            );
        }
        other => panic!("the case is refused, not {other:?}"),
    }
    assert!(!ran, "no case ran");
    let (outcome, ran, _) = refused(&|_, _, _| {});
    assert!(
        outcome.is_ok() && ran,
        "with a custody directory the case runs"
    );
}

#[test]
fn a_spawn_that_fails_removes_the_sentinel() {
    let (outcome, _, markers) = refused(&|place, _, run| {
        let program = place.scratch.0.join("case");
        fs::write(&program, "#!/bin/sh\n").expect("the program is written");
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o644);
        fs::set_permissions(&program, mode).expect("the program takes its mode");
        run.argv = vec![program.into_os_string()];
    });
    match outcome {
        Err(Error::Unstarted(error)) => {
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{error}"
            );
        }
        other => panic!("the spawn fails, not {other:?}"),
    }
    assert_eq!(
        markers,
        Vec::<String>::new(),
        "no marker outlives a case that never ran"
    );
    let (outcome, _, markers) = refused(&|_, _, _| {});
    assert!(outcome.is_ok(), "{outcome:?}");
    assert_eq!(
        markers.len(),
        1,
        "a case that ran leaves its group's marker: {markers:?}"
    );
}

#[test]
fn a_signal_during_the_sentinel_write_starts_no_case() {
    let (outcome, ran, markers) = refused(&|_, interrupt, _| interrupt.record(libc::SIGTERM));
    match outcome {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, INTERRUPTED);
            assert_eq!(reason, "interrupted by signal 15 before the::case started");
        }
        other => panic!("the case is refused, not {other:?}"),
    }
    assert!(!ran, "no case ran");
    assert_eq!(
        markers,
        Vec::<String>::new(),
        "the sentinel went with the unstarted case"
    );
    let (outcome, ran, _) = refused(&|_, _, _| {});
    assert!(outcome.is_ok() && ran, "with no signal the case runs");
}

/// What one start of a recorded row left: the start's outcome, the role's first failure, the entry,
/// each custody file's text and whether `ran` stands in the scratch directory, every text with the
/// custody path, group ID and process ID replaced by `<custody>`, `<pgid>` and `<pid>`.
struct Left {
    outcome: Result<Ended, Error>,
    failure: Option<String>,
    entry: Object,
    files: Option<Vec<(String, String)>>,
    ran: bool,
}

fn left(argv: &[&str], mut entry: Object, arrange: &dyn Fn(&Place, &Interrupt)) -> Left {
    let place = Place::new("run-recorded");
    let interrupt = Interrupt::new();
    arrange(&place, &interrupt);
    let argv: Vec<OsString> = argv.iter().map(OsString::from).collect();
    let environ: Environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
    let start = Start {
        argv: &argv,
        environ: &environ,
        cwd: Some(&place.scratch.0),
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let (outcome, pgid) = match lane.supervise(&case("30"), &mut entry, &start) {
        Ok(supervised) => {
            let mut reaped = Reaped::new(supervised);
            let outcome = reaped
                .0
                .ended
                .as_ref()
                .map(Clone::clone)
                .map_err(|error| Error::Process(std::io::Error::other(error.to_string())));
            let ended = lane.end(&mut reaped.0, &mut entry);
            assert!(ended.is_ok(), "the ending step reaps the case: {ended:?}");
            (outcome, Some(reaped.0.pid()))
        }
        Err(error) => (Err(error), None),
    };
    let custody = place.custody.display().to_string();
    let mask = |text: &str| {
        let mut text = text.replace(&custody, "<custody>");
        if let Some(pgid) = pgid {
            for (from, to) in [
                (format!("{pgid}.json"), "<pgid>.json"),
                (format!("\"pgid\": {pgid}"), "\"pgid\": <pgid>"),
                (format!("process group {pgid} "), "process group <pgid> "),
            ] {
                text = text.replace(&from, to);
            }
        }
        let own = std::process::id();
        text.replace(&format!("starting-{own}"), "starting-<pid>")
            .replace(&format!("\"supervisor\": {own}"), "\"supervisor\": <pid>")
    };
    let files = place.custody.is_dir().then(|| {
        place
            .markers()
            .into_iter()
            .map(|name| {
                let body = fs::read_to_string(place.custody.join(&name)).expect("a marker reads");
                (mask(&name), mask(&body))
            })
            .collect()
    });
    let outcome = outcome.map_err(|error| match error {
        Error::Refused { code, reason } => Error::Refused {
            code,
            reason: Text::from(mask(&reason.to_string()).as_str()),
        },
        other => other,
    });
    let mut entry = entry.without("seconds");
    if let Some(Value::String(custody)) = entry.get("custody") {
        let masked = Text::from(mask(&custody.to_string()).as_str());
        entry.insert("custody", Value::String(masked));
    }
    Left {
        outcome,
        failure: lane
            .first_failure()
            .map(|failure| mask(&failure.to_string())),
        entry,
        files,
        ran: place.scratch.0.join("ran").exists(),
    }
}

fn row_named(name: &str) -> Object {
    recorded("supervise")
        .into_iter()
        .find(|row| text_of(row, "name") == name)
        .unwrap_or_else(|| panic!("the row {name} is recorded"))
}

fn files_of(row: &Object) -> Option<Vec<(String, String)>> {
    let Some(Value::Object(files)) = row.get("files") else {
        return None;
    };
    let mut files: Vec<(String, String)> = files
        .iter()
        .map(|(name, body)| match body {
            Value::String(body) => (name.to_string(), body.to_string()),
            other => panic!("a recorded file is a text, not {other:?}"),
        })
        .collect();
    files.sort();
    Some(files)
}

fn reason_of(row: &Object) -> String {
    let Some(Value::Object(result)) = row.get("result") else {
        panic!("the row holds a refusal");
    };
    text_of(result, "reason")
}

fn custody_of(entry: &Object) -> String {
    text_of(entry, "custody")
}

/// `basics` compares a start with its recorded row: whether the command ran, a first failure where
/// the row records none, and a refusal's code.
fn basics(run: &Left, row: &Object) {
    let name = text_of(row, "name");
    assert_eq!(Some(&Value::Bool(run.ran)), row.get("ran"), "{name}: ran");
    if row.get("first_failure") == Some(&Value::Null) {
        assert_eq!(run.failure, None, "{name}: the first failure");
    }
    if let Some(Value::Object(result)) = row.get("result") {
        let Err(Error::Refused { code, .. }) = &run.outcome else {
            panic!("{name}: the start is refused, not {:?}", run.outcome);
        };
        let code = Value::Integer(
            u64::try_from(*code)
                .expect("a refusal code is positive")
                .into(),
        );
        assert_eq!(Some(&code), result.get("code"), "{name}: the code");
    }
}

/// The sentences of the recorded rows end in the error's own text, which Python and the Rust
/// module phrase differently. `ahead_of` returns the prefix through the first `error_from` match.
fn ahead_of(sentence: &str, error_from: &str) -> String {
    let at = sentence
        .find(error_from)
        .unwrap_or_else(|| panic!("{sentence:?} holds {error_from:?}"));
    sentence[..at + error_from.len()].to_owned()
}

#[test]
fn every_recorded_start_row_gives_the_script_s_markers_and_sentences() {
    let sh = ["/bin/sh", "-c", "echo > ran"];
    let row = row_named("a signal recorded by the sentinel's write");
    let run = left(&sh, entry(), &|_, interrupt| {
        interrupt.record(libc::SIGTERM)
    });
    basics(&run, &row);
    match &run.outcome {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(*code, INTERRUPTED);
            assert_eq!(reason.to_string(), reason_of(&row));
        }
        other => panic!("the start is refused, not {other:?}"),
    }
    assert_eq!((run.files, run.ran), (files_of(&row), false));

    let row = row_named("a sentinel that cannot be written");
    let run = left(&sh, entry(), &|place, _| {
        fs::write(&place.custody, "").expect("a file takes the directory's name");
    });
    basics(&run, &row);
    let under = "could not be written under <custody>: ";
    match &run.outcome {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(*code, REJECTED);
            let reason = reason.to_string();
            assert_eq!(ahead_of(&reason, under), ahead_of(&reason_of(&row), under));
        }
        other => panic!("the start is refused, not {other:?}"),
    }
    assert_eq!((run.files, run.ran), (files_of(&row), false));

    let row = row_named("a case that exits");
    let run = left(&sh, entry(), &|_, _| {});
    basics(&run, &row);
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(run.outcome.ok(), Some(exited));
    assert_eq!(Some(&Value::Object(run.entry)), row.get("entry"));
    let marker = |files: Option<Vec<(String, String)>>| {
        let files = files.expect("the custody directory stands");
        assert_eq!(files.len(), 1, "{files:?}");
        let Value::Object(marker) = json::parse(&files[0].1.replace("<pgid>", "0")).expect("JSON")
        else {
            panic!("a marker is an object");
        };
        (files[0].0.clone(), marker.without("members"))
    };
    assert_eq!(
        marker(run.files),
        marker(files_of(&row)),
        "the group's marker"
    );
    assert!(run.ran);

    let row = row_named("a group marker that fails beside a custody");
    let mut held = Object::new();
    held.insert("id", deep());
    held.insert("custody", string("held: earlier"));
    let run = left(&["/bin/true"], held, &|_, _| {});
    basics(&run, &row);
    assert!(matches!(run.outcome, Ok(Ended::Exited { status: 0, .. })));
    let Some(Value::Object(recorded_entry)) = row.get("entry") else {
        panic!("the row holds its entry");
    };
    let (custody, recorded_custody) = (custody_of(&run.entry), custody_of(recorded_entry));
    let noted = "could not be written under <custody> (";
    assert_eq!(
        ahead_of(&custody, noted),
        ahead_of(&recorded_custody, noted)
    );
    let offline = "), so take this host offline";
    assert!(custody.ends_with(offline) && recorded_custody.ends_with(offline));
    assert_eq!(
        (run.failure, run.files),
        (None, files_of(&row)),
        "the sentinel stays"
    );

    let row = row_named("a group marker that fails");
    let mut failed = Object::new();
    failed.insert("id", deep());
    let run = left(&["/bin/true"], failed, &|_, _| {});
    basics(&run, &row);
    assert!(matches!(run.outcome, Ok(Ended::Exited { status: 0, .. })));
    let failure = run.failure.expect("a first failure");
    let recorded_failure = text_of(&row, "first_failure");
    let marker = "'s custody marker could not be written under <custody>: ";
    assert!(
        failure.contains(marker) && recorded_failure.contains(marker),
        "{failure}"
    );
    assert_eq!(run.files, files_of(&row), "the sentinel stays");

    let row = row_named("a spawn that fails");
    let place = Place::new("run-unrunnable");
    let program = place.scratch.0.join("case");
    fs::write(&program, "#!/bin/sh\n").expect("the program is written");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o644);
    fs::set_permissions(&program, mode).expect("the program takes its mode");
    let path = program.display().to_string();
    let run = left(&[path.as_str()], entry(), &|_, _| {});
    basics(&run, &row);
    assert_eq!(text_of(&row, "raises"), "PermissionError");
    match &run.outcome {
        Err(Error::Unstarted(error)) => {
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        }
        other => panic!("the spawn fails, not {other:?}"),
    }
    assert_eq!(run.files, files_of(&row), "the sentinel went");
}

#[test]
fn an_exit_by_a_signal_is_the_signal_s_negated_number() {
    let place = Place::new("run-term");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "kill");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: -libc::SIGKILL,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(-libc::SIGKILL)), exited);
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    assert!(reaped.gone(), "the ending step reaped the leader");
}

#[test]
fn a_log_write_past_the_file_size_limit_with_sigxfsz_ignored_is_a_recorded_failure_kind() {
    let place = Place::new("run-fsize");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "fsize");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert!(matches!(
        ended(&reaped, Held::Ended(0)),
        Ended::Exited { status: 0, .. }
    ));
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    let verdict = fs::read_to_string(run.directory.join("fault")).expect("the role's verdict");
    assert_eq!(verdict, "write EFBIG failure");
}

#[test]
fn a_marker_that_fails_by_another_error_leaves_the_case_to_the_ending_step() {
    let place = Place::new("run-unnamed");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = Object::new();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert_eq!(held(reaped.0.pid()).ok(), Some(Held::Running));
    assert!(
        matches!(
            reaped.0.ended(),
            Err(Error::Custody(crate::hardware_host::StopError::Entry("id")))
        ),
        "{:?}",
        reaped.0.ended()
    );
    let sentinel = format!("starting-{}.json", std::process::id());
    assert_eq!(
        place.markers(),
        std::slice::from_ref(&sentinel),
        "the sentinel stays"
    );
    assert!(run.armed(), "the role arms its parent-death signal");
    let ending = lane.end(&mut reaped.0, &mut entry);
    assert!(matches!(ending, Err(Error::Custody(_))), "{ending:?}");
    let pid = reaped.0.pid();
    assert_eq!(state(pid), "T", "the ending step's hold stopped the group");
    assert_eq!(member(&entry, "stop"), string("lane error"));
    assert!(
        lane.held().is_empty(),
        "a hold that fails leaves the held list as it stood"
    );
    assert_eq!(place.markers(), [sentinel], "the sentinel guards the host");
}

#[test]
fn a_start_that_start_leader_refuses_removes_the_sentinel() {
    let place = Place::new("run-unopened");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "exit");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let blocked = place.scratch.0.join("file");
    fs::write(&blocked, "").expect("the file is written");
    let unopened = blocked.join("out");
    let empty: Vec<OsString> = Vec::new();
    for (argv, stdout) in [(&run.argv, unopened.as_path()), (&empty, place.stdout())] {
        let start = Start {
            argv,
            environ: &run.environ,
            cwd: None,
            stdout,
            stderr: place.stderr(),
        };
        match lane.supervise(&case("60"), &mut entry(), &start) {
            Err(Error::Start(Stop::Refused { code, .. })) => assert_eq!(code, REJECTED),
            Err(Error::Start(Stop::Fault(fault))) => {
                assert!(fault.to_string().starts_with("supervise: "), "{fault}");
            }
            Err(error) => panic!("the shared start refuses, not {error}"),
            Ok(supervised) => panic!("no case starts, not {}", supervised.pid()),
        }
        assert!(place.markers().is_empty(), "the sentinel went");
    }
    assert!(!run.ran(), "no case ran");
}

#[test]
fn the_readiness_is_appended_once_across_turns() {
    let place = Place::new("run-ready-once");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready");
    let log = place.observer.join("e1.jsonl");
    let mut clocks = Hooked::new();
    let mut seen = 0;
    clocks.on_sleep = Box::new(|_| {
        let ready = fs::read_to_string(&log).is_ok_and(|log| log.contains("\"kind\": \"ready\""));
        seen += usize::from(ready);
        if seen == 3 {
            interrupt.record(libc::SIGTERM);
        }
    });
    let declared = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Ended::Stopped(Text::from("lane signal 15"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    let log = fs::read_to_string(place.observer.join("e1.jsonl")).expect("the log reads");
    assert_eq!(log.matches("\"kind\": \"ready\"").count(), 1, "{log}");
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn the_kill_point_waits_for_the_readiness() {
    let place = Place::new("run-kill-unready");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let declared = role("owner", r#"{"ready": "READY", "kill": 0}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, System);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop, "no readiness, no kill");
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn a_lane_runs_one_case_until_its_ending_step() {
    let place = Place::new("run-one");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "exit");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    match lane.supervise(&case("60"), &mut self::entry(), &run.start(&place)) {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            assert!(reason.to_string().contains("another case of its lane runs"));
        }
        Err(error) => panic!("the second case is refused, not {error}"),
        Ok(supervised) => panic!("the second case is refused, not {}", supervised.pid()),
    }
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    let after = entry.clone();
    assert!(
        lane.end(&mut reaped.0, &mut entry).is_ok(),
        "a second ending step does nothing"
    );
    assert_eq!(entry, after);
    let run = Run::new(&place, "exit");
    let mut entry = self::entry();
    let mut next = started(&mut lane, &place, &run, "60", &mut entry);
    if let Err(error) = lane.end(&mut next.0, &mut entry) {
        panic!("behind the ending step the next case runs and ends: {error}");
    }
}

#[test]
fn a_leader_another_waiter_reaped_gives_echild_and_gets_nothing() {
    let place = Place::new("run-reaped");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "exit");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert_eq!(
        reaped.0.ended().ok(),
        Some(&Ended::Exited {
            status: 3,
            descendants: false
        }),
        "the leader exited and stays unreaped"
    );
    assert_eq!(held(reaped.0.pid()).ok(), Some(Held::Ended(3)));
    let status = reaped
        .0
        .child
        .wait()
        .expect("the case's leader is reaped elsewhere");
    assert_eq!(status.code(), Some(3));
    match lane.end(&mut reaped.0, &mut entry) {
        Err(Error::Process(error)) => assert_eq!(error.raw_os_error(), Some(libc::ECHILD)),
        other => panic!("the ending step reports the reap elsewhere, not {other:?}"),
    }
    assert_eq!(
        member(&entry, "stop"),
        Value::Null,
        "the ending step held nothing"
    );
    assert!(lane.held().is_empty());
}

fn beside(leader: u32) -> Vec<String> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&pid| pid != leader)
        .filter_map(|pid| {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let fields: Vec<&str> = stat
                .rsplit_once(')')
                .map_or(Vec::new(), |(_, rest)| rest.split_whitespace().collect());
            let state = fields.first()?.to_string();
            (fields.get(2) == Some(&leader.to_string().as_str())).then_some(state)
        })
        .collect()
}

fn exited_first(place: &Place) -> Hooked<'static> {
    let custody = place.custody.clone();
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(move |at| {
        if at != 0 {
            return;
        }
        let pid = fs::read_dir(&custody)
            .expect("the custody directory lists")
            .filter_map(|entry| {
                let name = entry.ok()?.file_name();
                name.to_str()?.strip_suffix(".json")?.parse().ok()
            })
            .next()
            .expect("the group's marker names its pid");
        let begun = Instant::now();
        while !matches!(held(pid), Ok(Held::Ended(_))) && begun.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(matches!(held(pid), Ok(Held::Ended(_))), "the leader exits");
    });
    clocks
}

fn observer_events(place: &Place, kind: &str) -> usize {
    let log = fs::read_to_string(place.observer.join("e1.jsonl")).unwrap_or_default();
    log.matches(&format!("\"kind\": \"{kind}\"")).count()
}

fn observed_names(entry: &Object) -> Vec<Value> {
    let Some(Value::Array(events)) = entry.get("observed") else {
        return Vec::new();
    };
    events
        .iter()
        .map(|event| match event {
            Value::Object(event) => member(event, "name"),
            other => panic!("an observed event is an object, not {other:?}"),
        })
        .collect()
}

#[test]
fn the_kill_point_counts_from_the_readiness_and_not_from_the_start() {
    let place = Place::new("run-kill-late");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "late-ready");
    let declared = role("owner", r#"{"ready": "READY", "kill": 0.3}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, System);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let now = System.monotonic_ns().expect("the clock reads");
    assert_eq!(ended(&reaped, Held::Running), Ended::Kill);
    let Some(Value::Object(ready)) = entry.get("ready") else {
        panic!("the readiness is recorded");
    };
    let Some(Value::Integer(at)) = ready.get("monotonic_ns") else {
        panic!("the readiness holds its reading");
    };
    let at: u64 = at.to_string().parse().expect("a reading");
    assert!(now.saturating_sub(at) >= 300_000_000, "{now} {at}");
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

/// `stepped` gives a [`Hooked`] clock that advances `step` nanoseconds for each sleep of the lane,
/// with `log` named so that the observer's lock waits leave its time alone.
fn stepped(place: &Place, step: u64) -> Hooked<'static> {
    let mut clocks = Hooked::new();
    clocks.step = Some(step);
    clocks.log = Some(place.observer.join("e1.jsonl"));
    clocks
}

fn seconds_at(entry: &Object) -> f64 {
    match entry.get("seconds") {
        Some(Value::Float(seconds)) => *seconds,
        other => panic!("the seconds are a float, not {other:?}"),
    }
}

#[test]
fn the_deadline_passes_only_past_its_last_second() {
    let place = Place::new("run-deadline-edge");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let clocks = stepped(&place, 50_000_000);
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.1", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert_eq!(lane.clocks.slept, 3, "the turn at 0.1 seconds runs on");
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
    assert_eq!(seconds_at(&entry), 0.15);
}

#[test]
fn a_signal_recorded_on_the_turn_at_the_deadline_itself_stops_the_case_as_a_lane_signal() {
    let place = Place::new("run-deadline-signal-edge");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut clocks = stepped(&place, 50_000_000);
    clocks.on_sleep = Box::new(|earlier| {
        if earlier == 1 {
            interrupt.record(libc::SIGTERM);
        }
    });
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.1", &mut entry);
    let stop = Text::from("lane signal 15");
    assert_eq!(ended(&reaped, Held::Running), Ended::Stopped(stop.clone()));
    assert_eq!(member(&entry, "stop"), Value::String(stop));
    assert_eq!(lane.clocks.slept, 2);
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn the_kill_point_passes_at_its_last_second() {
    let place = Place::new("run-kill-edge");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready");
    let stdout = place.stdout().to_owned();
    let mut clocks = stepped(&place, 50_000_000);
    clocks.on_read = Box::new(move |at| {
        let begun = Instant::now();
        while at == 0
            && !fs::read_to_string(&stdout).is_ok_and(|out| out.contains("READY"))
            && begun.elapsed() < LIMIT
        {
            thread::sleep(Duration::from_millis(2));
        }
    });
    let declared = role("owner", r#"{"ready": "READY", "kill": 0.1}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert_eq!(ended(&reaped, Held::Running), Ended::Kill);
    assert_eq!(
        lane.clocks.slept, 2,
        "the kill point counts from the first turn's readiness"
    );
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

/// Each `step` places the turn behind the first sleep 0.0005 seconds past the deadline, a decimal tie
/// at the third place: Python's `round` of 1.0005 gives 1.0 and of 2.0005 gives 2.001.
#[test]
fn the_seconds_round_a_tie_as_python_rounds_the_same_float() {
    for (step, deadline, rounded) in [(1_000_500_000, "1", 1.0), (2_000_500_000, "2", 2.001)] {
        let place = Place::new("run-seconds-tie");
        let interrupt = Interrupt::new();
        let run = Run::new(&place, "wait");
        let clocks = stepped(&place, step);
        let mut lane = live(
            &place,
            &place.observer,
            role("owner", "{}"),
            &interrupt,
            clocks,
        );
        let mut entry = entry();
        let mut reaped = started(&mut lane, &place, &run, deadline, &mut entry);
        let stop = Ended::Stopped(Text::from("deadline"));
        assert_eq!(ended(&reaped, Held::Running), stop);
        held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
        assert_eq!(seconds_at(&entry), rounded, "{deadline}");
    }
}

#[test]
fn a_passed_deadline_outranks_a_signal_recorded_in_the_same_turn() {
    let place = Place::new("run-deadline-first");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(|at| {
        if at == 1 {
            assert!(run.armed(), "the role arms its parent-death signal");
            interrupt.record(libc::SIGTERM);
        }
    });
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.000001", &mut entry);
    let stop = Text::from("deadline");
    assert_eq!(ended(&reaped, Held::Running), Ended::Stopped(stop.clone()));
    assert_eq!(member(&entry, "stop"), Value::String(stop));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn observations_on_both_streams_behind_the_exit_are_relayed() {
    let place = Place::new("run-observe-exit");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe-exit");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        exited_first(&place),
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    let mut names = observed_names(&entry);
    names.sort_by_key(|name| format!("{name:?}"));
    assert_eq!(names, [string("err"), string("out")]);
    assert_eq!(observer_events(&place, "observed"), 2);
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
}

#[test]
fn an_observation_is_relayed_once_across_turns() {
    let place = Place::new("run-observe-once");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe");
    let log = place.observer.join("e1.jsonl");
    let mut clocks = Hooked::new();
    let mut seen = 0;
    clocks.on_sleep = Box::new(|_| {
        let observed = fs::read_to_string(&log).is_ok_and(|log| log.contains("\"observed\""));
        seen += usize::from(observed);
        if seen == 3 {
            interrupt.record(libc::SIGTERM);
        }
    });
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Ended::Stopped(Text::from("lane signal 15"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert_eq!(observed_names(&entry), [string("x")]);
    assert_eq!(observer_events(&place, "observed"), 1);
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn a_readiness_that_cannot_be_recorded_stops_the_case() {
    let place = Place::new("run-ready-blocked");
    let blocked = place.scratch.0.join("file");
    fs::write(&blocked, "").expect("the file is written");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready");
    let declared = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = live(
        &place,
        &blocked.join("observer"),
        declared,
        &interrupt,
        System,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let Ended::Stopped(stop) = ended(&reaped, Held::Running) else {
        panic!("the readiness's failure stops the case");
    };
    assert!(stop.to_string().starts_with("observer failure: "), "{stop}");
    assert_eq!(member(&entry, "stop"), Value::String(stop));
    assert_eq!(entry.get("ready"), None, "no readiness stands");
    let failure = lane.first_failure().expect("a first failure").to_string();
    assert!(
        failure.starts_with("the::case could not record its readiness: "),
        "{failure}"
    );
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn an_observation_that_fails_behind_the_exit_keeps_the_exit() {
    let place = Place::new("run-exit-blocked");
    let blocked = place.scratch.0.join("file");
    fs::write(&blocked, "").expect("the file is written");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe-exit");
    let observer = blocked.join("observer");
    let owner = role("owner", "{}");
    let mut lane = live(&place, &observer, owner, &interrupt, exited_first(&place));
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    let Some(Value::String(stop)) = entry.get("stop") else {
        panic!("the failure stands as the entry's stop");
    };
    assert!(stop.to_string().starts_with("observer failure: "), "{stop}");
    let failure = lane.first_failure().expect("a first failure").to_string();
    assert!(
        failure.starts_with("the::case could not record an observation: "),
        "{failure}"
    );
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    assert!(reaped.gone());
}

#[test]
fn an_exited_leader_whose_member_cannot_be_held_is_left_unreaped_with_its_member() {
    let place = Place::new("run-member-unheld");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "fork");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = Object::new();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert!(reaped.0.ended().is_err(), "{:?}", reaped.0.ended());
    let pid = reaped.0.pid();
    let begun = Instant::now();
    while held(pid).ok() != Some(Held::Ended(0)) && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(held(pid).ok(), Some(Held::Ended(0)), "the leader exited");
    let ending = lane.end(&mut reaped.0, &mut entry);
    assert!(matches!(ending, Err(Error::Custody(_))), "{ending:?}");
    assert_eq!(
        held(pid).ok(),
        Some(Held::Ended(0)),
        "the leader stays unreaped"
    );
    assert!(lane.held().is_empty());
    assert!(!beside(pid).is_empty(), "the member is left in its group");
}

#[test]
fn a_second_ending_step_behind_a_failed_one_is_refused_and_the_guarded_lane_starts_no_case() {
    let place = Place::new("run-guarded");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let mut entry = Object::new();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert!(run.armed(), "the role arms its parent-death signal");
    let ending = lane.end(&mut reaped.0, &mut entry);
    assert!(matches!(ending, Err(Error::Custody(_))), "{ending:?}");
    let after = entry.clone();
    match lane.end(&mut reaped.0, &mut entry) {
        Err(Error::Refused { code, .. }) => assert_eq!(code, REJECTED),
        other => panic!("a second ending step is refused, not {other:?}"),
    }
    assert_eq!(entry, after, "the refused step changes no entry");
    let sentinel = place
        .custody
        .join(format!("starting-{}.json", std::process::id()));
    let bytes = fs::read(&sentinel).expect("the sentinel stands");
    let next = Run::new(&place, "exit");
    match lane.supervise(&case("60"), &mut self::entry(), &next.start(&place)) {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            assert!(
                reason.to_string().contains("custody sentinel guards"),
                "{reason}"
            );
        }
        Err(error) => panic!("the next case is refused, not {error}"),
        Ok(supervised) => panic!("the next case is refused, not {}", supervised.pid()),
    }
    assert_eq!(
        fs::read(&sentinel).ok(),
        Some(bytes),
        "the sentinel is unchanged"
    );
    assert_eq!(state(reaped.0.pid()), "T", "the first group stays");
}

#[test]
fn an_ending_step_of_another_lane_s_case_is_refused() {
    let (first, second) = (Place::new("run-lane-a"), Place::new("run-lane-b"));
    let interrupt = Interrupt::new();
    let run = Run::new(&first, "wait");
    let owner = || role("owner", "{}");
    let mut lane = live(&first, &first.observer, owner(), &interrupt, System);
    let mut other = live(&second, &second.observer, owner(), &interrupt, System);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &first, &run, "0.3", &mut entry);
    let after = entry.clone();
    match other.end(&mut reaped.0, &mut entry) {
        Err(Error::Refused { code, .. }) => assert_eq!(code, REJECTED),
        other => panic!("another lane's case is refused, not {other:?}"),
    }
    assert_eq!(entry, after);
    assert!(other.held().is_empty() && second.markers().is_empty());
    assert_eq!(held(reaped.0.pid()).ok(), Some(Held::Running));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&first, &run), "T");
}

#[test]
fn a_signal_recorded_inside_the_sentinel_write_starts_no_case() {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let place = Place::new("run-signal-writing");
    fs::remove_file(&place.boot).expect("the boot identity file goes");
    let fifo = std::ffi::CString::new(place.boot.as_os_str().as_encoded_bytes()).expect("a path");
    // SAFETY: `mkfifo` reads the NUL-terminated path `fifo`, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "exit");
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        System,
    );
    let outcome = thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let begun = Instant::now();
            let mut boot = loop {
                let opened = fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&place.boot);
                match opened {
                    Ok(boot) => break boot,
                    Err(error)
                        if error.raw_os_error() == Some(libc::ENXIO) && begun.elapsed() < LIMIT =>
                    {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => {
                        let file = place.scratch.0.join("boot");
                        fs::write(&file, "").expect("a file stands in for the boot identity");
                        fs::rename(&file, &place.boot).expect("the file replaces the pipe");
                        panic!("the sentinel's write reads the boot identity: {error}")
                    }
                }
            };
            interrupt.record(libc::SIGTERM);
            boot.write_all(format!("{}\n", crate::hardware_run::lane::tests::BOOT).as_bytes())
                .expect("the boot identity is written");
        });
        let outcome = lane.supervise(&case("60"), &mut entry(), &run.start(&place));
        writer.join().expect("the writer ends");
        outcome.map(Reaped::new)
    });
    match outcome {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, INTERRUPTED);
            assert_eq!(reason, "interrupted by signal 15 before the::case started");
        }
        Err(error) => panic!("the case is refused, not {error}"),
        Ok(reaped) => panic!("the case is refused, not {}", reaped.0.pid()),
    }
    assert!(!run.ran(), "no case ran");
    assert!(place.markers().is_empty(), "the sentinel went");
}

#[test]
fn two_spellings_of_one_output_file_are_relayed_as_one_stream() {
    let environ = Environ::new();
    let spelled = |stdout: &str, stderr: &str| {
        let start = Start {
            argv: &[],
            environ: &environ,
            cwd: None,
            stdout: Path::new(stdout),
            stderr: Path::new(stderr),
        };
        super::streams(&start).len()
    };
    assert_eq!(spelled("case.out", "./case.out"), 1);
    assert_eq!(spelled("/x/case.out", "/x//case.out/"), 1);
    assert_eq!(spelled("//x", "/x"), 2, "two leading slashes stay apart");
    assert_eq!(spelled("case.out", "case.err"), 2);
}

#[test]
fn one_turn_relays_every_waiting_observation_before_it_reads_the_deadline() {
    let place = Place::new("run-observe-three");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe-three");
    let stdout = place.stdout().to_owned();
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(move |at| {
        let begun = Instant::now();
        while at == 0
            && fs::read_to_string(&stdout).map_or(0, |out| out.matches("observe: ").count()) < 3
            && begun.elapsed() < LIMIT
        {
            thread::sleep(Duration::from_millis(2));
        }
    });
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.000001", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    let names = [string("a"), string("b"), string("c")];
    assert_eq!(
        observed_names(&entry),
        names,
        "the deadline waits behind the relay"
    );
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}
